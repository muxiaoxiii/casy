// @vitest-environment jsdom
/**
 * 提案流水线端到端单测（K-5）
 *
 * 这条链路是"AI 自主决策必须经用户确认"的唯一落地路径，任何一环退化成
 * "调了就执行"或"授权成功就汇报成功"都是数据静默篡改。这里用真实的
 * decisionEngine / proposals / tool-caller，只把 IPC 与 casyContext 换掉，
 * 覆盖：
 *
 *  1. 写工具 → 信封 payload（业务体在 data 下，元数据在 __decision）
 *  2. 重放执行用的是 standardize 的产物，不是模型给的原始参数
 *  3. 规范化报冲突 → 不生成卡片，原因喂回模型
 *  4. 旧工具（无 decision 契约）→ 扁平 payload，行为不变
 *  5. 进程内没有登记表条目时，授权成功 ≠ 执行成功（不得弹绿 toast）
 *  6. 用户策略 always_reject 在重放路径上硬拦
 *  7. 批量批准顺序执行、批量拒绝逐条独立
 */
import { beforeEach, describe, expect, it, vi } from 'vitest'

// ── IPC 替身 ────────────────────────────────────────────────────────────
const aiChat = vi.fn()
const ipcCalls: Array<{ command: string; args: Record<string, unknown> }> = []
const createdProposals: Array<{ id: string; payloadJson: string; targetEntityType: string; targetEntityId: string | null }> = []
const approved: string[] = []
const rejected: string[] = []

vi.mock('../../src/core/tauriBridge', () => ({
  tauriCall: vi.fn(async (command: string, args: Record<string, unknown>) => {
    ipcCalls.push({ command, args })
    if (command === 'create_ai_proposal') {
      const id = `p${createdProposals.length + 1}`
      createdProposals.push({
        id,
        payloadJson: String(args.payloadJson),
        targetEntityType: String(args.targetEntityType),
        targetEntityId: (args.targetEntityId as string | null) ?? null,
      })
      return {
        id,
        toolName: args.toolName,
        targetEntityType: args.targetEntityType,
        targetEntityId: args.targetEntityId ?? null,
        preStateHash: null,
        payloadJson: args.payloadJson,
        authToken: `tok-${id}`,
        expiresAt: '2026-11-16T10:00:00Z',
        status: 'pending',
        createdAt: '2026-11-16T09:00:00Z',
        executedAt: null,
      }
    }
    if (command === 'approve_ai_proposal') {
      approved.push(String(args.proposalId))
      return `tok-${args.proposalId}`
    }
    if (command === 'reject_ai_proposal') {
      rejected.push(String(args.proposalId))
      return null
    }
    return null
  }),
  tauriCallSafe: vi.fn(async (command: string) => {
    if (command === 'ai_chat') return aiChat()
    return { ok: true, data: null }
  }),
  humanErrorMessage: (raw: string) => raw,
}))

// ── casyContext 替身 ────────────────────────────────────────────────────
const tools: Record<string, any> = {}
/** 真正落盘的写执行（重放路径只统计这些；调研读不算） */
const executed: Array<{ name: string; params: Record<string, unknown> }> = []
/** 调研通道的读取（standardize 经 ctx.read 触发） */
const readCalls: Array<{ name: string; params: Record<string, unknown> }> = []
const writeApproval: Record<string, string> = {}

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    getTools: () => Object.values(tools),
    getProviders: () => [],
    getToolDefinitions: () => [],
    getTool: (name: string) => tools[name],
    getToolPolicy: () => ({ disabled: [], writeApproval }),
    executeTool: async (name: string, params: Record<string, unknown>) => {
      const tool = tools[name]
      if (!tool) return { ok: false, error: '工具不存在' }
      const result = await tool.execute(params)
      if (tool.policy?.write === true) executed.push({ name, params })
      else readCalls.push({ name, params })
      return result
    },
    emit: () => {},
    on: () => () => {},
  },
}))

import { defineTool } from '../../src/core/plugin/defineTool'
import { aiToolCaller } from '../../src/core/ai/tool-caller'
import { planCaseFileRenames } from '../../src/core/ai/namingRules'
import { DECISION_META_KEY, extractDecisionMeta } from '../../src/core/ai/proposals'

