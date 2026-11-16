/**
 * 收件箱插件
 * 
 * 将收件箱功能封装为插件
 */

import type { CasyPlugin, CasyContext, CasyTool, DecisionContext } from '../plugin/types'
import { defineTool } from '../plugin/defineTool'
import { previewText, requireTexts, softRead } from '../ai/decisionContracts'
import { normalizeDate } from '../ai/scheduleRules'
import { CASE_FILE_CATEGORIES } from '../ai/namingRules'
import type { IpcJsonObject } from '../../types/ipc'

/**
 * 收件箱来源类型 → 存储域。
 *
 * 与 Rust `normalize_inbox_source_type` 逐条对齐：数据库 CHECK 只认
 * file/email/sms/note/paste/imap 六个值，模型爱说的 text/clipboard/manual
 * 都会被归一。原来这条归一只发生在服务端，卡片上因此会显示一个
 * 库里根本不存在的来源；这里在提案阶段就归一，用户看到的是落库值。
 */
const INBOX_SOURCE_TYPE_ALIASES: Record<string, string> = {
  text: 'note',
  note: 'note',
  manual: 'note',
  voice: 'note',
  paste: 'paste',
  clipboard: 'paste',
  file: 'file',
  attachment: 'file',
  email: 'email',
  mail: 'email',
  sms: 'sms',
  message: 'sms',
  imap: 'imap',
}

const INBOX_STORAGE_SOURCE_TYPES = ['file', 'email', 'sms', 'note', 'paste', 'imap'] as const

/** list_inbox_items 返回的条目形状（InboxItemDto，camelCase） */
interface InboxItemView {
  id?: string
  title?: string
  contentText?: string
  status?: string
  sourceType?: string
}

/**
 * 收件箱条目的软读取。
 *
 * 两个口径（都是查过的）：
 * 1. `list_inbox_items` 不带 status 时返回全部状态，但**默认只回 100 条**。
 *    所以"没找到"只能提示，不能当冲突——那一页里没有不等于不存在。
 * 2. 读到了行，状态就是确定的：process 只认 pending、dismiss 拒绝 filed，
 *    这两个可以直接判冲突，比等服务端报错清楚得多。
 */
async function findInboxItem(
  ctx: DecisionContext,
  id: string,
): Promise<{ item: InboxItemView | null; listed: boolean }> {
  const rows = await softRead<InboxItemView[]>(ctx, 'list_inbox_items', {})
  if (!Array.isArray(rows)) return { item: null, listed: false }
  const item = rows.find((row) => String(row?.id) === id) || null
  return { item, listed: true }
}

export class InboxPlugin implements CasyPlugin {
  name = 'inbox'
  version = '1.0.0'
  description = '收件箱模块'
  
  async install(ctx: CasyContext): Promise<void> {
    ctx.registerTool(this.createListInboxItemsTool(ctx))
    ctx.registerTool(this.createAddInboxItemTool(ctx))
    ctx.registerTool(this.createProcessInboxItemTool(ctx))
    ctx.registerTool(this.createFileInboxItemTool(ctx))
    ctx.registerTool(this.createDismissInboxItemTool(ctx))
    ctx.registerTool(this.createTriageInboxItemTool(ctx))
    
    console.log('InboxPlugin installed')
  }
  
  async uninstall(ctx: CasyContext): Promise<void> {
    ctx.unregisterTool('list_inbox_items')
    ctx.unregisterTool('add_inbox_item')
    ctx.unregisterTool('process_inbox_item')
    ctx.unregisterTool('file_inbox_item')
    ctx.unregisterTool('dismiss_inbox_item')
    ctx.unregisterTool('triage_inbox_item')
    console.log('InboxPlugin uninstalled')
  }
  
