/**
 * 设置插件
 * 
 * 将设置功能封装为插件
 */

import type { CasyPlugin, CasyContext, CasyTool } from '../plugin/types'
import { defineTool } from '../plugin/defineTool'
import { previewValue } from '../ai/decisionContracts'
import type { IpcJsonObject, IpcJsonScalar } from '../../types/ipc'

type SettingsValue = IpcJsonScalar | IpcJsonObject | IpcJsonScalar[] | IpcJsonObject[]

/**
 * 通用设置保存路径会**静默跳过**的键。
 *
 * 与 src-tauri/src/commands/settings.rs 的 `PROTECTED_SETTING_KEYS` +
 * `is_protected_setting_key` 逐条对齐：这些键各有自己的写入口
 * （AI 配置走 configure_ai、案卷根目录走专属命令），走 save_settings 只会
 * 得到"保存成功"的假象——所以契约要把它们点出来。
 */
const PROTECTED_SETTING_KEYS = [
  'ai_api_key',
  'ai_profiles_v1',
  'ai_mode',
  'ai_api_url',
  'ai_model',
  'ai_daily_limit',
  'mcp_auth_token',
  'caseFolderBase',
] as const

/**
 * 凭据类键（Rust `credentials::settings_secret_type`）：写入会进系统钥匙串。
 *
 * 这里直接判冲突而不是提示：模型的上下文里不该出现真实密码，而
 * `save_settings_inner` 对非空字符串是**覆盖**语义——一个幻觉出来的密码
 * 会把用户存在钥匙串里的真密码换掉，且没有任何undo。
 */
const SECRET_SETTING_KEYS = [
  'smtp_pass',
  'caldav_pass',
  'webdavPassword',
  'webdav_password',
  'feishu_app_secret',
  'ocr.api_key',
] as const

function isProtectedSettingKey(key: string): boolean {
  return (
    (PROTECTED_SETTING_KEYS as readonly string[]).includes(key) ||
    key.endsWith('_configured') ||
    key.endsWith('_needs_migration')
  )
}

/**
 * `personal_calendar_days`（个人休息安排）的形状校验。
 *
 * 与 `personal_availability::parse` 对齐：数组 ≤3000 项，每项
 * `{date, kind, name?, start_time?, end_time?}`，日期须为 1900-2200 间的
 * 合法 YYYY-MM-DD，kind 限 holiday/workday，起止时间要么都给要么都不给。
 */
function validatePersonalDays(value: unknown): string | null {
  if (!Array.isArray(value)) return 'personal_calendar_days 必须是数组'
  if (value.length > 3000) return `personal_calendar_days 超过 3000 天（当前 ${value.length}）`
  for (const [index, entry] of value.entries()) {
    if (!entry || typeof entry !== 'object' || Array.isArray(entry)) {
      return `personal_calendar_days[${index}] 必须是对象`
    }
    const day = entry as Record<string, unknown>
    const date = typeof day.date === 'string' ? day.date : ''
    if (!/^\d{4}-\d{2}-\d{2}$/.test(date)) {
      return `personal_calendar_days[${index}].date「${date}」不是 YYYY-MM-DD`
    }
    if (date < '1900-01-01' || date > '2200-12-31') {
      return `personal_calendar_days[${index}].date「${date}」超出 1900-01-01 ~ 2200-12-31`
    }
    const month = Number(date.slice(5, 7))
    const dayOfMonth = Number(date.slice(8, 10))
    if (month < 1 || month > 12 || dayOfMonth < 1 || dayOfMonth > 31) {
      return `personal_calendar_days[${index}].date「${date}」不是真实日期`
    }
    if (day.kind !== 'holiday' && day.kind !== 'workday') {
      return `personal_calendar_days[${index}].kind 只能是 holiday / workday`
    }
    if (typeof day.name === 'string' && day.name.length > 80) {
      return `personal_calendar_days[${index}].name 超过 80 字`
    }
    const start = day.start_time
    const end = day.end_time
    if ((start === undefined) !== (end === undefined)) {
      return `personal_calendar_days[${index}] 需要同时填写 start_time 与 end_time`
    }
    if (start !== undefined) {
      if (typeof start !== 'string' || typeof end !== 'string' || !/^\d{2}:\d{2}$/.test(start) || !/^\d{2}:\d{2}$/.test(end)) {
        return `personal_calendar_days[${index}] 的休息时段须为 HH:MM`
      }
      if (start >= end) {
        return `personal_calendar_days[${index}] 的休息时段结束须晚于开始`
      }
    }
  }
  return null
}

export class SettingsPlugin implements CasyPlugin {
  name = 'settings'
  version = '1.0.0'
  description = '设置模块'
  