/** 只读调研工具：standardize 通过 ctx.read 调它拿案件文件清单 */
function registerReadTool() {
  tools.list_case_files = defineTool({
    name: 'list_case_files',
    description: '列出案件文件',
    category: 'files',
    parameters: { type: 'object', properties: { caseId: { type: 'string' } } },
    policy: { write: false, level: 'L1' },
    execute: async () => ({
      ok: true,
      data: {
        files: [
          { id: 'f1', fileName: '庭审记录.pdf' },
          { id: 'f2', fileName: '20260824_证据_材料.pdf' },
        ],
      },
    }),
  })
}

/** 写工具：AI 只给 caseId，规范名由 standardize 现算 */
function registerRenameTool() {
  tools.rename_case_files = defineTool({
    name: 'rename_case_files',
    description: '按 Casy 命名规范重命名案件文件',
    category: 'files',
    parameters: {
      type: 'object',
      properties: {
        caseId: { type: 'string' },
        fileIds: { type: 'array', items: { type: 'string' } },
        includeUnchanged: { type: 'boolean' },
        renames: { type: 'array' },
      },
      required: ['caseId'],
    },
    decision: {
      access: 'write',
      riskLevel: 'high',
      entityType: 'file',
      standardize: async (params, ctx) => {
        const listed = await ctx.read<{ files: Array<{ id: string; fileName: string }> }>('list_case_files', {
          caseId: params.caseId,
        })
        const wanted = Array.isArray(params.fileIds) ? (params.fileIds as string[]) : listed.files.map((f) => f.id)
        const candidates = listed.files.filter((f) => wanted.includes(f.id))
        const plan = planCaseFileRenames(candidates)
        const rows = plan.rows.filter((r) => r.changed)
        if (rows.length === 0) {
          // 没有可改的就不该出现一张空卡片：报冲突让模型直接告诉用户"已符合规范"
          return { params: { caseId: params.caseId }, conflict: '这些文件的名称已符合 Casy 命名规范，无需重命名' }
        }
        return {
          params: {
            caseId: params.caseId,
            renames: rows.map((r) => ({ id: r.id, newName: r.suggestedName })),
          },
          notes: [...plan.notes, ...rows.flatMap((r) => r.notes)],
          fieldDiffs: rows.map((r) => ({ field: r.originalName, before: r.originalName, after: r.suggestedName })),
        }
      },
      validateRule: (params) => (Array.isArray(params.renames) && params.renames.length === 0 ? ['没有可执行的改名项'] : []),
      describeProposal: (params) => ({
        goal: `把 ${Array.isArray(params.renames) ? params.renames.length : 0} 个文件改成 Casy 规范命名`,
        ruleBasis: ['Casy 命名规范：日期_文档类型_清洗后主体', '扩展名必须原样保留'],
        impactSummary: '只改显示名，磁盘内容不变',
        reversible: false,
      }),
    },
    execute: async (params) => {
      const renames = Array.isArray(params.renames) ? params.renames : []
      return { ok: true, data: { renamed: renames.length } }
    },
  } as Parameters<typeof defineTool>[0])

  // 重放路径直连 tool.execute（绕开内核二次确认），所以写执行要在工具自身记一笔
  const rawExecute = tools.rename_case_files.execute
  tools.rename_case_files.execute = async (params: Record<string, unknown>) => {
    executed.push({ name: 'rename_case_files', params })
    return rawExecute(params)
  }
}

/** 会报冲突的写工具 */
function registerConflictingTool() {
  tools.snooze_task = defineTool({
    name: 'snooze_task',
    description: '推迟任务',
    category: 'tasks',
    parameters: { type: 'object', properties: { id: { type: 'string' } }, required: ['id'] },
    policy: { write: true, level: 'L2' },
    decision: {
      access: 'write',
      riskLevel: 'medium',
      entityType: 'task',
      entityIdParam: 'id',
      standardize: (params) => {
        if (params.id === 'missing') return { params: {}, conflict: '任务不存在或已被删除' }
        return { params: { id: params.id, newDueDate: '2026-11-21' } }
      },
    },
    execute: async () => ({ ok: true, data: {} }),
  } as Parameters<typeof defineTool>[0])
}

