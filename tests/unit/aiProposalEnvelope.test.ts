/**
 * 提案信封（__decision 元数据通道）单测
 *
 * 这条通道的全部价值在于"不碰 Rust 也能让决策卡片有据可查"：
 * 后端 normalize_mutation_payload 取 `value["data"]` 当业务体，所以元数据必须
 * 放在 payload 的**顶层兄弟键**上，一旦挪进 data 就会进入提案哈希，
 * 批准时的一致性校验（validate_and_consume_token 第 5 步）会把用户自己的
 * 确认判成 payload 不匹配——那是个只在真机上才暴露的静默失败。
 * 所以信封的形状由这里钉死。
 */
import { describe, expect, it } from 'vitest'
import {
  DECISION_META_KEY,
  buildProposalPayloadJson,
  extractDecisionMeta,
  inferEntityType,
  isDecisionMetaKey,
  PROPOSAL_ENTITY_TYPES,
} from '../../src/core/ai/proposals'
import type { ProposalDecisionMeta } from '../../src/core/ai/proposals'

function meta(overrides: Partial<ProposalDecisionMeta> = {}): ProposalDecisionMeta {
  return {
    v: 1,
    goal: '把 3 个文件改成规范命名',
    ruleBasis: ['Casy 命名规范：日期_文档类型_清洗后主体'],
    impactSummary: '影响 3 个案件文件的显示名，磁盘内容不变',
    riskLevel: 'medium',
    reversible: true,
    warnings: [],
    fieldDiffs: [{ field: '20260824_庭审_记录.pdf', before: '庭审记录.pdf', after: '20260824_庭审_记录.pdf' }],
    ...overrides,
  }
}

describe('buildProposalPayloadJson · 信封形状', () => {
  it('无元数据时保持扁平业务体（老提案形状，向后兼容）', () => {
    const json = buildProposalPayloadJson({ id: 't1', taskName: 'x' }, null)
    expect(JSON.parse(json)).toEqual({ id: 't1', taskName: 'x' })
    expect(json).not.toContain(DECISION_META_KEY)
  })

  it('有元数据时包成 { data, __decision }，业务体原样落在 data 下', () => {
    const patch = { id: 't1', dueDate: '2026-11-21' }
    const parsed = JSON.parse(buildProposalPayloadJson(patch, meta()))
    expect(Object.keys(parsed).sort()).toEqual(['__decision', 'data'])
    expect(parsed.data).toEqual(patch)
    // 元数据绝不能渗进业务体（否则会进入提案哈希）
    expect(Object.keys(parsed.data)).toEqual(Object.keys(patch))
  })

  it('元数据不改变业务体的键序与值（哈希敏感性）', () => {
    const patch = { b: 2, a: 1, nested: { z: [1, 2] } }
    const parsed = JSON.parse(buildProposalPayloadJson(patch, meta()))
    expect(JSON.stringify(parsed.data)).toBe(JSON.stringify(patch))
  })

  it('fieldDiffs 原样往返（卡片上的 before→after 不允许被改写）', () => {
    const m = meta()
    const back = extractDecisionMeta(buildProposalPayloadJson({ id: 'x' }, m))
    expect(back?.fieldDiffs).toEqual(m.fieldDiffs)
  })
})

