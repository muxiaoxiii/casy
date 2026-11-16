// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import ReminderView from '../../src/modules/reminder/views/ReminderView.vue'

/**
 * ReminderView 的四处缺陷：
 *
 * 1. **任务提醒永远显示"未知案件"**。后端任务提醒的模板是
 *    `任务: {}\n关联案件: {}\n截止日期: {}\n状态: {}`（reminder.rs:450），
 *    前缀是"关联案件:"，而前端的 parseReminderMessage 只认"案件:"。
 *    于是每一行任务提醒的案件名都丢掉了——数据就在 message 里躺着。
 *    （顺带：原来用 line.replace('案件:','') 也不对，
 *     '关联案件: X'.replace 会得到"关 X"。按前缀长度切。）
 * 2. **loadLogs 没有 try/catch**，于是 casyContext.reminder 还是 undefined 时
 *    （main.js 不等插件系统初始化完就 mount）loading 永真、一直转圈，
 *    而错误条要等 loadError 才渲染，用户没有任何出口。
 * 3. **没有请求序号**，连点"刷新"时过期响应能覆盖新响应。
 * 4. daysLeft 为 null 时标签拿到 warning 橙色，而文案是"-"。
 */
const mocks = vi.hoisted(() => ({ log: vi.fn() }))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: { reminder: { log: mocks.log } },
}))
vi.mock('vue-router', () => ({
  useRoute: () => ({ params: {}, query: {} }),
  useRouter: () => ({ push: vi.fn() }),
}))

/** 后端 reminder.rs:450 的真实任务提醒模板 */
const TASK_MESSAGE = ['任务: 提交答辩状', '关联案件: 甲公司专利无效案', '截止日期: 2026-11-20', '状态: 今日到期'].join('\n')
/** 后端 reminder.rs:239 的期限提醒模板 */
const DEADLINE_MESSAGE = ['案件: 乙公司侵权纠纷', '期限: 举证期限', '截止日期: 2026-11-18', '剩余: 2 天'].join('\n')
/** 后端 reminder.rs:355 的庭审提醒模板 */
const HEARING_MESSAGE = ['案件: 丙公司行政诉讼', '庭审: 一审开庭', '日期: 2026-11-16', '剩余: 1 天'].join('\n')

function entry(overrides: Record<string, unknown> = {}) {
  return {
    id: 'l1',
    ruleId: 'r1',
    caseId: 'c1',
    taskId: null,
    channel: 'app',
    message: TASK_MESSAGE,
    level: 'R3',
    status: 'sent',
    sentAt: '2026-11-15 09:00',
    ...overrides,
  }
}

let view: ReturnType<typeof mount> | undefined

function render() {
  view = mount(ReminderView, {
    attachTo: document.body,
    // 不 stub el-button / el-alert：要断言的错误文案在 el-alert 里，
    // 要点的是它 slot 里的"重试"和工具栏的"刷新"
    global: { plugins: [ElementPlus] },
  })
  return view
}

/**
 * 工具栏的"刷新"按钮。
 *
 * 修前选择器是 `.reminder-tabs button`——那时级别筛选 tab 还是裸 <div>，
 * 这个选择器只会命中唯一那个 el-button。tab 改成真 <button> 之后
 * （键盘可达性修复）它就命中了第一个 tab，点下去只是在切筛选、不触发读取。
 * 现在按 aria-label 精确定位。 */
function refreshButton(wrapper: ReturnType<typeof mount>) {
  return wrapper.find('button[aria-label="刷新提醒记录"]')
}

/** 错误条里的"重试"按钮 */
function retryButton(wrapper: ReturnType<typeof mount>) {
  return wrapper.find('.el-alert button')
}

beforeEach(() => {
  vi.clearAllMocks()
  mocks.log.mockResolvedValue({ ok: true, data: [] })
})

afterEach(() => {
  document.body.innerHTML = ''
  view?.unmount()
  view = undefined
})

