/**
 * K-5 标准化决策契约 —— 内核侧单测
 *
 * 覆盖三件事：
 * 1. `defineTool` / `normalizeDecision` 的归一化铁律
 *    （access==='write' ⟺ policy.write，缺 level 时按风险补默认确认级）
 * 2. `buildDecisionPlan` 的流水线顺序与阻断语义
 *    （standardize → validateRule → describeProposal → 实体推导）
 * 3. `createDecisionContext` 的"调研通道不许写"边界
 *
 * 这些是纯函数，不碰 DOM 不碰 IPC——契约层的回归必须便宜到每次提交都跑。
 */
import { describe, expect, it, vi } from 'vitest'
import { defineTool, normalizeDecision, isValidDecision } from '../../src/core/plugin/defineTool'
import { buildDecisionPlan, createDecisionContext, isReversibleByDefault } from '../../src/core/ai/decisionEngine'
import { casyContext } from '../../src/core/plugin/context'
import type { CasyTool } from '../../src/core/plugin/types'

function makeTool(overrides: Partial<Parameters<typeof defineTool>[0]> & { name: string }): CasyTool {
  return defineTool({
    description: '测试工具',
    category: 'tasks',
    parameters: { type: 'object', properties: {} },
    execute: async () => ({ ok: true }),
    ...overrides,
  } as Parameters<typeof defineTool>[0])
}

describe('normalizeDecision · 契约归一化', () => {
  it('只读工具得到 read / low / 不需要确认', () => {
    const d = normalizeDecision({ write: false, level: 'L1' }, undefined)
    expect(d.access).toBe('read')
    expect(d.riskLevel).toBe('low')
    expect(d.requiresConfirmation).toBe(false)
  })

  it('policy.write 未声明 + decision.access=write → 推导为写', () => {
    const d = normalizeDecision(undefined, { access: 'write' })
    expect(d.access).toBe('write')
    expect(d.requiresConfirmation).toBe(true)
  })

  it('确认级映射风险等级：L2→medium，L3→high', () => {
    expect(normalizeDecision({ write: true, level: 'L2' }, undefined).riskLevel).toBe('medium')
    expect(normalizeDecision({ write: true, level: 'L3' }, undefined).riskLevel).toBe('high')
  })

  it('显式 riskLevel 覆盖确认级推导', () => {
    const d = normalizeDecision({ write: true, level: 'L2' }, { riskLevel: 'high' })
    expect(d.riskLevel).toBe('high')
    // riskLevel 显式给了 high，可逆性默认翻成 false
    expect(isReversibleByDefault(d.riskLevel)).toBe(false)
  })

  it('entityType / entityIdParam 原样透传', () => {
    const d = normalizeDecision({ write: true }, { entityType: 'file', entityIdParam: 'fileId' })
    expect(d.entityType).toBe('file')
    expect(d.entityIdParam).toBe('fileId')
  })

  it('归一化结果始终通过自检', () => {
    expect(isValidDecision(normalizeDecision({ write: true, level: 'L3' }, undefined))).toBe(true)
    expect(isValidDecision(undefined)).toBe(false)
  })
})

describe('defineTool · 写契约同步 policy', () => {
  it('只给 decision.access=write 时自动补 policy.write=true', () => {
    const tool = makeTool({
      name: 'x_write',
      decision: { access: 'write', riskLevel: 'low' },
    })
    expect(tool.policy?.write).toBe(true)
    expect(tool.decision?.access).toBe('write')
  })

  it('补的默认确认级按风险来：low/medium→L2，high→L3', () => {
    expect(makeTool({ name: 'a', decision: { access: 'write', riskLevel: 'low' } }).policy?.level).toBe('L2')
    expect(makeTool({ name: 'b', decision: { access: 'write', riskLevel: 'medium' } }).policy?.level).toBe('L2')
    expect(makeTool({ name: 'c', decision: { access: 'write', riskLevel: 'high' } }).policy?.level).toBe('L3')
  })

  it('policy 里显式写的 level 不被默认值覆盖', () => {
    const tool = makeTool({
      name: 'd',
      policy: { write: true, level: 'L3' },
      decision: { access: 'write', riskLevel: 'low' },
    })
    expect(tool.policy?.level).toBe('L3')
  })

  it('只读工具不被补上 write（不能把读变成写）', () => {
    const tool = makeTool({ name: 'e', policy: { write: false, level: 'L1' } })
    expect(tool.policy?.write).toBe(false)
    expect(tool.decision?.access).toBe('read')
  })

  it('旧工具（无 decision 入参）也拿到一个只读契约，行为不变', () => {
    const tool = makeTool({ name: 'legacy', policy: { write: false, level: 'L1' } })
    expect(tool.decision?.access).toBe('read')
    expect(tool.decision?.requiresConfirmation).toBe(false)
  })
})

