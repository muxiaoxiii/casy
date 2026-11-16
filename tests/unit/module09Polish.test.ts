// @vitest-environment jsdom
/**
 * 模块 09（Home / Dashboard / Persons / Whiteboard / Reminder / Notifications）
 * 打磨轮的回归防线。四件事，件件都是"看起来是对的、其实是错的"：
 *
 * 1. **早报的「总案件」不能吃案件列表的筛选**（P1）。
 *    `casesStore.total` 是后端 count_sql 的结果，而那条 SQL 按 store 的 filter
 *    现拼；CaseListView 又会就地改这个 filter 且从不重置。于是
 *    「看板点轨道柱 → 案件列表（已筛选）→ 回首页」一走，一份能导出 PNG 的
 *    早报就印着筛选后的条数。首页必须自己拉一次不带筛选的 case_stats。
 *
 * 2. **承诺事项的勾选框必须绑到任务真实状态上**（P2）。
 *    修前那个 <input type="checkbox"> 没有任何 checked 绑定：浏览器自己翻 DOM，
 *    而 Vue 的 patcher 在两个 vnode 里都找不到 checked 时根本不去碰它。
 *    于是 toggleTask 失败时，勾永远留在一个还没完成的任务旁；更糟的是这一行
 *    :key 是 c.id，todayCommitments 之后重排时 Vue 会搬动同一个 DOM 节点——
 *    那个假勾就跟着跑到另一个任务头上。
 *
 * 3. **提醒级别筛选 tab 必须键盘可达**（P2）。修前是裸 <div> + @click：
 *    带着每级计数的这一行是视觉上最主导的控件，键盘用户一个都 Tab 不到。
 *
 * 4. **提醒列表必须能标记「已处理」**（P3）。修前整张列表只能看：
 *    reminder_log append-only 到 log(200) 的硬上限，一条办完的 R4 会永远留着、
 *    并一直计入 R4 统计卡。record_reminder_feedback 全链路都在，却只有
 *    ReminderToast 一个调用方。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import { createI18n } from 'vue-i18n'
import { createPinia, setActivePinia } from 'pinia'
import zhCN from '../../src/locales/zh-CN.json'

const hoisted = vi.hoisted(() => {
  const context: Record<string, any> = {
    on: () => () => {},
    emit: vi.fn(),
    tasks: { list: vi.fn(), toggle: vi.fn() },
    cases: { list: vi.fn(), stats: vi.fn() },
    calendar: {
      events: vi.fn(),
      holidays: vi.fn(),
      dashboardStats: vi.fn(),
      deadlineWarningsWithLevels: vi.fn(),
      todayBrief: vi.fn(),
      weeklySummary: vi.fn(),
    },
    settings: { get: vi.fn(), profile: vi.fn() },
    ai: { recordDecision: vi.fn() },
  }
  const routerPush = vi.fn()
  const reminderLog = vi.fn()
  const recordFeedback = vi.fn()
  return { context, routerPush, reminderLog, recordFeedback }
})

vi.mock('../../src/core/plugin/context', () => ({ casyContext: hoisted.context }))

// HomeView 与 ReminderView 都用组合式 useRouter()，Options API 的 $router 注入不生效。
// 真 vue-router 的 push 返回 Promise；裸 vi.fn() 返回 undefined 会让组件里的
// .catch 炸成与本测试无关的 uncaught exception。
vi.mock('vue-router', () => ({
  useRouter: () => ({ push: hoisted.routerPush }),
  useRoute: () => ({ query: {} }),
}))
beforeEach(() => { hoisted.routerPush.mockReset(); hoisted.routerPush.mockImplementation(async () => undefined) })

import HomeView from '../../src/modules/home/HomeView.vue'
import ReminderView from '../../src/modules/reminder/views/ReminderView.vue'
import ReminderToast from '../../src/shared/components/ReminderToast.vue'

const ISO_TODAY = (() => {
  const d = new Date()
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
})()

function i18n() {
  return createI18n({ legacy: false, locale: 'zh-CN', messages: { 'zh-CN': zhCN }, missingWarn: false, fallbackWarn: false })
}

let wrapper: VueWrapper | undefined

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  vi.clearAllMocks()
})

// ─────────────────────────────────────────────────────────────
describe('HomeView · 「总案件」不得被案件列表的筛选污染', () => {
  function task(overrides: Record<string, unknown> = {}) {
    return {
      id: 't1', taskName: '提交证据', completed: 0, startBucket: 'today',
      dueDate: null, deadline: null, estimatedMinutes: null, priority: 'normal',
      waitingFor: null, followUpDate: null, taskType: 'action', deferUntil: null,
      plannedStartDate: null, startDate: null, todayIndex: 1,
      ...overrides,
    }
  }

  function stubAll(options: { cases?: Record<string, unknown>[]; storeTotal?: number; statsTotal?: number; statsFails?: boolean } = {}) {
    const ctx = hoisted.context
    ctx.tasks.list.mockResolvedValue({ ok: true, data: [task()] })
    ctx.tasks.toggle.mockResolvedValue({ ok: true, data: {} })
    ctx.cases.list.mockResolvedValue({
      ok: true,
      // store 的 total 是"按当前 filter 现拼的 count_sql"——这里模拟用户
      // 在案件列表页按轨道筛过：只剩 7 条。
      data: { cases: options.cases ?? [], total: options.storeTotal ?? 7, page: 1, perPage: 50 },
    })
    ctx.cases.stats.mockResolvedValue(
      options.statsFails
        ? { ok: false, error: '统计服务不可用' }
        : { ok: true, data: { total: options.statsTotal ?? 128, active: 100, closed: 28 } },
    )
    ctx.calendar.events.mockResolvedValue({ ok: true, data: [] })
    ctx.calendar.holidays.mockResolvedValue({ ok: true, data: { entries: [] } })
    ctx.calendar.dashboardStats.mockResolvedValue({ ok: true, data: {} })
    ctx.calendar.deadlineWarningsWithLevels.mockResolvedValue({ ok: true, data: [] })
    ctx.calendar.todayBrief.mockResolvedValue({ ok: true, data: { id: 'b1', content: '# 今日早报', periodStart: ISO_TODAY } })
    ctx.calendar.weeklySummary.mockResolvedValue({ ok: true, data: { id: 'w1', content: '# 本周复盘', periodStart: ISO_TODAY } })
    ctx.settings.get.mockResolvedValue({ ok: true, data: {} })
    ctx.settings.profile.mockResolvedValue({ ok: true, data: { name: '张律师', work_hours: { start_hour: 9, end_hour: 18 } } })
  }

  async function mountHome(options?: Parameters<typeof stubAll>[0]) {
    stubAll(options)
    setActivePinia(createPinia())
    wrapper = mount(HomeView, {
      global: { plugins: [ElementPlus, i18n()], stubs: { RouterLink: true, transition: false } },
    })
    await flushPromises()
    return wrapper
  }

  it('用不带筛选的 case_stats 总数，而不是 store 里被筛过的 total', async () => {
    const w = await mountHome({ storeTotal: 7, statsTotal: 128 })
    expect(w.vm.totalCases, '早报/周报的「总案件」必须是所内全量').toBe(128)
    // 并且确实发起了那次不带筛选的请求
    expect(hoisted.context.cases.stats).toHaveBeenCalled()
  })

  it('首次就读失败时回落到 store 的值，并渲染错误横幅', async () => {
    // 不能假装是 0：一个假的 0 会跟着导出的 PNG 一起发出去
    const w = await mountHome({ storeTotal: 7, statsTotal: 128, statsFails: true })
    expect(w.vm.totalCases).toBe(7)
    expect(w.text()).toContain('案件总数读取失败')
    expect(w.text()).toContain('统计服务不可用')
  })

  it('刷新失败保留上一次的好值（不清成 0），横幅照旧说明', async () => {
    const w = await mountHome({ storeTotal: 7, statsTotal: 128 })
    expect(w.vm.totalCases).toBe(128)
    hoisted.context.cases.stats.mockResolvedValue({ ok: false, error: '统计服务不可用' })
    await (w.vm as any).loadCasesTotal()
    await flushPromises()
    expect(w.vm.totalCases, '上次读到的好值不许被清掉').toBe(128)
    expect(w.text()).toContain('案件总数读取失败')
  })

  it('承诺事项的勾选框绑到任务真实状态，失败后不会留下假勾', async () => {
    const ctx = hoisted.context
    const w = await mountHome()
    const boxes = w.findAll('input.custom-chk')
    expect(boxes.length, '今日承诺至少要有一条').toBeGreaterThan(0)

    // 未完成 → 未勾选
    expect((boxes[0].element as HTMLInputElement).checked).toBe(false)

    // 失败：浏览器会自己翻 DOM，而 Vue 的 patcher 在 prev === next 时
    // 不会重写 DOM prop —— 必须在失败分支里显式复位。
    ctx.tasks.toggle.mockResolvedValue({ ok: false, error: '更新任务失败' })
    await boxes[0].trigger('click')
    await flushPromises()
    expect((w.findAll('input.custom-chk')[0].element as HTMLInputElement).checked,
      'toggleTask 失败后勾必须弹回未完成').toBe(false)
  })

  it('两条承诺时，失败留下的假勾不会跑到另一条任务上', async () => {
    const ctx = hoisted.context
    // 两条今日承诺，todayIndex 决定顺序
    ctx.tasks.list.mockResolvedValue({ ok: true, data: [
      task({ id: 'ta', taskName: '提交答辩状', todayIndex: 1 }),
      task({ id: 'tb', taskName: '整理证据目录', todayIndex: 2 }),
    ] })
    setActivePinia(createPinia())
    wrapper = mount(HomeView, {
      global: { plugins: [ElementPlus, i18n()], stubs: { RouterLink: true, transition: false } },
    })
    await flushPromises()
    const w = wrapper

    const titles = () => w.findAll('.commitment-item .c-title').map(b => b.text())
    expect(titles()).toEqual(['提交答辩状', '整理证据目录'])

    // 第一条失败。修前它的假勾留在第一个 DOM 节点上；
    // 而这一行 :key 是 c.id，列表一旦重排 Vue 搬动的是同一个节点。
    ctx.tasks.toggle.mockResolvedValue({ ok: false, error: '更新任务失败' })
    await w.findAll('input.custom-chk')[0].trigger('click')
    await flushPromises()

    const boxes = w.findAll('input.custom-chk')
    expect((boxes[0].element as HTMLInputElement).checked,
      '失败后第一条必须回到未勾选').toBe(false)
    expect((boxes[1].element as HTMLInputElement).checked,
      '另一条任务本来就没被点过，更不许被勾上').toBe(false)
  })
})

// ─────────────────────────────────────────────────────────────
describe('ReminderView · 筛选 tab 键盘可达 + 可标记已处理', () => {
  function entry(overrides: Record<string, unknown> = {}) {
    return {
      id: 'l1', ruleId: 'r1', caseId: 'c1', taskId: 't1', channel: 'local',
      message: '案件:某技术秘密案\n期限:举证期限\n截止日期:2026-11-20\n剩余:-2 天',
      level: 'R4', status: 'sent', sentAt: '2026-11-16 09:00',
      ...overrides,
    }
  }

  async function mountReminder(
    data: Record<string, unknown>[] = [entry()],
    feedback: Record<string, unknown> = { ok: true },
  ) {
    hoisted.reminderLog.mockResolvedValue({ ok: true, data })
    hoisted.recordFeedback.mockResolvedValue(feedback)
    setActivePinia(createPinia())
    wrapper = mount(ReminderView, {
      attachTo: document.body,
      global: { plugins: [ElementPlus, i18n()] },
    })
    await flushPromises()
    return wrapper
  }

  beforeEach(() => {
    // ReminderView 只用 casyContext.reminder.log / recordFeedback
    for (const key of Object.keys(hoisted.context)) delete hoisted.context[key]
    hoisted.context.reminder = {
      log: hoisted.reminderLog,
      recordFeedback: hoisted.recordFeedback,
    }
  })

  it('级别筛选 tab 是真 button，键盘能到', async () => {
    const w = await mountReminder()
    const tabs = w.findAll('.tab-btn')
    expect(tabs.length, '全部 + R1..R4 共 5 个').toBe(5)
    for (const tab of tabs) {
      expect(tab.element.tagName, '修前是裸 <div> + @click，键盘完全到不了').toBe('BUTTON')
      expect(tab.attributes('aria-pressed')).toBeDefined()
    }
  })

  it('标记「已处理」会写反馈并从列表和统计里摘掉', async () => {
    const w = await mountReminder()
    expect(w.findAll('.reminder-item').length).toBe(1)
    // R4 统计卡计数 1
    const before = w.text()
    expect(before).toContain('R4 逾期')

    await w.findAll('.item-actions button').at(-1)!.trigger('click')
    await flushPromises()

    expect(hoisted.recordFeedback).toHaveBeenCalledWith(
      expect.objectContaining({ reminderLogId: 'l1', taskId: 't1' }),
    )
    // reminder_log.status 的 CHECK 只允许 sent/failed/snoozed/deferred，没有 dismissed
    expect(hoisted.recordFeedback.mock.calls[0][0].status).toBe('snoozed')
    expect(w.findAll('.reminder-item').length, '标记后本会话内不再出现').toBe(0)
  })

  it('反馈写失败时不许把行悄悄删掉', async () => {
    const w = await mountReminder([entry()], { ok: false, error: '反馈写入失败' })
    await w.findAll('.item-actions button').at(-1)!.trigger('click')
    await flushPromises()
    // ElMessage 是 teleport 到 body 的，断言要读 document.body 而不是 wrapper.text()
    expect(document.body.textContent).toContain('反馈写入失败')
    expect(w.findAll('.reminder-item').length, '失败必须留在列表里让用户重试').toBe(1)
  })
})

// ─────────────────────────────────────────────────────────────
describe('ReminderToast · 反馈回收不得因服务缺失而炸', () => {
  it('casyContext.reminder 缺失时 dismiss 不抛未处理异常', async () => {
    // 插件 Proxy 的 get 落到 Reflect.get → undefined（不是抛错），
    // 修前读 .recordFeedback 就是一次同步 TypeError，两个按钮都中招。
    for (const key of Object.keys(hoisted.context)) delete hoisted.context[key]
    setActivePinia(createPinia())
    wrapper = mount(ReminderToast, { global: { plugins: [ElementPlus, i18n()] } })
    await flushPromises()
    expect(() => (wrapper!.vm as any).dismiss()).not.toThrow()
    await flushPromises()
    expect((wrapper!.vm as any).visible).toBe(false)
  })

  it('服务在时正常写反馈', async () => {
    for (const key of Object.keys(hoisted.context)) delete hoisted.context[key]
    hoisted.context.reminder = { recordFeedback: hoisted.recordFeedback }
    hoisted.recordFeedback.mockResolvedValue({ ok: true })
    setActivePinia(createPinia())
    wrapper = mount(ReminderToast, { global: { plugins: [ElementPlus, i18n()] } })
    await flushPromises()
    ;(wrapper!.vm as any).current = { message: '案件:X\n期限:举证', at: '09:00', taskId: 't1', reminderLogId: 'l1' }
    ;(wrapper!.vm as any).recordFeedback('dismissed')
    await flushPromises()
    expect(hoisted.recordFeedback).toHaveBeenCalledWith(
      expect.objectContaining({ reminderLogId: 'l1', taskId: 't1', status: 'dismissed' }),
    )
  })
})
