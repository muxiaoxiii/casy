/**
 * 提醒插件
 * 
 * 将提醒功能封装为插件
 */

import type { CasyPlugin, CasyContext, CasyTool } from '../plugin/types'
import { defineTool } from '../plugin/defineTool'
import { requireTexts } from '../ai/decisionContracts'

/** reminder_rules.trigger_type 的 CHECK 约束（src-tauri/src/db/schema.rs） */
const REMINDER_TRIGGER_TYPES = [
  'deadline_before',
  'deadline_on',
  'deadline_after',
  'hearing_before',
  'task_due',
  'task_overdue',
] as const

/** 这些触发类型不看 trigger_value（reminder.rs 的匹配分支里没有它） */
const TRIGGER_TYPES_WITHOUT_DAYS = ['deadline_on', 'task_due', 'task_overdue'] as const

/** 提醒引擎的间隔边界（Rust start_reminder_engine 的 clamp(30, 3600)） */
const ENGINE_INTERVAL_MIN = 30
const ENGINE_INTERVAL_MAX = 3600

/**
 * 把 channels 归一成 JSON 数组字符串。
 *
 * 模型有时给 `'["local"]'`、有时给 `'local'`、有时给真数组。
 * Rust 的 channels_to_json 对字符串原样落库，于是 `'local'` 会存成
 * 一个非法 JSON 行，parse_channels 读出来是空数组——规则建成了却不派发。
 */
function normalizeChannels(raw: unknown): string {
  const fallback = '["local"]'
  if (raw === undefined || raw === null || raw === '') return fallback
  let list: unknown = raw
  if (typeof raw === 'string') {
    try {
      list = JSON.parse(raw)
    } catch {
      list = [raw]
    }
  }
  if (!Array.isArray(list)) return fallback
  const channels = list.map((channel) => String(channel).trim()).filter(Boolean)
  return channels.length > 0 ? JSON.stringify(channels) : fallback
}

export class ReminderPlugin implements CasyPlugin {
  name = 'reminder'
  version = '1.0.0'
  description = '提醒模块'
  
  async install(ctx: CasyContext): Promise<void> {
    ctx.registerTool(this.createListReminderRulesTool(ctx))
    ctx.registerTool(this.createCreateReminderRuleTool(ctx))
    ctx.registerTool(this.createGetReminderLogTool(ctx))
    ctx.registerTool(this.createStartReminderEngineTool(ctx))
    
    console.log('ReminderPlugin installed')
  }
  
  async uninstall(ctx: CasyContext): Promise<void> {
    ctx.unregisterTool('list_reminder_rules')
    ctx.unregisterTool('create_reminder_rule')
    ctx.unregisterTool('get_reminder_log')
    ctx.unregisterTool('start_reminder_engine')
    console.log('ReminderPlugin uninstalled')
  }
  
  private createListReminderRulesTool(ctx: CasyContext): CasyTool {
    return defineTool<{}>({
      name: 'list_reminder_rules',
      policy: { write: false, level: 'L1' },
      description: '获取提醒规则列表',
      category: 'reminder',
      parameters: { type: 'object', properties: {} },
      execute: async () => {
        const result = await ctx.reminder.rules()
        return result
      },
    })
  }
  
  private createCreateReminderRuleTool(ctx: CasyContext): CasyTool {
    return defineTool<{ name: string; triggerType: string; triggerValue?: number; channels?: string }>({
      name: 'create_reminder_rule',
      policy: { write: true, level: 'L2' },
      description: '创建提醒规则',
      category: 'reminder',
      decision: {
        access: 'write',
        riskLevel: 'medium',
        standardize: (params) => {
          const missing = requireTexts(params, [
            ['name', '规则名称'],
            ['triggerType', '触发类型'],
          ])
          if (missing) return missing
          const name = String(params.name).trim()
          const triggerType = String(params.triggerType).trim()
          if (!(REMINDER_TRIGGER_TYPES as readonly string[]).includes(triggerType)) {
            return {
              params,
              conflict: `触发类型「${triggerType}」不在数据库约束内（${REMINDER_TRIGGER_TYPES.join(' / ')}）`,
            }
          }

          // 触发天数：负值会让 (0..=trigger) 变成空区间，规则建了却永不触发
          let triggerValue: number | null = null
          if (params.triggerValue !== undefined && params.triggerValue !== null && params.triggerValue !== '') {
            const raw = Number(params.triggerValue)
            if (!Number.isInteger(raw) || raw < 0) {
              return { params, conflict: `触发天数「${String(params.triggerValue)}」必须是不小于 0 的整数` }
            }
            triggerValue = raw
          }
          const channels = normalizeChannels(params.channels)
          const notes: string[] = []
          if (name.length > 40) notes.push(`规则名称较长（${name.length} 字），提醒列表可能显示不全`)
          if (triggerValue === null) {
            notes.push('未提供触发天数，服务端按 0 天处理（到期当天/当天开庭）')
          }
          if (triggerValue !== null && (TRIGGER_TYPES_WITHOUT_DAYS as readonly string[]).includes(triggerType)) {
            notes.push(`${triggerType} 不看触发天数，triggerValue 会被忽略`)
          }
          if (params.channels !== undefined && params.channels !== null && channels !== String(params.channels)) {
            notes.push(`通知渠道已归一为 ${channels}`)
          }
          return {
            params: {
              name,
              triggerType,
              ...(triggerValue === null ? {} : { triggerValue }),
              channels,
            },
            notes,
            fieldDiffs: [
              { field: '规则名称', before: null, after: name },
              { field: '触发类型', before: null, after: triggerType },
              { field: '触发天数', before: null, after: triggerValue === null ? '0（未提供）' : triggerValue },
              { field: '通知渠道', before: null, after: channels },
            ],
          }
        },
        validateRule: (params) => {
          const notes: string[] = []
          const triggerType = String(params.triggerType || '')
          const days = params.triggerValue === undefined || params.triggerValue === null ? 0 : Number(params.triggerValue)
          if ((triggerType === 'deadline_before' || triggerType === 'hearing_before') && days > 90) {
            notes.push(`提前 ${days} 天提醒间隔较久，期间事项可能已变化`)
          }
          return notes
        },
        describeProposal: (params) => {
          const triggerType = String(params.triggerType)
          const labels: Record<string, string> = {
            deadline_before: '法定期限前',
            deadline_on: '法定期限当天',
            deadline_after: '法定期限逾期',
            hearing_before: '开庭前',
            task_due: '任务当天到期',
            task_overdue: '任务逾期',
          }
          const days = params.triggerValue === undefined || params.triggerValue === null ? 0 : Number(params.triggerValue)
          return {
            goal: `新建提醒规则「${String(params.name)}」（${labels[triggerType] || triggerType}${days > 0 ? ` ${days} 天` : ''}）`,
            ruleBasis: [
              `触发类型受 CHECK 约束：${REMINDER_TRIGGER_TYPES.join(' / ')}`,
              '规则由提醒引擎按周期扫描，与手动创建的规则同一条写入口',
            ],
            impactSummary: '新增一条常驻提醒规则，引擎每轮检查都会评估它',
            reversible: true,
          }
        },
      },
      parameters: {
        type: 'object',
        properties: {
          name: { type: 'string', description: '规则名称' },
          triggerType: {
            type: 'string',
            enum: ['deadline_before', 'deadline_on', 'deadline_after', 'hearing_before', 'task_due', 'task_overdue'],
            description: '触发类型'
          },
          triggerValue: { type: 'number', description: '触发值（天数）' },
          channels: { type: 'string', description: '通知渠道（JSON数组）' },
        },
        required: ['name', 'triggerType'],
      },
      execute: async (params) => {
        const result = await ctx.reminder.createRule({
          name: params.name,
          triggerType: params.triggerType,
          triggerValue: params.triggerValue,
          channels: params.channels || '["local"]',
        })
        return result
      },
    })
  }