/** 没有 decision 契约的旧写工具 */
function registerLegacyTool() {
  tools.legacy_update = defineTool({
    name: 'legacy_update',
    description: '旧版写工具',
    category: 'tasks',
    parameters: { type: 'object', properties: { id: { type: 'string' } } },
    policy: { write: true, level: 'L2' },
    execute: async () => ({ ok: true, data: { legacy: true } }),
  } as Parameters<typeof defineTool>[0])
}

function reply(content: string) {
  return { ok: true, data: { content, runId: null, usedRefs: [] } }
}

beforeEach(() => {
  vi.clearAllMocks()
  ipcCalls.length = 0
  createdProposals.length = 0
  approved.length = 0
  rejected.length = 0
  executed.length = 0
  readCalls.length = 0
  for (const key of Object.keys(tools)) delete tools[key]
  for (const key of Object.keys(writeApproval)) delete writeApproval[key]
  registerReadTool()
  registerRenameTool()
  registerConflictingTool()
  registerLegacyTool()
})

describe('写工具 → 提案信封', () => {
  it('payload 是 { data, __decision }，业务体只含 standardize 的产物', async () => {
    aiChat
      .mockResolvedValueOnce(reply('{"tool":"rename_case_files","params":{"caseId":"c1"}}'))
      .mockResolvedValueOnce(reply('我准备了一张重命名提案，请确认。'))

    const result = await aiToolCaller.chatWithTools([{ role: 'user', content: '把这些文件改名' }])

    expect(result.proposals).toHaveLength(1)
    const created = createdProposals[0]!
    const payload = JSON.parse(created.payloadJson)
    // 信封形状：顶层只有 data 与 __decision（后端 normalize_mutation_payload 取 data）
    expect(Object.keys(payload).sort()).toEqual([DECISION_META_KEY, 'data'])
    expect(payload.data).toEqual({
      caseId: 'c1',
      renames: [{ id: 'f1', newName: '庭审_记录.pdf' }],
    })
    // f2 本来就合规，不进提案
    expect(payload.data.renames).toHaveLength(1)

    const meta = extractDecisionMeta(created.payloadJson)
    expect(meta?.riskLevel).toBe('high')
    expect(meta?.reversible).toBe(false)
    expect(meta?.goal).toContain('1 个文件')
    expect(meta?.fieldDiffs).toEqual([
      { field: '庭审记录.pdf', before: '庭审记录.pdf', after: '庭审_记录.pdf' },
    ])
    // 原名里没有日期 → 不编一个（"不猜"铁律），但要把这件事说出来
    expect(meta?.warnings.join()).toContain('未识别到日期')
    // 批量改名没有单个实体 id：entityType 一并置空，后端据此跳过前置哈希
    // （compute_current_entity_hash 只在有 id 时才调），走"无实体 diff"通道，
    // 前后对比由 standardize 给的 fieldDiffs 承担。
    expect(created.targetEntityType).toBe('')
    expect(created.targetEntityId).toBe(null)
  })

  it('有实体 id 的写操作才带 targetEntityType（后端据此算前置状态哈希）', async () => {
    aiChat
      .mockResolvedValueOnce(reply('{"tool":"snooze_task","params":{"id":"t1"}}'))
      .mockResolvedValueOnce(reply('请确认。'))
    await aiToolCaller.chatWithTools([{ role: 'user', content: '把任务推到明天' }])

    expect(createdProposals[0]?.targetEntityType).toBe('task')
    expect(createdProposals[0]?.targetEntityId).toBe('t1')
  })

  it('标准化阶段真的去读了案件文件（调研通道走 executeTool 的只读路径）', async () => {
    aiChat
      .mockResolvedValueOnce(reply('{"tool":"rename_case_files","params":{"caseId":"c1"}}'))
      .mockResolvedValueOnce(reply('请确认。'))
    await aiToolCaller.chatWithTools([{ role: 'user', content: '改名' }])

    expect(readCalls).toEqual([{ name: 'list_case_files', params: { caseId: 'c1' } }])
    // 读不算写执行
    expect(executed).toHaveLength(0)
  })

  it('登记与 toolCalls 里都是标准化后的参数，不是模型给的原始参数', async () => {
    aiChat
      .mockResolvedValueOnce(reply('{"tool":"rename_case_files","params":{"caseId":"c1","fileIds":["f1"],"includeUnchanged":true}}'))
      .mockResolvedValueOnce(reply('请确认。'))

    await aiToolCaller.chatWithTools([{ role: 'user', content: '改名' }])
    const pending = aiToolCaller.getPendingProposal('p1')

    expect(pending?.params.renames).toEqual([{ id: 'f1', newName: '庭审_记录.pdf' }])
    // 模型随口给的 includeUnchanged 不许活到重放（它会让服务端连合规文件一起改）
    expect(pending?.params.includeUnchanged).toBeUndefined()
  })

  it('冲突 → 不生成卡片，原因喂回模型', async () => {
    aiChat
      .mockResolvedValueOnce(reply('{"tool":"snooze_task","params":{"id":"missing"}}'))
      .mockResolvedValueOnce(reply('这个任务已经不存在了，我没法帮你改期。'))

    const result = await aiToolCaller.chatWithTools([{ role: 'user', content: '把任务推到下周五' }])

    expect(result.proposals).toHaveLength(0)
    expect(createdProposals).toHaveLength(0)
    expect(result.toolResults[0]?.ok).toBe(false)
    expect(result.toolResults[0]?.error).toContain('任务不存在或已被删除')
    expect(result.content).toContain('不存在')
  })

  it('旧工具（无 decision 入参）也拿到归一化契约，卡片仍有目标与风险', async () => {
    aiChat
      .mockResolvedValueOnce(reply('{"tool":"legacy_update","params":{"id":"t1"}}'))
      .mockResolvedValueOnce(reply('好了。'))

    const result = await aiToolCaller.chatWithTools([{ role: 'user', content: '改一下' }])
    expect(result.proposals).toHaveLength(1)
    const created = createdProposals[0]!
    const payload = JSON.parse(created.payloadJson)
    // defineTool 给旧工具也归一化了 decision，所以信封一样在；
    // 目标是工具描述兜底，风险等级由 L2 推导为 medium
    expect(payload.data).toEqual({ id: 't1' })
    const meta = extractDecisionMeta(created.payloadJson)
    expect(meta?.goal).toBe('旧版写工具')
    expect(meta?.riskLevel).toBe('medium')
    expect(meta?.fieldDiffs).toEqual([])
  })

  it('全部文件都已合规 → 不生成提案，只给规范提示', async () => {
    aiChat
      .mockResolvedValueOnce(reply('{"tool":"rename_case_files","params":{"caseId":"c1","fileIds":["f2"]}}'))
      .mockResolvedValueOnce(reply('都符合规范，不用改。'))

    const result = await aiToolCaller.chatWithTools([{ role: 'user', content: '看看要不要改名' }])
    expect(result.proposals).toHaveLength(0)
    expect(createdProposals).toHaveLength(0)
    expect(result.toolResults[0]?.error).toContain('已符合 Casy 命名规范')
  })
})

