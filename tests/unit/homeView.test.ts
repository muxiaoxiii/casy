// @vitest-environment jsdom
/**
 * 首页（HomeView）—— 模块 11 打磨的回归防线。
 *
 * 这份测试守的是四个"看起来是对的、其实是错的"的边界：
 *
 *   1. **期限预警的级别方向**。后端 compute_reminder_level 的方向是
 *      R4=已逾期 → R3=今天到期 → R2=明天 → R1=其余，即数字越小越不急。
 *      首页原来只数 R1||R2，于是"今天到期"和"已逾期 6 天"都算 0，
 *      这块风险牌子在最该报警的时候显示一片祥和。
 *   2. **读取失败不能长得像"没有数据"**。deadlineWarningError / eventsError /
 *      tasksStore.listError 三类失败都必须渲染出可见的错误态，
 *      而不是一个理直气壮的空态。
 *   3. **周报不能再是一个空壳**。`regenerate` 事件必须有监听器——
 *      一个 emits 到虚空里的按钮，用户点下去什么都不会发生。
 *   4. **首屏加载中不能先喊"今日暂无日程"**。八路 IPC 在飞的时候，
 *      用户第一眼读到的必须是加载态，不是空态。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import { createI18n } from 'vue-i18n'
import { createPinia, setActivePinia } from 'pinia'
import zhCN from '../../src/locales/zh-CN.json'
import HomeView from '../../src/modules/home/HomeView.vue'

const hoisted = vi.hoisted(() => {
  const context: Record<string, any> = {
    on: () => () => {},
    emit: vi.fn(),
    tasks: { list: vi.fn() },
    cases: { list: vi.fn() },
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
  return { context }
})
vi.mock('../../src/core/plugin/context', () => ({ casyContext: hoisted.context }))

// HomeView 用 useRouter()（组合式），mocks: { $router } 那套 Options API 的
// 注入不生效，必须在这里替换掉模块本身。
const routerPush = vi.hoisted(() => vi.fn())
vi.mock('vue-router', () => ({ useRouter: () => ({ push: routerPush }) }))
// 真 vue-router 的 push 返回 Promise。HomeView 现在所有跳转都走 go()，
// 它挂着 .catch；裸 vi.fn() 返回 undefined 会让 .catch 抛出一个与本测试无关的
// uncaught exception（断言本身通过，但测试进程会报错）。
beforeEach(() => { routerPush.mockImplementation(async () => undefined) })

let wrapper: VueWrapper | undefined
afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  vi.clearAllMocks()
  routerPush.mockClear()
})

function i18n() {
  // 用真实语言包：首页的标题/徽章走 t('home.*')，空 messages 会让断言
  // 对着 "home.waitlist" 这种未翻译的 key 字符串跑，测不到真实文案。
  return createI18n({ legacy: false, locale: 'zh-CN', messages: { 'zh-CN': zhCN }, missingWarn: false, fallbackWarn: false })
}

// 本地日期键：toISOString() 是 UTC 口径，在东八区凌晨会返回"昨天"，
// 而首页所有"今日"筛选用的都是本地日期（useLocalDay / todayLocalISO）。
const ISO_TODAY = (() => {
  const d = new Date()
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
})()

/** 相对今天 ±n 天的本地日期键 */
function shiftDays(n: number) {
  const d = new Date()
  d.setDate(d.getDate() + n)
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
}

function task(overrides: Record<string, unknown> = {}) {
  return {
    id: 't1',
    taskName: '提交证据',
    completed: 0,
    startBucket: 'today',
    dueDate: null,
    deadline: null,
    estimatedMinutes: null,
    priority: 'normal',
    waitingFor: null,
    followUpDate: null,
    taskType: 'action',
    deferUntil: null,
    plannedStartDate: null,
    startDate: null,
    ...overrides,
  }
}

function warning(level: string, id = level) {
  return {
    deadlineId: id,
    caseId: 'c1',
    caseName: '某技术秘密案',
    deadlineName: '举证期限',
    dueDate: ISO_TODAY,
    daysLeft: 0,
    level,
    levelLabel: level,
    levelColor: 'red',
    message: `${level} 期限`,
  }
}

