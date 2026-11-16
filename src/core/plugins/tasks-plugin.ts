/**
 * 任务管理插件
 * 
 * 将任务管理功能封装为插件，声明严格的 V5 权限策略 (A0-A3)
 */

import type { CasyPlugin, CasyContext, CasyTool } from '../plugin/types'
import { defineTool } from '../plugin/defineTool'
import { requireTexts } from '../ai/decisionContracts'
import type { CreateTaskPayload, UpdateTaskPayload } from '../../types/ipc'
import type { CommandMap } from '../../types/commandMap'
import { normalizeDate } from '../ai/scheduleRules'

type ListTasksToolParams = CommandMap['list_tasks']['params']

/** 建任务卡片上的字段中文名（与服务端列名一一对应） */
const LABELS: Record<string, string> = {
  startDate: '开始日期',
  dueDate: '截止日期',
  deadline: '法定期限',
  followUpDate: '跟进日期',
}

export class TasksPlugin implements CasyPlugin {
  name = 'tasks'
  version = '1.0.0'
  description = '任务管理模块'
  
  async install(ctx: CasyContext): Promise<void> {
    ctx.registerTool(this.createListTasksTool(ctx))
    ctx.registerTool(this.createCreateTaskTool(ctx))
    ctx.registerTool(this.createToggleTaskTool(ctx))
    ctx.registerTool(this.createUpdateTaskTool(ctx))
    ctx.registerTool(this.createDeleteTaskTool(ctx))
    ctx.registerTool(this.createSnoozeTaskTool(ctx))
  }
  
  async uninstall(ctx: CasyContext): Promise<void> {
    ctx.unregisterTool('list_tasks')
    ctx.unregisterTool('create_task')
    ctx.unregisterTool('toggle_task')
    ctx.unregisterTool('update_task')
    ctx.unregisterTool('delete_task')
    ctx.unregisterTool('snooze_task')
  }
  
  // ============================================================
  // 工具定义
  // ============================================================
  
