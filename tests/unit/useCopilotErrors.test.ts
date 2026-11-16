// @vitest-environment jsdom
import { describe, it, expect, vi, beforeEach } from 'vitest'

/**
 * useCopilot 的检索/生成错误路径与竞态守卫。
 *
 * 原来这里有三类静默失败，全部只能从用户视角发现：
 *  1. `hybrid_search_knowledge` 失败 → results 被清空，侧栏三个区块
 *     一律渲染"未找到相关法条"——把故障说成事实；
 *  2. 光标在编辑器里连续移动会连发多次检索，慢响应覆盖新响应；
 *  3. `generateWriting` 失败直接 return null，对话框静默地什么也不发生。
 */
const h = vi.hoisted(() => {
  const calls: Array<{ resolve: (v: unknown) => void; reject: (e: unknown) => void }> = []
  const tauriCallSafe = vi.fn(() => new Promise((resolve, reject) => { calls.push({ resolve, reject }) }))
  return { calls, tauriCallSafe }
})

vi.mock('../../src/core/tauriBridge', () => ({
  tauriCallSafe: h.tauriCallSafe,
  tauriCall: vi.fn(),
}))

import { useCopilot } from '../../src/modules/docs/composables/useCopilot'

function copilot() {
  return useCopilot({ value: null })
}

/** searchContext 要读光标所在段落的文本，给一个最小的 editor 桩 */
function editorState(paragraphText: string) {
  return {
    selection: { from: paragraphText.length },
    doc: {
      resolve: () => ({ parent: { textContent: paragraphText } }),
    },
  }
}

describe('useCopilot · 检索', () => {
  beforeEach(() => {
    h.calls.length = 0
    h.tauriCallSafe.mockClear()
  })

  it('检索失败要留下可见原因，而不是显示成"没有结果"', async () => {
    const c = copilot()
    const p = c.searchKnowledge('专利权无效')
    h.calls[0].resolve({ ok: false, error: 'fts5 索引损坏' })
    await p

    expect(c.searchError.value).toBe('fts5 索引损坏')
    expect(c.searchResults.value).toEqual({ paragraphs: [], laws: [], cases: [] })
    // searching 必须复位，否则侧栏永远停在"检索中..."
    expect(c.searching.value).toBe(false)
  })

  it('后端不给原因时用通用文案兜底', async () => {
    const c = copilot()
    const p = c.searchKnowledge('专利权无效')
    h.calls[0].resolve({ ok: true, data: null })
    await p
    expect(c.searchError.value).toBe('知识库检索失败')
  })

  it('光标检索把查询词写回 searchQuery，侧栏空态文案才读得到', async () => {
    const c = useCopilot({ value: { state: editorState('这是一段关于专利权无效宣告请求的正文内容') } })
    const p = c.searchContext('这是一段关于专利权无效宣告请求的正文内容')
    h.calls[0].resolve({ ok: true, data: [] })
    await p

    expect(c.searchQuery.value).toBe('这是一段关于专利权无效宣告请求的正文内容')
    expect(c.searchError.value).toBe('')
  })

  it('慢响应不许覆盖新响应', async () => {
    const c = copilot()
    const p1 = c.searchKnowledge('第一个查询词')
    const p2 = c.searchKnowledge('第二个查询词')

    // 新请求先回来
    h.calls[1].resolve({
      ok: true,
      data: [{ id: 'new', title: '新结果', category: 'reference', lawName: '专利法' }],
    })
    await p2
    // 旧请求后回来：必须被丢弃
    h.calls[0].resolve({
      ok: true,
      data: [{ id: 'stale', title: '旧结果', category: 'reference', lawName: '旧法' }],
    })
    await p1

    expect(c.searchResults.value.laws.map(x => x.id)).toEqual(['new'])
  })

  it('查询词太短时作废在途请求，不让它回头覆盖空态', async () => {
    const c = copilot()
    const p1 = c.searchKnowledge('足够长的查询词')
    // 用户清了输入框：此时第一次检索还在飞
    c.searchKnowledge('')
    h.calls[0].resolve({
      ok: true,
      data: [{ id: 'late', title: '迟到的结果', category: 'method' }],
    })
    await p1

    expect(c.searchResults.value.paragraphs).toHaveLength(0)
    expect(c.searchError.value).toBe('')
  })

  it('按职能分类分组：reference + 法条名进法条区，其余进参考判例区', async () => {
    const c = copilot()
    const p = c.searchKnowledge('专利')
    h.calls[0].resolve({
      ok: true,
      data: [
        { id: 'a', title: '灵感一条', category: 'inspiration' },
        { id: 'b', title: '专利法条文', category: 'reference', lawName: '专利法', articleNo: '第22条' },
        { id: 'c', title: '某判例', category: 'reference' },
      ],
    })
    await p

    expect(c.searchResults.value.paragraphs.map(x => x.id)).toEqual(['a'])
    expect(c.searchResults.value.laws.map(x => x.id)).toEqual(['b'])
    expect(c.searchResults.value.cases.map(x => x.id)).toEqual(['c'])
  })
})