  private createGetReminderLogTool(ctx: CasyContext): CasyTool {
    return defineTool<{ limit?: number }>({
      name: 'get_reminder_log',
      policy: { write: false, level: 'L1' },
      description: '获取提醒日志（R1-R4 分级）',
      category: 'reminder',
      parameters: {
        type: 'object',
        properties: {
          limit: { type: 'number', description: '返回数量' },
        },
      },
      execute: async (params) => {
        const result = await ctx.reminder.log(params.limit)
        return result
      },
    })
  }
  
  private createStartReminderEngineTool(ctx: CasyContext): CasyTool {
    return defineTool<{ intervalSeconds?: number }>({
      name: 'start_reminder_engine',
      policy: { write: true, level: 'L2' },
      description: '启动提醒引擎',
      category: 'reminder',
      decision: {
        access: 'write',
        riskLevel: 'medium',
        standardize: (params) => {
          // 间隔在服务端被 clamp(30, 3600)：给 5 秒不会更灵敏，给一天则
          // 一天只检查一次。这里按服务端的口径归一，卡片上写的是实际值。
          const raw = params.intervalSeconds
          if (raw !== undefined && raw !== null && raw !== '') {
            const value = Number(raw)
            if (!Number.isFinite(value) || value <= 0) {
              return { params, conflict: `检查间隔「${String(raw)}」必须是正数（秒）` }
            }
          }
          const requested = raw === undefined || raw === null || raw === '' ? null : Number(raw)
          const effective = requested === null ? 300 : Math.min(ENGINE_INTERVAL_MAX, Math.max(ENGINE_INTERVAL_MIN, Math.round(requested)))
          const notes: string[] = []
          if (requested !== null && requested !== effective) {
            notes.push(`间隔 ${requested} 秒超出 ${ENGINE_INTERVAL_MIN}~${ENGINE_INTERVAL_MAX} 秒范围，服务端将按 ${effective} 秒执行`)
          }
          notes.push('引擎已在运行时会直接返回，不会重复启动')
          return {
            params: { intervalSeconds: effective },
            notes,
            fieldDiffs: [
              { field: '提醒引擎', before: '未启动', after: `每 ${effective} 秒检查一次` },
            ],
          }
        },
        validateRule: (params) => {
          const seconds = Number(params.intervalSeconds)
          if (seconds < 60) return ['间隔小于 1 分钟，引擎会频繁扫描全库，建议 ≥60 秒']
          return []
        },
        describeProposal: (params) => ({
          goal: `启动提醒引擎（每 ${Number(params.intervalSeconds)} 秒检查一次）`,
          ruleBasis: [
            `间隔范围 ${ENGINE_INTERVAL_MIN}~${ENGINE_INTERVAL_MAX} 秒，缺省 300 秒`,
            '启动是幂等的：重复启动不会起第二个引擎',
          ],
          impactSummary: '后台按周期评估提醒规则，命中的规则走通知中心/本地提醒派发',
          reversible: true,
        }),
      },
      parameters: {
        type: 'object',
        properties: {
          intervalSeconds: { type: 'number', description: '检查间隔（秒）' },
        },
      },
      execute: async (params) => {
        const result = await ctx.reminder.startEngine(params.intervalSeconds)
        return result
      },
    })
  }
}
