/**
 * Copilot 写作辅助 composable
 *
 * 提供知识检索、AI 写作生成、建议插入等功能。
 * 与 TipTap 编辑器配合使用。
 */

import { ref, shallowRef } from 'vue'
import { tauriCallSafe } from '../../../core/tauriBridge'
import { mdToSafeHtml } from '../../../shared/markdown/mdBridge'

/**
 * Copilot composable
 * @param {import('vue').Ref} editorRef - TipTap editor ref
 * @param {Object} options - 配置选项
 * @param {string} [options.style] - 当前文书风格
 * @param {string} [options.caseId] - 关联案件 ID
 */
export function useCopilot(editorRef, options = {}) {
  // 检索状态
  const searchQuery = ref('')
  const searchResults = ref({
    paragraphs: [],  // 相关段落
    laws: [],        // 相关法条
    cases: [],       // 相关判例
  })
  const searching = ref(false)
  // 检索失败原因。原来没有这个字段：IPC 失败时 results 被清空，
  // 侧栏三个区块一律渲染"未找到相关段落/法条/判例"——把故障说成事实。
  const searchError = ref('')

  // AI 生成状态
  const generating = ref(false)
  // AI 生成失败原因：generateWriting 失败时原来直接 return null，
  // 对话框静默地什么也不发生，用户以为按钮坏了。
  const generateError = ref('')
  const aiDialogVisible = ref(false)
  const aiIntent = ref('')

  // 展开的知识条目
  const expandedItemId = ref(null)

  // 搜索防抖计时器
  let searchTimer = null
  // 检索请求序号：光标在编辑器里连续移动会连发多次检索，
  // 慢响应不许覆盖新响应（与 useDocsyBridge / WikiLinkSuggestion 同款守卫）。
  let searchSeq = 0

  /**
   * 根据查询文本检索知识库
   * 使用混合检索（FTS5 + 语义向量）
   * @param {string} query - 搜索查询
   * @param {number} [limit=15] - 返回条数
   */
  async function searchKnowledge(query, limit = 15) {
    const trimmed = (query || '').trim()
    if (trimmed.length < 2) {
      searchSeq += 1 // 作废在飞的那一次，别让它回头覆盖空态
      searchResults.value = { paragraphs: [], laws: [], cases: [] }
      searchError.value = ''
      return
    }

    const seq = ++searchSeq
    searching.value = true
    const result = await tauriCallSafe('hybrid_search_knowledge', {
      query: trimmed,
      limit,
    })

    if (seq !== searchSeq) return

    if (result.ok && result.data) {
      // 按 category 分组
      const paragraphs = []
      const laws = []
      const cases = []

      for (const item of result.data) {
        const entry = {
          id: item.id,
          title: item.title,
          content: item.content,
          category: item.category,
          tags: item.tags,
          lawName: item.lawName || item.law_name,
          articleNo: item.articleNo || item.article_no,
          score: item.score,
          source: item.source,
          expanded: false,
        }

        // 分类到不同区域（基于职能分类）
        if (item.category === 'reference') {
          // 参考类：法条、案例、文献
          if (item.lawName || item.articleNo) {
            laws.push(entry)
          } else {
            cases.push(entry)
          }
        } else {
          // 灵感、方法、问题、经验、日志
          paragraphs.push(entry)
        }
      }

      searchResults.value = { paragraphs, laws, cases }
      searchError.value = ''
    } else {
      searchResults.value = { paragraphs: [], laws: [], cases: [] }
      // 失败要留痕，侧栏才知道该说"没查到"还是"没查成"
      searchError.value = result.error || '知识库检索失败'
    }

    searching.value = false
  }

  /**
   * 防抖搜索（300ms）
   * @param {string} query
   */
  function debouncedSearch(query) {
    if (searchTimer) clearTimeout(searchTimer)
    searchTimer = setTimeout(() => searchKnowledge(query), 300)
  }

  /**
   * 根据编辑器内容自动检索相关上下文
   * 提取当前段落和选中文本作为查询
   * @param {string} editorContent - 编辑器全文内容
   */
  async function searchContext(editorContent) {
    if (!editorContent) return

    const editor = editorRef.value
    if (!editor) return

    // 获取当前光标所在段落的文本
    const { state } = editor
    const { from } = state.selection

    // 获取当前段落
    const resolvedPos = state.doc.resolve(from)
    const paragraphNode = resolvedPos.parent
    const paragraphText = paragraphNode.textContent || ''

    // 取段落前 100 字符作为检索查询
    const query = paragraphText.trim().substring(0, 100)
    if (query.length >= 4) {
      // 要把查询词写回 searchQuery：侧栏三个区块的空态文案读的是它，
      // 不写回去的话，光标检索明明已经跑完，区块里仍显示
      // "输入关键词或在编辑器中移动光标自动检索"——用户会以为没触发。
      // 另外这也会让 ElInput 的清除按钮从不可见变成可见。
      searchQuery.value = query
      await searchKnowledge(query, 10)
    }
  }

  /**
   * 根据职能分类名称获取中文标签
   */
  function getCategoryLabel(category) {
    const labels = {
      inspiration: '灵感',
      method: '方法',
      reference: '参考',
      question: '问题',
      experience: '经验',
      log: '日志',
      // 兼容旧分类
      common_paragraph: '参考',
      law_reference: '参考',
      legal_provision: '参考',
      case_note: '参考',
      complaint: '方法',
      defense_brief: '方法',
      legal_opinion: '方法',
      lawyer_letter: '方法',
      reply_brief: '方法',
      other: '参考',
    }
    return labels[category] || category
  }

  /**
   * 获取职能标签对应的 emoji
   */
  function getCategoryIcon(category) {
    const icons = {
      inspiration: '💡',
      method: '📐',
      reference: '📖',
      question: '❓',
      experience: '⭐',
      log: '📝',
      // 兼容旧分类
      common_paragraph: '📖',
      law_reference: '📖',
      legal_provision: '📖',
      case_note: '📖',
      complaint: '📐',
      defense_brief: '📐',
      legal_opinion: '📐',
      lawyer_letter: '📐',
      reply_brief: '📐',
      other: '📖',
    }
    return icons[category] || '📝'
  }

  /**
   * 将知识条目内容插入编辑器光标位置
   * @param {Object} item - 知识条目
   */
  function insertToEditor(item) {
    const editor = editorRef.value
    if (!editor || !item?.content) return

    // 知识正文是跨信任边界数据（导入 Markdown / OCR 卷宗 / 飞书同步 /
    // AI 生成），`insertContent(字符串)` 在 TipTap 里是 **HTML 解析**
    // （@tiptap/core createNodeFromContent 对 string 调 DOMParser.parseSlice），
    // 于是一条含 `<img src=x onerror=...>` 的知识会被插成真的节点。
    // 这里与 BlockReference / 知识笔记本同源处置：先走 mdToSafeHtml 消毒。
    const html = mdToSafeHtml(item.content)
    if (!html) return
    editor.chain().focus().insertContent(html).run()
  }

  /**
   * 插入引用脚注（来源 + 案号）
   * @param {Object} item - 知识条目
   */
  /**
   * 插入块引用（设计哲学 §9.3）
   * 
   * 如果知识条目有 id，使用 TipTap 块引用扩展插入可交互的引用节点；
   * 否则回退到文本引用。
   */
  function insertCitation(item) {
    const editor = editorRef.value
    if (!editor) return

    // 如果有知识条目 ID，使用块引用节点
    if (item.id) {
      editor.chain().focus().insertBlockReference(item.id, null).run()
      return
    }

    // 回退到文本引用（法条等）
    let citation = ''
    if (item.lawName && item.articleNo) {
      citation = `《${item.lawName}》${item.articleNo}`
    } else if (item.title) {
      citation = item.title
    }

    const source = item.tags ? `（来源：${item.tags}）` : ''
    const footnote = `\n【引用】${citation}${source}`

    // 同上：文本引用也是文书内容，不能走 HTML 解析
    editor
      .chain()
      .focus()
      .insertContent({ type: 'text', text: footnote })
      .run()
  }

  /**
   * 复制知识条目内容到剪贴板
   * @param {Object} item
   * @returns {Promise<boolean>} 是否复制成功——调用方据此决定提示"已复制"还是"复制失败"
   */
  async function copyContent(item) {
    if (!item?.content) return false
    try {
      await navigator.clipboard.writeText(item.content)
      return true
    } catch {
      // fallback
      const textarea = document.createElement('textarea')
      textarea.value = item.content
      textarea.style.position = 'fixed'
      textarea.style.opacity = '0'
      document.body.appendChild(textarea)
      textarea.select()
      let ok = false
      try {
        ok = document.execCommand('copy')
      } catch {
        ok = false
      }
      document.body.removeChild(textarea)
      // 两条路都失败时必须返回 false。原来无条件 return true，
      // 调用方于是永远弹"已复制到剪贴板"——用户在非安全上下文
      // （http、或权限被拒）里被告知复制成功，剪贴板里却是上一次的内容。
      return ok
    }
  }

  /**
   * 切换知识条目展开/折叠
   * @param {string} itemId
   */
  function toggleExpand(itemId) {
    expandedItemId.value = expandedItemId.value === itemId ? null : itemId
  }

  /**
   * 调用 AI 生成写作建议
   * @param {string} intent - 写作意图
   * @param {string} [context] - 当前编辑器上下文
   * @param {string} [style] - 文书风格
   * @returns {Promise<string|null>} 生成的文本
   */
  async function generateWriting(intent, context, style) {
    if (!intent || intent.trim().length === 0) return null

    generating.value = true
    generateError.value = ''

    // 将当前检索到的相关知识组装为上下文
    const allResults = [
      ...searchResults.value.paragraphs,
      ...searchResults.value.laws,
      ...searchResults.value.cases,
    ]
    const knowledgeText = allResults
      .slice(0, 5)
      .map((item) => `【${item.title}】\n${item.content}`)
      .join('\n\n---\n\n')

    try {
      const result = await tauriCallSafe('generate_writing_suggestion', {
        intent: intent.trim(),
        context: context || '',
        knowledge: knowledgeText,
        style: style || options.style || 'general',
      })

      if (result.ok && result.data) {
        return result.data
      }

      // 失败要留痕。原来直接 return null：对话框静默地什么也不发生，
      // 用户既看不到生成结果也看不到原因，只会以为按钮是坏的。
      generateError.value = result.error || 'AI 生成失败'
      return null
    } catch (e) {
      generateError.value = e instanceof Error && e.message ? e.message : 'AI 生成失败'
      return null
    } finally {
      // 没有 try/finally 时，任一环节抛错会让 generating 永真，
      // "生成建议"按钮永久转圈并禁用。
      generating.value = false
    }
  }

  /**
   * 将 AI 建议插入编辑器（高亮标记）
   * @param {string} text - 建议文本
   */
  function insertSuggestion(text) {
    const editor = editorRef.value
    if (!editor || !text) return

    // AI 输出是不可信文本。原来拼成
    // `insertContent('<mark class="ai-suggestion">' + text + '</mark>')`，
    // 那是**HTML 解析**：模型吐出的 `<img src=x onerror=...>` 会被插成
    // 真节点（文书里就是一段可执行脚本）。改成 JSON 文本节点 + highlight
    // mark，全程不经过 HTML 解析。
    // Highlight 扩展由 documentExtensions() 提供（schema.ts:154）。
    editor
      .chain()
      .focus()
      .insertContent({ type: 'text', marks: [{ type: 'highlight' }], text })
      .run()
  }

  /**
   * 打开 AI 写作对话框
   */
  function openAiDialog() {
    aiIntent.value = ''
    generateError.value = ''
    aiDialogVisible.value = true
  }

  /**
   * 关闭 AI 写作对话框
   */
  function closeAiDialog() {
    aiDialogVisible.value = false
    aiIntent.value = ''
  }

  /**
   * 执行 AI 写作辅助（从对话框调用）
   * @param {string} intent
   * @param {string} [style]
   */
  async function executeAiWriting(intent, style) {
    const editor = editorRef.value
    const context = editor ? editor.getText().substring(0, 2000) : ''

    const text = await generateWriting(intent, context, style)
    if (text) {
      insertSuggestion(text)
      aiDialogVisible.value = false
    }
    return text
  }

  return {
    // 搜索状态
    searchQuery,
    searchResults,
    searching,
    searchError,

    // AI 状态
    generating,
    generateError,
    aiDialogVisible,
    aiIntent,

    // 展开状态
    expandedItemId,

    // 方法
    searchKnowledge,
    debouncedSearch,
    searchContext,
    getCategoryLabel,
    getCategoryIcon,
    insertToEditor,
    insertCitation,
    copyContent,
    toggleExpand,
    generateWriting,
    insertSuggestion,
    openAiDialog,
    closeAiDialog,
    executeAiWriting,
  }
}
