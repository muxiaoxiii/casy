// @vitest-environment jsdom
/**
 * CaseListView「本案全景时间轴」的数据来源。
 *
 * 守住的边界：
 *   1. **时间轴窗口不能只有一个月。** `get_calendar_events` 的 month_count 不传
 *      就是 1（src-tauri/src/commands/calendar.rs:67），而 get_case_timeline
 *      不含 calendar_events——于是这条调用是用户自建日程的唯一来源。
 *      修前 submitEvent 弹"已记入本案时间轴与日历"然后只重查当前月，
 *      上/下个月的事件永远不出现，而这个 tab 叫"全景"。
 *   2. **期限三档必须归到"期限记录"分类。** 修前 `filter(ev=>ev.type==='event')`
 *      只留独立日程，把 deadline_red/yellow/green 和 hearing 全丢了，
 *      于是"期限记录"筛选丸几乎永远点出空——而案件明明有 case_deadlines。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { reactive } from 'vue'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia } from 'pinia'
import CaseListView from '../../src/modules/cases/views/CaseListView.vue'

const state = vi.hoisted(() => ({
  route: null as any,
  events: vi.fn(),
  timeline: vi.fn(),
  listCases: vi.fn(),
  listTasks: vi.fn(),
  listFiles: vi.fn(),
  listDirs: vi.fn(),
  listHearings: vi.fn(),
  relations: vi.fn(),
  push: vi.fn(),
  replace: vi.fn(),
}))

vi.mock('vue-router', () => ({
  useRoute: () => state.route,
  useRouter: () => ({ push: state.push, replace: state.replace }),
}))
vi.mock('element-plus', () => ({
  ElMessage: { error: vi.fn(), success: vi.fn(), warning: vi.fn(), info: vi.fn() },
  ElMessageBox: { confirm: vi.fn().mockResolvedValue(true) },
}))
vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    on: () => () => {},
    emit: () => {},
    cases: {
      list: state.listCases,
      timeline: state.timeline,
      listHearings: state.listHearings,
      relations: state.relations,
      caseTypeMetrics: async () => ({ ok: true, data: null }),
      exportCases: async () => ({ ok: true, data: '/tmp/x.csv' }),
    },
    tasks: { list: state.listTasks },
    files: { list: state.listFiles, listCaseDirs: state.listDirs },
    calendar: { events: state.events },
  },
}))

let view: VueWrapper | undefined

afterEach(() => {
  view?.unmount()
  view = undefined
  vi.clearAllMocks()
})

const CASE = {
  id: 'c1',
  caseName: '某发明专利无效宣告案',
  caseNo: '第 6W123456 号',
  track: 'patent_invalidation',
  caseRoute: '专利无效',
}

function stubAll() {
  return {
    CaseFilterBar: true, CaseWizard: true, CaseAttributes: true, ProcedureBoard: true,
    WhiteboardEntry: true, CaseImportDialog: true, StateFeedback: true, EmptyState: true,
    SkeletonCard: true, ContextMenu: true, CaseViewSwitcher: true,
  }
}

async function setup(calendarEvents: any[] = [], domain: any[] = []) {
  state.listCases.mockResolvedValue({ ok: true, data: { items: [CASE], total: 1, page: 1, perPage: 20 } })
  state.listTasks.mockResolvedValue({ ok: true, data: [] })
  state.listFiles.mockResolvedValue({ ok: true, data: [] })
  state.listDirs.mockResolvedValue({ ok: true, data: [] })
  state.listHearings.mockResolvedValue({ ok: true, data: [] })
  state.relations.mockResolvedValue({ ok: true, data: [] })
  state.timeline.mockResolvedValue({ ok: true, data: domain })
  // 忠实复刻 CasyCalendarService.events：Rust 吐的是 event_type（蛇形），
  // service 在 src/core/services/calendar.ts:22 把它映射成 `type`。
  // 这里也要照做，否则测的是前端没见过的数据形状。
  state.events.mockImplementation(async () => ({
    ok: true,
    data: calendarEvents.map((e) => ({ ...e, type: e.eventType })),
  }))
  state.route = reactive({ params: {}, query: {} })

  view = mount(CaseListView, {
    global: {
      plugins: [createPinia()],
      stubs: stubAll(),
      directives: { loading: () => {} },
    },
  })
  for (let i = 0; i < 25; i += 1) await flushPromises()
  return view
}

describe('全景时间轴的日历窗口', () => {
  it('asks the backend for a window wider than the current month', async () => {
    await setup()
    expect(state.events).toHaveBeenCalled()
    const [year, month, monthCount] = state.events.mock.calls[0]
    // 修前是 events(year, month) —— monthCount 不传，Rust 侧 unwrap_or(1)
    expect(monthCount, '只查一个月，"全景"就是假的').toBe(12)
    // 窗口要从当前月往前回溯，否则上个月的事件照样丢
    const now = new Date()
    const startMonthsAgo = (now.getFullYear() - year) * 12 + (now.getMonth() + 1 - month)
    expect(startMonthsAgo).toBeGreaterThan(0)
    expect(monthCount).toBeLessThanOrEqual(12)
  })
})

describe('全景时间轴的期限分类', () => {
  it('puts deadline_red/yellow/green under the 期限记录 filter', async () => {
    const w = await setup([
      { id: 'e1', title: '答复期限', date: '2026-11-20', eventType: 'deadline_red', caseId: 'c1' },
      { id: 'e2', title: '缴费期限', date: '2026-11-25', eventType: 'deadline_yellow', caseId: 'c1' },
      { id: 'e3', title: '口审通知', date: '2026-11-28', eventType: 'hearing', caseId: 'c1' },
      { id: 'e4', title: '客户会议', date: '2026-11-29', eventType: 'event', caseId: 'c1' },
    ])

    const kinds = w.vm.fullTimelineItems.map((i: any) => [i.type, i.title])
    expect(kinds).toContainEqual(['deadline', '答复期限'])
    expect(kinds).toContainEqual(['deadline', '缴费期限'])
    // 庭审也是客观事件，属于"诉讼事件"而不是被丢掉
    expect(kinds).toContainEqual(['event', '口审通知'])
    expect(kinds).toContainEqual(['event', '客户会议'])

    // 筛选丸"期限记录"必须真的筛得出东西
    w.vm.timelineFilter = 'deadline'
    await flushPromises()
    expect(w.vm.filteredTimelineItems.length, '期限记录筛选丸几乎永远点出空').toBe(2)
    // 时间轴按日期倒序（fullTimelineItems 末尾的 sort），所以晚的在前
    expect(w.vm.filteredTimelineItems.map((i: any) => i.title)).toEqual(['缴费期限', '答复期限'])
  })

  it('keeps the raw urgency so the three deadline tiers stay visually distinct', async () => {
    const w = await setup([
      { id: 'e1', title: '答复期限', date: '2026-11-20', eventType: 'deadline_red', caseId: 'c1' },
      { id: 'e2', title: '缴费期限', date: '2026-11-25', eventType: 'deadline_yellow', caseId: 'c1' },
      { id: 'e3', title: '递交期限', date: '2027-01-25', eventType: 'deadline_green', caseId: 'c1' },
    ])
    // 同样按日期倒序：11-20 → 11-25 → 01-25
    expect(w.vm.fullTimelineItems.map((i: any) => i.urgency)).toEqual([
      'deadline_green', 'deadline_yellow', 'deadline_red',
    ])
  })

  it('reports a failed domain-timeline read instead of silently showing "no history"', async () => {
    const w = await setup()
    // setup() 里给的是成功响应，这里覆盖成失败
    state.timeline.mockResolvedValue({ ok: false, error: '时间线读取失败' })
    await w.vm.loadCaseEvents()
    await flushPromises()
    // 两路数据分开报错，且不能互相抹掉
    expect(w.vm.caseDomainError).toContain('时间线读取失败')
    expect(w.vm.caseEventsError, '日程读成功时不该抢着报错').toBe('')
  })

  it('does not let a successful calendar read wipe the domain-timeline error', async () => {
    // 修前两个错误源共用一个 ref，而 `res.ok` 分支无条件把它清空——
    // 日程读成功、域时间线读失败时，错误被自己抹掉，用户看到"暂无该分类时序记录"。
    const w = await setup()
    state.timeline.mockResolvedValue({ ok: false, error: '时间线读取失败' })
    state.events.mockResolvedValue({ ok: true, data: [] })
    await w.vm.loadCaseEvents()
    await flushPromises()
    expect(w.vm.caseDomainError).toContain('时间线读取失败')
  })
})
