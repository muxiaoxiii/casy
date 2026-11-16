/**
 * 工具定义助手（K-2 类型双轨合一 · K-5 标准化决策契约）
 *
 * 把工具的 JSON Schema 与 execute 参数类型 P 绑定：
 * - 插件侧获得完全类型检查（params.x 不再需要 `as T` 收窄）
 * - 全项目唯一的边界断言点集中在本文件（raw as P），
 *   未来引入运行时校验（specta/zod）时只改这一处
 *
 * K-5：`decision` 是"AI 思考 → 标准化决策 → 用户确认 → 落地执行"流水线的注册点。
 * 任何模块只要在这里声明 access:'write'，就自动接入统一提案网关——
 * 归一化保证 `policy.write` 同步为 true，于是内核确认策略（context.ts）与
 * 提案路由（tool-caller.ts）两条老路径都不用改就能看到新工具。
 */

import { validateParams } from './validateParams'
import type {
  CasyTool,
  ToolDecision,
  ToolDecisionInput,
  ToolParameterSchema,
  ToolPolicy,
  RiskLevel,
} from './types'
import { RISK_LEVELS } from './types'

/** 与 tauriCallSafe / CasyTool.execute 一致的返回契约 */
export interface ToolResult {
  ok: boolean
  data?: unknown
  error?: string
}

/**
 * 确认级 → 风险等级（决策契约的缺省推导）
 *
 * L1 只读/L2 逐项确认 → medium 只是保守缺省：绝大多数 L2 写操作（建任务、改案件字段）
 * 都是可逆的单行 UPDATE。真正不可逆的删除类工具应当显式声明 riskLevel:'high'，
 * 让 Diff 卡片给出红色徽标与"不可逆"提示。
 */
function riskFromLevel(level: ToolPolicy['level']): RiskLevel {
  if (level === 'L3') return 'high'
  if (level === 'L2') return 'medium'
  return 'low'
}

/**
 * 归一化决策契约。
 *
 * 两条铁律（都有测试守着）：
 * 1. `access === 'write'` ⟺ `policy.write === true`。缺策略的写工具会被
 *    context.ts 的 V5 默认拒绝挡下，声明了 decision 却忘了 policy 等于注册一个
 *    永远调不通的工具——所以在这里强行补齐，而不是让各插件各自记得。
 * 2. 未声明 decision 的旧工具得到一个只读契约，`tool-caller` 的提案路由
 *    （判据是 `policy.write`）因此完全不受影响。
 */
export function normalizeDecision(
  policy: ToolPolicy | undefined,
  decision: ToolDecisionInput | undefined,
): ToolDecision {
  const policyWrite = policy?.write === true
  const access = decision?.access ?? (policyWrite ? 'write' : 'read')
  const riskLevel = decision?.riskLevel ?? riskFromLevel(policy?.level)
  const normalized: ToolDecision = {
    access,
    riskLevel,
    requiresConfirmation: decision?.requiresConfirmation ?? access === 'write',
  }
  if (decision?.entityType !== undefined) normalized.entityType = decision.entityType
  if (decision?.entityIdParam !== undefined) normalized.entityIdParam = decision.entityIdParam
  if (decision?.standardize) normalized.standardize = decision.standardize
  if (decision?.validateRule) normalized.validateRule = decision.validateRule
  if (decision?.describeProposal) normalized.describeProposal = decision.describeProposal
  return normalized
}

/** 决策契约自检：供测试与开发期断言使用 */
export function isValidDecision(decision: ToolDecision | undefined): boolean {
  if (!decision) return false
  if (decision.access !== 'read' && decision.access !== 'write') return false
  if (!RISK_LEVELS.includes(decision.riskLevel)) return false
  return typeof decision.requiresConfirmation === 'boolean'
}

export function defineTool<P extends object>(
  def: {
    name: string
    description: string
    category: string
    parameters: ToolParameterSchema
    /** 声明式确认策略：由 Context.executeTool 统一强制执行 */
    policy?: ToolPolicy
    /** 标准化决策契约（K-5）：声明 access:'write' 即接入统一提案流水线 */
    decision?: ToolDecisionInput
    execute: (params: P) => Promise<ToolResult>
  },
): CasyTool {
  const decision = normalizeDecision(def.policy, def.decision)
  // 铁律 1：写契约必须同步 policy.write，否则内核确认与提案路由都看不到它。
  // 只给了 decision 没给 policy 时，按风险等级补一个默认确认级：
  // context.ts 的 calculateEffectiveLevel 把 isExternalWrite 直接顶到 L3，
  // 不补 level 的话连"建一条日程"都要敲一遍"确认"二字。
  // policy 里显式写了的字段以 policy 为准（后展开的 def.policy 覆盖前面的默认值）。
  const policy: ToolPolicy | undefined =
    decision.access === 'write' && def.policy?.write !== true
      ? { write: true, level: decision.riskLevel === 'high' ? 'L3' : 'L2', ...(def.policy || {}) }
      : def.policy
  return {
    name: def.name,
    description: def.description,
    category: def.category,
    parameters: def.parameters,
    ...(policy ? { policy } : {}),
    decision,
    // 在运行时校验 schema，再进入类型化工具实现。
    execute: async (raw: Record<string, unknown>) => {
      const error = validateParams(def.parameters, raw)
      return error ? { ok: false, error } : def.execute(raw as P)
    },
  }
}