describe('批准与重放', () => {
  async function makeProposal() {
    aiChat
      .mockResolvedValueOnce(reply('{"tool":"rename_case_files","params":{"caseId":"c1"}}'))
      .mockResolvedValueOnce(reply('请确认。'))
    const result = await aiToolCaller.chatWithTools([{ role: 'user', content: '改名' }])
    return result.proposals[0]!.id
  }

  it('批准后重放的是标准化参数，并带上服务端一次性 token', async () => {
    const id = await makeProposal()
    const result = await aiToolCaller.approveProposalAndExecute(id)

    expect(approved).toEqual([id])
    expect(result.ok).toBe(true)
    expect(executed).toHaveLength(1)
    expect(executed[0]!.name).toBe('rename_case_files')
    expect(executed[0]!.params.renames).toEqual([{ id: 'f1', newName: '庭审_记录.pdf' }])
    expect(executed[0]!.params.proposalToken).toBe('tok-p1')
    expect(executed[0]!.params.origin).toBe('ai')
  })

  it('登记表里没有条目（页面刷新过）→ 如实报失败，不能汇报"已执行"', async () => {
    const id = await makeProposal()
    // 模拟刷新：登记表丢失，但服务端提案仍在
    aiToolCaller.discardProposal(id)
    const result = await aiToolCaller.approveProposalAndExecute(id)

    expect(approved).toEqual([id]) // token 确实被服务端换走了
    expect(result.ok).toBe(false)
    expect(result.error).toContain('没有可重放的写入内容')
    expect(executed).toHaveLength(0)
  })

  it('用户策略 always_reject → 重放路径硬拦，一个字节都不写', async () => {
    const id = await makeProposal()
    writeApproval.rename_case_files = 'always_reject'
    const result = await aiToolCaller.approveProposalAndExecute(id)

    expect(result.ok).toBe(false)
    expect(result.error).toContain('已被用户策略禁止写入')
    expect(executed).toHaveLength(0)
    // 授权换来的 token 被消费掉也没关系：服务端不会再放行第二次
    expect(approved).toEqual([id])
  })

  it('授权失败（提案过期）→ 报失败并清理登记表', async () => {
    const id = await makeProposal()
    approved.length = 0
    const { tauriCall } = await import('../../src/core/tauriBridge')
    ;(tauriCall as unknown as ReturnType<typeof vi.fn>).mockImplementationOnce(async () => {
      throw new Error('proposal expired')
    })
    const result = await aiToolCaller.approveProposalAndExecute(id)

    expect(result.ok).toBe(false)
    expect(result.error).toContain('授权失败')
    expect(aiToolCaller.getPendingProposal(id)).toBeUndefined()
  })
})

