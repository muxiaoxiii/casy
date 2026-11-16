// @vitest-environment jsdom
/**
 * AI 工具调用循环的"空答复"汇总。
 *
 * 循环有四条 continue 路径（工具不存在 / 参数非法 / 写提案待批 / 写提案创建失败），
 * 它们不产生最终答复。跑满 MAX_TOOL_ROUNDS 轮后 content 仍是 ''，
 * 而循环外的汇总原来挂在 `loopExhausted && !content` 上——
 * loopExhausted 只在"最后一轮返回的是工具调用"时置位，continue 路径不置。
 * 于是 content 一路空着返回，AIChatPanel 把这个空串当 assistant 消息推进 messages，
 * 用户看到一个完全空白的气泡，没有任何解释。
 */
import { beforeEach, describe, expect, it, vi } from 'vitest'

const chat = vi.fn()
const executeTool = vi.fn(async () => ({ ok: true, data: {} }))

vi.mock('../../src/core/tauriBridge', () => ({
  tauriCallSafe: vi.fn(async (command: string) => {
    if (command === 'ai_chat') return chat()
    return { ok: true, data: [] }
  }),
  tauriCall: vi.fn(async () => []),
}))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    getTools: vi.fn(() => [
      { name: 'ghost_tool', description: '不存在于清单里的工具', parameters: { type: 'object', properties: {} } },
    ]),
    getProviders: () => [],
    getToolDefinitions: () => [],
    getTool: () => undefined,
    getToolPolicy: () => ({ disabled: [], writeApproval: {} }),
    executeTool: (...args: unknown[]) => executeTool(...(args as [string, Record<string, unknown>])),
    emit: () => {},
    on: () => () => {},
  },
}))

// createAiProposal 走 tauriCall（失败返回 null）；这里让它失败，复现"写提案创建失败"
// buildProposalPayloadJson 必须一起给出：tool-caller 建提案时要调它组装 payload，
// 少一个导出就会让 Vitest 的 mock 代理抛"No export is defined"，提案一条都建不出来。
vi.mock('../../src/core/ai/proposals', () => ({
  createAiProposal: vi.fn(async () => null),
  approveProposal: vi.fn(async () => 'token'),
  rejectProposal: vi.fn(async () => undefined),
  buildProposalPayloadJson: (patch: Record<string, unknown>, meta: unknown) =>
    meta ? JSON.stringify({ data: patch, __decision: meta }) : JSON.stringify(patch),
  inferEntityType: () => 'task',
}))

import { aiToolCaller } from '../../src/core/ai/tool-caller'

beforeEach(() => {
  vi.clearAllMocks()
})

describe('aiToolCaller · 循环耗尽后的汇总', () => {
  it('每轮都调用清单里没有的工具时，给出可读汇总而不是空白气泡', async () => {
    // 每轮换一个不存在的工具名：`failures` 是按工具名计数的，
    // 同一个名字失败 2 次就会触发"连续失败"那条提前退出（那条路径本身有文案）。
    // 要走到"12 轮全被 continue 消耗完"必须让每个名字只失败一次。
    let round = 0
    chat.mockImplementation(async () => {
      round += 1
      return {
        ok: true,
        data: { content: `{"tool":"ghost_${round}","params":{}}`, runId: null, usedRefs: [] },
      }
    })

    const result = await aiToolCaller.chatWithTools([{ role: 'user', content: '帮个忙' }])

    expect(round).toBe(12)
    expect(result.content.length).toBeGreaterThan(0)
    expect(result.content).toContain('没有取得可用结果')
  })

  it('写提案创建失败时也给出汇总，而不是空白', async () => {
    // createAiProposal 失败会 fail(call.name)，同一个名字失败 2 次就触发
    // "连续失败"那条提前退出（那条本身有文案）。要走到"轮次全被 continue 消耗完"，
    // 必须让两个不同的写工具交替失败，任何一个名字都只失败一次。
    const { createAiProposal } = await import('../../src/core/ai/proposals')
    ;(createAiProposal as unknown as ReturnType<typeof vi.fn>).mockResolvedValue(null)
    const { casyContext } = await import('../../src/core/plugin/context')
    // 12 个不同的写工具：failures 是按名字计数的，任何名字失败 2 次就会
    // 触发"连续失败"提前退出。要走到"轮次全被 continue 消耗完"必须每个名字只失败一次。
    const writeTools = Array.from({ length: 12 }, (_, i) => ({
      name: `write_tool_${i}`,
      description: `写工具 ${i}`,
      policy: { write: true, level: 'L2' },
      parameters: { type: 'object', properties: {} },
    }))
    ;(casyContext.getTools as unknown as ReturnType<typeof vi.fn>).mockReturnValue(writeTools)

    let round = 0
    chat.mockImplementation(async () => {
      const tool = `write_tool_${round}`
      round += 1
      return {
        ok: true,
        data: { content: `{"tool":"${tool}","params":{"id":"t1"}}`, runId: null, usedRefs: [] },
      }
    })

    const result = await aiToolCaller.chatWithTools([{ role: 'user', content: '改一下' }])

    expect(round).toBe(12)
    expect(result.proposals).toHaveLength(0)
    // 写失败也往 toolCalls 里记了一条，所以汇总走"已连续执行 N 次工具调用"这一档。
    // 关键只有一个：内容不是空的。旧代码这里 content 恒为 ''。
    //
    // 条数从 11 改成 12：修前最后一轮的 break 在"解析出 call 之后、tool 查找之前"，
    // 于是第 12 次调用从 toolCalls/toolResults 里整条消失，汇总少数一次。
    // 12 轮都调到了清单里的写工具（提案创建失败），12 条都该在册——
    // 前 11 条是"创建失败"，第 12 条是"达到单轮上限，本次未执行"。
    expect(result.toolCalls).toHaveLength(12)
    expect(result.content).toContain('已连续执行 12 次工具调用')
  })

  it('生成了提案时，汇总说明在等待确认', async () => {
    // 写提案成功路径不调 fail()，所以可以一路 continue 到轮次耗尽，
    // content 始终是 ''——这正是旧代码漏掉的那一类。
    const { createAiProposal } = await import('../../src/core/ai/proposals')
    let seq = 0
    ;(createAiProposal as unknown as ReturnType<typeof vi.fn>).mockImplementation(async () => {
      seq += 1
      return { id: `p${seq}` }
    })
    const { casyContext } = await import('../../src/core/plugin/context')
    ;(casyContext.getTools as unknown as ReturnType<typeof vi.fn>).mockReturnValue([
      { name: 'update_task', description: '改任务', policy: { write: true, level: 'L2' }, parameters: { type: 'object', properties: {} } },
    ])

    chat.mockImplementation(async () => ({
      ok: true,
      data: { content: '{"tool":"update_task","params":{"id":"t1"}}', runId: null, usedRefs: [] },
    }))

    const result = await aiToolCaller.chatWithTools([{ role: 'user', content: '把截止日改到下周五' }])

    // 最后一轮（round === MAX_TOOL_ROUNDS - 1）直接 break，不再建提案
    expect(result.proposals.length).toBe(11)
    expect(result.content).toContain('等待你在下方确认')
  })

  it('正常取得最终答复时，汇总不覆盖模型原文', async () => {
    chat.mockImplementationOnce(async () => ({
      ok: true,
      data: { content: '这是最终答复。', runId: null, usedRefs: [] },
    }))
    const result = await aiToolCaller.chatWithTools([{ role: 'user', content: '你好' }])
    expect(result.content).toBe('这是最终答复。')
  })
})
