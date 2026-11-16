/**
 * 知识库插件
 * 
 * 将知识库功能封装为插件
 */

import type { CasyPlugin, CasyContext, CasyTool } from '../plugin/types'
import { defineTool } from '../plugin/defineTool'
import { previewText, previewValue, requireTexts, softRead } from '../ai/decisionContracts'
import type { CreateKnowledgeInput } from '../../types/bindings'
import type { CommandMap } from '../../types/commandMap'
import type { KnowledgePatchInput } from '../../types/ipc'

type ListKnowledgeToolParams = CommandMap['list_knowledge']['params']

/**
 * 知识条目的"职能分类"——应用层约定，**不是数据库约束**。
 *
 * 唯一真相在 `src/modules/knowledge/lib/knowledgeCategories.ts`（core 不依赖
 * modules，所以这里照抄一份取值）。后端 `knowledge_items.category` 自 v23 起
 * 是自由文本（schema.rs:481），所以分类越界只提示、不阻断。
 */
const KNOWLEDGE_CATEGORIES = [
  'inspiration',
  'method',
  'reference',
  'question',
  'experience',
  'log',
  'document_summary',
] as const

/**
 * `update_knowledge` 认识的补丁字段（Rust update_knowledge 的 fields 表）。
 *
 * 表外的键会被**静默忽略**：UPDATE 照样执行、照样返回 Ok，前端显示"已保存"，
 * 而用户要改的那个字段一个字都没动。契约要把它们点出来。
 */
const KNOWLEDGE_PATCH_FIELDS = [
  'title',
  'category',
  'content',
  'tags',
  'lawName',
  'articleNo',
  'effectiveDate',
  'status',
  'linkedCaseId',
  'parentId',
] as const

/** 补丁字段 → 卡片上的中文名 */
const KNOWLEDGE_FIELD_LABELS: Record<string, string> = {
  title: '标题',
  category: '分类',
  content: '正文',
  tags: '标签',
  lawName: '法规名称',
  articleNo: '条文号',
  effectiveDate: '生效日期',
  status: '状态',
  linkedCaseId: '关联案件',
  parentId: '父级条目',
}

/** get_knowledge_detail 的 item 形状（KnowledgeItemDto，camelCase） */
interface KnowledgeItemView {
  title?: string
  category?: string
  tags?: string | null
  status?: string
  linkedCaseId?: string | null
  parentId?: string | null
  lawName?: string | null
  articleNo?: string | null
  effectiveDate?: string | null
}

export class KnowledgePlugin implements CasyPlugin {
  name = 'knowledge'
  version = '1.0.0'
  description = '知识库模块'
  
  async install(ctx: CasyContext): Promise<void> {
    // 注册工具
    ctx.registerTool(this.createListKnowledgeTool(ctx))
    ctx.registerTool(this.createSearchKnowledgeTool(ctx))
    ctx.registerTool(this.createReadDocumentTool(ctx))
    ctx.registerTool(this.createListDocumentsTool(ctx))
    ctx.registerTool(this.createCreateKnowledgeTool(ctx))
    ctx.registerTool(this.createUpdateKnowledgeTool(ctx))
    ctx.registerTool(this.createDeleteKnowledgeTool(ctx))
    ctx.registerTool(this.createCreateDraftTool(ctx))
    ctx.registerTool(this.createUpdateDraftTool(ctx))

    console.log('KnowledgePlugin installed')
  }

  async uninstall(ctx: CasyContext): Promise<void> {
    ctx.unregisterTool('list_knowledge')
    ctx.unregisterTool('search_knowledge')
    ctx.unregisterTool('read_document')
    ctx.unregisterTool('list_documents')
    ctx.unregisterTool('create_knowledge')
    ctx.unregisterTool('update_knowledge')
    ctx.unregisterTool('delete_knowledge')
    ctx.unregisterTool('create_draft')
    ctx.unregisterTool('update_draft')

    console.log('KnowledgePlugin uninstalled')
  }
  
  // ============================================================
  // 工具定义
  // ============================================================
  
