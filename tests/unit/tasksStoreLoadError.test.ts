import { describe, it, expect, vi, beforeEach } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'

/**
 * tasks store 的加载错误可见性。
 *
 * 原实现在 `result.ok` 为假时什么都不记：store 里既没有 error 字段，
 * 调用方也无从区分"加载失败"和"本来就没任务"。HomeView / CaseListView /
 * AICompanionView 都直接渲染 `tasks.length === 0` 的空态，
 * 于是后端一抖，用户读到的是"我今天没事做"。
 */
const mocks = vi.hoisted(() => ({ list: vi.fn(), calendar: { events: vi.fn(), holidays: vi.fn() } }))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: { tasks: mocks, calendar: mocks.calendar } }))

beforeEach(() => {
  vi.resetModules()
  vi.clearAllMocks()
  // store 在测试里脱离组件使用，必须先有 active pinia
  setActivePinia(createPinia())
})

async function freshStore() {
  const { useTasksStore } = await import('../../src/stores/tasks')
  return useTasksStore()
}

async function freshCalendarStore() {
  mocks.calendar.holidays.mockResolvedValue({ ok: true, data: { entries: [] } })
  const { useCalendarStore } = await import('../../src/stores/calendar')
  return useCalendarStore()
}

describe('tasks store loadTasks', () => {
  it('records the failure reason instead of looking identical to an empty list', async () => {
    // 用已经剥过错误码的文案：`CAS-1001|` 前缀是在 tauriBridge 里剥的
    // （见 errorCodeDisplay.test.ts），service 交到 store 的就是人话部分。
    mocks.list.mockResolvedValueOnce({ ok: false, error: '任务列表读取失败' })
    const store = await freshStore()

    await store.loadTasks()

    expect(store.listError).toBe('任务列表读取失败')
    expect(store.loading).toBe(false)
    expect(store.tasks).toEqual([])
  })

  it('keeps the previously loaded list on a failed refresh rather than blanking it', async () => {
    mocks.list.mockResolvedValueOnce({ ok: true, data: [{ id: 't1', taskName: '提交证据' }] })
    const store = await freshStore()
    await store.loadTasks()
    expect(store.listError).toBe('')

    mocks.list.mockResolvedValueOnce({ ok: false, error: '数据库锁定' })
    await store.loadTasks()

    expect(store.listError).toBe('数据库锁定')
    // 用户此刻看到的应该还是上一次成功的列表，不是空列表
    expect(store.tasks.map(t => (t as { id: string }).id)).toEqual(['t1'])
  })

  it('clears the error on the next successful load', async () => {
    mocks.list.mockResolvedValueOnce({ ok: false, error: 'boom' })
    const store = await freshStore()
    await store.loadTasks()
    expect(store.listError).toBe('boom')

    mocks.list.mockResolvedValueOnce({ ok: true, data: [] })
    await store.loadTasks()
    expect(store.listError).toBe('')
  })

  it('falls back to a generic message when the backend gives no reason', async () => {
    mocks.list.mockResolvedValueOnce({ ok: false })
    const store = await freshStore()
    await store.loadTasks()
    expect(store.listError).toBe('任务列表加载失败')
  })

  it('does not let a stale response clear a newer load’s loading flag', async () => {
    let resolveFirst: (v: unknown) => void = () => {}
    mocks.list.mockImplementationOnce(() => new Promise(resolve => { resolveFirst = resolve }))
    mocks.list.mockResolvedValueOnce({ ok: true, data: [{ id: 'new' }] })
    const store = await freshStore()

    const stale = store.loadTasks()
    const fresh = store.loadTasks()
    await fresh
    expect(store.loading).toBe(false)

    // 旧请求此时才回来：不能把 loading 重新打开，也不能覆盖新数据
    resolveFirst({ ok: true, data: [{ id: 'old' }] })
    await stale
    expect(store.loading).toBe(false)
    expect(store.tasks.map(t => (t as { id: string }).id)).toEqual(['new'])
  })
})

/**
 * calendar store 的 eventsError（模块 11 补上）。
 *
 * `loadEvents` 原来在 `result.ok` 为假时什么都不记：events 停在 `[]`，
 * 于是"读取失败"和"这个月真的没有日程"对调用方完全同形。
 * HomeView / CalendarView 都直接渲染 `events.length === 0` 的空态，
 * 后端一抖就显示成"你今天没有庭要开"。
 */
describe('calendar store loadEvents 失败必须留痕', () => {
  it('记录失败原因，并且不清空上一次成功加载的日程', async () => {
    const calendar = mocks.calendar
    calendar.events.mockResolvedValueOnce({ ok: true, data: [{ id: 'e1', date: '2026-11-15', title: '开庭', eventType: 'hearing' }] })
    const store = await freshCalendarStore()
    await store.loadEvents(2026, 11)
    expect(store.eventsError).toBe('')

    calendar.events.mockResolvedValueOnce({ ok: false, error: '数据库锁定' })
    await store.loadEvents(2026, 11)

    expect(store.eventsError).toBe('数据库锁定')
    // 用户此刻看到的应该还是上一次成功的日程，不是空日程
    expect(store.events.map((e) => (e as { id: string }).id)).toEqual(['e1'])
    expect(store.loading).toBe(false)
  })

  it('下一次成功加载清掉错误', async () => {
    const calendar = mocks.calendar
    calendar.events.mockResolvedValueOnce({ ok: false, error: 'boom' })
    const store = await freshCalendarStore()
    await store.loadEvents(2026, 11)
    expect(store.eventsError).toBe('boom')

    calendar.events.mockResolvedValueOnce({ ok: true, data: [] })
    await store.loadEvents(2026, 11)
    expect(store.eventsError).toBe('')
  })

  it('后端不给原因时用通用文案，不能落成空串（空串等于"没错误"）', async () => {
    const calendar = mocks.calendar
    calendar.events.mockResolvedValueOnce({ ok: false })
    const store = await freshCalendarStore()
    await store.loadEvents(2026, 11)
    expect(store.eventsError).toBe('日程加载失败')
  })
})
