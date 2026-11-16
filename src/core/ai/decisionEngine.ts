/**
 * 标准化决策引擎（K-5）
 *
 * 「AI 思考 → 标准化决策 → 用户确认 → 落地执行」的中间那一层。
 * AI 只输出"我想调这个工具、给这些参数"；本模块负责把它收敛成一张
 * **可被用户直接决策的标准卡片**：
 *
 *   1. standardize  按 Casy 规范修正参数（命名规范、日期归一、目录层级），
 *                   并在这一步做冲突预检（目标名被占用、文件正在处理…）
 *   2. validateRule 规范合规提示（不阻断，展示在卡片上）
 *   3. describeProposal  决策目标 / 规范依据 / 影响范围
 *   4. 推导提案目标实体类型与 id（供后端算前置状态哈希、渲染字段级 diff）
 *
 * 设计约束：
 * - 纯函数优先，便于单测（不碰 DOM、不碰 casyContext，除非 standardize 主动 read）
 * - standardize 只能通过 ctx.read 调**只读**工具——否则"调研"会变成第二次写入，
 *   用户确认的边界被绕开（有测试守着）
 * - 阻断性冲突返回 { ok:false, error }，由 tool-caller 原样喂回模型，
 *   模型据此换参数重试，而不是生成一张注定执行失败的卡片
 */

import type {
  CasyTool,
  DecisionContext,
  DecisionFieldDiff,
  RiskLevel,
  ToolDecision,
} from '../plugin/types'
import { RISK_LABELS } from '../plugin/types'
import { casyContext } from '../plugin/context'
import { inferEntityType } from './proposals'

/** 一张标准决策卡片 */
export interface DecisionPlan {
  toolName: string
  category: string
  description: string
  /** 决策目标（一句话） */
  goal: string
  /** Casy 规范/依据 */
  ruleBasis: string[]
  /** 影响范围摘要 */
  impactSummary: string
  riskLevel: RiskLevel
  reversible: boolean
  /** 规范合规提示 / 冲突预检结论（非阻断） */
  warnings: string[]
  /** 标准化后将要重放执行的参数 */
  params: Record<string, unknown>
  /** standardize 提供的结构化前后对比（优先于后端实体 diff） */
  fieldDiffs: DecisionFieldDiff[]
  /** 提案目标实体类型（'' 表示后端白名单外，走"无实体 diff"通道） */
  entityType: string
  /** 提案目标实体 id */
  entityId: string | null
}

export type DecisionPlanResult =
  | ({ ok: true } & DecisionPlan)
  | { ok: false; error: string; warnings: string[] }

/** 风险等级 → 是否默认可逆（删除/物理落盘类必须显式声明） */
export function isReversibleByDefault(riskLevel: RiskLevel): boolean {
  return riskLevel !== 'high'
}

/**
 * 构造受控调研通道。
 *
 * 只放行 access='read' 的工具；写工具（含 policy.write）一律拒绝。
 * 这条限制是"确认边界不可绕开"的机械化保证——不依赖各插件自觉。
 */
export function createDecisionContext(): DecisionContext {
  return {
    async read<T>(toolName: string, params: Record<string, unknown> = {}): Promise<T> {
      const tool = casyContext.getTool(toolName)
      if (!tool) throw new Error(`调研工具不可用: ${toolName}`)
      if (tool.decision?.access === 'write' || tool.policy?.write === true) {
        throw new Error(`调研通道拒绝写工具: ${toolName}`)
      }
      const result = await casyContext.executeTool(toolName, params, { origin: 'ai' })
      if (!result.ok) throw new Error(result.error || `调研失败: ${toolName}`)
      return result.data as T
    },
  }
}

/** 从参数里取目标实体 id（decision.entityIdParam 优先，缺省 'id'） */
function pickEntityId(
  params: Record<string, unknown>,
  entityIdParam?: string,
): string | null {
  const key = entityIdParam || 'id'
  const value = params[key]
  return typeof value === 'string' && value ? value : null
}