describe('批量决策', () => {
  it('按给定顺序逐条批准（并发会打断同一实体的前置哈希）', async () => {
    const order: string[] = []
    tools.legacy_update.execute = async (params: Record<string, unknown>) => {
      order.push(String(params.id))
      return { ok: true, data: {} }
    }
    for (const id of ['t1', 't2']) {
      aiChat
        .mockResolvedValueOnce(reply(`{"tool":"legacy_update","params":{"id":"${id}"}}`))
        .mockResolvedValueOnce(reply('请确认。'))
      await aiToolCaller.chatWithTools([{ role: 'user', content: '改一下' }])
    }

    const ids = aiToolCaller.listPendingProposalIds()
    expect(ids).toEqual(['p1', 'p2'])
    const outcomes = await aiToolCaller.approveProposals(ids)

    expect(outcomes.every((o) => o.ok)).toBe(true)
    expect(order).toEqual(['t1', 't2']) // 顺序执行，不是 Promise.all
    expect(aiToolCaller.listPendingProposalIds()).toEqual([])
  })

  it('批量拒绝逐条独立，任一条失败不影响其余', async () => {
    for (const id of ['t1', 't2']) {
      aiChat
        .mockResolvedValueOnce(reply(`{"tool":"legacy_update","params":{"id":"${id}"}}`))
        .mockResolvedValueOnce(reply('请确认。'))
      await aiToolCaller.chatWithTools([{ role: 'user', content: '改一下' }])
    }
    const { tauriCall } = await import('../../src/core/tauriBridge')
    const real = tauriCall as unknown as ReturnType<typeof vi.fn>
    const original = real.getMockImplementation()
    real.mockImplementation(async (command: string, args: Record<string, unknown>) => {
      if (command === 'reject_ai_proposal' && args.proposalId === 'p2') throw new Error('已处理')
      return original!(command, args)
    })

    const outcomes = await aiToolCaller.rejectProposals(['p1', 'p2'])

    expect(outcomes[0]!.ok).toBe(true)
    expect(outcomes[1]!.ok).toBe(false)
    expect(outcomes[1]!.error).toContain('已处理')
    // 失败的那条仍要留在登记表里，用户可以再试
    expect(aiToolCaller.listPendingProposalIds()).toEqual(['p2'])
    real.mockImplementation(original!)
  })
})
