import { describe, expect, it } from 'vitest'
import { parseFactHistory, factEventLabel, FACT_EVENT_LABELS } from '../../src/modules/whiteboard/lib/history'
import { parseScene, hasUnbackedFacts } from '../../src/modules/whiteboard/lib/document'
import type { FactHistoryDto } from '../../src/types/bindings'

/**
 * 两处 payload 解析：
 *
 * 1. **一条坏 payload 干掉整页修订记录**。修前 WhiteboardView 是
 *    `history.push(...rows.map(r => ({...r, detail: JSON.parse(r.payload)})))`——
 *    `.map()` 在第一个坏 payload 处中断，push 一条都不执行，
 *    `historyMore` 的更新在同一句后面也跟着不执行。
 * 2. **RichCanvas.restore 的裸 JSON.parse**。sceneJson 是老版本写的，
 *    可能缺 `files`（那会儿还没有嵌入截图）甚至缺 `elements`，
 *    而 restore 没有任何 catch：点了"恢复"什么都不发生，对话框还开着。
 */
function row(payload: string, overrides: Partial<FactHistoryDto> = {}): FactHistoryDto {
  return { id: 'e1', sequence: 1, eventType: 'fact_updated', payload, createdAt: '2026-11-15 09:00', ...overrides }
}

describe('parseFactHistory · 一条坏 payload 不该带走整页', () => {
  it('好记录照常解析出 before/after', () => {
    const [entry] = parseFactHistory([
      row(JSON.stringify({
        before: { excerpt: '旧摘录', note: null, sourceTitle: '起诉状', page: 3 },
        after: { excerpt: '新摘录', note: '要核对', sourceTitle: '起诉状', page: 3 },
      })),
    ])
    expect(entry.payloadUnreadable).toBe(false)
    expect(entry.detail.before?.excerpt).toBe('旧摘录')
    expect(entry.detail.after?.note).toBe('要核对')
    expect(entry.detail.after?.page).toBe(3)
    expect(entry.sequence).toBe(1)
    expect(entry.eventType).toBe('fact_updated')
  })

  it('坏 payload 只让自己降级，同页其余记录全部保留', () => {
    const good = JSON.stringify({ after: { excerpt: '好的' } })
    const rows = [
      row(good, { id: 'a', sequence: 1 }),
      row('{ 这不是 JSON', { id: 'b', sequence: 2 }),
      row(good, { id: 'c', sequence: 3 }),
    ]
    const parsed = parseFactHistory(rows)

    expect(parsed).toHaveLength(3, '三条都要在——修前一条坏的会让整页消失')
    expect(parsed.map((p) => p.id)).toEqual(['a', 'b', 'c'])
    expect(parsed[0].detail.after?.excerpt).toBe('好的')
    expect(parsed[1].payloadUnreadable).toBe(true)
    expect(parsed[1].detail).toEqual({}, '坏的那条 detail 是空对象，模板的 v-if 会跳过')
    expect(parsed[2].detail.after?.excerpt).toBe('好的')
  })

  it('合法 JSON 但不是对象（null / 数字 / 数组）也算不可读', () => {
    for (const payload of ['null', '42', '"文本"', '[1,2,3]', 'true']) {
      const [entry] = parseFactHistory([row(payload)])
      expect(entry.payloadUnreadable, payload).toBe(true)
      expect(entry.detail).toEqual({})
    }
  })

  it('只有一侧快照时另一侧不渲染（detail 里没有那个键）', () => {
    const [entry] = parseFactHistory([row(JSON.stringify({ after: { excerpt: '新增的' } }))])
    expect(entry.detail.before).toBeUndefined()
    expect(entry.detail.after?.excerpt).toBe('新增的')
  })
})

describe('factEventLabel', () => {
  it('四种后端事件类型都有中文标签', () => {
    expect(factEventLabel('fact_created')).toBe('新增事实')
    expect(factEventLabel('fact_updated')).toBe('修订事实')
    expect(factEventLabel('fact_deleted')).toBe('移除事实')
    expect(factEventLabel('whiteboard_deleted')).toBe('删除白板')
  })

  it('未知事件类型原样透出，不显示成空白', () => {
    expect(factEventLabel('something_new')).toBe('something_new')
  })

  it('标签表覆盖后端 IN 列表里的全部取值', () => {
    // whiteboard.rs 的 list_fact_history：event_type IN ('fact_created','fact_updated',
    // 'fact_deleted','whiteboard_deleted')。漏一个，那一行就显示英文原名。
    expect(Object.keys(FACT_EVENT_LABELS).sort()).toEqual(
      ['fact_created', 'fact_deleted', 'fact_updated', 'whiteboard_deleted'],
    )
  })
})

