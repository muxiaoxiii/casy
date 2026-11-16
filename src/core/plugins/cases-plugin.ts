/**
 * 案件管理插件
 * 
 * 将案件管理功能封装为插件，严格声明 V5 策略
 */

import type { CasyPlugin, CasyContext, CasyTool } from '../plugin/types'
import { defineTool } from '../plugin/defineTool'
import { requireTexts, softRead } from '../ai/decisionContracts'
import type { CasePatchInput, CreateCasePayload } from '../../types/ipc'
import type { CommandMap } from '../../types/commandMap'
import { normalizeDate } from '../ai/scheduleRules'

type ListCasesToolParams = CommandMap['list_cases']['params']

/** get_case 的返回形状（CaseDto，camelCase） */
interface CaseView {
  caseName?: string
  caseNo?: string | null
  clientName?: string | null
}

export class CasesPlugin implements CasyPlugin {
  name = 'cases'
  version = '1.0.0'
  description = '案件管理模块'
  
  async install(ctx: CasyContext): Promise<void> {
    ctx.registerTool(this.createListCasesTool(ctx))
    ctx.registerTool(this.createGetCaseTool(ctx))
    ctx.registerTool(this.createCreateCaseTool(ctx))
    ctx.registerTool(this.createUpdateCaseTool(ctx))
    ctx.registerTool(this.createDeleteCaseTool(ctx))
    ctx.registerTool(this.createSearchCasesTool(ctx))
  }
  
  async uninstall(ctx: CasyContext): Promise<void> {
    ctx.unregisterTool('list_cases')
    ctx.unregisterTool('get_case')
    ctx.unregisterTool('create_case')
    ctx.unregisterTool('update_case')
    ctx.unregisterTool('delete_case')
    ctx.unregisterTool('search_cases')
  }
  
  // ============================================================
  // 工具定义
  // ============================================================
  
  private createListCasesTool(ctx: CasyContext): CasyTool {
    return defineTool<ListCasesToolParams>({
      name: 'list_cases',
      description: '获取案件列表，支持按轨道、状态、客户筛选',
      category: 'cases',
      policy: {
        write: false,
        level: 'L1',
      },
      parameters: {
        type: 'object',
        properties: {
          filter: {
            type: 'object',
            properties: {
              track: { type: 'string', description: '案件轨道' },
              status: { type: 'string', description: '案件状态' },
              clientId: { type: 'string', description: '客户ID' },
              search: { type: 'string', description: '搜索关键词' },
            },
          },
        },
      },
      execute: async (params) => {
        return ctx.cases.list(params.filter || {})
      },
    })
  }
  
