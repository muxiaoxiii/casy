// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import DashboardView from '../../src/modules/dashboard/DashboardView.vue'

/**
 * DashboardView 的三处收口：
 *
 * 1. **庭审预览截断**：后端 get_upcoming_hearings 没有 LIMIT（`3eaf7f7` 为了修
 *    50 行截断故意去掉的），GanttTimeline 是一场一行、没有虚拟化。庭审密集的
 *    月份能把这一节撑到几百行，把另外三块顶出屏幕。看板侧截断到 30 场，
 *    计数仍报真实总数，并给一个"查看全部"的去处。
 * 2. **全零趋势要有空态**：后端每个月都返回一个点，所以 `trend.length === 0`
 *    永远不成立，模板里"近 N 个月暂无任务记录"原是死分支；判据改成"所有点都是 0"。
 * 3. **整体失败时不盖更新时间**：原来无条件盖戳，一次只成功一部分的刷新会显示
 *    新鲜的"更新于 HH:mm"，而仍然失败的几块悄悄停在空数据上。
 */
const mocks = vi.hoisted(() => ({
  push: vi.fn(),
  trend: vi.fn(),
  status: vi.fn(),
  track: vi.fn(),
  hearings: vi.fn(),
  kpis: vi.fn(),
}))

vi.mock('vue-router', () => ({ useRouter: () => ({ push: mocks.push }) }))
// 真 vue-router 的 push 返回 Promise。DashboardView 的四处跳转现在都走 go()，
// 它挂着 .catch；裸 vi.fn() 返回 undefined 会让 .catch 抛出一个与本测试无关的
// uncaught exception（断言本身通过，但测试进程会报错）。
beforeEach(() => { mocks.push.mockReset(); mocks.push.mockImplementation(async () => undefined) })
vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    cases: { stats: mocks.status },
    dashboard: {
      monthlyTaskTrend: mocks.trend,
      projectStatusDistribution: mocks.status,
      trackDistribution: mocks.track,
      upcomingHearings: mocks.hearings,
      todayKpis: mocks.kpis,
    },
    on: () => () => {},
  },
}))

const OK_KPIS = { ok: true, data: { todayEvents: 1, dueToday: 2, waitingOverdue: 0, reviewDue: 0 } }
const HEARING = (index: number) => ({
  id: `h${index}`,
  title: `庭审${index}`,
  date: '2026-11-20',
  caseId: 'c1',
  caseName: '测试案',
  daysLeft: index % 30,
})

let view: ReturnType<typeof mount> | undefined

function render() {
  view = mount(DashboardView, {
    global: {
      plugins: [ElementPlus],
      // EmptyState 不能 stub 掉：空态文案正是要断言的东西
      stubs: { AreaLineChart: true, DonutChart: true, HBarChart: true, GanttTimeline: true },
    },
  })
  return view
}

beforeEach(() => {
  vi.clearAllMocks()
  mocks.trend.mockResolvedValue({ ok: true, data: [{ month: '2026-06', created: 3, completed: 1 }] })
  mocks.status.mockResolvedValue({ ok: true, data: { active: 2, closed: 1 } })
  mocks.track.mockResolvedValue({ ok: true, data: [{ label: 'civil_tort', value: 2 }] })
  mocks.hearings.mockResolvedValue({ ok: true, data: [HEARING(0)] })
  mocks.kpis.mockResolvedValue(OK_KPIS)
})

afterEach(() => {
  view?.unmount()
  view = undefined
})

describe('DashboardView · 庭审预览截断', () => {
  it('超过预览上限只渲染前 30 场，但计数报真实总数', async () => {
    mocks.hearings.mockResolvedValue({
      ok: true,
      data: Array.from({ length: 80 }, (_, index) => HEARING(index)),
    })
    const wrapper = render()
    await flushPromises()

    const timeline = wrapper.findComponent({ name: 'GanttTimeline' })
    expect(timeline.exists()).toBe(true)
    expect((timeline.props('items') as unknown[]).length).toBe(30)
    expect(wrapper.text()).toContain('80 场')
    expect(wrapper.text()).toContain('预览前 30 场')
  })

  it('没超上限时不出现"预览前 N 场"的提示', async () => {
    mocks.hearings.mockResolvedValue({ ok: true, data: [HEARING(0), HEARING(1)] })
    const wrapper = render()
    await flushPromises()

    expect(wrapper.text()).toContain('2 场')
    expect(wrapper.text()).not.toContain('预览前')
  })

  it('"查看全部"跳到日历议程视图', async () => {
    const wrapper = render()
    await flushPromises()

    const button = wrapper.findAll('button').find(el => el.text().includes('查看全部'))
    expect(button, '近期庭审一节要有"查看全部"入口').toBeTruthy()
    await button!.trigger('click')
    expect(mocks.push).toHaveBeenCalledWith({ name: 'calendar', query: { view: 'agenda' } })
  })
})

describe('DashboardView · 趋势空态', () => {
  it('所有月份都是 0 时显示空态，而不是一张平线图', async () => {
    mocks.trend.mockResolvedValue({
      ok: true,
      data: [
        { month: '2026-04', created: 0, completed: 0 },
        { month: '2026-05', created: 0, completed: 0 },
        { month: '2026-06', created: 0, completed: 0 },
      ],
    })
    const wrapper = render()
    await flushPromises()

    expect(wrapper.findComponent({ name: 'AreaLineChart' }).exists()).toBe(false)
    expect(wrapper.text()).toContain('近 6 个月暂无任务记录')
  })

  it('有数据时照常渲染折线图', async () => {
    const wrapper = render()
    await flushPromises()

    expect(wrapper.findComponent({ name: 'AreaLineChart' }).exists()).toBe(true)
    expect(wrapper.text()).not.toContain('暂无任务记录')
  })
})

describe('DashboardView · 更新时间只在有收获时盖戳', () => {
  it('五个区块全挂时说"数据未能更新"，不显示任何时间', async () => {
    mocks.trend.mockResolvedValue({ ok: false, error: 'offline' })
    mocks.status.mockResolvedValue({ ok: false, error: 'offline' })
    mocks.track.mockResolvedValue({ ok: false, error: 'offline' })
    mocks.hearings.mockResolvedValue({ ok: false, error: 'offline' })
    mocks.kpis.mockResolvedValue({ ok: false, error: 'offline' })
    const wrapper = render()
    await flushPromises()

    expect(wrapper.text()).toContain('数据未能更新')
    expect(wrapper.text()).not.toContain('更新于')
  })

  it('只挂了一半时说"部分数据未更新"，不冒充新鲜时间', async () => {
    mocks.trend.mockResolvedValue({ ok: false, error: 'offline' })
    const wrapper = render()
    await flushPromises()

    expect(wrapper.text()).toContain('任务趋势加载失败')
    expect(wrapper.text()).toContain('部分数据未更新')
    expect(wrapper.text()).not.toContain('更新于')
  })

  it('全部成功才显示"更新于 HH:mm"', async () => {
    const wrapper = render()
    await flushPromises()

    expect(wrapper.text()).toMatch(/更新于 \d{1,2}:\d{2}/)
    expect(wrapper.text()).not.toContain('未能更新')
  })
})
