/**
 * AI 提案网关前端封装（W1：Cursor 式 Diff 确认视图 + @ 引用沙箱 · K-5 标准化决策卡片）
 *
 * - 命令、参数与返回值均由 CommandMap 推导
 * - TS interface 与后端 #[serde(rename_all = "camelCase")] 对齐
 */

import { tauriCall } from '../tauriBridge'
import type { DecisionFieldDiff, RiskLevel } from '../plugin/types'

// ============================================================
// 类型（对齐 Rust：ai::gateway::AiProposal / commands::ai_routes::ProposalPreviewDto）
// ============================================================

export type ProposalStatus = 'pending' | 'approved' | 'executed' | 'rejected' | 'expired'

export interface AiProposal {
  id: string
  toolName: string
  targetEntityType: string
  targetEntityId: string | null
  preStateHash: string | null
  payloadJson: string
  authToken: string
  expiresAt: string
  status: ProposalStatus
  createdAt: string
  executedAt: string | null
}

export interface ProposalFieldDiff {
  /** 字段名（payload 中的 camelCase key） */
  field: string
  before: unknown
  after: unknown
  changed: boolean
}

export interface ProposalPreviewDto {
  proposal: AiProposal
  targetEntityName: string | null
  currentState: Record<string, unknown> | null
  fieldDiffs: ProposalFieldDiff[]
}

export type ContextRefKind = 'file' | 'knowledge' | 'task' | 'case'

export interface ContextRef {
  kind: ContextRefKind
  id: string
}

// ============================================================
// K-5：标准化决策元数据（随提案 payload 一起落库）
// ============================================================

/**
 * payload_json 里承载决策元数据的保留键。
 *
 * 为什么塞在 payload 里而不是新开一列：
 * 后端 normalize_mutation_payload（gateway.rs）取 `value["data"]` 作为业务体，
 * 顶层的 `__decision` 因此**不进入**提案哈希——批准时的 payload 一致性校验
 * （validate_and_consume_token 第 5 步）不受影响，无需改 Rust。
 * 代价是 get_proposal_preview 的字段 diff 会多出一行 `__decision`，
 * 由前端按本常量过滤（isDecisionMetaKey）。
 */
export const DECISION_META_KEY = '__decision'

/** 一张标准决策卡片的内容（与 decisionEngine.DecisionPlan 同源） */
export interface ProposalDecisionMeta {
  /** 契约版本；将来改形状时按它分流 */
  v: 1
  goal: string
  ruleBasis: string[]
  impactSummary: string
  riskLevel: RiskLevel
  reversible: boolean
  warnings: string[]
  /** standardize 提供的结构化前后对比（优先于后端实体 diff） */
  fieldDiffs: DecisionFieldDiff[]
}

/** 该键是决策元数据保留键，不应作为业务字段渲染 */
export function isDecisionMetaKey(key: string): boolean {
  return key === DECISION_META_KEY
}

/**
 * 从 payload_json 解析决策元数据。
 *
 * 解析失败一律返回 null：老提案（扁平 payload）与脏数据都走"无决策元数据"分支，
 * 由 ProposalDiffCard 退回原来的 payload 摊开展示。
 */
export function extractDecisionMeta(payloadJson: string | null | undefined): ProposalDecisionMeta | null {
  if (!payloadJson) return null
  let parsed: unknown
  try {
    parsed = JSON.parse(payloadJson)
  } catch {
    return null
  }
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return null
  const meta = (parsed as Record<string, unknown>)[DECISION_META_KEY]
  if (!meta || typeof meta !== 'object' || Array.isArray(meta)) return null
  const m = meta as Record<string, unknown>
  const risk = m.riskLevel
  if (risk !== 'low' && risk !== 'medium' && risk !== 'high') return null
  return {
    v: 1,
    goal: typeof m.goal === 'string' ? m.goal : '',
    ruleBasis: Array.isArray(m.ruleBasis) ? m.ruleBasis.filter((x): x is string => typeof x === 'string') : [],
    impactSummary: typeof m.impactSummary === 'string' ? m.impactSummary : '',
    riskLevel: risk,
    reversible: m.reversible !== false,
    warnings: Array.isArray(m.warnings) ? m.warnings.filter((x): x is string => typeof x === 'string') : [],
    fieldDiffs: Array.isArray(m.fieldDiffs)
      ? (m.fieldDiffs as unknown[]).flatMap((row) => {
          if (!row || typeof row !== 'object') return []
          const r = row as Record<string, unknown>
          return typeof r.field === 'string' ? [{ field: r.field, before: r.before, after: r.after }] : []
        })
      : [],
  }
}

/** 实际注入成功的引用（后端 ai_chat 返回） */
export interface UsedRef {
  kind: string
  id: string
  title: string
}

/** 输入框上方的引用 chip */
export interface RefChip extends ContextRef {
  title: string
}

// ============================================================
// 命令封装
// ============================================================

/** 获取提案预览（字段级 before→after diff） */
export function getProposalPreview(proposalId: string) {
  return tauriCall('get_proposal_preview', { proposalId })
}

