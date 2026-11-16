// @vitest-environment jsdom
/**
 * `[[` 建议浮层在**真实 DocumentEditor 组件**里的端到端回归。
 *
 * 与 wikiLinkEditorInteraction.test.ts 的分工：那个文件挂的是裸 Editor + 手写的
 * wikiLink 节点；这个文件挂的是 `MarkdownWysiwygEditor`（它就是 DocumentEditor），
 * 也就是说插件、wikiLink 节点、`insertWikiLinkNode`、`searchNotes` 全是生产代码。
 * 要断言的那件事——"光标移走之后按 Enter 不会插出一条旧知识链接"——只有把这三者
 * 放回一起才真的成立。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { mount, type VueWrapper } from '@vue/test-utils'
import { nextTick } from 'vue'
import MarkdownWysiwygEditor from '../../src/modules/knowledge/components/MarkdownWysiwygEditor.vue'

let wrapper: VueWrapper | null = null
beforeEach(() => setActivePinia(createPinia()))
afterEach(() => {
  wrapper?.unmount()
  wrapper = null
})

// jsdom 不实现布局：PM 换行后会 scrollToSelection → coordsAtPos →
// range.getClientRects()，缺了它就是 TypeError。给一个非空的假矩形列表，
// 让按键链能走完（坐标值本身在这个测试里没有意义）。
if (!Range.prototype.getClientRects) {
  Range.prototype.getClientRects = (() => [
    { top: 0, bottom: 10, left: 0, right: 10, width: 10, height: 10 },
  ]) as unknown as typeof Range.prototype.getClientRects
}
if (!Range.prototype.getBoundingClientRect) {
  Range.prototype.getBoundingClientRect = (() => ({
    top: 0,
    bottom: 10,
    left: 0,
    right: 10,
    width: 10,
    height: 10,
  })) as unknown as typeof Range.prototype.getBoundingClientRect
}

type WikiState = {
  active: boolean
  query: string
  items: Array<{ id: string; title: string }>
  pos: number | null
  selectedIndex: number
  loading: boolean
}

async function waitForEditor() {
  for (let index = 0; index < 20; index += 1) {
    await new Promise(resolve => setTimeout(resolve, 0))
    await nextTick()
    if (wrapper?.find('.tiptap').exists()) return
  }
  throw new Error('编辑器没有挂起来')
}

function openEditor(modelValue: string) {
  wrapper = mount(MarkdownWysiwygEditor, {
    attachTo: document.body,
    props: {
      modelValue,
      noteTitles: [
        { id: 'n1', title: '证据清单' },
        { id: 'n2', title: '另一条笔记' },
      ],
    },
  })
  return wrapper.vm as unknown as { getEditor: () => any }
}

function wikiState(): WikiState {
  const editor = (wrapper!.vm as unknown as { getEditor: () => any }).getEditor()
  const plugin = editor.state.plugins.find((p: { key: string }) =>
    p.key.startsWith('wikiLinkSuggestion'),
  )
  if (!plugin) throw new Error('wikiLinkSuggestion 插件没注册上')
  return plugin.getState(editor.state) as WikiState
}

function countWikiLinks(): number {
  const editor = (wrapper!.vm as unknown as { getEditor: () => any }).getEditor()
  let count = 0
  editor.state.doc.descendants((node: { type: { name: string } }) => {
    if (node.type.name === 'wikiLink') count += 1
    return true
  })
  return count
}

/** 走完整的 handleKeyDown 链（含 StarterKit 的 keymap），与真实击键同一条路 */
function pressKey(key: string) {
  const editor = (wrapper!.vm as unknown as { getEditor: () => any }).getEditor()
  const event = new KeyboardEvent('keydown', { key, cancelable: true, bubbles: true })
  editor.view.someProp('handleKeyDown', (f: (view: unknown, event: unknown) => boolean) =>
    f(editor.view, event),
  )
}

describe('DocumentEditor 的 [[ 建议浮层', () => {
  it('输入 [[ 会真的去搜 noteTitles 并弹出候选', async () => {
    openEditor('正文开始。')
    await waitForEditor()
    const editor = (wrapper!.vm as unknown as { getEditor: () => any }).getEditor()
    editor.commands.focus()
    editor.commands.insertContent('[[')

    await vi.waitFor(() => expect(wikiState().active).toBe(true))
    await vi.waitFor(() => expect(wikiState().items).toHaveLength(2))
    expect(wikiState().items.map(item => item.title)).toEqual(['证据清单', '另一条笔记'])
    expect(wikiState().pos).toBe(editor.state.selection.from)
  })

  /**
   * 核心回归：敲出 `[[` 之后把光标点到文档别处，浮层必须收起，
   * 且 Enter 既不被截获、也不会把旧建议插成知识链接。
   *
   * 修前 apply 只在 `tr.docChanged` 时校验触发区，"点别处"是纯选区事务
   * （docChanged=false、selectionSet=true）——浮层挂着旧候选项不走，
   * Enter 被 `handleKeyDown` 吃掉，`insertWikiLinkNode` 再把旧标题插到新光标处
   * （它的 `match` 为 null 时 start 退化成 from，等于凭空插一个链接）。
   */
  it('光标移走后按 Enter 既不截获按键也不插入旧建议', async () => {
    openEditor('正文开始。后面还有第二段。')
    await waitForEditor()
    const editor = (wrapper!.vm as unknown as { getEditor: () => any }).getEditor()
    editor.commands.focus()
    editor.commands.insertContent('[[')
    await vi.waitFor(() => expect(wikiState().items).toHaveLength(2))

    // 点文档别处：一条纯选区事务
    editor.commands.setTextSelection(2)
    await vi.waitFor(() => expect(wikiState().active).toBe(false))
    expect(wikiState().items).toHaveLength(0)

    const paragraphsBefore = editor.state.doc.content.childCount
    pressKey('Enter')
    await nextTick()

    expect(countWikiLinks()).toBe(0)
    expect(editor.getText()).toContain('正文开始', '正文必须原样还在，没被替换成链接')
    expect(editor.state.doc.content.childCount).toBeGreaterThan(
      paragraphsBefore,
      'Enter 被浮层吞掉时插不进换行',
    )
  })
  /** 选中建议时仍然正常插入一条 wikiLink——修好之后不该被破坏的那一半。 */
  it('光标停在 [[ 之后按 Enter 仍然插得出知识链接', async () => {
    openEditor('正文开始。')
    await waitForEditor()
    const editor = (wrapper!.vm as unknown as { getEditor: () => any }).getEditor()
    editor.commands.focus()
    editor.commands.insertContent('[[')
    await vi.waitFor(() => expect(wikiState().items).toHaveLength(2))

    const plugin = editor.state.plugins.find((p: { key: string }) =>
      p.key.startsWith('wikiLinkSuggestion'),
    )
    const event = new KeyboardEvent('keydown', { key: 'Enter', cancelable: true, bubbles: true })
    expect(plugin.props.handleKeyDown(editor.view, event)).toBe(true)
    await vi.waitFor(() => expect(countWikiLinks()).toBe(1))
    await vi.waitFor(() => expect(wikiState().active).toBe(false))
    // atom 节点对 getText() 不可见（leafText 默认是空串），所以看 HTML
    const html = editor.getHTML()
    expect(html).toContain('data-wiki-link')
    expect(html).toContain('证据清单')
    expect(html).not.toContain('[[')
  })
})