describe('ReminderView · 消息解析', () => {
  it('任务提醒显示真实案件名，而不是"未知案件"', async () => {
    mocks.log.mockResolvedValue({ ok: true, data: [entry()] })
    const wrapper = render()
    await flushPromises()

    expect(wrapper.text()).toContain('甲公司专利无效案')
    expect(wrapper.text()).not.toContain('未知案件')
    // 关联案件名里带冒号也要按前缀切干净，不能出现"关 甲公司…"
    expect(wrapper.text()).not.toContain('关 甲')
  })

  it('案件名里带冒号也不会被截坏', async () => {
    mocks.log.mockResolvedValue({
      ok: true,
      data: [entry({ message: ['任务: 提交答辩状', '关联案件: 甲公司: 二审', '截止日期: 2026-11-20', '状态: 今日到期'].join('\n') })],
    })
    const wrapper = render()
    await flushPromises()
    expect(wrapper.text()).toContain('甲公司: 二审')
  })

  it('期限提醒和庭审提醒照旧解析', async () => {
    mocks.log.mockResolvedValue({
      ok: true,
      data: [entry({ id: 'a', message: DEADLINE_MESSAGE }), entry({ id: 'b', message: HEARING_MESSAGE })],
    })
    const wrapper = render()
    await flushPromises()
    expect(wrapper.text()).toContain('乙公司侵权纠纷')
    expect(wrapper.text()).toContain('丙公司行政诉讼')
    expect(wrapper.text()).toContain('举证期限')
    expect(wrapper.text()).toContain('一审开庭')
    expect(wrapper.text()).toContain('2026-11-18')
    expect(wrapper.text()).toContain('2 天后')
    expect(wrapper.text()).toContain('1 天后')
  })
})

describe('ReminderView · 没有 level 时按剩余天数分级', () => {
  // classifyLevel 的后端 level 缺失时的回退阶梯，是本屏的核心产品逻辑，
  // 修前一条测试都没有。
  const cases: Array<[string, string]> = [
    ['剩余: -3 天', 'R4'],
    ['剩余: 0 天', 'R3'],
    ['剩余: 1 天', 'R2'],
    ['剩余: 5 天', 'R1'],
  ]
  for (const [line, expected] of cases) {
    it(`${line} → ${expected}`, async () => {
      mocks.log.mockResolvedValue({
        ok: true,
        data: [entry({ level: null, message: ['案件: 甲公司', '期限: 举证期限', '截止日期: 2026-11-20', line].join('\n') })],
      })
      const wrapper = render()
      await flushPromises()
      expect(wrapper.text()).toContain(expected)
    })
  }

  it('没有"剩余:"行时按状态兜底：逾期 → R4，其余 → R1', async () => {
    mocks.log.mockResolvedValue({
      ok: true,
      data: [
        entry({ id: 'a', level: null, message: ['任务: 提交答辩状', '截止日期: 2026-11-10', '状态: 已逾期 3 天'].join('\n') }),
        entry({ id: 'b', level: null, message: ['任务: 提交答辩状', '截止日期: 2026-11-20', '状态: 今日到期'].join('\n') }),
      ],
    })
    const wrapper = render()
    await flushPromises()
    // 统计卡片顺序是 R1/R2/R3/R4：逾期那条 → R4，另一条 → R1
    const counts = wrapper.findAll('.stat-card-count').map((c) => c.text())
    expect(counts).toEqual(['1', '0', '0', '1'])
  })

  it('解析不出剩余天数时，标签是中性色而不是警示色', async () => {
    mocks.log.mockResolvedValue({
      ok: true,
      data: [
        entry({
          id: 'a',
          level: 'R2',
          message: ['任务: 提交答辩状', '关联案件: 甲公司', '截止日期: 2026-11-20', '状态: 今日到期'].join('\n'),
        }),
      ],
    })
    const wrapper = render()
    await flushPromises()

    const dash = wrapper.findAll('.el-tag').find((t) => t.text() === '-')
    expect(dash, '文案为"-"的那个天数标签要存在').toBeTruthy()
    // `null <= 1` 在 JS 里成立，修前这里拿到 warning 橙色
    expect(dash!.classes()).toContain('el-tag--info')
    expect(dash!.classes()).not.toContain('el-tag--warning')
  })
})

