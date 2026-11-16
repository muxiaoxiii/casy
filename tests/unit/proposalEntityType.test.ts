import { describe, expect, it } from 'vitest'
import { inferEntityType, PROPOSAL_ENTITY_TYPES } from '../../src/core/ai/proposals'

/**
 * inferEntityType —— 提案目标实体类型必须落在后端白名单内。
 *
 * 守住的边界：修前这张表里有 reminder→reminder / settings→setting 两项，
 * 注释写着"与后端 preview 白名单对齐"，但后端两处
 * （ai/gateway.rs compute_current_entity_hash 与
 * commands/ai_routes.rs proposal_entity_table）都是 match + `_ => Err/None`，
 * 白名单外一律拒绝。
 *
 * 后果是 100% 不可达：create_ai_proposal 带着 targetEntityId 去调
 * compute_current_entity_hash(conn, "reminder", id) → Err(...)，用户看到一条
 * **原始 Rust 字符串**的红 toast，Diff 卡片永远不出现，写操作走不通。
 *
 * K-5 起白名单从 4 项扩到 9 项（calendar_event / inbox_item / draft / summary /
 * sticky_note，两侧 Rust match 同步加臂），因此 inbox / calendar 这类分类现在
 * **可以**映射了——它们有真实的后置 diff 可用。仍然留在表外的 reminder /
 * settings / sync 是后端确实没有对应表的，必须继续返回空串。
 */
describe('inferEntityType 只产出后端接受的实体类型', () => {
  it('maps the whitelisted categories', () => {
    expect(inferEntityType('create_task', 'tasks')).toBe('task')
    expect(inferEntityType('update_case', 'cases')).toBe('case')
    expect(inferEntityType('create_knowledge', 'knowledge')).toBe('knowledge')
    expect(inferEntityType('add_case_file', 'files')).toBe('file')
  })

  it('K-5 新增的五个实体类型现在可映射（后端有对应表）', () => {
    expect(inferEntityType('move_calendar_event', 'calendar')).toBe('calendar_event')
    expect(inferEntityType('triage_inbox_item', 'inbox')).toBe('inbox_item')
    expect(inferEntityType('update_draft', 'docs')).toBe('draft')
    expect(inferEntityType('save_report_as_knowledge', 'reports')).toBe('summary')
    expect(inferEntityType('deliver_sticky_note', 'sticky')).toBe('sticky_note')
  })

  it('returns empty for categories the backend cannot diff', () => {
    // 后端没有 reminder / settings / sync 表：映射过去就是 100% 失败的提案
    expect(inferEntityType('create_reminder_rule', 'reminder')).toBe('')
    expect(inferEntityType('save_settings', 'settings')).toBe('')
    expect(inferEntityType('configure_ai', 'settings')).toBe('')
    expect(inferEntityType('manual_sync_push', 'sync')).toBe('')
    expect(inferEntityType('whatever', 'unknown_category')).toBe('')
  })

  it('never emits a type outside the whitelist, for any tool name', () => {
    // 兜底分支修前直接返回 toolName.split('_').pop()，于是 record_confirmed_fact
    // 推断出 'fact'、manual_sync_push 推断出 'push'——同样不在白名单里。
    // 不变量：返回值要么是白名单内的类型，要么是空串（后端据此跳过前置哈希）。
    const names = [
      'record_confirmed_fact', 'manual_sync_push', 'manual_sync_pull',
      'add_inbox_item', 'start_reminder_engine', 'toggle_task', 'delete_case',
      'get_case_context', 'search_workspace',
    ]
    for (const name of names) {
      const got = inferEntityType(name, 'workspace')
      expect(got === '' || (PROPOSAL_ENTITY_TYPES as readonly string[]).includes(got)).toBe(true)
    }
    // 白名单内的尾部词仍然认得出（category 缺失时的兜底）
    expect(inferEntityType('update_task')).toBe('task')
    expect(inferEntityType('delete_case')).toBe('case')
    expect(inferEntityType('list_knowledge')).toBe('knowledge')
    expect(inferEntityType('delete_case_file')).toBe('file')
    // 白名单外的一律空串，绝不猜
    expect(inferEntityType('record_confirmed_fact')).toBe('')
    expect(inferEntityType('add_inbox_item')).toBe('')
  })
})
