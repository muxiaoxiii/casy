/**
 * 报表插件（日报 / 周报）—— K-5 接入 Cordis 标准化提案体系
 *
 * 设计依据：设计哲学 §11.3「对内结构化数据 → 对外可读叙事」。
 *
 * 三个读取工具全部**不依赖 AI**：`generate_daily_brief` /
 * `generate_weekly_summary` 是纯 SQL 统计 + 规则拼接 Markdown
 * （src-tauri/src/ai/reports.rs 模块头明确"统计永远本地 SQL 计算，不经过 AI 路径"），
 * noop 模式下 narrative layer 直接 return Ok(false)，规则版照样出得来。
 * 因此"没有 AI 也能看到有温度的日报/周报"这条是后端既有保证，前端只需要把它
 * 呈现出来，本插件负责让 AI 也能读到同一份事实。
 *
 * 写工具只有一个：把报表沉淀成知识库笔记。AI 想"把这份周报存成笔记"时走提案，
 * 不静默写库。
 */

import type { CasyPlugin, CasyContext, CasyTool } from '../plugin/types'
import { defineTool } from '../plugin/defineTool'

type ReportKind = 'daily' | 'weekly'

export class ReportsPlugin implements CasyPlugin {
  name = 'reports'
  version = '1.0.0'
  description = '日报 / 周报模块'

  async install(ctx: CasyContext): Promise<void> {
    ctx.registerTool(this.createDailyReportTool(ctx))
    ctx.registerTool(this.createWeeklyReportTool(ctx))
    ctx.registerTool(this.createListReportsTool(ctx))
    ctx.registerTool(this.createSaveReportAsKnowledgeTool(ctx))
    console.log('ReportsPlugin installed')
  }

  async uninstall(ctx: CasyContext): Promise<void> {
    for (const name of [
      'generate_daily_report',
      'generate_weekly_report',
      'list_reports',
      'save_report_as_knowledge',
    ]) {
      ctx.unregisterTool(name)
    }
    console.log('ReportsPlugin uninstalled')
  }

  /** 日报：跨模块聚合当天/昨天的结构化事实（纯本地统计，无 AI 也能出） */
  private createDailyReportTool(ctx: CasyContext): CasyTool {
    return defineTool<{}>({
      name: 'generate_daily_report',
      policy: { write: false, level: 'L1' },
      description:
        '生成今日日报：昨日完成情况、今日硬性日程与到期任务、等待预警、跨模块成果统计（知识沉淀/文书产出/收件箱清理）。纯本地统计，不经过 AI。',
      category: 'reports',
      parameters: { type: 'object', properties: {} },
      execute: async () => {
        const result = await ctx.calendar.generateDailyBrief()
        if (!result.ok || !result.data) return result
        const brief = result.data as Record<string, unknown>
        return { ok: true, data: brief }
      },
    })
  }

  /** 周报：本周完成、案件状态变迁、时间分布、下周开庭与期限 */
  private createWeeklyReportTool(ctx: CasyContext): CasyTool {
    return defineTool<{}>({
      name: 'generate_weekly_report',
      policy: { write: false, level: 'L1' },
      description:
        '生成本周周报：完成任务数、逾期情况、案件状态变迁、时间分布、下周开庭与法定期限、跨模块成果统计。纯本地统计，不经过 AI。',
      category: 'reports',
      parameters: { type: 'object', properties: {} },
      execute: async () => {
        const result = await ctx.calendar.generateWeeklySummary()
        if (!result.ok || !result.data) return result
        return { ok: true, data: result.data as Record<string, unknown> }
      },
    })
  }

  /** 历史报表列表 */
  private createListReportsTool(ctx: CasyContext): CasyTool {
    return defineTool<{ kind?: ReportKind; limit?: number }>({
      name: 'list_reports',
      policy: { write: false, level: 'L1' },
      description: '列出已生成的日报/周报历史（含叙事层来源：规则版或 AI 版）。',
      category: 'reports',
      parameters: {
        type: 'object',
        properties: {
          kind: { type: 'string', enum: ['daily', 'weekly'], description: '报表类型' },
          limit: { type: 'number', description: '返回条数上限' },
        },
      },
      execute: async (params) => {
        const result = await ctx.ai.listSummaries(
          params.kind || 'daily',
          typeof params.limit === 'number' ? params.limit : null,
        )
        if (!result.ok || !result.data) return result
        return {
          ok: true,
          data: (result.data as Array<Record<string, unknown>>).map((row) => ({
            id: row.id,
            title: row.title,
            kind: row.summaryType,
            periodStart: row.periodStart,
            periodEnd: row.periodEnd,
            narrativeSource: row.narrativeSource,
            createdAt: row.createdAt,
          })),
        }
      },
    })
  }

