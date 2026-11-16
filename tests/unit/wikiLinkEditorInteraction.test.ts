// @vitest-environment jsdom
/**
 * `[[` 建议浮层的**真实编辑器交互**回归。
 *
 * 这个文件刻意不用状态机桩（那是 wikiLinkSuggestion.test.ts 的职责）：这里挂的
 * 是一个真的 tiptap Editor + 真的 WikiLinkSuggestion 扩展 + 真的 wikiLink 节点，
 * 击键和光标移动都走 ProseMirror 的真实事务。桩可以证明"apply 的返回值对"，
 * 但证明不了"点了文档别处之后按 Enter 不会插出一条旧知识链接"——后者要的正是
 * 真实事务上的 docChanged / selectionSet 组合，以及 handleKeyDown 与文档状态
 * 之间的一致性。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { Editor } from '@tiptap/core'
import StarterKit from '@tiptap/starter-kit'
import { Node } from '@tiptap/core'
import WikiLinkSuggestion from '../../src/modules/docs/extensions/WikiLinkSuggestion'

/** 与 DocumentEditor 里内联定义的 wikiLink atom 同构（span[data-wiki-link]） */
const WikiLinkNode = Node.create({
  name: 'wikiLink',
  group: 'inline',
  inline: true,
  atom: true,
  selectable: true,
  addAttributes() {
    return {
      title: {
        default: '',
        parseHTML: (element: HTMLElement) =>
          element.getAttribute('data-title') || element.textContent || '',
        renderHTML: (attributes: Record<string, unknown>) => ({
          'data-title': String(attributes.title ?? ''),
        }),
      },
    }
  },
  parseHTML() {
    return [{ tag: 'span[data-wiki-link]' }]
  },
  renderHTML({ node, HTMLAttributes }) {
    return ['span', HTMLAttributes, String(node.attrs.title || '')]
  },
})

let ed: Editor | undefined

function open(search: (query: string) => Promise<Array<{ id: string; title: string }>>) {
  ed = new Editor({
    extensions: [
      StarterKit,
      WikiLinkNode,
      WikiLinkSuggestion.configure({
        trigger: '[[',
        // 与 DocumentEditor 的配置一致：0 表示空查询也去搜
        minQueryLength: 0,
        search,
        onSelect: title => {},
      }),
    ],
    content: '<p>开头一段正文，后面还有内容。</p><p>第二段，光标可以停在这里。</p>',
  })
  return ed
}

afterEach(() => {
  ed?.destroy()
  ed = undefined
})

/** 取插件状态。按插件名找——PM 的 PluginKey 会给名字加后缀，所以用前缀匹配 */
function wikiPlugin(editor: Editor) {
  const plugin = editor.state.plugins.find(p => p.key.startsWith('wikiLinkSuggestion'))
  if (!plugin) throw new Error('wikiLinkSuggestion 插件没注册上')
  return plugin
}

/** 取插件状态。PluginKey 挂在 state 上，与 prosemirror-state 的实现一致 */
function pluginState(editor: Editor) {
  return wikiPlugin(editor).getState(editor.state) as {
    active: boolean
    query: string
    items: Array<{ id: string; title: string }>
    pos: number | null
    selectedIndex: number
    loading: boolean
  }
}

/** 走 editorProps.handleKeyDown，与 PM 分发按键的同一条路 */
function press(editor: Editor, key: string): boolean {
  const event = new KeyboardEvent('keydown', { key, cancelable: true, bubbles: true })
  return editor.view.someProp('handleKeyDown', f => f(editor.view, event))
}

/**
 * 只驱**本插件**的 handleKeyDown。
 *
 * 不能直接用 `press`：Enter/Tab 也被 StarterKit 的 keymap 处理，`someProp`
 * 会替它们返回 true——那是"正常换行/移焦点"，正是我们想要的行为。
 * 要断言的是"浮层不再截获"，所以必须单独看这一个插件。
 */
