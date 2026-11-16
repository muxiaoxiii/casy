/**
 * 日历插件
 *
 * 将日历和期限功能封装为插件。K-5 起补齐写工具（建日程 / 改期 / 更新 / 删除），
 * 全部走标准化决策契约：日期时刻先归一成服务端认的 YYYY-MM-DD 与 HH:MM，
 * 再生成带前后对比的提案卡片。
 */

import type { CasyPlugin, CasyContext, CasyTool } from '../plugin/types'
import { defineTool } from '../plugin/defineTool'
import { previewText, softRead } from '../ai/decisionContracts'
import type { CalendarEventInput } from '../../types/ipc'
import {
  describeDateShift,
  normalizeDate,
  normalizeEventTitle,
  normalizeTime,
} from '../ai/scheduleRules'

/** 今天 ±n 天的 YYYY-MM-DD（改期提案读"原日期"用的查询窗口） */
function shiftDays(days: number): string {
  const d = new Date()
  d.setDate(d.getDate() + days)
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
}

export class CalendarPlugin implements CasyPlugin {
  name = 'calendar'
  version = '1.1.0'
  description = '日历与期限模块'

  async install(ctx: CasyContext): Promise<void> {
    ctx.registerTool(this.createGetCalendarEventsTool(ctx))
    ctx.registerTool(this.createGetDeadlineWarningsTool(ctx))
    ctx.registerTool(this.createGetDashboardStatsTool(ctx))
    ctx.registerTool(this.createCreateEventTool(ctx))
    ctx.registerTool(this.createUpdateEventTool(ctx))
    ctx.registerTool(this.createMoveEventTool(ctx))
    ctx.registerTool(this.createDeleteEventTool(ctx))

    console.log('CalendarPlugin installed')
  }

  async uninstall(ctx: CasyContext): Promise<void> {
    for (const name of [
      'get_calendar_events',
      'get_deadline_warnings',
      'get_dashboard_stats',
      'create_calendar_event',
      'update_calendar_event',
      'move_calendar_event',
      'delete_calendar_event',
    ]) {
      ctx.unregisterTool(name)
    }
    console.log('CalendarPlugin uninstalled')
  }
  
  private createGetCalendarEventsTool(ctx: CasyContext): CasyTool {
    return defineTool<{ year?: number; month?: number }>({
      name: 'get_calendar_events',
      policy: { write: false, level: 'L1' },
      description: '获取日历事件（开庭、口审、期限、任务）',
      category: 'calendar',
      parameters: {
        type: 'object',
        properties: {
          year: { type: 'number', description: '年份' },
          month: { type: 'number', description: '月份' },
        },
      },
      execute: async (params) => {
        const result = await ctx.calendar.events(params.year, params.month)
        return result
      },
    })
  }
  
  private createGetDeadlineWarningsTool(ctx: CasyContext): CasyTool {
    return defineTool<{}>({
      name: 'get_deadline_warnings',
      policy: { write: false, level: 'L1' },
      description: '获取期限预警（红/黄/绿分级）',
      category: 'calendar',
      parameters: { type: 'object', properties: {} },
      execute: async () => {
        const result = await ctx.calendar.deadlineWarnings()
        return result
      },
    })
  }
  
  private createGetDashboardStatsTool(ctx: CasyContext): CasyTool {
    return defineTool<{}>({
      name: 'get_dashboard_stats',
      policy: { write: false, level: 'L1' },
      description: '获取仪表盘统计（活跃案件、期限预警、最近活动）',
      category: 'calendar',
      parameters: { type: 'object', properties: {} },
      execute: async () => {
        const result = await ctx.calendar.dashboardStats()
        return result
      },
    })
  }

  // ============================================================
  // K-5 标准化写工具
  // ============================================================

