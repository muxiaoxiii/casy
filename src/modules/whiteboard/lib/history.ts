import type { FactHistoryDto } from '../../../types/bindings'

/**
 * 事实修订记录的 payload 解析。
 *
 * 后端把每次事实变更的 before/after 快照 JSON 存进 `audit_events.payload`
 * （whiteboard.rs 的 list_fact_history）。原来 WhiteboardView 里是一句
 *
 *   history.value.push(...result.data.map(row => ({...row, detail: JSON.parse(row.payload)})))
 *
 * 两个问题：
 *   1. **一条坏 payload 干掉整页记录**。`.map()` 在第一个 JSON.parse 抛错处中断，
 *      `push` 一个都没执行——于是这一页 100 条里 99 条好的也一起消失，
 *      而 `historyMore` 的更新在同一句后面，跟着一起不执行，
 *      "加载更早记录"按钮也消失了。用户看到的是一个错误 toast 和一条没变的历史。
 *   2. `detail` 可能是 `null` / 数字 / 字符串（`JSON.parse('null')` 是合法的），
 *      模板里 `entry.detail[side]` 会 TypeError。
 *
 * 现在一条一条解析：坏的那条降级成"只有事件类型和时间"，
 * 好的照常渲染，页码状态照常推进。
 */

/** before / after 快照里的一个侧面 */
export interface FactHistorySide {
  excerpt?: string
  note?: string | null
  sourceTitle?: string | null
  fileName?: string | null
  page?: number | null
}

export interface FactHistoryEntry extends FactHistoryDto {
  /** 解析出来的 before/after 快照；payload 坏了就是空对象 */
  detail: Record<string, FactHistorySide>
  /** payload 不是合法 JSON 时为 true —— 那一行只能显示事件类型和时间 */
  payloadUnreadable: boolean
}

export function parseFactHistory(rows: readonly FactHistoryDto[]): FactHistoryEntry[] {
  return rows.map((row) => {
    let detail: Record<string, FactHistorySide> = {}
    let payloadUnreadable = false
    try {
      const parsed: unknown = JSON.parse(row.payload)
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
        detail = parsed as Record<string, FactHistorySide>
      } else {
        payloadUnreadable = true
      }
    } catch {
      payloadUnreadable = true
    }
    return { ...row, detail, payloadUnreadable }
  })
}

/** 修订记录里的事件类型 → 中文标签。与后端写入的 event_type 对齐 */
export const FACT_EVENT_LABELS: Record<string, string> = {
  fact_created: '新增事实',
  fact_updated: '修订事实',
  fact_deleted: '移除事实',
  whiteboard_deleted: '删除白板',
}

export function factEventLabel(eventType: string): string {
  return FACT_EVENT_LABELS[eventType] || eventType
}