  private createListTasksTool(ctx: CasyContext): CasyTool {
    return defineTool<ListTasksToolParams>({
      name: 'list_tasks',
      description: '获取任务列表，支持按案件、类型、状态筛选',
      category: 'tasks',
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
              caseId: { type: 'string', description: '案件ID' },
              completed: { type: 'boolean', description: '是否完成' },
              taskType: { type: 'string', description: '任务类型' },
              startBucket: { type: 'string', description: '时间桶' },
              areaId: { type: 'string', description: '领域ID' },
            },
          },
        },
      },
      execute: async (params) => {
        return ctx.tasks.list(params.filter || {})
      },
    })
  }
  
  private createCreateTaskTool(ctx: CasyContext): CasyTool {
    return defineTool<CreateTaskPayload>({
      name: 'create_task',
      description: '创建新任务',
      category: 'tasks',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 创建任务确认',
        message: (p) => `确定由 AI 创建任务「${p.taskName || '未命名任务'}」吗？`,
      },
      decision: {
        access: 'write',
        riskLevel: 'low',
        entityType: 'task',
        standardize: (params) => {
          const taskName = String(params.taskName || '').trim()
          if (!taskName) return { params, conflict: '缺少任务名称 taskName' }
          const normalized: Record<string, unknown> = { ...params, taskName }
          const diffs: Array<{ field: string; before: unknown; after: unknown }> = [
            { field: '任务名称', before: null, after: taskName },
          ]
          // 日期归一：模型很爱给"下周五""11/20"，而 Rust 侧 parse_from_str
          // 只认 YYYY-MM-DD。这里就地收口，认不出的报冲突让模型重新问用户，
          // 而不是编一个日期落库。
          for (const key of ['startDate', 'dueDate', 'deadline', 'followUpDate'] as const) {
            const raw = params[key]
            if (raw === null || raw === undefined || raw === '') continue
            const date = normalizeDate(raw)
            if (!date) {
              return { params, conflict: `${key}「${String(raw)}」无法识别为日期，请用 YYYY-MM-DD` }
            }
            normalized[key] = date.date
            diffs.push({ field: LABELS[key], before: null, after: date.date })
          }
          const priority = String(params.priority || '').trim()
          if (priority && !['urgent_important', 'urgent', 'important', 'normal'].includes(priority)) {
            return { params, conflict: `优先级「${priority}」无效，只能是 urgent_important / urgent / important / normal` }
          }
          const taskType = String(params.taskType || '').trim()
          if (taskType && !['action', 'waiting', 'delegated', 'someday'].includes(taskType)) {
            return { params, conflict: `任务类型「${taskType}」无效，只能是 action / waiting / delegated / someday` }
          }
          return { params: normalized, fieldDiffs: diffs }
        },
        validateRule: (params) => {
          const warnings: string[] = []
          const due = params.dueDate ? String(params.dueDate) : ''
          const start = params.startDate ? String(params.startDate) : ''
          if (due && start && due < start) warnings.push('截止日期早于开始日期，请确认是否写反')
          if (String(params.taskType || '') === 'waiting' && !params.waitingFor) {
            warnings.push('等待类任务建议填写 waitingFor（在等谁/等什么）')
          }
          return warnings
        },
        describeProposal: (params) => ({
          goal: `新建任务「${String(params.taskName)}」`,
          ruleBasis: [
            '日期统一归一为 YYYY-MM-DD（服务端只认这一种）',
            '优先级取值：urgent_important / urgent / important / normal',
            '任务类型取值：action / waiting / delegated / someday',
          ],
          impactSummary: '新增一条任务，可在任务看板与首页今日焦点中看到',
          reversible: true,
        }),
      },
      parameters: {
        type: 'object',
        properties: {
          taskName: { type: 'string', description: '任务名称' },
          caseId: { type: 'string', description: '关联案件ID' },
          taskType: { type: 'string', description: '任务类型：action/waiting/delegated/someday' },
          startDate: { type: 'string', description: '开始日期' },
          dueDate: { type: 'string', description: '截止日期' },
          priority: { type: 'string', description: '优先级' },
          context: { type: 'string', description: '上下文标签' },
        },
        required: ['taskName'],
      },
      execute: async (params) => {
        return ctx.tasks.create(params)
      },
    })
  }
  
  private createToggleTaskTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string; origin?: string; proposalToken?: string }>({
      name: 'toggle_task',
      description: '切换任务完成状态',
      category: 'tasks',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 变更任务状态确认',
        message: (p) => `确定由 AI 切换任务 #${p.id} 的完成状态吗？`,
      },
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '任务ID' },
        },
        required: ['id'],
      },
      decision: {
        access: 'write',
        riskLevel: 'low',
        entityType: 'task',
        entityIdParam: 'id',
        standardize: (params) => {
          const id = String(params.id || '').trim()
          if (!id) return { params, conflict: '缺少任务 id' }
          return { params: { ...params, id } }
        },
        describeProposal: (params) => ({
          goal: `切换任务 #${String(params.id)} 的完成状态`,
          ruleBasis: ['完成状态切换会写入 task_events 行为事件，早报/周报的完成统计以它为准'],
          impactSummary: '任务的完成标记取反，并记录一条 completed 事件',
          reversible: true,
        }),
      },
      execute: async (params) => {
        // P0-2：提案批准后的重放会注入 origin/proposalToken，透传给服务端网关消费 token
        return ctx.tasks.toggle(params.id, null, { origin: params.origin, proposalToken: params.proposalToken })
      },
    })
  }

  private createUpdateTaskTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string; data: Omit<UpdateTaskPayload, 'id'> }>({
      name: 'update_task',
      description: '更新任务信息',
      category: 'tasks',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 更新任务确认',
        message: (p) => `确定由 AI 修改任务 #${p.id} 的字段吗？`,
      },
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '任务ID' },
          data: { type: 'object', description: '更新数据' },
        },
        required: ['id', 'data'],
      },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        entityType: 'task',
        entityIdParam: 'id',
        standardize: (params) => {
          const id = String(params.id || '').trim()
          if (!id) return { params, conflict: '缺少任务 id' }
          const raw = params.data && typeof params.data === 'object' ? (params.data as Record<string, unknown>) : null
          if (!raw) return { params, conflict: '缺少 data（要改哪些字段）' }
          const data: Record<string, unknown> = { ...raw }
          const diffs: Array<{ field: string; before: unknown; after: unknown }> = []
          // 日期就地归一：模型常给"下周五""11/20"，Rust 侧 parse_from_str 只认
          // YYYY-MM-DD。认不出就报冲突，让模型重新问用户，不编日期。
          for (const key of ['startDate', 'dueDate', 'deadline', 'followUpDate'] as const) {
            const value = data[key]
            if (value === null || value === undefined || value === '') continue
            const date = normalizeDate(value)
            if (!date) return { params, conflict: `${key}「${String(value)}」无法识别为日期，请用 YYYY-MM-DD` }
            data[key] = date.date
            diffs.push({ field: LABELS[key], before: null, after: date.date })
          }
          const priority = data.priority ? String(data.priority).trim() : ''
          if (priority && !['urgent_important', 'urgent', 'important', 'normal'].includes(priority)) {
            return { params, conflict: `优先级「${priority}」无效，只能是 urgent_important / urgent / important / normal` }
          }
          return {
            params: { ...params, id, data },
            notes: diffs.length > 0 ? ['日期已归一为 YYYY-MM-DD'] : [],
            fieldDiffs: diffs,
          }
        },
        describeProposal: (params) => {
          const data = (params.data || {}) as Record<string, unknown>
          const fields = Object.keys(data)
          return {
            goal: `修改任务 #${String(params.id)} 的 ${fields.length} 个字段`,
            ruleBasis: ['日期统一归一为 YYYY-MM-DD（服务端只认这一种）', '只提交 data 内的字段，未提及的字段不动'],
            impactSummary: fields.length > 0 ? `将更新：${fields.join('、')}` : '没有实际变更',
            reversible: true,
          }
        },
      },
      execute: async (params) => {
        return ctx.tasks.update({
          ...params.data,
          id: params.id,
        })
      },
    })
  }
  
  private createDeleteTaskTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string; origin?: string; proposalToken?: string }>({
      name: 'delete_task',
      description: '删除任务',
      category: 'tasks',
      policy: {
        write: true,
        level: 'L3',
        title: 'AI 删除任务二次确认',
        message: (p) => `⚠️ 危险操作：确定由 AI 删除任务 #${p.id} 吗？此操作不可逆。`,
      },
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '任务ID' },
        },
        required: ['id'],
      },
      decision: {
        access: 'write',
        // 高危删除：v24 起是软删除（行保留、不级联），但界面上没有恢复入口，
        // 用户视角就是"没了"。确认级沿用既有的 L3。
        riskLevel: 'high',
        entityType: 'task',
        entityIdParam: 'id',
        standardize: (params) => {
          const missing = requireTexts(params, [['id', '任务 id']])
          if (missing) return missing
          // 没有单条任务的只读工具（list_tasks 只能按案件/类型筛），
          // 所以这里不做软读取：宁可少一行预览，也不为了好看去翻全表。
          return {
            params: { id: String(params.id).trim() },
            fieldDiffs: [{ field: '任务', before: String(params.id).trim(), after: '（删除）' }],
          }
        },
        validateRule: () => [
          '软删除：行仍在库中（deleted_at），但所有列表与统计都不再包含它',
          '关联的提醒、日程与资产链接会被清理，资产本身不删除',
        ],
        describeProposal: (params) => ({
          goal: `删除任务 #${String(params.id)}`,
          ruleBasis: [
            '删除走 delete_task，与任务看板的手动删除同一条写入口',
            '重复删除是幂等的：已软删的任务再删一次不报错',
          ],
          impactSummary: '任务从所有列表与统计中消失；界面上没有恢复入口',
          reversible: false,
        }),
      },
      execute: async (params) => {
        return ctx.tasks.remove(params.id, { origin: params.origin, proposalToken: params.proposalToken })
      },
    })
  }

  /**
   * 推迟/排期任务（K-5）。
   *
   * 对应"把未完成事项延后/排期到明天"这类决策。option 取值与服务端
   * snooze_task 一致（tonight/tomorrow/weekend/next_week/custom），
   * custom 必须给 newDueDate——由 standardize 挡在提案生成之前，
   * 否则要等落库才看到一句"请选择计划日期"。
   */
  private createSnoozeTaskTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string; option: string; newDueDate?: string | null }>({
      name: 'snooze_task',
      description:
        '推迟或重新排期任务：tonight=今晚 / tomorrow=明天 / weekend=周末 / next_week=下周 / custom=指定日期（需给 newDueDate）。',
      category: 'tasks',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 改期任务',
        message: (p) => `确定由 AI 把任务 #${String(p.id)} 改期吗？`,
      },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        entityType: 'task',
        standardize: (params) => {
          const id = String(params.id || '').trim()
          if (!id) return { params, conflict: '缺少任务 id' }
          const option = String(params.option || '').trim()
          const allowed = ['tonight', 'tomorrow', 'weekend', 'next_week', 'custom']
          if (!allowed.includes(option)) {
            return { params, conflict: `计划选项「${option}」无效，只能是 ${allowed.join(' / ')}` }
          }
          if (option === 'custom') {
            const raw = params.newDueDate === null || params.newDueDate === undefined ? '' : String(params.newDueDate).trim()
            if (!raw) return { params, conflict: 'custom 选项必须提供 newDueDate（YYYY-MM-DD）' }
            const date = normalizeDate(raw)
            if (!date) return { params, conflict: `日期「${raw}」无法识别，请用 YYYY-MM-DD` }
            return {
              params: { id, option, newDueDate: date.date },
              fieldDiffs: [{ field: '计划日期', before: null, after: date.date }],
            }
          }
          const label: Record<string, string> = {
            tonight: '今晚',
            tomorrow: '明天',
            weekend: '周末',
            next_week: '下周',
          }
          return {
            params: { id, option, newDueDate: null },
            notes: [`服务端会按「${label[option]}」计算具体日期`],
            fieldDiffs: [{ field: '计划日期', before: null, after: label[option] }],
          }
        },
        describeProposal: (params) => {
          const label: Record<string, string> = {
            tonight: '今晚',
            tomorrow: '明天',
            weekend: '周末',
            next_week: '下周',
            custom: String(params.newDueDate || '指定日期'),
          }
          const target = label[String(params.option)] || String(params.option)
          return {
            goal: `把任务 #${String(params.id)} 改期到${target}`,
            ruleBasis: ['改期走 snooze_task：只改 start_date/start_bucket，不动法定期限'],
            impactSummary: '任务从当前计划日移到新的计划日，并写入 snoozed 行为事件',
            reversible: true,
          }
        },
      },
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '任务ID' },
          option: {
            type: 'string',
            enum: ['tonight', 'tomorrow', 'weekend', 'next_week', 'custom'],
            description: '计划选项',
          },
          newDueDate: { type: 'string', description: 'option=custom 时的目标日期 YYYY-MM-DD' },
        },
        required: ['id', 'option'],
      },
      execute: async (params) =>
        ctx.tasks.snooze(params.id, params.option, (params.newDueDate as string | null) ?? null),
    })
  }
}