function pressViaWikiPlugin(editor: Editor, key: string): boolean {
  const handler = wikiPlugin(editor).props.handleKeyDown
  if (!handler) return false
  const event = new KeyboardEvent('keydown', { key, cancelable: true, bubbles: true })
  return Boolean(handler(editor.view, event))
}

function countWikiLinks(editor: Editor): number {
  let count = 0
  editor.state.doc.descendants(node => {
    if (node.type.name === 'wikiLink') count += 1
    return true
  })
  return count
}

describe('[[ 建议浮层的真实编辑器交互', () => {
  it('typing [[ opens the popup and the search really runs', async () => {
    const search = vi.fn(async () => [{ id: 'n1', title: '证据清单' }])
    const editor = open(search)
    editor.commands.focus()
    editor.commands.insertContent('[[')

    await vi.waitFor(() => expect(pluginState(editor).active).toBe(true))
    await vi.waitFor(() => expect(search).toHaveBeenCalled())
    await vi.waitFor(() => expect(pluginState(editor).items).toHaveLength(1))
    expect(pluginState(editor).pos).toBe(editor.state.selection.from)
  })

  /**
   * 核心回归：敲出 `[[` 之后把光标点到文档别处，浮层必须收起，
   * 且 Enter/Tab 既不被截获、也不会把旧建议插进文档。
   *
   * 修前 apply 只在 `tr.docChanged` 时校验触发区，而"点别处"是一条纯选区
   * 事务（docChanged=false、selectionSet=true）——于是浮层挂着旧 items 不走，
   * handleKeyDown 照旧 return true 吃掉 Enter，onSelect 再把旧标题插到新光标处。
   */
  it('moving the cursor away closes the popup and stops Enter/Tab from inserting', async () => {
    const inserted: string[] = []
    const search = vi.fn(async () => [{ id: 'n1', title: '证据清单' }])
    const editor = new Editor({
      extensions: [
        StarterKit,
        WikiLinkNode,
        WikiLinkSuggestion.configure({
          trigger: '[[',
          minQueryLength: 0,
          search,
          onSelect: item => inserted.push(item.title),
        }),
      ],
      content: '<p>开头一段正文，后面还有内容。</p><p>第二段，光标可以停在这里。</p>',
    })
    ed = editor
    try {
      editor.commands.focus()
      editor.commands.insertContent('[[')
      await vi.waitFor(() => expect(pluginState(editor).items).toHaveLength(1))

      // 点文档别处：一条纯选区事务
      editor.commands.setTextSelection(2)
      await vi.waitFor(() => expect(pluginState(editor).active).toBe(false))
      expect(pluginState(editor).items).toHaveLength(0)

      // 浮层不再截获 Enter/Tab。注意不能直接用 someProp 判整条链：Enter/Tab
      // 本来就被 StarterKit 的 keymap 处理，那条路返回 true 是正确行为。
      expect(pressViaWikiPlugin(editor, 'Enter')).toBe(false)
      expect(pressViaWikiPlugin(editor, 'Tab')).toBe(false)
      expect(inserted).toEqual([])
      expect(countWikiLinks(editor)).toBe(0)

      // 按键没被浮层吃掉：Enter 真的换了一段出来
      const paragraphs = () =>
        editor.state.doc.content.childCount
      expect(paragraphs()).toBe(2)
      press(editor, 'Enter')
      expect(paragraphs()).toBe(3, 'Enter 被浮层吞掉时插不进换行')
      expect(countWikiLinks(editor)).toBe(0)
    } finally {
      editor.destroy()
    }
  })

  /** 拖蓝同样要收起：有选区时不可能在输入查询词。 */
  it('a non-empty selection closes the popup too', async () => {
    const search = vi.fn(async () => [{ id: 'n1', title: '证据清单' }])
    const editor = open(search)
    editor.commands.focus()
    editor.commands.insertContent('[[')
    await vi.waitFor(() => expect(pluginState(editor).active).toBe(true))

    editor.commands.setTextSelection({ from: 1, to: 6 })
    await vi.waitFor(() => expect(pluginState(editor).active).toBe(false))
    expect(pluginState(editor).items).toHaveLength(0)
  })

  /**
   * 核心回归：异步搜索晚返回时不许把浮层重开。
   *
   * 修前 `searchSeq` 只在发起新搜索时推进，关浮层不推进。光标移走之后旧响应
   * 回来，`setItems({items})` 照样执行——items 落在一个已关闭的状态里，
   * 用户再敲一次 `[[` 时会先看到上一轮的旧候选。
   */
  it('a late search response does not reopen the popup', async () => {
    let release: (value: Array<{ id: string; title: string }>) => void = () => {}
    const search = vi.fn(
      () =>
        new Promise(resolve => {
          release = resolve
        }),
    )
    const editor = open(search)
    editor.commands.focus()
    editor.commands.insertContent('[[')
    await vi.waitFor(() => expect(search).toHaveBeenCalledTimes(1))
    expect(pluginState(editor).loading).toBe(true)

    // 光标移走，浮层收起
    editor.commands.setTextSelection(2)
    await vi.waitFor(() => expect(pluginState(editor).active).toBe(false))

    // 旧搜索这会儿才回来
    release([{ id: 'stale', title: '上一轮的旧结果' }])
    await vi.waitFor(() => expect(search).toHaveBeenCalledTimes(1))
    await Promise.resolve()
    await Promise.resolve()

    expect(pluginState(editor).active).toBe(false)
    expect(pluginState(editor).items).toHaveLength(0)
    expect(countWikiLinks(editor)).toBe(0)
  })

  /** 光标仍在 `[[` 后面时浮层不能被打断——这是修好之后不该被破坏的那一半。 */
  it('keeps the popup alive while the cursor stays inside the [[ range', async () => {
    const search = vi.fn(async () => [{ id: 'n1', title: '证据清单' }])
    const editor = open(search)
    editor.commands.focus()
    editor.commands.insertContent('[[')
    await vi.waitFor(() => expect(pluginState(editor).items).toHaveLength(1))
    const at = editor.state.selection.from

    editor.commands.insertContent('证')
    await vi.waitFor(() => expect(pluginState(editor).query).toBe('证'))
    // 在查询词内部左右移动：仍然是有效触发区
    editor.commands.setTextSelection(at)
    await Promise.resolve()
    expect(pluginState(editor).active).toBe(true)
    expect(pluginState(editor).query).toBe('')
  })

  /** 选中之后浮层必须收起，且连按第二次 Enter 不会再触发一次选中。 */
  it('selecting an item closes the popup and a second Enter does nothing', async () => {
    const search = vi.fn(async () => [
      { id: 'n1', title: '证据清单' },
      { id: 'n2', title: '另一条' },
    ])
    let selected = ''
    const editor = new Editor({
      extensions: [
        StarterKit,
        WikiLinkNode,
        WikiLinkSuggestion.configure({
          trigger: '[[',
          minQueryLength: 0,
          search,
          onSelect: item => {
            selected = item.title
          },
        }),
      ],
      content: '<p>开头一段正文，后面还有内容。</p>',
    })
    ed = editor
    try {
      editor.commands.focus()
      editor.commands.insertContent('[[')
      await vi.waitFor(() => expect(pluginState(editor).items).toHaveLength(2))

      // 键盘选中第二项再回车
      expect(pressViaWikiPlugin(editor, 'ArrowDown')).toBe(true)
      expect(pressViaWikiPlugin(editor, 'Enter')).toBe(true)
      expect(selected).toBe('另一条')
      await vi.waitFor(() => expect(pluginState(editor).active).toBe(false))
      expect(pluginState(editor).items).toHaveLength(0)

      // 连按第二次 Enter 不该再插一次：onSelect 只被调用过一次
      expect(pressViaWikiPlugin(editor, 'Enter')).toBe(false)
      expect(selected).toBe('另一条')
    } finally {
      editor.destroy()
    }
  })
})