  private createListKnowledgeTool(ctx: CasyContext): CasyTool {
    return defineTool<ListKnowledgeToolParams>({
      name: 'list_knowledge',
      policy: { write: false, level: 'L1' },
      description: '获取知识库列表，支持按职能分类筛选',
      category: 'knowledge',
      parameters: {
        type: 'object',
        properties: {
          filter: {
            type: 'object',
            properties: {
              category: { 
                type: 'string', 
                description: '职能分类：inspiration/method/reference/question/experience/log' 
              },
              search: { type: 'string', description: '搜索关键词' },
            },
          },
        },
      },
      execute: async (params) => {
        const result = await ctx.knowledge.list(params.filter || {})
        return result
      },
    })
  }
  
  private createSearchKnowledgeTool(ctx: CasyContext): CasyTool {
    return defineTool<{ query: string; limit?: number }>({
      name: 'search_knowledge',
      policy: { write: false, level: 'L1' },
      description: '搜索知识库（支持全文搜索和混合检索）。命中带 citation（knowledge:{id}），用 read_document 读正文。',
      category: 'knowledge',
      parameters: {
        type: 'object',
        properties: {
          query: { type: 'string', description: '搜索查询' },
          limit: { type: 'number', description: '返回数量限制，默认 10' },
        },
        required: ['query'],
      },
      execute: async (params) => {
        const limit = typeof params.limit === 'number' ? Math.max(1, Math.min(50, params.limit)) : 10
        const result = await ctx.knowledge.search(String(params.query || ''))
        if (!result.ok || !result.data) return result
        const rows = Array.isArray(result.data) ? result.data : []
        return {
          ok: true,
          data: rows.slice(0, limit).map((row: { id: string; title: string; content?: string | null; category?: string | null }) => ({
            id: row.id,
            title: row.title,
            category: row.category,
            snippet: (row.content || '').slice(0, 240),
            citation: `knowledge:${row.id}`,
            source: 'knowledge',
          })),
        }
      },
    })
  }