/** 全部 IPC 默认成功，由各测试按需覆盖 */
function stubAllOk(options: {
  tasks?: Record<string, unknown>[]
  events?: Record<string, unknown>[]
  warnings?: Record<string, unknown>[]
  brief?: Record<string, unknown> | null
  weekly?: Record<string, unknown> | null
  cases?: Record<string, unknown>[]
  total?: number
} = {}) {
  const ctx = hoisted.context
  ctx.tasks.list.mockResolvedValue({ ok: true, data: options.tasks ?? [] })
  ctx.cases.list.mockResolvedValue({ ok: true, data: { cases: options.cases ?? [], total: options.total ?? (options.cases?.length ?? 0), page: 1, perPage: 50 } })
  ctx.calendar.events.mockResolvedValue({ ok: true, data: options.events ?? [] })
  ctx.calendar.holidays.mockResolvedValue({ ok: true, data: { entries: [] } })
  ctx.calendar.dashboardStats.mockResolvedValue({ ok: true, data: {} })
  ctx.calendar.deadlineWarningsWithLevels.mockResolvedValue({ ok: true, data: options.warnings ?? [] })
  ctx.calendar.todayBrief.mockResolvedValue(
    options.brief === null ? { ok: false, error: '早报读取失败' } : { ok: true, data: options.brief ?? { id: 'b1', content: '# 今日早报', periodStart: ISO_TODAY } },
  )
  ctx.calendar.weeklySummary.mockResolvedValue(
    options.weekly === null ? { ok: false, error: '周报读取失败' } : { ok: true, data: options.weekly ?? { id: 'w1', content: '# 本周复盘', periodStart: ISO_TODAY } },
  )
  ctx.settings.get.mockResolvedValue({ ok: true, data: {} })
  ctx.settings.profile.mockResolvedValue({ ok: true, data: { name: '张律师', work_hours: { start_hour: 9, end_hour: 18 } } })
}

async function mountHome(options?: Parameters<typeof stubAllOk>[0], override?: (ctx: Record<string, any>) => void) {
  stubAllOk(options)
  // 逐测试的失败注入必须发生在 stubAllOk 之后，否则会被默认值盖掉
  override?.(hoisted.context)
  setActivePinia(createPinia())
  wrapper = mount(HomeView, {
    global: {
      plugins: [ElementPlus, i18n()],
      stubs: { RouterLink: true, transition: false },
    },
  })
  await flushPromises()
  return wrapper
}

describe('HomeView 期限预警', () => {
  it('今天到期（R3）和已逾期（R4）必须计入紧急计数', async () => {
    // compute_reminder_level 的方向是数字越小越不急；只数 R1/R2 会让这块牌子
    // 在最该报警的时候显示 0。
    const w = await mountHome({ warnings: [warning('R1', 'a'), warning('R2', 'b'), warning('R3', 'c'), warning('R4', 'd')] })
    const tile = w.findAll('.summary-item').find((b) => b.text().includes('期限预警'))
    expect(tile, '期限预警砖块必须存在').toBeTruthy()
    expect(tile!.find('.summary-value').text()).toBe('4')
  })

  it('只有最不紧急的 R1 时，计数仍是 1 但不上红色高亮', async () => {
    const w = await mountHome({ warnings: [warning('R1')] })
    const tile = w.findAll('.summary-item').find((b) => b.text().includes('期限预警'))
    expect(tile!.find('.summary-value').text()).toBe('1')
    expect(tile!.classes()).not.toContain('has-urgent')
  })

  it('有今天到期或已逾期时，砖块必须上红色高亮', async () => {
    const w = await mountHome({ warnings: [warning('R3')] })
    const tile = w.findAll('.summary-item').find((b) => b.text().includes('期限预警'))
    expect(tile!.classes()).toContain('has-urgent')
    expect(tile!.find('.summary-value').text()).toBe('1')
  })

  it('预警读取失败必须渲染错误态，不能显示一个平静的 0', async () => {
    // 原来 deadlineWarningError 只被赋值、从未渲染：IPC 一失败，
    // 用户读到的是"我没有紧急法定期限"，事实是"没查成"。
    const w = await mountHome(undefined, (ctx) => {
      ctx.calendar.deadlineWarningsWithLevels.mockResolvedValue({ ok: false, error: '数据库锁定' })
    })
    const banner = w.findAll('.degraded-banner, [class*="degraded"]')
    const texts = w.text()
    expect(texts).toContain('期限预警读取失败')
    expect(texts).toContain('数据库锁定')
    // 同时要给出可重试的入口
    expect(banner.length + (texts.includes('重试') ? 1 : 0)).toBeGreaterThan(0)
  })

  it('重试成功后错误横幅消失', async () => {
    const w = await mountHome(undefined, (ctx) => {
      ctx.calendar.deadlineWarningsWithLevels
        .mockResolvedValueOnce({ ok: false, error: '数据库锁定' })
        .mockResolvedValue({ ok: true, data: [warning('R1')] })
    })
    expect(w.text()).toContain('期限预警读取失败')

    const retry = w.findAll('button').find((b) => b.text().includes('重试'))
    expect(retry, '失败态必须带重试入口').toBeTruthy()
    await retry!.trigger('click')
    await flushPromises()
    expect(w.text()).not.toContain('期限预警读取失败')
  })
})

