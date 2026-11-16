import { Service } from '../plugin/types'
import { tauriCallSafe } from '../tauriBridge'
import type { InboxItem } from '../../types'
import type { CommandMap } from '../../types/commandMap'
import type { IpcJsonObject } from '../../types/ipc'

type ProcessedInboxResult = CommandMap['process_inbox_item']['result']
type QuickJudgeResult = CommandMap['quick_judge_inbox_item']['result']
type InboxProgress = CommandMap['get_inbox_progress']['result']

/**
 * 列表查询参数（V2 规格 §3.1：筛选/排序/分页下推服务端）。
 *
 * `cursor` 与 `offset` 二选一：`created_at` 在同一秒内会重复，OFFSET 翻页会
 * 重复或漏行；键集游标 `"<created_at>|<id>"` 才稳定。
 */
export interface InboxListQuery {
  status?: string
  limit?: number
  offset?: number
  cursor?: string | null
  /** screenshot / clipboard_image / imported_file / image / 任一 source_type */
  captureKind?: string | null
  query?: string | null
  sort?: 'newest' | 'oldest' | null
}

/** 收件箱服务：ctx.inbox */
export class InboxService extends Service {
  static inject: string[] = []

  async list(
    statusOrQuery?: string | InboxListQuery,
    limit?: number,
    offset?: number,
  ): Promise<{ ok: boolean; data?: InboxItem[]; error?: string }> {
    // 兼容旧签名 list(status, limit, offset)：第一个参数是字符串时按旧口径走。
    const query: InboxListQuery =
      typeof statusOrQuery === 'string' || statusOrQuery === undefined
        ? { status: statusOrQuery, limit, offset }
        : statusOrQuery
    return tauriCallSafe('list_inbox_items', {
      status: query.status || undefined,
      limit: query.limit,
      offset: query.offset,
      cursor: query.cursor ?? null,
      captureKind: query.captureKind ?? null,
      query: query.query ?? null,
      sort: query.sort ?? null,
    })
  }

  /** 后端聚合计数：待处理徽标不用已加载数组长度冒充 */
  async count(status?: string): Promise<{ ok: boolean; data?: number; error?: string }> {
    return tauriCallSafe('count_inbox_items', { status: status || undefined })
  }

  /**
   * 来源/捕获种类的**全库**计数。左侧筛选器的数字必须来自这里——
   * 用已加载数组 length 冒充会把"只加载了 100 条"说成"全库只有这些"。
   */
  async facets(query?: string): Promise<{ ok: boolean; data?: Record<string, number>; error?: string }> {
    return tauriCallSafe('count_inbox_facets', { query: query ?? null })
  }

  async add(sourceType: string, contentText?: string, sourcePath?: string): Promise<{ ok: boolean; data?: string; error?: string }> {
    return tauriCallSafe('add_inbox_item', {
      sourceType,
      contentText: contentText ?? null,
      sourcePath: sourcePath ?? null,
    })
  }

  async process(id: string): Promise<{ ok: boolean; data?: ProcessedInboxResult; error?: string }> {
    // 返回类型由 CommandMap 提供（ProcessedInboxResult），此处不再显式泛型
    return tauriCallSafe('process_inbox_item', { id })
  }

  async file(id: string, caseId: string, category?: string): Promise<{ ok: boolean; error?: string }> {
    return tauriCallSafe('file_inbox_item', {
      itemId: id,
      caseId,
      category: category || '',
    })
  }

  async dismiss(id: string): Promise<{ ok: boolean; error?: string }> {
    return tauriCallSafe('dismiss_inbox_item', { id })
  }

  /** 即时意图判断（本地规则，0ms）：文件 → 归档推荐；文本 → 任务/期限/知识/案件/提醒推荐 */
  async quickJudge(id: string): Promise<{ ok: boolean; data?: QuickJudgeResult; error?: string }> {
    return tauriCallSafe('quick_judge_inbox_item', { id })
  }

  /** AI 分析（带缓存） */
  async aiAnalyze(id: string): Promise<{ ok: boolean; data?: ProcessedInboxResult; error?: string }> {
    return tauriCallSafe('ai_analyze_inbox_item', { id })
  }