  private createReadDocumentTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string; offset?: number; withBacklinks?: boolean }>({
      name: 'read_document',
      policy: { write: false, level: 'L1' },
      description: '读取知识/文书正文（分页 6000 字符）与关联；可选 backlinks 一圈。有 nextOffset 时继续读取。',
      category: 'knowledge',
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '知识 ID、knowledge:ID 或 draft:ID' },
          offset: { type: 'integer', description: '字符偏移，默认 0' },
          withBacklinks: { type: 'boolean', description: '是否附反链/相关笔记摘要' },
        },
        required: ['id'],
      },
      execute: async (params) => {
        const offset = Number(params.offset) || 0
        if (offset < 0) return { ok: false, error: 'offset 不能小于 0' }
        const sourceId = String(params.id)
        if (sourceId.startsWith('draft:')) {
          const id = sourceId.slice(6)
          const result = await ctx.docs.getDraft(id)
          if (!result.ok || !result.data) return result
          const { content, ...item } = result.data
          const text = content || ''
          return { ok: true, data: { item: { ...item, content: text.slice(offset, offset + 6000) }, citation: `draft:${id}`, offset, totalCharacters: text.length, nextOffset: offset + 6000 < text.length ? offset + 6000 : null, backlinks: [] } }
        }
        const id = sourceId.replace(/^knowledge:/, '')
        const result = await ctx.knowledge.getWithBlocks(id)
        if (!result.ok || !result.data) return result
        const { content, ...item } = result.data.item as { content?: string | null; [k: string]: unknown }
        const text = content || ''
        let backlinks: Array<{ id: string; title: string }> = []
        if (params.withBacklinks) {
          const g = await ctx.knowledge.graph(200)
          if (g.ok && g.data) {
            const nodes = g.data.nodes || []
            const edges = g.data.edges || []
            const titleOf = (id: string) => {
              const n = nodes.find((x: { id: string; name?: string }) => x.id === id) as { name?: string } | undefined
              return n?.name || id
            }
            backlinks = edges
              .filter((e: { source: string; target: string }) => e.source === id || e.target === id)
              .map((e: { source: string; target: string }) => {
                const other = e.source === id ? e.target : e.source
                return { id: other, title: titleOf(other) }
              })
              .slice(0, 12)
          }
        }
        return {
          ok: true,
          data: {
            item: { ...item, content: text.slice(offset, offset + 6000) },
            citation: `knowledge:${id}`,
            offset,
            totalCharacters: text.length,
            nextOffset: offset + 6000 < text.length ? offset + 6000 : null,
            backlinks,
          },
        }
      },
    })
  }

  private createListDocumentsTool(ctx: CasyContext): CasyTool {
    return defineTool<{ query?: string; limit?: number }>({
      name: 'list_documents',
      policy: { write: false, level: 'L1' },
      description: '列出知识笔记与文书草稿目录（不含正文）。正文用 read_document / get_draft。',
      category: 'knowledge',
      parameters: {
        type: 'object',
        properties: {
          query: { type: 'string', description: '标题关键词' },
          limit: { type: 'integer', description: '默认 30' },
        },
      },
      execute: async (params) => {
        const limit = typeof params.limit === 'number' ? Math.max(1, Math.min(100, params.limit)) : 30
        const q = String(params.query || '').trim().toLowerCase()
        const [notes, drafts] = await Promise.all([
          ctx.knowledge.list({}),
          ctx.docs.listDrafts().catch(() => ({ ok: false as const, data: [] as unknown[] })),
        ])
        const noteRows = ((notes.ok && notes.data) ? notes.data : []) as Array<Record<string, unknown>>
        const items = Array.isArray(noteRows) ? noteRows : []
        const draftRows = (((drafts as { ok: boolean; data?: unknown }).ok && (drafts as { data?: unknown[] }).data) || []) as Array<Record<string, unknown>>
        const knowledge = items
          .filter((r: Record<string, unknown>) => !q || String(r.title || '').toLowerCase().includes(q))
          .slice(0, limit)
          .map((r: Record<string, unknown>) => ({ kind: 'knowledge', id: r.id, title: r.title, category: r.category, citation: `knowledge:${r.id}` }))
        const docs = draftRows
          .filter((r: Record<string, unknown>) => !q || String(r.title || r.name || '').toLowerCase().includes(q))
          .slice(0, limit)
          .map((r: Record<string, unknown>) => ({ kind: 'draft', id: r.id, title: r.title || r.name, citation: `draft:${r.id}` }))
        return { ok: true, data: { knowledge, drafts: docs, counts: { knowledge: knowledge.length, drafts: docs.length } } }
      },
    })
  }

  private createCreateKnowledgeTool(ctx: CasyContext): CasyTool {
    return defineTool<Partial<CreateKnowledgeInput>>({
      name: 'create_knowledge',
      policy: { write: true, level: 'L2' },
      decision: {
        access: 'write',
        riskLevel: 'low',
        entityType: 'knowledge',
        standardize: (params) => {
          const title = typeof params.title === 'string' ? params.title.trim() : ''
          if (!title) return { params, conflict: '缺少知识标题 title' }
          const content = typeof params.content === 'string' ? params.content.trim() : ''
          if (!content) return { params, conflict: '缺少知识内容 content' }
          // tags 是逗号分隔字符串（Rust CreateKnowledgeInput.tags: Option<String>），
          // 模型有时给数组——数组会被 serde 以 "invalid type: sequence" 整条拒掉。
          let tags: string | null = null
          if (Array.isArray(params.tags)) {
            tags = (params.tags as unknown[]).map((t) => String(t).trim()).filter(Boolean).join(',') || null
          } else if (params.tags !== undefined && params.tags !== null && String(params.tags).trim()) {
            tags = String(params.tags).trim()
          }
          const category = params.category ? String(params.category).trim() : ''
          const notes: string[] = []
          if (Array.isArray(params.tags)) notes.push('标签已归一为逗号分隔字符串')
          if (category && !(KNOWLEDGE_CATEGORIES as readonly string[]).includes(category)) {
            notes.push(`分类「${category}」不在应用层约定取值内（${KNOWLEDGE_CATEGORIES.join(' / ')}）`)
          }
          return {
            params: { ...params, title, content, tags, ...(category ? { category } : {}) },
            notes,
            fieldDiffs: [
              { field: '标题', before: null, after: previewText(title, 40) },
              { field: '分类', before: null, after: category || 'other（服务端默认）' },
              { field: '正文长度', before: null, after: `${content.length} 字` },
            ],
          }
        },
        describeProposal: (params) => ({
          goal: `创建知识条目「${String(params.title || '未命名')}」`,
          ruleBasis: ['职能分类限 inspiration/method/reference/question/experience/log', '标签为逗号分隔字符串'],
          impactSummary: '新增一条知识条目，可被检索与引用',
          reversible: true,
        }),
      },
      description: '创建知识条目',
      category: 'knowledge',
      parameters: {
        type: 'object',
        properties: {
          title: { type: 'string', description: '知识标题' },
          content: { type: 'string', description: '知识内容' },
          category: { 
            type: 'string', 
            description: '职能分类：inspiration/method/reference/question/experience/log' 
          },
          // tags 是**逗号分隔字符串**，不是数组：Rust CreateKnowledgeInput.tags 是
          // Option<String>（commands/knowledge.rs:1104），前端读取时按 ',' split
          // （KnowledgeView.vue:650）。修前这里声明成 array，AI 一旦带上 tags，
          // serde 就以 "invalid type: sequence, expected a string" 拒掉整条调用——
          // 建笔记失败，而错误串指向的是 Rust 内部类型名，用户完全看不出该改什么。
          tags: { type: 'string', description: '标签，逗号分隔（如：日报,复盘）' },
        },
        required: ['title', 'content'],
      },
      execute: async (params) => {
        const result = await ctx.knowledge.create({
          ...params,
          blockType: 'note',
          status: 'current',
          tags: params.tags ? String(params.tags) : null,
        })
        return result
      },
    })
  }
  
  private createUpdateKnowledgeTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string; data: KnowledgePatchInput }>({
      name: 'update_knowledge',
      policy: { write: true, level: 'L2' },
      description: '更新知识条目',
      category: 'knowledge',
      decision: {
        access: 'write',
        riskLevel: 'medium',
        entityType: 'knowledge',
        entityIdParam: 'id',
        standardize: async (params, decisionCtx) => {
          const missing = requireTexts(params, [
            ['id', '知识条目 id'],
          ])
          if (missing) return missing
          const id = String(params.id).trim()
          const raw = params.data
          if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
            return { params, conflict: '缺少 data（要改哪些字段）' }
          }
          const data = raw as Record<string, unknown>
          const keys = Object.keys(data)
          if (keys.length === 0) return { params, conflict: 'data 为空，没有任何要修改的字段' }

          const unknown = keys.filter((key) => !(KNOWLEDGE_PATCH_FIELDS as readonly string[]).includes(key) && key !== 'expectedContent')
          if (unknown.length === keys.length) {
            return {
              params,
              conflict: `data 里的 ${unknown.join('、')} 都不是知识条目字段，服务端会静默忽略（可改：${KNOWLEDGE_PATCH_FIELDS.join(' / ')}）`,
            }
          }

          const patch: Record<string, unknown> = {}
          const notes: string[] = []
          if (unknown.length > 0) notes.push(`${unknown.join('、')} 不是知识条目字段，将被服务端忽略`)
          if ('expectedContent' in data) {
            notes.push('expectedContent 已忽略：AI 早先读到的正文可能已过期，冲突检测交给服务端版本机制')
          }
          for (const key of keys) {
            if (!(KNOWLEDGE_PATCH_FIELDS as readonly string[]).includes(key)) continue
            const value = data[key]
            if (key === 'title' && (value === null || String(value).trim() === '')) {
              return { params, conflict: '标题不能为空' }
            }
            if (key === 'content' && (value === null || String(value).trim() === '')) {
              notes.push('正文将写成空内容，这条笔记会变成一条空白笔记')
            }
            if (key === 'category' && value !== null && value !== '' && !(KNOWLEDGE_CATEGORIES as readonly string[]).includes(String(value))) {
              notes.push(`分类「${String(value)}」不在应用层约定取值内（${KNOWLEDGE_CATEGORIES.join(' / ')}），后端不拦截但列表里会显示为未分类`)
            }
            patch[key] = typeof value === 'string' ? value.trim() : value
          }

          // 软读取当前条目：让卡片写"原标题 → 新标题"，而不是一列 null。
          const current = await softRead<{ item?: KnowledgeItemView }>(decisionCtx, 'get_knowledge_detail', { id })
          const item = current?.item
          const diffs = Object.keys(patch).map((key) => ({
            field: KNOWLEDGE_FIELD_LABELS[key] || key,
            before: item && key in item ? previewValue((item as Record<string, unknown>)[key], 40) : null,
            after: previewValue(patch[key], 40),
          }))
          if (item) {
            const unchanged = Object.keys(patch).every(
              (key) => String((item as Record<string, unknown>)[key] ?? '') === String(patch[key] ?? ''),
            )
            if (unchanged) return { params, conflict: '这些字段与当前值完全相同，没有实际变更' }
          } else {
            notes.push('未能读到条目当前内容，卡片只显示将要写入的值')
          }
          return {
            params: { id, data: patch },
            notes,
            fieldDiffs: diffs,
          }
        },
        describeProposal: (params) => {
          const data = (params.data || {}) as Record<string, unknown>
          const fields = Object.keys(data)
          return {
            goal: `修改知识条目 #${String(params.id)} 的 ${fields.length} 个字段`,
            ruleBasis: [
              '只更新 data 内的字段，未提及的字段不动',
              `可改字段：${KNOWLEDGE_PATCH_FIELDS.join(' / ')}（表外字段服务端静默忽略）`,
              '改正文会触发 Wiki 双链同步，与编辑器保存同一条路径',
            ],
            impactSummary: `将更新：${fields.map((f) => KNOWLEDGE_FIELD_LABELS[f] || f).join('、')}`,
            reversible: true,
          }
        },
      },
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '知识ID' },
          data: { type: 'object', description: '更新数据' },
        },
        required: ['id', 'data'],
      },
      execute: async (params) => {
        const result = await ctx.knowledge.update(params.id, params.data)
        return result
      },
    })
  }
  
  private createDeleteKnowledgeTool(ctx: CasyContext): CasyTool {
    return defineTool<{ id: string }>({
      name: 'delete_knowledge',
      description: '删除知识条目',
      category: 'knowledge',
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '知识ID' },
        },
        required: ['id'],
      },
      // 需要 L2 确认（策略声明，由 executeTool 统一强制执行）
      policy: {
        write: true,
        level: 'L3',
        title: '确认删除知识',
        message: (p) => `确定要删除知识条目 ${String(p.id)} 吗？`,
      },
      decision: {
        access: 'write',
        // 硬删除：行、版本历史、双链一起没了，条目自有的配图目录也被回收。
        // 与 delete_case / delete_task 同级的高危删除，确认级随之升到 L3。
        riskLevel: 'high',
        entityType: 'knowledge',
        entityIdParam: 'id',
        standardize: async (params, decisionCtx) => {
          const missing = requireTexts(params, [['id', '知识条目 id']])
          if (missing) return missing
          const id = String(params.id).trim()
          const current = await softRead<{ item?: KnowledgeItemView & { title?: string } }>(
            decisionCtx,
            'get_knowledge_detail',
            { id },
          )
          const title = current?.item?.title
          return {
            params: { id },
            notes: title ? [] : ['未能读到条目标题，卡片只显示 id'],
            fieldDiffs: [
              { field: '知识条目', before: title ? `${title}` : id, after: '（删除）' },
              ...(current?.item?.category
                ? [{ field: '分类', before: current.item.category, after: '（删除）' }]
                : []),
            ],
          }
        },
        validateRule: (params) => [
          '删除是硬删除：条目、版本历史与双链一并移除，子笔记改挂到祖父级',
          '条目自有的配图目录（knowledge-artifacts/<id>/）会被回收，图片不保留',
        ],
        describeProposal: (params) => ({
          goal: `删除知识条目 #${String(params.id)}`,
          ruleBasis: [
            '删除走 delete_knowledge，与知识库列表的删除同一条写入口',
            '资产只解除链接不删除：同一张图若还挂在任务/日程/案件文件上则保留',
          ],
          impactSummary: '条目及其版本历史、双链被永久移除，子笔记上移到祖父级，无恢复入口',
          reversible: false,
        }),
      },
      execute: async (params) => {
        const result = await ctx.knowledge.remove(params.id)
        return result
      },
    })
  }

  // ── 文书草稿写工具（K-5） ─────────────────────────────────────────────────

  /**
   * 新建文书草稿。
   *
   * 修前 workspace-plugin 只注册了 get_draft / list_drafts 两个**读**工具，
   * AI 能读文书却不能落一份新草稿——"把这份周报整理成一份复盘文书"这类请求
   * 只能退化成"我帮你写好了，你复制过去"。
   */
  private createCreateDraftTool(ctx: CasyContext): CasyTool {
    return defineTool<{ title: string; content?: string | null; caseId?: string | null }>({
      name: 'create_draft',
      description: '新建文书草稿（可关联案件）。用于把分析结论、报表、笔记落成一份可继续编辑的文书。',
      category: 'knowledge',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 创建文书草稿',
        message: (p) => `确定由 AI 创建文书草稿「${String(p.title || '未命名')}」吗？`,
      },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        entityType: 'draft',
        standardize: (params) => {
          const title = String(params.title || '').trim()
          if (!title) return { params, conflict: '缺少文书标题 title' }
          if (title.length > 200) return { params, conflict: `文书标题过长（${title.length} 字，上限 200）` }
          const content = params.content === null || params.content === undefined ? '' : String(params.content)
          const caseId = params.caseId ? String(params.caseId).trim() : ''
          return {
            params: { title, content, caseId: caseId || null },
            notes: content ? [] : ['未提供正文，将创建一份空白草稿'],
            fieldDiffs: [
              { field: '标题', before: null, after: title },
              { field: '关联案件', before: null, after: caseId || '（无）' },
              { field: '正文长度', before: null, after: `${content.length} 字` },
            ],
          }
        },
        describeProposal: (params) => ({
          goal: `新建文书草稿「${String(params.title)}」`,
          ruleBasis: ['草稿写入 drafts 表，与文书编辑器同一份数据'],
          impactSummary: '新增一份草稿，可在文书编辑器中继续编辑与导出',
          reversible: true,
        }),
      },
      parameters: {
        type: 'object',
        properties: {
          title: { type: 'string', description: '文书标题' },
          content: { type: 'string', description: '正文（可空）' },
          caseId: { type: 'string', description: '关联案件ID（可空）' },
        },
        required: ['title'],
      },
      execute: async (params) =>
        ctx.docs.createDraft({
          title: params.title,
          content: (params.content as string | null) ?? null,
          caseId: (params.caseId as string | null) ?? null,
        }),
    })
  }

  /** 更新文书草稿（标题/正文/状态/关联案件，只改提供的字段） */
  private createUpdateDraftTool(ctx: CasyContext): CasyTool {
    return defineTool<{
      id: string
      title?: string
      content?: string | null
      status?: string
      caseId?: string | null
    }>({
      name: 'update_draft',
      description: '更新文书草稿的标题、正文、状态或关联案件（只改提供的字段）。',
      category: 'knowledge',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 更新文书草稿',
        message: (p) => `确定由 AI 修改文书草稿 #${String(p.id)} 吗？`,
      },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        entityType: 'draft',
        standardize: (params) => {
          const id = String(params.id || '').trim()
          if (!id) return { params, conflict: '缺少草稿 id' }
          const patch: Record<string, unknown> = {}
          if (params.title !== undefined) {
            const title = String(params.title).trim()
            if (!title) return { params, conflict: '文书标题不能为空' }
            if (title.length > 200) return { params, conflict: `文书标题过长（${title.length} 字，上限 200）` }
            patch.title = title
          }
          if (params.content !== undefined) {
            patch.content = params.content === null ? null : String(params.content)
          }
          if (params.status !== undefined) {
            const status = String(params.status).trim()
            if (!['draft', 'final', 'archived'].includes(status)) {
              return { params, conflict: `状态「${status}」无效，只能是 draft / final / archived` }
            }
            patch.status = status
          }
          if (params.caseId !== undefined) {
            patch.caseId = params.caseId ? String(params.caseId).trim() : null
          }
          if (Object.keys(patch).length === 0) return { params, conflict: '没有提供任何要修改的字段' }
          return { params: { id, ...patch } }
        },
        describeProposal: (params) => ({
          goal: `更新文书草稿 #${String(params.id)}`,
          ruleBasis: ['草稿状态限 draft / final / archived', '只更新提供的字段'],
          impactSummary: '修改一份已有草稿的内容或元数据',
          reversible: true,
        }),
      },
      parameters: {
        type: 'object',
        properties: {
          id: { type: 'string', description: '草稿ID' },
          title: { type: 'string', description: '新标题' },
          content: { type: 'string', description: '新正文' },
          status: { type: 'string', enum: ['draft', 'final', 'archived'], description: '新状态' },
          caseId: { type: 'string', description: '关联案件ID（null 解除关联）' },
        },
        required: ['id'],
      },
      execute: async (params) =>
        ctx.docs.updateDraft(params.id, {
          title: params.title as string | undefined,
          content: (params.content as string | null) ?? undefined,
          status: params.status as string | undefined,
          caseId: (params.caseId as string | null) ?? undefined,
        }),
    })
  }
}
