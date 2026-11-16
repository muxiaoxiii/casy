import { describe, it, expect, vi, beforeEach } from 'vitest'

/**
 * 周报 IPC 接线（模块 11）。
 *
 * 后端 `get_latest_weekly_summary` / `generate_weekly_summary_cmd`
 * （ai/reports.rs:964、commands/mod.rs:920）一直都在，但 `commandMap.ts` 里
 * 从来没有这两条契约，前端也就从来没有接到过。症状是首页"本周规划 / 周末复盘"
 * 按钮打开的模态框是个空壳，页脚的"重新生成"按钮 emits 的 `regenerate` 事件
 * 没有任何监听器——点下去绝对没反应。
 *
 * 这份测试守住两件事：
 *   1. 两条命令名必须与 commandMap 的 key 完全一致（tests/contract.commands.test.ts
 *      会反向校验 Rust 侧，这里校验前端侧真的去调了这两个名字）；
 *   2. 服务方法必须把失败透传成 { ok: false, error }，而不是抛出去让界面静默。
 */
const mocks = vi.hoisted(() => ({ call: vi.fn() }))
vi.mock('../../src/core/tauriBridge', () => ({ tauriCallSafe: mocks.call }))

beforeEach(() => {
  vi.clearAllMocks()
})

async function freshService() {
  const { CalendarService } = await import('../../src/core/services/calendar')
  return new CalendarService({} as never)
}

describe('CalendarService 周报', () => {
  it('weeklySummary 调 get_latest_weekly_summary，参数为空对象', async () => {
    mocks.call.mockResolvedValue({ ok: true, data: { id: 'w1', content: '# 本周复盘' } })
    const service = await freshService()

    const result = await service.weeklySummary()

    expect(mocks.call).toHaveBeenCalledWith('get_latest_weekly_summary', {})
    expect(result.ok).toBe(true)
    expect(result.data?.content).toBe('# 本周复盘')
  })

  it('generateWeeklySummary 调 generate_weekly_summary_cmd', async () => {
    mocks.call.mockResolvedValue({ ok: true, data: { markdown: '# 重新生成' } })
    const service = await freshService()

    const result = await service.generateWeeklySummary()

    expect(mocks.call).toHaveBeenCalledWith('generate_weekly_summary_cmd', {})
    expect(result.ok).toBe(true)
  })

  it('读取失败时透传 error，不抛异常', async () => {
    // 界面靠 result.ok 判断，抛出去会让 HomeView 的 try/finally 之外裸奔
    mocks.call.mockResolvedValue({ ok: false, error: '周报生成失败' })
    const service = await freshService()

    await expect(service.weeklySummary()).resolves.toEqual({ ok: false, error: '周报生成失败' })
    await expect(service.generateWeeklySummary()).resolves.toEqual({ ok: false, error: '周报生成失败' })
  })
})