  /**
   * 确认推荐动作并自行推送（设计哲学 §10：推荐按钮 → 一键落地）
   * action: file_to_case | create_task | create_deadline | save_knowledge | create_case | set_reminder
   */
  async confirmAction(opts: {
    inboxItemId: string
    targetCaseId?: string | null
    targetCategory?: string | null
    action?: string
    intent?: IpcJsonObject | null
  }): Promise<{ ok: boolean; data?: IpcJsonObject; error?: string }> {
    const result = await tauriCallSafe('confirm_inbox_action', {
      inboxItemId: opts.inboxItemId,
      targetCaseId: opts.targetCaseId ?? null,
      targetCategory: opts.targetCategory ?? null,
      action: opts.action ?? 'file_to_case',
      intent: opts.intent ?? null,
    })
    if (result.ok) this.ctx.emit('inbox:confirmed', { action: opts.action ?? 'file_to_case', result: result.data })
    return result
  }

  async parseHolidays(content: string) {
    return tauriCallSafe('parse_holiday_notice', { content })
  }

  async actionResult(inboxItemId: string) {
    return tauriCallSafe('get_inbox_action_result', { inboxItemId })
  }

  /** 语音转写（需 OpenAI 兼容 STT） */
  async transcribeVoiceNote(inboxItemId: string): Promise<{ ok: boolean; data?: string; error?: string }> {
    return tauriCallSafe('transcribe_voice_note', { voiceNoteId: inboxItemId })
  }

  /**
   * 拒绝推荐反馈（设计哲学 §10：推荐拒绝 → 记录学习信号）
   * 
   * 记录用户拒绝推荐的原因，供推荐系统学习改进。
   * 后端 reject_inbox_recommendation 写入 inbox_feedback 表。
   */
  async rejectRecommendation(opts: {
    inboxItemId: string
    action: string
    reason?: string
    intent?: IpcJsonObject | null
  }): Promise<{ ok: boolean; error?: string }> {
    return tauriCallSafe('reject_inbox_recommendation', {
      inboxItemId: opts.inboxItemId,
      action: opts.action,
      reason: opts.reason ?? null,
      intent: opts.intent ?? null,
    })
  }

  /** 批量 AI 处理队列控制 */
  async startBatch(): Promise<{ ok: boolean; error?: string }> {
    return tauriCallSafe('start_inbox_batch', {})
  }
  async pauseBatch(): Promise<{ ok: boolean; error?: string }> {
    return tauriCallSafe('pause_inbox_batch', {})
  }
  async resumeBatch(): Promise<{ ok: boolean; error?: string }> {
    return tauriCallSafe('resume_inbox_batch', {})
  }
  async cancelBatch(): Promise<{ ok: boolean; error?: string }> {
    return tauriCallSafe('cancel_inbox_batch', {})
  }
  async getBatchProgress(): Promise<{ ok: boolean; data?: InboxProgress; error?: string }> {
    return tauriCallSafe('get_inbox_progress', {})
  }

  /**
   * 多目标非终结「另存」（V2 规格 §5.3）。
   *
   * 与 `confirmAction` 的分工，前端必须守住的边界：
   *   · `confirmAction` = 「完成整理」，终态，一条收件项一张收据；
   *   · `exportItem`    = 「另存到…」，非终态，同一条可以有很多张回执，
   *     并且**不会**把收件项标成已处理。已处理项也能再另存。
   *
   * `operationId` 由前端生成：同一 ID + 同一参数重试返回原回执（不重复建目标），
   * 同一 ID + 不同参数报冲突。想再创建一个目标就换新 ID——所以调用方要为
   * "每一次用户意图明确的另存"生成新 ID，而不是为 item 复用同一个。
   */
  async exportItem(opts: {
    operationId: string
    inboxItemId: string
    target: CommandMap['export_inbox_item']['params']['target']
  }): Promise<{ ok: boolean; data?: CommandMap['export_inbox_item']['result']; error?: string }> {
    const result = await tauriCallSafe('export_inbox_item', {
      operationId: opts.operationId,
      inboxItemId: opts.inboxItemId,
      target: opts.target,
    })
    if (result.ok) this.ctx.emit('inbox:exported', { operationId: opts.operationId, result: result.data })
    return result
  }

  /** 这条收件项已经另存到过哪里（新的在前）。 */
  async listExports(inboxItemId: string): Promise<{ ok: boolean; data?: CommandMap['list_inbox_exports']['result']; error?: string }> {
    return tauriCallSafe('list_inbox_exports', { inboxItemId })
  }
}