  private createGetCaseTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string }>({
      name: 'get_case',
      description: '获取单个案件详情',
      category: 'cases',
      policy: {
        write: false,
        level: 'L1',
      },
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '案件ID' },
        },
        required: ['id'],
      },
      execute: async (params) => {
        return ctx.cases.get(params.id)
      },
    })
  }
  
  private createCreateCaseTool(ctx: CasyContext): CasyTool {
    return defineTool<CreateCasePayload>({
      name: 'create_case',
      description: '创建新案件',
      category: 'cases',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 创建案件确认',
        message: (p) => `确定由 AI 创建案件「${p.caseName || '未命名案件'}」吗？`,
      },
      parameters: {
        type: 'object',
        properties: {
          caseName: { type: 'string', description: '案件名称' },
          clientName: { type: 'string', description: '客户名称' },
          track: { type: 'string', description: '案件轨道' },
          caseNo: { type: 'string', description: '案号' },
          court: { type: 'string', description: '法院' },
        },
        required: ['caseName', 'clientName'],
      },
      decision: {
        access: 'write',
        riskLevel: 'low',
        standardize: (params) => {
          const caseName = String(params.caseName || '').trim()
          const clientName = String(params.clientName || '').trim()
          if (!caseName) return { params, conflict: '缺少案件名称 caseName' }
          if (!clientName) return { params, conflict: '缺少客户名称 clientName（案件必须有委托人）' }
          const track = params.track ? String(params.track).trim() : ''
          if (track && !['patent_invalidation', 'admin_litigation', 'civil_tort', 'other'].includes(track)) {
            return {
              params,
              conflict: `案件轨道「${track}」无效，只能是 patent_invalidation / admin_litigation / civil_tort / other`,
            }
          }
          const normalized: Record<string, unknown> = { ...params, caseName, clientName }
          const diffs: Array<{ field: string; before: unknown; after: unknown }> = [
            { field: '案件名称', before: null, after: caseName },
            { field: '客户名称', before: null, after: clientName },
          ]
          if (track) {
            normalized.track = track
            diffs.push({ field: '案件轨道', before: null, after: track })
          }
          if (params.caseNo) diffs.push({ field: '案号', before: null, after: String(params.caseNo) })
          if (params.court) diffs.push({ field: '审理法院', before: null, after: String(params.court) })
          return { params: normalized, fieldDiffs: diffs }
        },
        describeProposal: (params) => ({
          goal: `新建案件「${String(params.caseName)}」`,
          ruleBasis: [
            '案件名称与客户名称必填',
            '案件轨道取值：patent_invalidation / admin_litigation / civil_tort / other',
          ],
          impactSummary: '新增一个案件，可在案件库与首页统计中看到',
          reversible: true,
        }),
      },
      execute: async (params) => {
        return ctx.cases.create(params)
      },
    })
  }
  
  private createUpdateCaseTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string; data: CasePatchInput; origin?: string; proposalToken?: string }>({
      name: 'update_case',
      description: '更新案件信息',
      category: 'cases',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 更新案件确认',
        message: (p) => `确定由 AI 修改案件 #${p.id} 吗？`,
      },
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '案件ID' },
          data: { type: 'object', description: '更新数据' },
        },
        required: ['id', 'data'],
      },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        entityType: 'case',
        entityIdParam: 'id',
        standardize: (params) => {
          const id = String(params.id || '').trim()
          if (!id) return { params, conflict: '缺少案件 id' }
          const raw = params.data && typeof params.data === 'object' ? (params.data as Record<string, unknown>) : null
          if (!raw) return { params, conflict: '缺少 data（要改哪些字段）' }
          const data: Record<string, unknown> = { ...raw }
          const track = data.track ? String(data.track).trim() : ''
          if (track && !['patent_invalidation', 'admin_litigation', 'civil_tort', 'other'].includes(track)) {
            return {
              params,
              conflict: `案件轨道「${track}」无效，只能是 patent_invalidation / admin_litigation / civil_tort / other`,
            }
          }
          if (track) data.track = track
          // 里程碑日期同样归一：filing_date 之类的字段服务端按 YYYY-MM-DD 存
          for (const key of ['filingDate', 'dueDate', 'deadline'] as const) {
            const value = data[key]
            if (value === null || value === undefined || value === '') continue
            const date = normalizeDate(value)
            if (!date) return { params, conflict: `${key}「${String(value)}」无法识别为日期，请用 YYYY-MM-DD` }
            data[key] = date.date
          }
          const fields = Object.keys(data)
          return {
            params: { ...params, id, data },
            fieldDiffs: fields.map((f) => ({ field: f, before: null, after: data[f] })),
            notes: ['只提交 data 内的字段，未提及的字段不动'],
          }
        },
        describeProposal: (params) => {
          const data = (params.data || {}) as Record<string, unknown>
          const fields = Object.keys(data)
          return {
            goal: `修改案件 #${String(params.id)} 的 ${fields.length} 个字段`,
            ruleBasis: ['案件轨道取值：patent_invalidation / admin_litigation / civil_tort / other', '日期字段统一为 YYYY-MM-DD'],
            impactSummary: fields.length > 0 ? `将更新：${fields.join('、')}` : '没有实际变更',
            reversible: true,
          }
        },
      },
      execute: async (params) => {
        // P0-2：透传提案批准后的 origin/proposalToken（随 data 进入服务端网关校验）
        return ctx.cases.update(params.id, params.data, { origin: params.origin, proposalToken: params.proposalToken })
      },
    })
  }
  
  private createDeleteCaseTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string; origin?: string; proposalToken?: string }>({
      name: 'delete_case',
      description: '删除案件',
      category: 'cases',
      policy: {
        write: true,
        level: 'L3',
        title: 'AI 删除案件二次确认',
        message: (p) => `⚠️ 危险操作：确定由 AI 删除案件 #${p.id} 吗？此操作不可逆。`,
      },
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '案件ID' },
        },
        required: ['id'],
      },
      decision: {
        access: 'write',
        // 高危删除：CASCADE 会硬删该案的任务与案卷文件登记，案件文件夹移入
        // 系统回收站，数据库内没有任何恢复入口。
        riskLevel: 'high',
        entityType: 'case',
        entityIdParam: 'id',
        standardize: async (params, decisionCtx) => {
          const missing = requireTexts(params, [['id', '案件 id']])
          if (missing) return missing
          const id = String(params.id).trim()
          // 只带 id 的卡片用户无从判断删的是哪个案子。软读取当前案件，
          // 读不到（已删除/工具被禁用）时降级成 id，不阻断。
          const current = await softRead<CaseView>(decisionCtx, 'get_case', { id })
          const name = (current?.caseName || '').trim()
          return {
            params: { id },
            notes: name ? [] : ['未能读到案件详情，卡片只显示 id'],
            fieldDiffs: [
              { field: '案件名称', before: name || id, after: '（删除）' },
              ...(current?.caseNo ? [{ field: '案号', before: current.caseNo, after: '（删除）' }] : []),
              ...(current?.clientName ? [{ field: '委托人', before: current.clientName, after: '（删除）' }] : []),
            ],
          }
        },
        validateRule: () => [
          '该案的任务与案卷文件登记会被级联硬删（FK CASCADE），不是软删除',
          '案件文件夹移入系统回收站，可从回收站找回文件，但数据库记录不回滚',
        ],
        describeProposal: (params) => ({
          goal: `删除案件 #${String(params.id)}`,
          ruleBasis: [
            '删除走 delete_case，与案件库的手动删除同一条写入口',
            '删除前会先断 links / 父子任务链 / 程序回执，避免留下孤儿行',
          ],
          impactSummary: '案件、该案的任务与案卷文件登记、提醒回执一并移除，无恢复入口',
          reversible: false,
        }),
      },
      execute: async (params) => {
        return ctx.cases.remove(params.id, { origin: params.origin, proposalToken: params.proposalToken })
      },
    })
  }
  
  private createSearchCasesTool(ctx: CasyContext): CasyTool {
    return defineTool<{ keyword: string }>({
      name: 'search_cases',
      description: '搜索案件',
      category: 'cases',
      policy: {
        write: false,
        level: 'L1',
      },
      parameters: {
        type: 'object',
        properties: {
          keyword: { type: 'string', description: '搜索关键词' },
        },
        required: ['keyword'],
      },
      execute: async (params) => {
        return ctx.cases.search(params.keyword)
      },
    })
  }
}