/** 未声明 decision 的旧工具：按既有行为推导一份最小可用计划（向后兼容） */
function legacyPlan(tool: CasyTool, params: Record<string, unknown>): DecisionPlanResult {
  const level = tool.policy?.level
  const riskLevel: RiskLevel = level === 'L3' ? 'high' : level === 'L2' ? 'medium' : 'low'
  const entityType = inferEntityType(tool.name, tool.category)
  const entityId = pickEntityId(params, tool.decision?.entityIdParam)
  return {
    ok: true,
    toolName: tool.name,
    category: tool.category,
    description: tool.description,
    goal: tool.description,
    ruleBasis: [],
    impactSummary: '',
    riskLevel,
    reversible: isReversibleByDefault(riskLevel),
    warnings: [],
    params,
    fieldDiffs: [],
    // 旧工具没有 decision.entityType，沿用 category 推断；白名单外置空
    entityType: entityId ? entityType : '',
    entityId: entityId && entityType ? entityId : null,
  }
}

/**
 * 构建决策计划。
 *
 * 返回 { ok:false } 表示**不生成提案**：冲突已确定（目标名被占用、文件正在处理），
 * 此时把原因喂回模型比生成一张必失败的卡片更有用。
 */
export async function buildDecisionPlan(
  tool: CasyTool,
  rawParams: Record<string, unknown>,
  opts: { ctx?: DecisionContext } = {},
): Promise<DecisionPlanResult> {
  const decision: ToolDecision | undefined = tool.decision
  if (!decision) return legacyPlan(tool, rawParams)

  const warnings: string[] = []
  let params = rawParams
  let standardizedDiffs: DecisionFieldDiff[] = []

  // 1. 规范化 + 冲突预检
  if (decision.standardize) {
    let standardized
    try {
      standardized = await decision.standardize(rawParams, opts.ctx ?? createDecisionContext())
    } catch (e) {
      return {
        ok: false,
        error: '决策规范化失败: ' + (e instanceof Error ? e.message : String(e)),
        warnings,
      }
    }
    if (standardized.conflict) {
      return { ok: false, error: standardized.conflict, warnings }
    }
    params = standardized.params
    for (const note of standardized.notes || []) warnings.push(note)
    standardizedDiffs = standardized.fieldDiffs || []
  }

  // 2. 规范校验（提示，不阻断）
  if (decision.validateRule) {
    try {
      for (const note of decision.validateRule(params) || []) warnings.push(note)
    } catch (e) {
      warnings.push('规范校验未执行: ' + (e instanceof Error ? e.message : String(e)))
    }
  }

  // 3. 决策描述
  let goal = tool.description
  let ruleBasis: string[] = []
  let impactSummary = ''
  let reversible = isReversibleByDefault(decision.riskLevel)
  if (decision.describeProposal) {
    try {
      const described = decision.describeProposal(params)
      goal = described.goal || goal
      ruleBasis = described.ruleBasis || []
      impactSummary = described.impactSummary || ''
      if (typeof described.reversible === 'boolean') reversible = described.reversible
    } catch (e) {
      warnings.push('决策描述未生成: ' + (e instanceof Error ? e.message : String(e)))
    }
  }

  // 4. 提案目标实体（后端白名单内的类型才有字段级 before→after diff）
  const entityType = decision.entityType ?? inferEntityType(tool.name, tool.category)
  const entityId = pickEntityId(params, decision.entityIdParam)
  const resolvedEntityType = entityId ? entityType : ''
  const resolvedEntityId = entityId && resolvedEntityType ? entityId : null

  return {
    ok: true,
    toolName: tool.name,
    category: tool.category,
    description: tool.description,
    goal,
    ruleBasis,
    impactSummary,
    riskLevel: decision.riskLevel,
    reversible,
    warnings,
    params,
    fieldDiffs: standardizedDiffs,
    entityType: resolvedEntityType,
    entityId: resolvedEntityId,
  }
}

/** 风险徽标文案（Diff 卡片与批量条共用） */
export function riskLabel(riskLevel: RiskLevel): string {
  return RISK_LABELS[riskLevel] || riskLevel
}
