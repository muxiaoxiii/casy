// @vitest-environment jsdom
/**
 * CalendarView 的深链接与拖拽门闩。
 *
 * 守住的边界：
 *   1. **`?layout=gantt` 不能只在挂载时读一次。** TasksView 的"在甘特图中安排"
 *      （`openScheduleGantt`）推的正是 `/calendar?view=forecast&layout=gantt`；
 *      人已经在 /calendar 上时点它，只有 `view` 在 watch 依赖里、`layout` 没有人看
 *      → 永远落在负荷列表。
 *   2. **agenda 的 14 天窗口必须锚在 `currentDate` 上。** 原来是 `new Date()`，
 *      顶栏的 prev/next/今天按钮只改标题不改内容——用户看着一个什么都不做的导航条。
 *   3. **dragleave 必须判 relatedTarget。** dragleave 会冒泡：指针从日格移到它自己
 *      内部的胶囊/缎带上就触发一次，"指针还压在落点上、高亮却消失了"。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { createPinia } from 'pinia'
import { createRouter, createMemoryHistory } from 'vue-router'
import ElementPlus from 'element-plus'
import i18n from '../../src/locales'
import CalendarView from '../../src/modules/calendar/views/CalendarView.vue'

const calls = vi.hoisted(() => ({
  tasksList: vi.fn(),
  events: vi.fn(),
  casesList: vi.fn(),
  plans: vi.fn(),
  holidays: vi.fn(),
  warnings: vi.fn(),
  levels: vi.fn(),
  overview: vi.fn(),
}))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    tasks: { list: calls.tasksList, plans: calls.plans },
    calendar: {
      events: calls.events,
      holidays: calls.holidays,
      deadlineWarnings: calls.warnings,
      deadlineWarningsWithLevels: calls.levels,
      scheduleOverview: calls.overview,
    },
    cases: { list: calls.casesList },
    on: () => () => {},
    emit: () => {},
  },
}))

let wrapper: VueWrapper | undefined
let router: ReturnType<typeof createRouter>

beforeEach(() => {
  calls.tasksList.mockResolvedValue({ ok: true, data: [] })
  calls.events.mockResolvedValue({ ok: true, data: [] })
  calls.casesList.mockResolvedValue({ ok: true, data: [] })
  calls.plans.mockResolvedValue({ ok: true, data: [] })
  calls.holidays.mockResolvedValue({ ok: true, data: [] })
  calls.warnings.mockResolvedValue({ ok: true, data: [] })
  calls.levels.mockResolvedValue({ ok: true, data: [] })
  calls.overview.mockResolvedValue({ ok: true, data: [] })
  router = createRouter({
    history: createMemoryHistory(),
    routes: [{ path: '/calendar', component: { template: '<div />' } }],
  })
})

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  vi.clearAllMocks()
})

async function setup(query = '') {
  vi.resetModules()
  const View = (await import('../../src/modules/calendar/views/CalendarView.vue')).default
  await router.push(`/calendar${query}`)
  await router.isReady()
  wrapper = mount(View, {
    global: {
      plugins: [router, createPinia(), ElementPlus, i18n],
      stubs: {
        TimeGrid: true,
        HolidayBadges: true,
        DeadlineChip: true,
        TimelineStream: true,
        TaskGantt: true,
        YearHeatmap: true,
        CalendarComposer: true,
        ScheduleOverviewPanel: true,
        DeadlineEnginePanel: true,
        PersonalDaysDialog: true,
        SkeletonCard: true,
        EmptyState: true,
      },
    },
  })
  for (let i = 0; i < 30; i += 1) await flushPromises()
  return wrapper
}

describe('CalendarView 深链接', () => {
  it('honours ?layout=gantt that arrives while already on the page', async () => {
    const w = await setup('?view=forecast&layout=gantt')
    expect(w.vm.forecastMode).toBe('gantt')

    // 关键：已经在 /calendar 上，只改 layout 再推一次
    await router.push('/calendar?view=forecast&layout=list')
    await flushPromises()
    expect(w.vm.forecastMode).toBe('list')
    await router.push('/calendar?view=forecast&layout=gantt')
    await flushPromises()
    expect(w.vm.forecastMode, 'TasksView.openScheduleGantt 推的就是这个组合').toBe('gantt')
  })

  it('anchors the 14-day agenda window on currentDate, not on today', async () => {
    const w = await setup('?view=agenda')
    const first = w.vm.agendaDays[0] as { dateStr: string }
    // 跳到 3 天后
    w.vm.currentDate = new Date(Date.now() + 3 * 86400000)
    await flushPromises()
    const moved = w.vm.agendaDays[0] as { dateStr: string }
    expect(moved.dateStr, '顶栏 prev/next 改了 currentDate，14 天窗口必须跟着走').not.toBe(first.dateStr)
  })

  it('steps the agenda window by 14 days, not by a month', async () => {
    const w = await setup('?view=agenda')
    const first = w.vm.agendaDays[0] as { dateStr: string }
    w.vm.nextPeriod()
    await flushPromises()
    const next = w.vm.agendaDays[0] as { dateStr: string }
    const days = Math.round(
      (new Date(`${next.dateStr}T00:00:00`).getTime() - new Date(`${first.dateStr}T00:00:00`).getTime()) / 86400000,
    )
    expect(days).toBe(14)
  })
})

describe('CalendarView 拖拽门闩', () => {
  it('keeps the drop highlight when the pointer moves onto a child of the cell', async () => {
    const w = await setup('?view=month')
    w.vm.dragOverKey = '2026-11-16'
    const cell = w.get('.month-matrix-day-cell')
    const child = document.createElement('span')
    cell.element.appendChild(child)
    // relatedTarget 在单元格内部 → 不清高亮
    await cell.trigger('dragleave', { relatedTarget: child })
    expect(w.vm.dragOverKey).toBe('2026-11-16')
  })

  it('clears the drop highlight when the pointer really leaves the cell', async () => {
    const w = await setup('?view=month')
    w.vm.dragOverKey = '2026-11-16'
    const cell = w.get('.month-matrix-day-cell')
    const outside = document.createElement('span')
    document.body.appendChild(outside)
    await cell.trigger('dragleave', { relatedTarget: outside })
    expect(w.vm.dragOverKey).toBe(null)
    outside.remove()
  })

  it('clears the highlight when the pointer leaves the window entirely', async () => {
    const w = await setup('?view=month')
    w.vm.dragOverKey = '2026-11-16'
    await w.get('.month-matrix-day-cell').trigger('dragleave', { relatedTarget: null })
    expect(w.vm.dragOverKey).toBe(null)
  })
})