describe('extractDecisionMeta · 容错', () => {
  it('往返后字段不丢', () => {
    const m = meta({ warnings: ['未识别到日期'], reversible: false, riskLevel: 'high' })
    const back = extractDecisionMeta(buildProposalPayloadJson({}, m))
    expect(back).not.toBe(null)
    expect(back?.goal).toBe(m.goal)
    expect(back?.ruleBasis).toEqual(m.ruleBasis)
    expect(back?.riskLevel).toBe('high')
    expect(back?.reversible).toBe(false)
    expect(back?.warnings).toEqual(['未识别到日期'])
  })

  it('老提案（扁平 payload）→ null，退回摊开展示', () => {
    expect(extractDecisionMeta(JSON.stringify({ id: 't1', taskName: 'x' }))).toBe(null)
  })

  it('空 / 非 JSON / 数组 / 标量 → null', () => {
    expect(extractDecisionMeta(null)).toBe(null)
    expect(extractDecisionMeta('')).toBe(null)
    expect(extractDecisionMeta('{oops')).toBe(null)
    expect(extractDecisionMeta('[]')).toBe(null)
    expect(extractDecisionMeta('42')).toBe(null)
  })

  it('__decision 是标量或数组 → null', () => {
    expect(extractDecisionMeta(JSON.stringify({ data: {}, __decision: 5 }))).toBe(null)
    expect(extractDecisionMeta(JSON.stringify({ data: {}, __decision: [] }))).toBe(null)
  })

  it('riskLevel 不在枚举内 → null（不允许未知风险等级渲染成徽标）', () => {
    expect(extractDecisionMeta(JSON.stringify({ data: {}, __decision: { riskLevel: 'critical' } }))).toBe(null)
    expect(extractDecisionMeta(JSON.stringify({ data: {}, __decision: {} }))).toBe(null)
  })

  it('缺字段时给安全缺省值，不抛', () => {
    const back = extractDecisionMeta(JSON.stringify({ data: {}, __decision: { riskLevel: 'low' } }))
    expect(back?.goal).toBe('')
    expect(back?.ruleBasis).toEqual([])
    expect(back?.warnings).toEqual([])
    expect(back?.fieldDiffs).toEqual([])
    // reversible 缺省 true（低风险可逆），只有显式 false 才翻
    expect(back?.reversible).toBe(true)
  })

  it('ruleBasis/warnings 里的非字符串元素被剔除（不让渲染层炸）', () => {
    const back = extractDecisionMeta(
      JSON.stringify({ data: {}, __decision: { riskLevel: 'low', ruleBasis: ['ok', 3, null], warnings: [{}] } }),
    )
    expect(back?.ruleBasis).toEqual(['ok'])
    expect(back?.warnings).toEqual([])
  })

  it('fieldDiffs 里没有 field 键的行被丢弃', () => {
    const back = extractDecisionMeta(
      JSON.stringify({ data: {}, __decision: { riskLevel: 'low', fieldDiffs: [{ before: 1 }, { field: 'x', before: 1, after: 2 }] } }),
    )
    expect(back?.fieldDiffs).toEqual([{ field: 'x', before: 1, after: 2 }])
  })
})

describe('isDecisionMetaKey', () => {
  it('只认保留键', () => {
    expect(isDecisionMetaKey(DECISION_META_KEY)).toBe(true)
    expect(isDecisionMetaKey('data')).toBe(false)
    expect(isDecisionMetaKey('__decisionx')).toBe(false)
    expect(isDecisionMetaKey('')).toBe(false)
  })
})

describe('inferEntityType · 后端白名单收口', () => {
  it('category 命中映射表', () => {
    expect(inferEntityType('whatever', 'tasks')).toBe('task')
    expect(inferEntityType('whatever', 'calendar')).toBe('calendar_event')
    expect(inferEntityType('whatever', 'inbox')).toBe('inbox_item')
    expect(inferEntityType('whatever', 'reports')).toBe('summary')
  })

  it('白名单外的分类返回空串（不能带一个后端必拒的类型去建提案）', () => {
    // 修前 reminder/settings 也在表里，后端没有对应臂 → 用户看到裸 Rust 错误串
    expect(inferEntityType('create_reminder_rule', 'reminder')).toBe('')
    expect(inferEntityType('save_settings', 'settings')).toBe('')
    expect(inferEntityType('x', 'unknown')).toBe('')
  })

  it('category 缺失时按工具名尾段兜底，命中白名单才用', () => {
    expect(inferEntityType('reschedule_task')).toBe('task')
    expect(inferEntityType('move_case_file')).toBe('file')
    expect(inferEntityType('snooze_reminder')).toBe('')
  })

  it('白名单本身是 9 项（两侧 Rust match 必须同步）', () => {
    expect([...PROPOSAL_ENTITY_TYPES]).toHaveLength(9)
  })
})