  private createListInboxItemsTool(ctx: CasyContext): CasyTool {
    return defineTool<{ status?: string }>({
      name: 'list_inbox_items',
      policy: { write: false, level: 'L1' },
      description: '获取收件箱列表（待处理/已归档/已忽略）',
      category: 'inbox',
      parameters: {
        type: 'object',
        properties: {
          status: { 
            type: 'string', 
            enum: ['pending', 'processed', 'filed', 'dismissed', 'ignored', 'all'],
            description: '筛选状态' 
          },
        },
      },
      execute: async (params) => {
        const result = await ctx.inbox.list(params.status)
        return result
      },
    })
  }
  
  private createAddInboxItemTool(ctx: CasyContext): CasyTool {
    return defineTool<{ content?: string; sourceType?: string; sourcePath?: string }>({
      name: 'add_inbox_item',
      policy: { write: true, level: 'L2' },
      description: '添加收件箱条目（文本/文件/邮件）',
      category: 'inbox',
      parameters: {
        type: 'object',
        properties: {
          content: { type: 'string', description: '内容文本' },
          // 与 db/schema.rs 的 CHECK(source_type IN (...)) 和 Rust 侧
          // add_inbox_item 的归一化保持一致。之前这里写的是
          // ['text','file','email','clipboard']——那组值没有一个是真正的存储值
          // （text/clipboard 会被归一成 note/paste），却把真正的 note/sms/imap
          // 漏在外面，照着调用会得到一个对不上账的来源。
          sourceType: {
            type: 'string',
            enum: ['file', 'email', 'sms', 'note', 'paste', 'imap'],
            description: '来源类型（存储域；text/manual/voice 等别名会归一为 note）',
          },
          sourcePath: { type: 'string', description: '文件路径（file类型）' },
        },
        required: ['content'],
      },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        standardize: (params) => {
          const missing = requireTexts(params, [['content', '内容']])
          if (missing) return missing
          const content = String(params.content).trim()
          const rawType = params.sourceType ? String(params.sourceType).trim() : ''
          const sourceType = INBOX_SOURCE_TYPE_ALIASES[rawType.toLowerCase()] || 'note'
          const sourcePath = params.sourcePath ? String(params.sourcePath).trim() : ''
          const notes: string[] = []
          if (rawType && rawType !== sourceType) {
            notes.push(`来源类型「${rawType}」将按存储域记为 ${sourceType}`)
          }
          if (!rawType) notes.push('未指定来源类型，按 note 落入待处理')
          // file 类型走"安全拷贝 + SHA-256 校验"：缺路径时服务端才报
          // "请选择存在的普通文件"，那时用户已经按过确认了。
          if (sourceType === 'file' && !sourcePath) {
            return { params, conflict: 'file 类型必须提供 sourcePath（要放入收件箱的文件路径）' }
          }
          return {
            params: {
              content,
              ...(rawType ? { sourceType } : {}),
              ...(sourcePath ? { sourcePath } : {}),
            },
            notes,
            fieldDiffs: [
              { field: '来源类型', before: null, after: sourceType },
              { field: '内容', before: null, after: previewText(content, 40) },
              ...(sourcePath ? [{ field: '文件路径', before: null, after: sourcePath }] : []),
            ],
          }
        },
        validateRule: (params) => {
          const notes: string[] = []
          if (String(params.sourceType || 'note') === 'file') {
            notes.push('文件会被复制进收件箱目录并校验 sha256，源文件保持原位')
          }
          return notes
        },
        describeProposal: (params) => ({
          goal: `把${params.sourceType === 'file' ? '文件' : '一条内容'}放入收件箱待处理`,
          ruleBasis: [
            `来源类型受 CHECK 约束：${INBOX_STORAGE_SOURCE_TYPES.join(' / ')}`,
            '落入 inbox_items，状态为 pending，与手动添加同一条写入口',
          ],
          impactSummary: '收件箱新增一条待处理项，可随后分拣为任务/期限/案件等',
          reversible: true,
        }),
      },
      execute: async (params) => {
        const result = await ctx.inbox.add(
          params.sourceType || 'note',
          params.content,
          params.sourcePath
        )
        return result
      },
    })
  }

  private createProcessInboxItemTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string }>({
      name: 'process_inbox_item',
      policy: { write: true, level: 'L2' },
      description: '处理收件箱条目（AI 分类 + 案件匹配）',
      category: 'inbox',
      decision: {
        access: 'write',
        riskLevel: 'medium',
        entityType: 'inbox_item',
        entityIdParam: 'id',
        standardize: async (params, decisionCtx) => {
          const missing = requireTexts(params, [['id', '收件箱条目 id']])
          if (missing) return missing
          const id = String(params.id).trim()
          const found = await findInboxItem(decisionCtx, id)
          if (found.item && found.item.status && found.item.status !== 'pending') {
            return {
              params,
              conflict: `这条收件项当前状态是 ${found.item.status}，服务端只处理 pending 项`,
            }
          }
          const title = previewText(found.item?.title || found.item?.contentText, 40)
          return {
            params: { id },
            notes: [
              ...(title ? [`待处理内容：${title}`] : []),
              ...(found.listed ? [] : ['未能读到收件箱列表，无法确认条目状态']),
            ],
            fieldDiffs: [
              { field: '收件项', before: title || id, after: '已分类待分拣' },
              { field: '状态', before: found.item?.status || 'pending', after: 'processed' },
            ],
          }
        },
        validateRule: () => [
          '处理会跑一次 AI 分类与案件匹配（AI 未配置时只用本地规则）',
          '处理不等于归档：内容仍在收件箱，需要再走归档或分拣',
        ],
        describeProposal: (params) => ({
          goal: `处理收件箱条目 #${String(params.id)}（分类 + 案件匹配）`,
          ruleBasis: [
            '处理走 process_inbox_item，与手动「确认处理」同一条写入口',
            '只处理 pending 项；已归档/已忽略的条目服务端会拒绝',
          ],
          impactSummary: '条目写入 AI 分类、置信度与建议案件，状态变为 processed',
          reversible: true,
        }),
      },
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '条目ID' },
        },
        required: ['id'],
      },
      execute: async (params) => {
        const result = await ctx.inbox.process(params.id)
        return result
      },
    })
  }
  
  private createFileInboxItemTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string; caseId: string; category?: string }>({
      name: 'file_inbox_item',
      policy: { write: true, level: 'L2' },
      description: '归档收件箱条目到案件',
      category: 'inbox',
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '条目ID' },
          caseId: { type: 'string', description: '目标案件ID' },
          category: { type: 'string', description: '文件分类' },
        },
        required: ['id', 'caseId'],
      },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        entityType: 'inbox_item',
        entityIdParam: 'id',
        standardize: (params) => {
          const id = String(params.id || '').trim()
          const caseId = String(params.caseId || '').trim()
          if (!id) return { params, conflict: '缺少收件箱条目 id' }
          if (!caseId) return { params, conflict: '缺少 caseId（要归档到哪个案件）' }
          const category = params.category ? String(params.category).trim() : ''
          if (category && !CASE_FILE_CATEGORIES.includes(category as never)) {
            return {
              params,
              conflict: `分类「${category}」不在案件文件分类内（${CASE_FILE_CATEGORIES.join(' / ')}）`,
            }
          }
          return {
            params: { ...params, id, caseId, ...(category ? { category } : {}) },
            fieldDiffs: [
              { field: '状态', before: 'pending', after: 'filed' },
              { field: '归属案件', before: null, after: caseId },
              { field: '文件分类', before: null, after: category || 'other（服务端默认）' },
            ],
          }
        },
        describeProposal: (params) => ({
          goal: `把收件箱条目 #${String(params.id)} 归档到案件 #${String(params.caseId)}`,
          ruleBasis: [
            `归档后的文件分类受 CHECK 约束：${CASE_FILE_CATEGORIES.join(' / ')}`,
            '归档会写入 case_files，收件箱条目状态变为 filed',
          ],
          impactSummary: '案件文件列表新增一条记录，收件箱条目从待处理转为已归档',
          // 归档本身可从案件文件侧反做，但收件箱原文不再回到 pending，按不可逆呈现更稳妥
          reversible: false,
        }),
      },
      execute: async (params) => {
        const result = await ctx.inbox.file(
          params.id,
          params.caseId,
          params.category
        )
        return result
      },
    })
  }
  
  private createDismissInboxItemTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string }>({
      name: 'dismiss_inbox_item',
      policy: { write: true, level: 'L2' },
      description: '忽略收件箱条目',
      category: 'inbox',
      decision: {
        access: 'write',
        riskLevel: 'medium',
        entityType: 'inbox_item',
        entityIdParam: 'id',
        standardize: async (params, decisionCtx) => {
          const missing = requireTexts(params, [['id', '收件箱条目 id']])
          if (missing) return missing
          const id = String(params.id).trim()
          const found = await findInboxItem(decisionCtx, id)
          // 已归卷项带回执与案件关联，服务端明确拒绝按"忽略"覆盖
          if (found.item && found.item.status === 'filed') {
            return { params, conflict: '已归档（filed）的收件项不能忽略' }
          }
          const title = previewText(found.item?.title || found.item?.contentText, 40)
          return {
            params: { id },
            notes: [
              ...(title ? [`将忽略：${title}`] : []),
              ...(found.listed ? [] : ['未能读到收件箱列表，无法确认条目状态']),
            ],
            fieldDiffs: [
              { field: '收件项', before: title || id, after: '（忽略）' },
              { field: '状态', before: found.item?.status || 'pending', after: 'ignored' },
            ],
          }
        },
        validateRule: () => [
          '已归档的条目不能忽略（带回执与案件关联），服务端会拒绝',
          '忽略只改状态，条目原文仍在库里',
        ],
        describeProposal: (params) => ({
          goal: `忽略收件箱条目 #${String(params.id)}`,
          ruleBasis: ['忽略走 dismiss_inbox_item，与手动「忽略」同一条写入口'],
          impactSummary: '条目从待处理转入已忽略；界面上没有"取消忽略"，需要改状态才能回到待处理',
          reversible: false,
        }),
      },
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '条目ID' },
        },
        required: ['id'],
      },
      execute: async (params) => {
        const result = await ctx.inbox.dismiss(params.id)
        return result
      },
    })
  }

  /**
   * 收件箱分拣（K-5）：把一条收件项转成任务 / 法定期限 / 提醒 / 日程 /
   * 知识笔记 / 案件 / 项目，或并入节假日表。
   *
   * 服务端 `confirm_inbox_action` 的八种 action（inbox_actions.rs:5）本来就
   * 是现成的"分拣投递"能力，但 Cordis 里一个工具都没暴露——AI 只能看到
   * process/file/dismiss 三个粗动作，想"把这条短信变成下周五的任务"时无工具可用。
   * 这里补上，并把 intent 的必填字段在提案生成前校验掉。
   */
  private createTriageInboxItemTool(ctx: CasyContext): CasyTool {
    return defineTool<{
      id: string
      action: string
      targetCaseId?: string | null
      targetCategory?: string | null
      intent?: Record<string, unknown> | null
    }>({
      name: 'triage_inbox_item',
      description:
        '把收件箱条目分拣为具体业务记录：create_task / create_deadline / set_reminder / create_event / save_knowledge / create_case / create_project / update_holidays。会用条目原文补全缺失字段，但标题/日期这类关键字段建议在 intent 里给准。',
      category: 'inbox',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 分拣收件箱条目',
        message: (p) => `确定由 AI 把收件箱条目 #${String(p.id)} 转为${String(p.action)}吗？`,
      },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        entityType: 'inbox_item',
        standardize: (params) => {
          const id = String(params.id || '').trim()
          if (!id) return { params, conflict: '缺少收件箱条目 id' }
          const action = String(params.action || '').trim()
          const allowed = [
            'create_task',
            'create_deadline',
            'set_reminder',
            'create_event',
            'save_knowledge',
            'create_case',
            'create_project',
            'update_holidays',
          ]
          if (!allowed.includes(action)) {
            return { params, conflict: `分拣动作「${action}」无效，只能是 ${allowed.join(' / ')}` }
          }
          const intent: Record<string, unknown> =
            params.intent && typeof params.intent === 'object' && !Array.isArray(params.intent)
              ? { ...(params.intent as Record<string, unknown>) }
              : {}
          const notes: string[] = []
          const needsDate = action === 'create_deadline' || action === 'create_event' || action === 'set_reminder'
          if (needsDate) {
            const raw = intent.dueDate ?? intent.remindAt ?? intent.eventDate ?? intent.triggerDate
            if (raw !== undefined && raw !== null && String(raw).trim()) {
              const date = normalizeDate(raw)
              if (!date) {
                return { params, conflict: `${action} 的日期「${String(raw)}」无法识别，请用 YYYY-MM-DD` }
              }
              intent.dueDate = date.date
              if (action === 'create_event') intent.eventDate = date.date
            } else {
              notes.push(`${action} 未提供日期，服务端可能拒绝或按条目内容推断`)
            }
          }
          const caseId = params.targetCaseId ? String(params.targetCaseId).trim() : ''
          if (action === 'create_case' && !intent.caseName && !intent.name) {
            notes.push('create_case 未给 caseName，服务端会用条目原文当案件名')
          }
          return {
            params: {
              id,
              action,
              targetCaseId: caseId || null,
              targetCategory: params.targetCategory ? String(params.targetCategory) : null,
              intent,
            },
            notes,
            fieldDiffs: [
              { field: '分拣动作', before: '待处理', after: action },
              ...(caseId ? [{ field: '目标案件', before: null, after: caseId }] : []),
            ],
          }
        },
        describeProposal: (params) => {
          const labels: Record<string, string> = {
            create_task: '创建任务',
            create_deadline: '创建法定期限',
            set_reminder: '设置提醒',
            create_event: '创建日程',
            save_knowledge: '保存为知识笔记',
            create_case: '创建案件',
            create_project: '创建项目',
            update_holidays: '并入节假日表',
          }
          const action = String(params.action)
          return {
            goal: `把收件箱条目 #${String(params.id)} 分拣为：${labels[action] || action}`,
            ruleBasis: [
              '分拣走 confirm_inbox_action，与手动"确认处理"同一条写入口',
              '回执与业务记录在同一事务提交，重复确认不会产生第二份',
            ],
            impactSummary: '收件箱条目状态变为 filed，并生成对应业务记录',
            reversible: false,
          }
        },
      },
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '收件箱条目ID' },
          action: {
            type: 'string',
            enum: [
              'create_task',
              'create_deadline',
              'set_reminder',
              'create_event',
              'save_knowledge',
              'create_case',
              'create_project',
              'update_holidays',
            ],
            description: '分拣动作',
          },
          targetCaseId: { type: 'string', description: '目标案件ID（可空）' },
          targetCategory: { type: 'string', description: '目标分类（可空）' },
          intent: {
            type: 'object',
            description:
              '结构化意图：taskName/description/dueDate/startDate/taskType（任务）；deadlineName/legalBasis/triggerDate（期限）；title/eventDate/startTime/location（日程）；title/category（知识）；caseName/clientName/track（案件）；name/description（项目）',
          },
        },
        required: ['id', 'action'],
      },
      execute: async (params) =>
        ctx.inbox.confirmAction({
          inboxItemId: params.id,
          action: params.action,
          targetCaseId: (params.targetCaseId as string | null) ?? null,
          targetCategory: (params.targetCategory as string | null) ?? null,
          intent: (params.intent as IpcJsonObject | null) ?? null,
        }),
    })
  }
}