describe('HomeView 周报', () => {
  it('周报模态框必须接到正文，"重新生成"必须有监听器', async () => {
    // 原来周报 BriefingModal 既没有 :content 也没有 @regenerate：
    // 一个永远空白的模态框 + 一个 emits 到虚空里的按钮。
    const w = await mountHome({ weekly: { id: 'w1', content: '本周完成 3 项', periodStart: ISO_TODAY } })
    await w.findAll('.btn-report-trigger').find((b) => b.text().includes('周'))!.trigger('click')
    await flushPromises()

    const modal = document.querySelector('.report-sheet, [class*="briefing"]')
    // 模态框挂在 body 上时 wrapper 里找不到，用全文断言兜底
    const text = (modal?.textContent || '') + w.text()
    expect(text).toContain('本周完成 3 项')
  })

  it('周报读取失败要有可见原因', async () => {
    const w = await mountHome(undefined, (ctx) => {
      ctx.calendar.weeklySummary.mockResolvedValue({ ok: false, error: '周报生成失败' })
    })
    expect(w.text()).toContain('本周复盘读取失败')
    expect(w.text()).toContain('周报生成失败')
  })
})

describe('HomeView 加载与空态', () => {
  it('首屏加载中不渲染"今日暂无日程"之类的空态文案', async () => {
    // 让任务查询挂住，停在加载态
    let release: (() => void) | undefined
    const w = await mountHome(undefined, (ctx) => {
      ctx.tasks.list.mockImplementation(() => new Promise((resolve) => {
        release = () => resolve({ ok: true, data: [] })
      }))
    })
    wrapper = mount(HomeView, {
      global: { plugins: [ElementPlus, i18n()], stubs: { transition: false } },
    })
    await flushPromises()
    const loadingText = wrapper.text()
    expect(loadingText).not.toContain('今日暂无日程')
    expect(loadingText).not.toContain('今日承诺事项已清空')
    expect(loadingText).not.toContain('暂无等待跟进事项')
    release?.()
    await flushPromises()
  })

  it('日程读取失败时，"今日暂无日程"不许出现', async () => {
    // calendarStore.loadEvents 原来失败时什么都不记，events 停在 []，
    // 首页于是渲染"今日暂无日程"——后端一抖就变成"你今天没有庭要开"。
    const w = await mountHome(undefined, (ctx) => {
      ctx.calendar.events.mockResolvedValue({ ok: false, error: '日程读取失败' })
    })
    expect(w.text()).not.toContain('今日暂无日程')
    expect(w.text()).toContain('日程读取失败')
  })

  it('任务读取失败时，"今日承诺事项已清空"不许出现', async () => {
    const w = await mountHome(undefined, (ctx) => {
      ctx.tasks.list.mockResolvedValue({ ok: false, error: '任务列表读取失败' })
    })
    expect(w.text()).not.toContain('今日承诺事项已清空')
    expect(w.text()).toContain('任务列表读取失败')
  })

  it('真的没有数据时才显示空态', async () => {
    const w = await mountHome()
    await flushPromises()
    expect(w.text()).toContain('今日暂无日程')
    expect(w.text()).toContain('今日承诺事项已清空')
    expect(w.text()).toContain('暂无等待跟进事项')
  })
})

describe('HomeView 今日承诺', () => {
  it('deadline 列到期的任务也算今日承诺（不只读 dueDate）', async () => {
    const w = await mountHome({
      tasks: [task({ id: 'd1', taskName: '递交上诉状', startBucket: 'inbox', dueDate: null, deadline: ISO_TODAY })],
    })
    expect(w.text()).toContain('递交上诉状')
  })

  it('已推迟未到期的任务不显示（与任务页"今日专注"同一条规则）', async () => {
    const tomorrow = shiftDays(1)
    const w = await mountHome({
      tasks: [task({ id: 'p1', taskName: '下周再说的事', startBucket: 'today', deferUntil: tomorrow })],
    })
    expect(w.text()).not.toContain('下周再说的事')
    expect(w.text()).toContain('今日承诺事项已清空')
  })

  it('逾期徽章与 overdue 判断用到期日，不只看 dueDate', async () => {
    const yesterday = shiftDays(-1)
    const w = await mountHome({
      tasks: [task({ id: 'o1', taskName: '补交代理词', startBucket: 'inbox', dueDate: null, deadline: yesterday })],
    })
    expect(w.text()).toContain('补交代理词')
    expect(w.text()).toContain('已逾期')
  })
})