describe('buildDecisionPlan · 流水线', () => {
  it('按顺序跑 standardize → validateRule → describeProposal', async () => {
    const order: string[] = []
    const tool = makeTool({
      name: 'pipeline',
      policy: { write: true, level: 'L2' },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        entityType: 'task',
        standardize: (params) => {
          order.push('standardize')
          return { params: { ...params, normalized: true }, notes: ['n1'] }
        },
        validateRule: () => {
          order.push('validateRule')
          return ['r1']
        },
        describeProposal: () => {
          order.push('describeProposal')
          return { goal: '目标', ruleBasis: ['依据'], impactSummary: '影响' }
        },
      },
    })
    const plan = await buildDecisionPlan(tool, { id: 't1' })
    expect(order).toEqual(['standardize', 'validateRule', 'describeProposal'])
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.params).toEqual({ id: 't1', normalized: true })
    expect(plan.goal).toBe('目标')
    expect(plan.ruleBasis).toEqual(['依据'])
    expect(plan.impactSummary).toBe('影响')
    expect(plan.warnings).toEqual(['n1', 'r1'])
    expect(plan.riskLevel).toBe('medium')
  })

  it('standardize 报冲突 → 不生成计划，错误原样带回', async () => {
    const tool = makeTool({
      name: 'conflict',
      policy: { write: true, level: 'L2' },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        standardize: () => ({ params: {}, conflict: '目标名已被占用' }),
      },
    })
    const plan = await buildDecisionPlan(tool, {})
    expect(plan.ok).toBe(false)
    if (plan.ok) return
    expect(plan.error).toBe('目标名已被占用')
  })

  it('standardize 抛异常 → 归约为"规范化失败"，不把堆栈抛给调用方', async () => {
    const tool = makeTool({
      name: 'boom',
      policy: { write: true, level: 'L2' },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        standardize: () => {
          throw new Error('读不到案件')
        },
      },
    })
    const plan = await buildDecisionPlan(tool, {})
    expect(plan.ok).toBe(false)
    if (plan.ok) return
    expect(plan.error).toContain('读不到案件')
    expect(plan.error).toContain('决策规范化失败')
  })

  it('entityType + entityId 决定提案目标；缺 id 时置空（后端跳过哈希计算）', async () => {
    const tool = makeTool({
      name: 'with_entity',
      policy: { write: true, level: 'L2' },
      decision: { access: 'write', riskLevel: 'low', entityType: 'file', entityIdParam: 'fileId' },
    })
    const withId = await buildDecisionPlan(tool, { fileId: 'f1', category: 'evidence' })
    expect(withId.ok).toBe(true)
    if (!withId.ok) return
    expect(withId.entityType).toBe('file')
    expect(withId.entityId).toBe('f1')

    const withoutId = await buildDecisionPlan(tool, { category: 'evidence' })
    expect(withoutId.ok).toBe(true)
    if (!withoutId.ok) return
    expect(withoutId.entityType).toBe('')
    expect(withoutId.entityId).toBe(null)
  })

  it('未声明 decision 的旧工具走 legacy 计划（向后兼容）', async () => {
    const tool = makeTool({
      name: 'legacy_write',
      category: 'tasks',
      policy: { write: true, level: 'L2' },
    })
    const plan = await buildDecisionPlan(tool, { id: 't1', taskName: 'x' })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.goal).toBe('测试工具')
    expect(plan.params).toEqual({ id: 't1', taskName: 'x' })
    expect(plan.riskLevel).toBe('medium')
    expect(plan.entityType).toBe('task')
    expect(plan.entityId).toBe('t1')
  })

  it('legacy 的 L3 工具推导为 high / 不可逆', async () => {
    const tool = makeTool({ name: 'legacy_delete', category: 'tasks', policy: { write: true, level: 'L3' } })
    const plan = await buildDecisionPlan(tool, { id: 't1' })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.riskLevel).toBe('high')
    expect(plan.reversible).toBe(false)
  })

  it('validateRule 抛异常只降级为提示，不阻断提案', async () => {
    const tool = makeTool({
      name: 'rule_boom',
      policy: { write: true, level: 'L2' },
      decision: {
        access: 'write',
        riskLevel: 'low',
        validateRule: () => {
          throw new Error('规则表没加载')
        },
      },
    })
    const plan = await buildDecisionPlan(tool, { id: 'x' })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.warnings.join()).toContain('规则表没加载')
  })
})

describe('createDecisionContext · 调研通道只读', () => {
  it('拒绝写工具（不能借着"调研"触发第二次写入）', async () => {
    const executeTool = vi.fn(async () => ({ ok: true, data: {} }))
    vi.spyOn(casyContext, 'getTool').mockReturnValue({
      name: 'w',
      description: '',
      category: 'tasks',
      parameters: {},
      policy: { write: true, level: 'L2' },
      decision: { access: 'write', riskLevel: 'medium', requiresConfirmation: true },
      execute: async () => ({ ok: true }),
    } as CasyTool)
    vi.spyOn(casyContext, 'executeTool').mockImplementation(executeTool as never)

    const ctx = createDecisionContext()
    await expect(ctx.read('w', {})).rejects.toThrow('调研通道拒绝写工具')
    expect(executeTool).not.toHaveBeenCalled()
    vi.restoreAllMocks()
  })

  it('工具不存在时拒绝，不静默返回 undefined', async () => {
    vi.spyOn(casyContext, 'getTool').mockReturnValue(null)
    const ctx = createDecisionContext()
    await expect(ctx.read('nope')).rejects.toThrow('调研工具不可用')
    vi.restoreAllMocks()
  })
})