describe('useCopilot · AI 生成', () => {
  beforeEach(() => {
    h.calls.length = 0
    h.tauriCallSafe.mockClear()
  })

  it('生成失败要留下可见原因，并释放 generating', async () => {
    const c = copilot()
    const p = c.generateWriting('起草一段质证意见')
    h.calls[0].resolve({ ok: false, error: '模型网关超时' })
    const text = await p

    expect(text).toBeNull()
    expect(c.generateError.value).toBe('模型网关超时')
    // 没有 try/finally 时这里会永真，按钮永久转圈并禁用
    expect(c.generating.value).toBe(false)
  })

  it('IPC 抛错也不能让 generating 卡住', async () => {
    const c = copilot()
    const p = c.generateWriting('起草一段质证意见')
    h.calls[0].reject(new Error('bridge exploded'))
    expect(await p).toBeNull()

    expect(c.generating.value).toBe(false)
    expect(c.generateError.value).toBe('bridge exploded')
  })

  it('成功时清除上一次的失败原因', async () => {
    const c = copilot()
    const p1 = c.generateWriting('第一次')
    h.calls[0].resolve({ ok: false, error: '第一次失败' })
    await p1

    const p2 = c.generateWriting('第二次')
    h.calls[1].resolve({ ok: true, data: '生成好的正文' })
    expect(await p2).toBe('生成好的正文')
    expect(c.generateError.value).toBe('')
  })
})

describe('useCopilot · 剪贴板', () => {
  it('两条剪贴板路径都失败时必须返回 false', async () => {
    const c = copilot()
    const writeText = vi.fn(async () => { throw new Error('denied') })
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
    const execCommand = vi.fn(() => false)
    Object.defineProperty(document, 'execCommand', { value: execCommand, configurable: true })

    // 原来无条件 return true：用户被告知"已复制"，剪贴板里却是上一次的内容
    expect(await c.copyContent({ content: '要复制的正文' })).toBe(false)
  })

  it('execCommand 兜底成功时返回 true', async () => {
    const c = copilot()
    const writeText = vi.fn(async () => { throw new Error('denied') })
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
    const execCommand = vi.fn(() => true)
    Object.defineProperty(document, 'execCommand', { value: execCommand, configurable: true })

    expect(await c.copyContent({ content: '要复制的正文' })).toBe(true)
  })
})

describe('useCopilot · 返回面', () => {
  it('不再暴露两个空转的 accept/rejectSuggestion 和无人读的 aiSuggestion', () => {
    const c = copilot()
    // acceptSuggestion / rejectSuggestion 的函数体除了置空 aiSuggestion
    // 之外什么都没做（doc.descendants 里的回调是空的），
    // aiSuggestion 也没有任何模板读它——留着只会让人以为功能存在。
    expect('acceptSuggestion' in c).toBe(false)
    expect('rejectSuggestion' in c).toBe(false)
    expect('aiSuggestion' in c).toBe(false)
    // 但错误原因必须暴露出来，否则视图层没法提示
    expect('searchError' in c).toBe(true)
    expect('generateError' in c).toBe(true)
  })
})