describe('parseScene · 老版本的 sceneJson 不能让恢复变成静默失败', () => {
  it('正常快照原样解析', () => {
    const scene = parseScene(JSON.stringify({ elements: [{ id: 'a' }], appState: { theme: 'dark' }, files: { f1: { id: 'f1' } } }))
    expect(scene?.elements).toHaveLength(1)
    expect(scene?.appState.theme).toBe('dark')
    expect(Object.keys(scene?.files ?? {})).toEqual(['f1'])
  })

  it('缺 files 的老快照补空对象，不抛', () => {
    // W7 早期没有嵌入截图，快照里没有 files 字段。
    // 修前 `Object.values(scene.files)` 会 TypeError，而 restore 没有 catch。
    const scene = parseScene(JSON.stringify({ elements: [{ id: 'a' }] }))
    expect(scene).not.toBeNull()
    expect(scene?.files).toEqual({})
  })

  it('缺 elements / 空串 / 非对象 / 坏 JSON 一律返回 null', () => {
    expect(parseScene(JSON.stringify({ appState: {}, files: {} }))).toBeNull()
    expect(parseScene('')).toBeNull()
    expect(parseScene('null')).toBeNull()
    expect(parseScene('[1,2]')).toBeNull()
    expect(parseScene('42')).toBeNull()
    expect(parseScene('{ 坏了')).toBeNull()
  })

  it('appState / files 类型不对时退回空对象', () => {
    const scene = parseScene(JSON.stringify({ elements: [], appState: 'x', files: 5 }))
    expect(scene?.appState).toEqual({})
    expect(scene?.files).toEqual({})
  })

  it('修前那串裸访问确实会抛——这条钉住"为什么要抽成函数"', () => {
    // 缺 elements 的老快照：JSON.parse 本身是成功的，炸在后面两步
    const noElements = JSON.parse(JSON.stringify({ appState: {}, files: {} })) as Record<string, any>
    expect(() => noElements.elements.some(() => true)).toThrow(TypeError)
    // 缺 files 的快照（W7 早期没有嵌入截图）：Object.values(undefined) 抛
    const noFiles = JSON.parse(JSON.stringify({ elements: [] })) as Record<string, any>
    expect(() => Object.values(noFiles.files)).toThrow(TypeError)

    // 抽成函数之后，同一种输入得到 null，调用方可以体面地告诉用户
    expect(parseScene(JSON.stringify({ appState: {}, files: {} }))).toBeNull()
    expect(parseScene(JSON.stringify({ elements: [] }))).not.toBeNull()
  })
})

describe('hasUnbackedFacts · 与 RichCanvas 里原来的内联判定等价', () => {
  it('抽函数没有改变判定结果', () => {
    // RichCanvas.restore() 修前的那句，原样抄过来做对照
    const inline = (scene: { elements: Array<Record<string, any>> }) =>
      scene.elements.some(
        (e) =>
          !e.isDeleted &&
          (e.customData?.factId ||
            (e.type === 'rectangle' && String(e.link || '').startsWith('casy-ref:') && !e.customData?.casy?.fact)),
      )
    const cases: Array<{ elements: Array<Record<string, any>>; appState: Record<string, any>; files: Record<string, any> }> = [
      { elements: [{ type: 'rectangle', customData: { casy: { fact: { id: 'f1' } } } }], appState: {}, files: {} },
      { elements: [{ type: 'rectangle', link: 'casy-ref:file:abc:1' }], appState: {}, files: {} },
      { elements: [{ type: 'rectangle', customData: { factId: 'f1' } }], appState: {}, files: {} },
      { elements: [{ type: 'rectangle', link: 'casy-ref:file:abc', isDeleted: true }], appState: {}, files: {} },
      { elements: [{ type: 'rectangle' }, { type: 'arrow' }, { type: 'text', text: 'hi' }], appState: {}, files: {} },
      { elements: [], appState: {}, files: {} },
      { elements: [{ type: 'rectangle', link: 'https://example.com' }], appState: {}, files: {} },
      // 有 casy.fact 的矩形即使带 casy-ref 链接也是安全的
      {
        elements: [{ type: 'rectangle', link: 'casy-ref:file:abc:1', customData: { casy: { fact: { id: 'f1' } } } }],
        appState: {},
        files: {},
      },
    ]
    for (const scene of cases) {
      expect(hasUnbackedFacts(scene), JSON.stringify(scene.elements)).toBe(Boolean(inline(scene)))
    }
  })
})

describe('hasUnbackedFacts · 旧版独立画布不能覆盖当前白板', () => {
  const casyFact = { customData: { casy: { fact: { id: 'f1' } } } }

  it('带 casy.fact 元数据的卡片是安全的', () => {
    expect(hasUnbackedFacts({ elements: [{ ...casyFact, type: 'rectangle' }], appState: {}, files: {} })).toBe(false)
  })

  it('带 casy-ref 链接却没有事实元数据的旧矩形要被拦住', () => {
    const scene = { elements: [{ type: 'rectangle', link: 'casy-ref:file:abc:1' }], appState: {}, files: {} }
    expect(hasUnbackedFacts(scene)).toBe(true)
  })

  it('带 factId 的旧元素也要拦', () => {
    const scene = { elements: [{ type: 'rectangle', customData: { factId: 'f1' } }], appState: {}, files: {} }
    expect(hasUnbackedFacts(scene)).toBe(true)
  })

  it('已删除的元素不算', () => {
    const scene = { elements: [{ type: 'rectangle', link: 'casy-ref:file:abc', isDeleted: true }], appState: {}, files: {} }
    expect(hasUnbackedFacts(scene)).toBe(false)
  })

  it('普通自由绘图（箭头、无链接矩形）不算', () => {
    const scene = {
      elements: [
        { type: 'rectangle' },
        { type: 'arrow', customData: { casy: { edgeId: 'e1' } } },
        { type: 'rectangle', link: 'https://example.com' },
      ],
      appState: {},
      files: {},
    }
    expect(hasUnbackedFacts(scene)).toBe(false)
  })
})