describe('ReminderView · 读取失败有出口', () => {
  it('casyContext.reminder 缺失（插件未初始化）时出错误条并解除 loading，而不是永久转圈', async () => {
    // 模拟 main.js 的 mount 窗口期：Proxy 对缺失服务返回 undefined
    mocks.log.mockImplementation(() => {
      throw new TypeError("Cannot read properties of undefined (reading 'log')")
    })
    const wrapper = render()
    await flushPromises()

    expect(wrapper.find('.el-alert').exists(), '要有错误条，用户才看得见重试入口').toBe(true)
    expect(wrapper.find('.el-alert').text()).toContain("Cannot read properties of undefined (reading 'log')")
    expect(wrapper.text()).not.toContain('暂无提醒记录')
    expect((wrapper.vm as unknown as { loading: boolean }).loading, 'loading 必须解除').toBe(false)
  })

  it('IPC 返回 not-ok 时显示后端原因', async () => {
    mocks.log.mockResolvedValue({ ok: false, error: '提醒索引损坏' })
    const wrapper = render()
    await flushPromises()
    expect(wrapper.find('.el-alert').text()).toContain('提醒索引损坏')
    expect(wrapper.text()).not.toContain('暂无提醒记录')
  })

  it('失败后重试能恢复', async () => {
    mocks.log.mockResolvedValueOnce({ ok: false, error: '读取失败' })
    const wrapper = render()
    await flushPromises()
    expect(wrapper.find('.el-alert').text()).toContain('读取失败')

    mocks.log.mockResolvedValue({ ok: true, data: [entry()] })
    await retryButton(wrapper).trigger('click')
    await flushPromises()
    expect(wrapper.find('.el-alert').exists()).toBe(false)
    expect(wrapper.text()).toContain('甲公司专利无效案')
  })
})

describe('ReminderView · 请求序号', () => {
  it('连点刷新时过期响应不许覆盖新响应', async () => {
    mocks.log.mockResolvedValueOnce({ ok: true, data: [entry({ id: 'first' })] })
    const wrapper = render()
    await flushPromises()
    const vm = wrapper.vm as unknown as { logs: Array<{ id: string }>; loadLogs(): Promise<void> }
    expect(vm.logs.map((l) => l.id)).toEqual(['first'])

    // 第二次刷新挂住，第三次立刻返回，然后第二次才到
    let release!: (value: unknown) => void
    mocks.log.mockImplementationOnce(() => new Promise((resolve) => { release = resolve }))
    void vm.loadLogs()
    await flushPromises()
    mocks.log.mockResolvedValueOnce({ ok: true, data: [entry({ id: 'new' })] })
    await vm.loadLogs()
    await flushPromises()
    expect(vm.logs.map((l) => l.id)).toEqual(['new'])

    release({ ok: true, data: [entry({ id: 'stale' })] })
    await flushPromises()
    expect(vm.logs.map((l) => l.id)).toEqual(['new'], '迟到的旧响应不能覆盖新响应')
  })

  it('空闲时"刷新"按钮能真的触发一次读取', async () => {
    mocks.log.mockResolvedValue({ ok: true, data: [] })
    const wrapper = render()
    await flushPromises()
    expect(mocks.log).toHaveBeenCalledTimes(1)

    await refreshButton(wrapper).trigger('click')
    await flushPromises()
    expect(mocks.log).toHaveBeenCalledTimes(2)
    expect(mocks.log).toHaveBeenLastCalledWith(200)
  })
})