  /** 新建独立日程 */
  private createCreateEventTool(ctx: CasyContext): CasyTool {
    return defineTool<CalendarEventInput>({
      name: 'create_calendar_event',
      description: '创建独立日程（开庭、口审、会面、时间块）。日期与时刻会先按规范归一，再生成提案。',
      category: 'calendar',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 创建日程',
        message: (p) => `确定由 AI 创建日程「${normalizeEventTitle(p.title) || '未命名日程'}」吗？`,
      },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        standardize: (params) => {
          const title = normalizeEventTitle(params.title)
          if (!title) return { params, conflict: '缺少日程标题 title' }
          const date = normalizeDate(params.eventDate)
          if (!date) {
            return { params, conflict: `日期「${String(params.eventDate)}」无法识别，请用 YYYY-MM-DD 或「2026年11月20日」这类写法` }
          }
          const start = params.startTime ? normalizeTime(params.startTime) : null
          if (params.startTime && !start) {
            return { params, conflict: `开始时刻「${String(params.startTime)}」无法识别，请用 HH:MM` }
          }
          const end = params.endTime ? normalizeTime(params.endTime) : null
          if (params.endTime && !end) {
            return { params, conflict: `结束时刻「${String(params.endTime)}」无法识别，请用 HH:MM` }
          }
          if (start && end && end <= start) {
            return { params, conflict: `结束时刻（${end}）必须晚于开始时刻（${start}）` }
          }
          return {
            params: {
              title,
              eventDate: date.date,
              startTime: start ?? null,
              endTime: end ?? null,
              allDay: start ? 0 : 1,
              location: params.location ? String(params.location) : null,
              notes: params.notes ? String(params.notes) : null,
              caseId: params.caseId ? String(params.caseId) : null,
              taskId: params.taskId ? String(params.taskId) : null,
              eventType: params.eventType ? String(params.eventType) : null,
            },
            notes: start ? [] : ['未提供开始时刻，按全天日程创建'],
            fieldDiffs: [
              { field: '标题', before: null, after: title },
              { field: '日期', before: null, after: date.date },
              { field: '时间', before: null, after: start ? `${start}${end ? ' – ' + end : ''}` : '全天' },
            ],
          }
        },
        describeProposal: (params) => ({
          goal: `新建日程「${String(params.title)}」（${String(params.eventDate)}）`,
          ruleBasis: ['日期归一为 YYYY-MM-DD，时刻归一为 HH:MM', '未给开始时刻时按全天日程创建'],
          impactSummary: '新增一条独立日程，可关联案件或任务',
          reversible: true,
        }),
      },
      parameters: {
        type: 'object',
        properties: {
          title: { type: 'string', description: '日程标题' },
          eventDate: { type: 'string', description: '日期 YYYY-MM-DD（也接受 2026年11月20日）' },
          startTime: { type: 'string', description: '开始时刻 HH:MM（可空=全天）' },
          endTime: { type: 'string', description: '结束时刻 HH:MM' },
          location: { type: 'string', description: '地点' },
          notes: { type: 'string', description: '备注' },
          caseId: { type: 'string', description: '关联案件ID' },
          taskId: { type: 'string', description: '关联任务ID' },
          eventType: { type: 'string', description: '事件类型' },
        },
        required: ['title', 'eventDate'],
      },
      execute: async (params) => ctx.calendar.createEvent(params),
    })
  }

  /** 更新日程字段 */
  private createUpdateEventTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string; data: Partial<CalendarEventInput> }>({
      name: 'update_calendar_event',
      description: '更新日程的标题、日期、时刻、地点、备注等字段（只改提供的字段）。',
      category: 'calendar',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 更新日程',
        message: (p) => `确定由 AI 修改日程 #${String(p.id)} 吗？`,
      },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        entityType: 'calendar_event',
        standardize: (params) => {
          const id = String(params.id || '').trim()
          if (!id) return { params, conflict: '缺少日程 id' }
          const data = (params.data && typeof params.data === 'object' ? params.data : {}) as Record<string, unknown>
          const patch: Record<string, unknown> = {}
          const notes: string[] = []
          if (data.title !== undefined) {
            const title = normalizeEventTitle(data.title)
            if (!title) return { params, conflict: '日程标题不能为空' }
            patch.title = title
          }
          if (data.eventDate !== undefined && data.eventDate !== null) {
            const date = normalizeDate(data.eventDate)
            if (!date) return { params, conflict: `日期「${String(data.eventDate)}」无法识别，请用 YYYY-MM-DD` }
            patch.eventDate = date.date
          }
          if (data.startTime !== undefined) {
            if (data.startTime === null || data.startTime === '') patch.startTime = null
            else {
              const t = normalizeTime(data.startTime)
              if (!t) return { params, conflict: `开始时刻「${String(data.startTime)}」无法识别，请用 HH:MM` }
              patch.startTime = t
            }
          }
          if (data.endTime !== undefined) {
            if (data.endTime === null || data.endTime === '') patch.endTime = null
            else {
              const t = normalizeTime(data.endTime)
              if (!t) return { params, conflict: `结束时刻「${String(data.endTime)}」无法识别，请用 HH:MM` }
              patch.endTime = t
            }
          }
          if (patch.startTime && patch.endTime && String(patch.endTime) <= String(patch.startTime)) {
            return { params, conflict: '结束时刻必须晚于开始时刻' }
          }
          for (const key of ['location', 'notes', 'caseId', 'taskId', 'eventType'] as const) {
            if (data[key] !== undefined) patch[key] = data[key] === null ? null : String(data[key])
          }
          if (Object.keys(patch).length === 0) return { params, conflict: '没有提供任何要修改的字段' }
          // before 值不在这里读：后端 get_proposal_preview 已把 calendar_events 加进
          // 实体白名单，eventDate/startTime/title 都能 camel→snake 对上真实列，
          // 由服务端给出权威的 before。客户端再读一遍只会多一次 IPC。
          return { params: { id, data: patch }, notes }
        },
        describeProposal: (params) => {
          const data = (params.data && typeof params.data === 'object' ? params.data : {}) as Record<string, unknown>
          const fields = Object.keys(data)
          return {
            goal: `更新日程 #${String(params.id)} 的 ${fields.join('、') || '字段'}`,
            ruleBasis: ['只更新提供的字段，未提供的保持原值', '日期/时刻已按规范归一'],
            impactSummary: '修改一条已有日程',
            reversible: true,
          }
        },
      },
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '日程ID' },
          data: { type: 'object', description: '要更新的字段（title/eventDate/startTime/endTime/location/notes/caseId/taskId/eventType）' },
        },
        required: ['id', 'data'],
      },
      execute: async (params) => ctx.calendar.updateEvent(params.id, params.data as CalendarEventInput),
    })
  }

  /** 改期：把日程移到另一天（可同时改开始时刻） */
  private createMoveEventTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string; newDate: string; newStart?: string | null }>({
      name: 'move_calendar_event',
      description: '把日程改期到另一天（可同时改开始时刻）。用于"把下周的庭调到月底""这次会议推迟到周四"这类请求。',
      category: 'calendar',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 改期日程',
        message: (p) => `确定由 AI 把日程 #${String(p.id)} 改到 ${String(p.newDate)} 吗？`,
      },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        entityType: 'calendar_event',
        standardize: async (params, decisionCtx) => {
          const id = String(params.id || '').trim()
          if (!id) return { params, conflict: '缺少日程 id' }
          const date = normalizeDate(params.newDate)
          if (!date) {
            return { params, conflict: `新日期「${String(params.newDate)}」无法识别，请用 YYYY-MM-DD` }
          }
          const start =
            params.newStart === null || params.newStart === undefined || params.newStart === ''
              ? null
              : normalizeTime(params.newStart)
          if (params.newStart && !start) {
            return { params, conflict: `新开始时刻「${String(params.newStart)}」无法识别，请用 HH:MM` }
          }
          // move_calendar_event 的 patch 是 {id,newDate,newStart}，newDate 对不上
          // calendar_events 的任何列，后端 diff 只能给出 after。所以改期的"原日期"
          // 在这里读一次——窗口取今天 ±400 天，覆盖 AI 能看到的绝大多数日程。
          let currentDate: string | null = null
          try {
            const events = await decisionCtx.read<Array<{ id: string; eventDate?: string }>>(
              'list_calendar_events',
              { startDate: shiftDays(-400), endDate: shiftDays(400) },
            )
            currentDate = (Array.isArray(events) ? events : []).find((e) => e.id === id)?.eventDate ?? null
          } catch {
            currentDate = null
          }
          return {
            params: { id, newDate: date.date, newStart: start },
            notes: currentDate ? [] : ['未读到日程当前日期，卡片仅显示新日期'],
            fieldDiffs: [
              { field: '日期', before: currentDate, after: date.date },
              ...(start ? [{ field: '开始时刻', before: null, after: start }] : []),
            ],
          }
        },
        describeProposal: (params) => ({
          goal: `把日程 #${String(params.id)} 改到 ${String(params.newDate)}`,
          ruleBasis: ['改期走 move_calendar_event，与手动拖拽同一条写入口'],
          impactSummary: describeDateShift(null, String(params.newDate)),
          reversible: true,
        }),
      },
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '日程ID' },
          newDate: { type: 'string', description: '新日期 YYYY-MM-DD' },
          newStart: { type: 'string', description: '新开始时刻 HH:MM（可空=保持原时刻）' },
        },
        required: ['id', 'newDate'],
      },
      execute: async (params) =>
        ctx.calendar.moveEvent(params.id, params.newDate, (params.newStart as string | null) ?? null),
    })
  }

  /** 删除日程（高风险：不可逆） */
  private createDeleteEventTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string }>({
      name: 'delete_calendar_event',
      description: '删除一条独立日程。不可逆，仅在用户明确要求删除时使用。',
      category: 'calendar',
      policy: {
        write: true,
        level: 'L3',
        title: 'AI 删除日程二次确认',
        message: (p) => `⚠️ 危险操作：确定由 AI 删除日程 #${String(p.id)} 吗？此操作不可逆。`,
      },
      decision: {
        access: 'write',
        riskLevel: 'high',
        entityType: 'calendar_event',
        entityIdParam: 'id',
        standardize: async (params, decisionCtx) => {
          const id = typeof params.id === 'string' ? params.id.trim() : ''
          if (!id) return { params, conflict: '缺少日程 id' }
          // 软读取当前日程：卡片上写"删的是哪一天的什么事"。
          // 窗口取 ±400 天（与 move_calendar_event 同一口径），读不到不阻断。
          const events = await softRead<Array<{ id: string; title?: string; eventDate?: string }>>(
            decisionCtx,
            'list_calendar_events',
            { startDate: shiftDays(-400), endDate: shiftDays(400) },
          )
          const target = (Array.isArray(events) ? events : []).find((e) => String(e?.id) === id)
          const label = target ? `${target.eventDate || ''} ${target.title || ''}`.trim() : ''
          return {
            params: { id },
            notes: label ? [] : ['未读到这条日程，卡片只显示 id'],
            fieldDiffs: [{ field: '日程', before: previewText(label, 40) || id, after: '（删除）' }],
          }
        },
        describeProposal: (params) => ({
          goal: `删除日程 #${String(params.id)}`,
          ruleBasis: ['删除为物理删除，服务端不提供撤销'],
          impactSummary: '该日程将永久消失；由任务生成的时间块请改用任务侧的取消',
          reversible: false,
        }),
      },
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '日程ID' },
        },
        required: ['id'],
      },
      execute: async (params) => ctx.calendar.removeEvent(params.id),
    })
  }
}