  /**
   * 把日报/周报沉淀为知识库笔记。
   *
   * 这是"AI 思考之后给出标准化后续决策"的典型：读一份报表 → 提议归档成笔记。
   * 走提案而非直接写，用户可以在卡片上改标题/分类后再确认。
   */
  private createSaveReportAsKnowledgeTool(ctx: CasyContext): CasyTool {
    return defineTool<{
      reportKind: ReportKind
      title?: string
      content?: string
      category?: string
      /** 逗号分隔字符串（Rust CreateKnowledgeInput.tags 是 Option<String>） */
      tags?: string
    }>({
      name: 'save_report_as_knowledge',
      description:
        '把日报/周报沉淀为知识库笔记。content 为必填的报表正文（Markdown）；建议先用 generate_daily_report / generate_weekly_report 取得正文。',
      category: 'reports',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 保存报表为知识笔记',
        message: (p) => `确定由 AI 把${p.reportKind === 'weekly' ? '周报' : '日报'}保存为知识库笔记吗？`,
      },
      decision: {
        access: 'write',
        riskLevel: 'low',
        entityType: 'knowledge',
        standardize: (params) => {
          const kind = params.reportKind === 'weekly' ? 'weekly' : 'daily'
          const content = String(params.content || '').trim()
          if (content.length < 20) {
            return { params, conflict: '报表正文过短（至少 20 字），请先调用 generate_daily_report / generate_weekly_report 取得正文' }
          }
          if (content.length > 200000) {
            return { params, conflict: `报表正文过长（${content.length} 字，上限 200000）` }
          }
          const category = String(params.category || '').trim()
          if (category && !['inspiration', 'method', 'reference', 'question', 'experience', 'log'].includes(category)) {
            return {
              params,
              conflict: '分类必须是 inspiration / method / reference / question / experience / log 之一',
            }
          }
          const fallbackTitle = kind === 'weekly' ? '周报' : '日报'
          const title = String(params.title || '').trim() || `${fallbackTitle} ${new Date().toISOString().slice(0, 10)}`
          const tags = String(params.tags || '').trim() || (kind === 'weekly' ? '周报' : '日报')
          return {
            params: { title, content, category: category || 'log', tags },
            notes: ['未指定标题时按「日报/周报 + 日期」命名', '未指定分类时归入 log'],
            fieldDiffs: [
              { field: '标题', before: null, after: title },
              { field: '分类', before: null, after: category || 'log' },
              { field: '正文长度', before: null, after: `${content.length} 字` },
            ],
          }
        },
        describeProposal: (params) => ({
          goal: `把${params.reportKind === 'weekly' ? '周报' : '日报'}沉淀为知识库笔记「${String(params.title)}」`,
          ruleBasis: ['知识库分类受职能枚举约束：inspiration/method/reference/question/experience/log'],
          impactSummary: '新增一条知识条目，可在知识库检索与引用',
          reversible: true,
        }),
      },
      parameters: {
        type: 'object',
        properties: {
          reportKind: { type: 'string', enum: ['daily', 'weekly'], description: '报表类型' },
          title: { type: 'string', description: '笔记标题（可空，按日期自动命名）' },
          content: { type: 'string', description: '报表正文 Markdown' },
          category: { type: 'string', description: '职能分类（默认 log）' },
          tags: { type: 'string', description: '标签，逗号分隔（默认 日报/周报）' },
        },
        required: ['reportKind', 'content'],
      },
      execute: async (params) =>
        ctx.knowledge.create({
          title: params.title as string,
          content: params.content as string,
          category: params.category as string,
          blockType: 'note',
          status: 'current',
          tags: params.tags as string,
        }),
    })
  }
}