/** 用户授权通过提案，返回一次性 auth_token */
export function approveProposal(proposalId: string) {
  return tauriCall('approve_ai_proposal', { proposalId })
}

/** 用户拒绝提案 */
export function rejectProposal(proposalId: string) {
  return tauriCall('reject_ai_proposal', { proposalId })
}

export interface CreateProposalInput {
  toolName: string
  targetEntityType: string
  targetEntityId?: string | null
  preStateHash?: string | null
  payloadJson: string
  ttlSeconds?: number | null
}

/** 创建 AI 写操作提案（初始 pending，默认 5 分钟有效期） */
export function createAiProposal(input: CreateProposalInput) {
  return tauriCall('create_ai_proposal', {
    toolName: input.toolName,
    targetEntityType: input.targetEntityType,
    targetEntityId: input.targetEntityId ?? null,
    preStateHash: input.preStateHash ?? null,
    payloadJson: input.payloadJson,
    ttlSeconds: input.ttlSeconds ?? null,
  })
}

// ============================================================
// 工具名 → 目标实体类型推断
// ============================================================

/**
 * 后端**唯一接受**的提案目标实体类型白名单。
 * 来源（两处独立硬编码，必须同步）：
 *   - src-tauri/src/ai/gateway.rs:77-90  compute_current_entity_hash()
 *   - src-tauri/src/commands/ai_routes.rs:388-407  proposal_entity_table()
 * 两侧都是 match + `_ => Err/None`，白名单之外的类型一律拒绝。
 *
 * K-5 起白名单从 4 项扩到 9 项（calendar_events / inbox_items / drafts /
 * smart_summaries / sticky_notes），目的是让日程改期、收件箱分拣、文书修订、
 * 报表落库这些提案也有字段级 before→after diff，不再只能摊开 payload。
 * 两侧的 match 臂是纯增量，既有类型的走向不变。
 */
export const PROPOSAL_ENTITY_TYPES = [
  'task',
  'case',
  'knowledge',
  'file',
  'calendar_event',
  'inbox_item',
  'draft',
  'summary',
  'sticky_note',
] as const
export type ProposalEntityType = (typeof PROPOSAL_ENTITY_TYPES)[number]

/** 工具分类 → 目标实体类型。只收录白名单内的项。 */
const ENTITY_TYPE_BY_CATEGORY: Record<string, ProposalEntityType> = {
  tasks: 'task',
  cases: 'case',
  knowledge: 'knowledge',
  files: 'file',
  calendar: 'calendar_event',
  inbox: 'inbox_item',
  docs: 'draft',
  reports: 'summary',
  sticky: 'sticky_note',
}

/**
 * 把 payload 组装成落库形态。
 *
 * 有决策元数据时用 `{ data: <业务体>, __decision: <元数据> }`：
 * 后端 normalize_mutation_payload 取 `value["data"]` 当业务体，顶层的
 * `__decision` 因此不进入提案哈希——批准时的一致性校验（第 5 步）不受影响。
 * 没有元数据时保持扁平业务体（老提案的形状，向后兼容）。
 */
export function buildProposalPayloadJson(
  patch: Record<string, unknown>,
  meta: ProposalDecisionMeta | null,
): string {
  return meta ? JSON.stringify({ data: patch, [DECISION_META_KEY]: meta }) : JSON.stringify(patch)
}

/**
 * 由工具分类/名称推断提案的目标实体类型。
 *
 * 修前这张表还有 calendar→calendar_event / inbox→inbox_item / reminder→reminder /
 * settings→setting 四项，注释写着"与后端 preview 白名单对齐"——但后端白名单里没有它们。
 * 后果是 100% 不可达：`process_inbox_item` / `file_inbox_item` / `dismiss_inbox_item`
 * 都要求 id 参数，create_ai_proposal 于是带着 targetEntityId 调
 * compute_current_entity_hash(conn, "inbox_item", id) → Err("Unsupported proposal
 * entity type: inbox_item")，用户看到一条**原始 Rust 字符串**的红 toast，
 * Diff 卡片永远不出现，AI 汇报"变更提案创建失败，写操作未执行"。
 *
 * 现在白名单外的一律返回空串；配合 createWriteProposal 把 targetEntityId 也置空
 * （后端在 id 为 None 时跳过哈希计算），这类写操作改走"无实体 diff"通道——
 * 与 save_settings / configure_ai / create_reminder_rule 本来就在用的那条路相同。
 */
export function inferEntityType(toolName: string, category?: string): string {
  if (category && ENTITY_TYPE_BY_CATEGORY[category]) {
    return ENTITY_TYPE_BY_CATEGORY[category]
  }
  // 兜底（category 缺失或不在表内）：取工具名最后一段，命中白名单才用
  const parts = toolName.split('_')
  const tail = parts[parts.length - 1] || toolName
  return (PROPOSAL_ENTITY_TYPES as readonly string[]).includes(tail) ? tail : ''
}