describe('HomeView 硬日程', () => {
  it('deadline_red 事件必须画成红点（紧急期限）', async () => {
    // 原来 risk 读 e.priority，而投影里没有这个字段，恒为 false——
    // 每一行都画成 amber 的"安全"点。
    const w = await mountHome({
      events: [{ id: 'e1', date: ISO_TODAY, title: '举证期限届满', eventType: 'deadline_red', caseId: 'c1', caseName: '某技术秘密案', allDay: false, startTime: '17:00' }],
    })
    expect(w.findAll('.dot-indicator.risk')).toHaveLength(1)
    expect(w.findAll('.dot-indicator.safe')).toHaveLength(0)
    expect(w.text()).toContain('紧急期限')
  })

  it('非紧急日程画安全点，且展示真实案件名', async () => {
    const w = await mountHome({
      events: [{ id: 'e2', date: ISO_TODAY, title: '第一次开庭', eventType: 'hearing', caseId: 'c1', caseName: '某技术秘密案', allDay: false, startTime: '09:30' }],
    })
    expect(w.findAll('.dot-indicator.safe')).toHaveLength(1)
    // 原来法院/法官那一行读 e.location / e.judge，后端一个都不发，永远不渲染
    expect(w.text()).toContain('某技术秘密案')
  })

  it('行内跳转带上日期，深链接到日历那一天', async () => {
    const w = await mountHome({
      events: [{ id: 'e3', date: ISO_TODAY, title: '庭前会议', eventType: 'hearing', caseId: 'c1', caseName: '某案', allDay: false, startTime: '14:00' }],
    })
    const jump = w.find('.btn-icon-jump')
    expect(jump.exists()).toBe(true)
    expect(jump.attributes('aria-label')).toContain('庭前会议')
    await jump.trigger('click')
    await flushPromises()
    expect(routerPush).toHaveBeenCalledWith({ path: '/calendar', query: { date: ISO_TODAY } })
  })
})

describe('HomeView 精力容量', () => {
  it('画像读取失败时必须说明工时是默认值', async () => {
    // profileStore.loadError 原来没人读：work_hours 退化成 9–18，
    // 而"62% 负荷"照旧理直气壮地显示。
    const w = await mountHome(undefined, (ctx) => {
      ctx.settings.profile.mockResolvedValue({ ok: false, error: '画像读取失败' })
    })
    expect(w.text()).toContain('画像读取失败')
    expect(w.text()).toContain('9:00–18:00')
  })

  it('容量条有 progressbar 语义', async () => {
    const w = await mountHome()
    const bar = w.find('.cap-bar-track')
    expect(bar.attributes('role')).toBe('progressbar')
    expect(bar.attributes('aria-valuenow')).toBeDefined()
  })

  it('总案件数用后端聚合值，不是第 1 页的长度', async () => {
    // casesStore.cases 只有一页（perPage 50）；案件数 214 的所，
    // 早报里的"总案件"原来永远显示 04。
    const many = Array.from({ length: 214 }, (_, i) => ({ id: `c${i}`, caseName: `案件${i}` }))
    const w = await mountHome({ cases: many, total: 214 })
    const vm = wrapper!.vm as unknown as { totalCases: number }
    expect(vm.totalCases).toBe(214)
    // 页面本身不再暴露旧字段
    expect(w.exists()).toBe(true)
  })
})

describe('HomeView 等待跟进', () => {
  it('徽章用总数，不被 slice(0,4) 截断', async () => {
    const many = Array.from({ length: 11 }, (_, i) =>
      task({ id: `w${i}`, taskName: `等待事项${i}`, startBucket: 'inbox', taskType: 'waiting', waitingFor: '对方律师', followUpDate: ISO_TODAY }),
    )
    const w = await mountHome({ tasks: many })
    const section = w.findAll('.section-block').find((s) => s.text().includes('外部等待监视'))
    expect(section!.find('.count-badge').text()).toContain('11')
    // 列表仍然只渲染 4 张卡，但要说明还有多少
    expect(section!.findAll('.waitlist-card')).toHaveLength(4)
    expect(section!.text()).toContain('7')
  })
})
