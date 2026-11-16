import { Extension } from '@tiptap/core'
import { Plugin, PluginKey, Transaction } from '@tiptap/pm/state'
import type { Node as PmNode } from '@tiptap/pm/model'
import { Decoration, DecorationSet } from '@tiptap/pm/view'

/**
 * [[ ]] 自动补全建议插件
 * 设计哲学 §8.2：双向链接体验
 */
export interface WikiLinkSuggestionOptions {
  /** 搜索知识条目的函数 */
  search: (query: string) => Promise<Array<{ id: string; title: string; category?: string }>>
  /** 选中后的回调 */
  onSelect: (item: { id: string; title: string }) => void
  /** 触发字符 */
  trigger: string
  /** 最小触发长度 */
  minQueryLength: number
}

/** 插件状态。抽成接口是为了让"重新校验触发区"能原样返回同一个对象 */
interface WikiLinkState {
  active: boolean
  query: string
  items: Array<{ id: string; title: string; category?: string }>
  pos: number | null
  selectedIndex: number
  loading: boolean
}

/** 往回看多少个字符找未闭合的 `[[`。与 insertWikiLinkNode 的窗口一致 */
const TRIGGER_LOOKBEHIND = 80

export const WikiLinkSuggestion = Extension.create<WikiLinkSuggestionOptions>({
  name: 'wikiLinkSuggestion',

  addOptions() {
    return {
      search: async () => [],
      onSelect: () => {},
      trigger: '[[',
      minQueryLength: 1,
    }
  },

  addProseMirrorPlugins() {
    const options = this.options
    const editor = this.editor
    const key = new PluginKey('wikiLinkSuggestion')

    // 查询 → 搜索。带请求序号，避免慢响应覆盖新响应（与 useDocsyBridge 同款守卫）；
    // 也认 minQueryLength，否则空查询会把整库条目都列出来。
    let searchSeq = 0
    /** 鼠标悬停项；-1 表示跟随键盘选中项。见 decorations() 里的说明 */
    let hoverIndex = -1
    /** 已经发出去（或已经决定不发）的查询词，供 view.update 做幂等 */
    let dispatchedQuery: string | null = null

    function setItems(meta: Record<string, unknown>) {
      if ('items' in meta) hoverIndex = -1
      editor.view.dispatch(editor.view.state.tr.setMeta(key, meta))
    }

    function closeSuggestions() {
      hoverIndex = -1
      setItems({ active: false, items: [], query: '', pos: null, selectedIndex: 0 })
    }

    function scheduleSearch(query: string, pos: number | null) {
      const seq = ++searchSeq
      const trimmed = query.trim()
      if (trimmed.length < options.minQueryLength || pos === null) {
        setItems({ items: [], loading: false })
        return
      }
      setItems({ loading: true })
      void (async () => {
        try {
          const items = await options.search(trimmed)
          if (seq !== searchSeq) return
          setItems({ items, loading: false, selectedIndex: 0 })
        } catch {
          if (seq !== searchSeq) return
          // 搜索失败不能显示成"没有匹配"——那是在把故障说成事实。
          setItems({ items: [], loading: false })
        }
      })()
    }

    /** 光标前是否还有一个未闭合的 `[[`；是则给出查询词和触发位置 */
    function readTrigger(doc: PmNode, from: number): { query: string; pos: number } | null {
      const textBefore = doc.textBetween(
        Math.max(0, from - TRIGGER_LOOKBEHIND),
        from,
        ' ',
        ' '
      )
      const match = textBefore.match(/\[\[([^\]]*)$/)
      return match ? { query: match[1], pos: from } : null
    }

    /** 关闭后的状态。loading 也要归位，否则"正在搜"会挂在关掉的浮层上 */
    function closedState(value: WikiLinkState): WikiLinkState {
      return {
        ...value,
        active: false,
        query: '',
        items: [],
        pos: null,
        selectedIndex: 0,
        loading: false,
      }
    }

    /**
     * 按当前选区重新校验 `[[` 触发区。
     *
     * 状态没变就原样返回同一个对象引用——`view.update` 与 React/Pinia 一样
     * 靠引用来判断"要不要重算"，每次选区变动都给一个新对象会让浮层反复重建。
     */
    function validateTrigger(tr: Transaction, value: WikiLinkState): WikiLinkState {
      const sel = tr.selection
      // 有选区（拖蓝）时不可能在输入查询词，直接关
      const trigger = sel.empty ? readTrigger(tr.doc, sel.from) : null
      if (trigger) {
        if (value.active && value.query === trigger.query && value.pos === trigger.pos) {
          return value
        }
        return {
          ...value,
          active: true,
          query: trigger.query,
          pos: trigger.pos,
          selectedIndex: 0,
        }
      }
      return value.active ? closedState(value) : value
    }

    return [
      new Plugin({
        key,

        // 搜索触发点。原来它写在 apply() 里，那是错的：apply 是 ProseMirror
        // 正在应用一个事务的过程中被调用的，在里面再 view.dispatch 一个
        // 新事务属于重入（PM 会以 "Applying a mismatched transaction" 之类的
        // 方式报错，或让插件状态与文档自相矛盾）。PluginView.update() 在状态
        // 更新完成之后调用，是唯一安全的再入点。
        view() {
          return {
            update(view) {
              const value = key.getState(view.state)
              if (!value) return
              if (!value.active) {
                // 关弹窗时必须作废还没回来的搜索。scheduleSearch 的守卫是
                // `seq !== searchSeq`，只比较序号；关弹窗时若不推进序号，
                // 上一次的响应晚回来仍会把 items 写进一个已经关掉的弹窗——
                // 用户再敲一次 [[ 时会先看到上一轮的旧候选，而按下 Enter
                // 插进去的就是那份旧建议。dispatchedQuery 是"曾经开着"的标记，
                // 用它保证只在"开 → 关"那一次推进，不会每次 update 都作废。
                if (dispatchedQuery !== null) searchSeq += 1
                dispatchedQuery = null
                hoverIndex = -1
                return
              }
              if (dispatchedQuery === value.query) return
              dispatchedQuery = value.query
              scheduleSearch(value.query, value.pos)
            },
          }
        },

        state: {
          init() {
            return {
              active: false,
              query: '',
              items: [] as Array<{ id: string; title: string; category?: string }>,
              pos: null as number | null,
              selectedIndex: 0,
              loading: false,
            }
          },
          apply(tr, value) {
            const meta = tr.getMeta(key)
            if (meta) {
              // 只合并 meta。搜索的触发搬到了 view().update()——原来这里
              // 写着 `if (next.active && next.query !== value.query)
              // scheduleSearch(...)`，可 `pos` 从来只有 init 里那个 null，
              // scheduleSearch 的第一个判断就是 `current.pos === null`
              // 直接返回，所以那行代码**从来没有真正执行过**。
              return { ...value, ...meta }
            }
            // 光标/选区变化时重新校验触发区。**纯选区事务也要验**：敲出 [[
            // 之后点文档别处，那条事务 docChanged 是 false，原来因此原样
            // 放行——浮层挂着上一次的候选项不走，按 Enter/Tab 会把旧建议插到
            // 新光标处，而且按键被吃掉（换行插不进、Tab 移不出焦点）。
            if ((tr.docChanged || tr.selectionSet) && !tr.getMeta('wikiLinkSelect')) {
              const next = validateTrigger(tr, value as WikiLinkState)
              if (next !== value) return next
            }
            return value
          },
        },

        props: {
          handleKeyDown(view, event) {
            const state = key.getState(view.state)
            if (!state?.active) return false

            // 键盘要选的项：鼠标悬停优先，否则跟随键盘选中项
            const currentIndex = hoverIndex >= 0 ? hoverIndex : state.selectedIndex

            switch (event.key) {
              case 'ArrowDown':
                if (!state.items.length) return false
                event.preventDefault()
                hoverIndex = -1
                view.dispatch(
                  view.state.tr.setMeta(key, {
                    selectedIndex: (currentIndex + 1) % state.items.length,
                  })
                )
                return true
              case 'ArrowUp':
                if (!state.items.length) return false
                event.preventDefault()
                hoverIndex = -1
                view.dispatch(
                  view.state.tr.setMeta(key, {
                    selectedIndex:
                      (currentIndex - 1 + state.items.length) % state.items.length,
                  })
                )
                return true
              case 'Enter':
              case 'Tab': {
                const item = state.items[currentIndex]
                // 没有可选项时**不能吃掉按键**：原来无条件
                // preventDefault + return true，于是刚敲出 `[[` 还没搜出
                // 结果（或根本没有匹配）时按回车，换行插不进去，Tab 也
                // 无法移出焦点，编辑器像卡住一样。
                if (!item) return false
                event.preventDefault()
                options.onSelect(item)
                // 关闭建议
                view.dispatch(
                  view.state.tr
                    .setMeta(key, { active: false, items: [], query: '', pos: null })
                    .setMeta('wikiLinkSelect', true)
                )
                return true
              }
              case 'Escape':
                event.preventDefault()
                closeSuggestions()
                return true
            }
            return false
          },

          decorations(state) {
            const pluginState = key.getState(state)
            if (!pluginState?.active || pluginState.items.length === 0) return null

            const sel = state.selection
            if (!sel.empty) return null

            // 在光标位置显示建议列表的标记
            const deco = Decoration.widget(sel.from, () => {
              const container = document.createElement('div')
              container.className = 'wiki-link-suggestions'
              // 修前这里把 background:white / #e4e7ed / box-shadow 全写进内联
              // cssText。内联优先级最高，会盖掉样式表里的主题变量——
              // 于是 [[ 补全浮层在 dark / solarized-dark / docket-dark 三套
              // 暗色主题下永远是一个纯白盒子。内联只留定位相关的布局，
              // 颜色全部交给 ui-utils.css 的 .wiki-link-suggestions。
              container.style.cssText = `
                position: absolute;
                max-height: 200px;
                overflow-y: auto;
                z-index: 1000;
                min-width: 200px;
              `

              pluginState.items.forEach((item: { id: string; title: string; category?: string }, index: number) => {
                const div = document.createElement('div')
                div.className = `wiki-link-item ${index === pluginState.selectedIndex ? 'selected' : ''}`
                // 同上：选中态的 #f5f7fa 也挪走，改由 .wiki-link-item.selected
                // 用 var(--c-bg-hover) / var(--c-primary) 表达，暗色才跟得上。
                div.style.cssText = `
                  padding: 8px 12px;
                  cursor: pointer;
                  display: flex;
                  align-items: center;
                  gap: 8px;
                `
                // 安全（审查 P0-2）：item.title / item.category 来自知识条目
                // （用户输入 / 导入 / 同步），原本未转义直接进 innerHTML 会被执行。
                // 改用 textContent，与 4 个平行 suggestion composable 对齐。
                const titleEl = document.createElement('span')
                titleEl.className = 'title'
                titleEl.textContent = item.title || ''
                div.appendChild(titleEl)

                if (item.category) {
                  const categoryEl = document.createElement('span')
                  categoryEl.className = 'category'
                  categoryEl.textContent = item.category
                  div.appendChild(categoryEl)
                }
                div.addEventListener('click', () => {
                  options.onSelect(item)
                })
                div.addEventListener('mouseenter', () => {
                  // 不要在这里 dispatch：decorations() 是在 view.updateState
                  // 内部被调用的，在它里面再 dispatch 一个事务属于重入
                  // （PM 会抛 "Applying a mismatched transaction"，或让插件
                  // 状态与文档自相矛盾）。高亮纯粹是 DOM 的事，直接改 class
                  // 就够了；同时把悬停项记给 handleKeyDown，让 Enter 选中的
                  // 就是鼠标指着的那一项。
                  hoverIndex = index
                  const siblings = container.children
                  for (let i = 0; i < siblings.length; i += 1) {
                    const child = siblings[i] as HTMLElement
                    child.classList.toggle('selected', i === index)
                  }
                })
                container.appendChild(div)
              })

              return container
            })

            return DecorationSet.create(state.doc, [deco])
          },
        },
      }),
    ]
  },
})

export default WikiLinkSuggestion