  async install(ctx: CasyContext): Promise<void> {
    ctx.registerTool(this.createGetSettingsTool(ctx))
    ctx.registerTool(this.createSaveSettingsTool(ctx))
    ctx.registerTool(this.createConfigureAiTool(ctx))
    
    console.log('SettingsPlugin installed')
  }
  
  async uninstall(ctx: CasyContext): Promise<void> {
    ctx.unregisterTool('get_settings')
    ctx.unregisterTool('save_settings')
    ctx.unregisterTool('configure_ai')
    console.log('SettingsPlugin uninstalled')
  }
  
  private createGetSettingsTool(ctx: CasyContext): CasyTool {
    return defineTool<{}>({
      name: 'get_settings',
      policy: { write: false, level: 'L1' },
      description: '获取设置',
      category: 'settings',
      parameters: { type: 'object', properties: {} },
      execute: async () => {
        const result = await ctx.settings.get()
        // Preferences only. Credentials and connection details stay in native settings.
        const allowed = ['theme', 'language', 'locale', 'fontSize', 'font_size', 'weekStart', 'week_start']
        return { ...result, data: result.data ? Object.fromEntries(Object.entries(result.data).filter(([key]) => allowed.includes(key))) : undefined }
      },
    })
  }
  
  private createSaveSettingsTool(ctx: CasyContext): CasyTool {
    return defineTool<{ data: Record<string, SettingsValue> }>({
      name: 'save_settings',
      policy: { write: true, level: 'L3' },
      description: '保存设置',
      category: 'settings',
      decision: {
        access: 'write',
        // 全局设置：一改影响所有模块（主题、语言、法定节假日外的个人休息安排
        // 都会进期限计算），且没有逐字段的撤销入口，按高风险 + 不可逆呈现。
        riskLevel: 'high',
        standardize: (params) => {
          const raw = params.data
          if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
            return { params, conflict: '缺少设置数据 data（必须是对象）' }
          }
          const data = raw as Record<string, unknown>
          const keys = Object.keys(data)
          if (keys.length === 0) return { params, conflict: '设置数据 data 为空，没有任何要保存的键' }

          // 凭据类键：模型的上下文里不该有真实密码，而服务端是覆盖语义
          const secrets = keys.filter((key) => (SECRET_SETTING_KEYS as readonly string[]).includes(key))
          if (secrets.length > 0) {
            return {
              params,
              conflict: `凭据类设置（${secrets.join('、')}）只能由本人在设置页填写，AI 不写入`,
            }
          }

          const protectedKeys = keys.filter(isProtectedSettingKey)
          if (protectedKeys.length === keys.length) {
            return {
              params,
              conflict: `${protectedKeys.join('、')} 由服务端保护，save_settings 会静默跳过，等于没有变更`,
            }
          }

          // 两个有形状约束的键：不在提案阶段挡下来，就要等落库才看到一句
          // 英文 serde 错误（用户完全看不出该改什么）。
          const personalDaysError = 'personal_calendar_days' in data ? validatePersonalDays(data.personal_calendar_days) : null
          if (personalDaysError) return { params, conflict: personalDaysError }
          if ('quote_sources' in data) {
            const sources = data.quote_sources
            if (!Array.isArray(sources) || sources.length !== 4 || sources.some((s) => typeof s !== 'string' || s.length > 24)) {
              return { params, conflict: 'quote_sources 须为 4 项文本，每项 ≤24 字' }
            }
          }
          if ('workspace_sync' in data) {
            const sync = data.workspace_sync
            if (!sync || typeof sync !== 'object' || Array.isArray(sync)) {
              return { params, conflict: 'workspace_sync 必须是对象（Options 结构）' }
            }
          }

          const effective = keys.filter((key) => !isProtectedSettingKey(key))
          return {
            params,
            notes: protectedKeys.length > 0
              ? [`${protectedKeys.join('、')} 受服务端保护将被跳过，本次实际写入 ${effective.join('、')}`]
              : [],
            fieldDiffs: effective.map((key) => ({ field: key, before: null, after: previewValue(data[key]) })),
          }
        },
        validateRule: (params) => {
          const data = (params.data || {}) as Record<string, unknown>
          const keys = Object.keys(data)
          if (keys.length > 8) return [`一次修改 ${keys.length} 个设置项，影响面较大，请逐项确认`]
          return []
        },
        describeProposal: (params) => {
          const data = (params.data || {}) as Record<string, unknown>
          const keys = Object.keys(data)
          return {
            goal: keys.length === 1 ? `修改设置项「${keys[0]}」` : `一次修改 ${keys.length} 个设置项`,
            ruleBasis: [
              '设置写入 settings 表，与设置页保存同一条路径',
              'AI 配置、案卷根目录等键有专属写入口，通用路径会跳过',
              '凭据类键（密码/API Key）走系统钥匙串，AI 不写入',
            ],
            impactSummary: `将写入：${keys.join('、')}`,
            // 保存是覆盖语义：改一个键就覆盖一个键，旧值不留档
            reversible: false,
          }
        },
      },
      parameters: {
        type: 'object',
        properties: {
          data: { type: 'object', description: '设置数据' },
        },
        required: ['data'],
      },
      execute: async (params) => {
        const result = await ctx.settings.save(params.data)
        return result
      },
    })
  }

  private createConfigureAiTool(ctx: CasyContext): CasyTool {
    return defineTool<{ mode: string; endpoint?: string; apiKey?: string; model?: string }>({
      name: 'configure_ai',
      policy: { write: true, level: 'L3' },
      description: '配置 AI 后端',
      category: 'settings',
      decision: {
        access: 'write',
        // 改 AI 后端 = 换掉整个智伴层的出口：模式/端点/模型任一变化都会让
        // 后续所有 AI 请求走到另一个服务上，按全局高风险处理。
        riskLevel: 'high',
        standardize: (params) => {
          const mode = typeof params.mode === 'string' ? params.mode.trim() : ''
          if (!mode) return { params, conflict: '缺少 AI 模式 mode' }
          if (!['ollama', 'openai', 'noop'].includes(mode)) {
            return { params, conflict: `AI 模式「${mode}」无效，只能是 ollama / openai / noop` }
          }
          const endpoint = params.endpoint === undefined || params.endpoint === null ? '' : String(params.endpoint).trim()
          if (endpoint && !/^https?:\/\/\S+$/i.test(endpoint)) {
            return { params, conflict: `接口地址「${endpoint}」不是合法的 http(s) URL` }
          }
          // openai 兼容端点必须给出地址：缺了它会回落到内置默认值，
          // 于是"配到自己的网关"静默变成"配到别人家"。
          if (mode === 'openai' && !endpoint) {
            return { params, conflict: 'openai 模式必须提供 endpoint（API 端点）' }
          }
          const apiKey = params.apiKey === undefined || params.apiKey === null ? '' : String(params.apiKey)
          // 密钥由用户粘贴：AI 从对话里"复述"一个密钥，写进去的就是幻觉值，
          // 而且会覆盖设置页里已经能用的那把。
          if (apiKey) {
            return {
              params,
              conflict: 'apiKey 需要本人在设置页粘贴，AI 不写入密钥（可只配置 mode/endpoint/model）',
            }
          }
          const model = params.model === undefined || params.model === null ? '' : String(params.model).trim()
          return {
            params: { mode, ...(endpoint ? { endpoint } : {}), ...(model ? { model } : {}) },
            notes: [
              mode === 'noop'
                ? 'noop 模式会关闭 AI 功能，后续对话将无响应'
                : `AI 请求将发往 ${endpoint || '服务端默认地址'}`,
            ],
            fieldDiffs: [
              { field: 'AI 模式', before: null, after: mode },
              ...(endpoint ? [{ field: '接口地址', before: null, after: endpoint }] : []),
              ...(model ? [{ field: '模型', before: null, after: model }] : []),
            ],
          }
        },
        validateRule: (params) => {
          const notes: string[] = []
          if (String(params.mode) === 'noop') notes.push('切到 noop 后智伴层停用，直到重新配置')
          if (String(params.mode) === 'ollama' && !params.endpoint) {
            notes.push('未提供 endpoint，将使用服务端默认的本地地址')
          }
          return notes
        },
        describeProposal: (params) => ({
          goal: `把 AI 后端切换为 ${String(params.mode)}`,
          ruleBasis: [
            '模式取值：ollama（本地）/ openai（OpenAI 兼容端点）/ noop（关闭）',
            '配置写入 ai_config，与设置页的 AI 面板同一条路径',
            '密钥不在此写入，需本人在设置页粘贴',
          ],
          impactSummary: '后续所有 AI 请求改走新配置的后端；切换后建议先做一次连接测试',
          reversible: false,
        }),
      },
      parameters: {
        type: 'object',
        properties: {
          mode: {
            type: 'string',
            enum: ['ollama', 'openai', 'noop'],
            description: 'AI 模式'
          },
          endpoint: { type: 'string', description: 'API 端点' },
          apiKey: { type: 'string', description: 'API Key' },
          model: { type: 'string', description: '模型名称' },
        },
        required: ['mode'],
      },
      execute: async (params) => {
        const result = await ctx.settings.configureAi({
          mode: params.mode,
          apiUrl: params.endpoint,
          apiKey: params.apiKey,
          model: params.model,
        })
        return result
      },
    })
  }
}
