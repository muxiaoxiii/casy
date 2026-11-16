/**
 * 建议浮层的共享工厂。
 *
 * 四个 `[[` / `【` / `{` / `@` 补全 composable 原来各写一份 renderer，
 * 而且四份都带着同一组缺陷：
 *
 *   1. **`props.selected` 不存在。** `@tiptap/suggestion` 3.31.3 的
 *      `SuggestionProps` 只有 editor/range/query/text/items/command/
 *      decorationNode/clientRect/placement/offset/container/flip/floatingUi/
 *      mount/loading（`node_modules/@tiptap/suggestion/dist/index.d.ts`，
 *      `.cjs` 里 "selected" 出现 0 次）。四份代码都在用它算高亮，
 *      于是高亮永远不渲染。
 *   2. **插件不处理方向键。** `createSuggestionProps.handleKeyDown`
 *      （`index.cjs:129-148`）只对 Escape 特判，其余按键转交
 *      `renderer.onKeyDown`，而四份 renderer 对非 Escape 一律 `return false`。
 *      结果是浮层只能用鼠标点，键盘没有任何导航，也没有可见的选中项。
 *   3. **`clientRect()` 返回 null 时浮层留在 body 底部。** top/left 从不赋值，
 *      静态定位把它扔到页面最下方。
 *
 * 这个工厂把选中序号收回 renderer 自己的闭包，自己处理
 * ArrowUp/ArrowDown/Enter/Tab/Escape，并在缺 clientRect 时给一个兜底位置。
 *
 * 注意：`onKeyDown` 的 props 只有 `{ view, event, range }`，**没有 command**，
 * 所以这里复用 onStart/onUpdate 存下的最近一次 props 来取 command——
 * 与 Tiptap 官方 suggestion 示例同一做法。浮层打开期间建议范围由插件维持，
 * 该 range 仍然有效。
 */
export function createSuggestionPopup({ renderItem, emptyText, minWidth = 220 }) {
  let popup = null
  let items = []
  let selected = 0
  /** 最近一次 onStart/onUpdate 的 props；onKeyDown 里要靠它拿 command */
  let lastProps = null

  function close() {
    popup?.remove()
    popup = null
    items = []
    selected = 0
    lastProps = null
  }

  /** 定位放在内容挂完之后：量的是装满条目之后的真实尺寸，空浮层量出来是 0。 */
  function place() {
    const rect = typeof lastProps?.clientRect === 'function' ? lastProps.clientRect() : null
    const box = popup.getBoundingClientRect()
    const width = box.width || 240
    const height = box.height || 200
    const margin = 8
    const maxLeft = Math.max(margin, window.innerWidth - width - margin)
    const maxTop = Math.max(margin, window.innerHeight - height - margin)
    if (rect) {
      // 修前只有 bottom+4 / left 两个裸值，没有任何钳制：光标靠近视口右缘时
      // 整块浮层伸出屏幕，靠近底部时列表下半截在视口外，而容器自身的
      // overflow-y:auto 也没法把折叠项滚进视野。
      popup.style.top = `${Math.min(rect.bottom + 4, maxTop)}px`
      popup.style.left = `${Math.min(Math.max(margin, rect.left), maxLeft)}px`
    } else {
      // 兜底：贴到编辑器可视区上方一点，而不是留在 body 底部
      popup.style.top = '120px'
      popup.style.left = `${Math.min(window.innerWidth / 2 - width / 2, maxLeft)}px`
    }
    // 兜底分支曾经写过 translateX(-50%)，而 rect 分支只改 top/left 不清它，
    // 于是浮层此后一直向左偏自身宽度的一半（约 140px），光标在屏幕右侧时
    // 直接偏出可视区。两条分支统一清掉。
    popup.style.transform = ''
  }

  function redraw() {
    if (!popup || !lastProps) return
    const props = lastProps
    popup.innerHTML = ''

    items.forEach((item, index) => {
      const div = document.createElement('div')
      div.className = 'docs-suggestion-item'
      div.dataset.selected = index === selected ? 'true' : 'false'
      renderItem(div, item, index === selected)
      div.addEventListener('mousedown', (event) => {
        // mousedown 而不是 click：编辑器会抢在 click 之前把焦点拿回去
        event.preventDefault()
        props.command(item)
      })
      div.addEventListener('mouseenter', () => {
        selected = index
        redraw()
      })
      popup.appendChild(div)
    })

    if (items.length === 0 && emptyText) {
      const div = document.createElement('div')
      div.className = 'docs-suggestion-empty'
      div.textContent = emptyText
      popup.appendChild(div)
    }
    place()
  }

  return {
    onStart(props) {
      close()
      popup = document.createElement('div')
      popup.className = 'docs-suggestion-popup'
      popup.setAttribute('role', 'listbox')
      // 定位相关的四个属性必须内联兜底：这个 div 挂在 document.body 上，
      // 一旦全局样式表没加载到位（或类名被改），没有 position:fixed 的话
      // 下面 redraw() 写的 top/left 对一个 static 元素完全无效，
      // 浮层会落进 body 末尾的常规文档流——也就是页面最底部。
      popup.style.position = 'fixed'
      popup.style.zIndex = '9999'
      document.body.appendChild(popup)
      selected = 0
      lastProps = props
      items = props.items || []
      redraw()
    },

    onUpdate(props) {
      lastProps = props
      items = props.items || []
      // 列表变短时选中下标要收回，否则 KeyboardNav 会指向不存在的项
      if (selected >= items.length) selected = Math.max(0, items.length - 1)
      redraw()
    },

    onKeyDown(props) {
      const { event } = props
      switch (event.key) {
        case 'ArrowDown':
          event.preventDefault()
          if (items.length) selected = (selected + 1) % items.length
          redraw()
          return true
        case 'ArrowUp':
          event.preventDefault()
          if (items.length) selected = (selected - 1 + items.length) % items.length
          redraw()
          return true
        case 'Enter':
        case 'Tab': {
          const item = items[selected]
          // 没有可选项时**不能吃掉按键**：原来无条件 `return true`，
          // 于是刚敲出 `【` 还没搜出结果时按回车，换行插不进去，
          // 光标像卡住一样；Tab 也无法移出焦点。
          if (!item) return false
          event.preventDefault()
          lastProps?.command(item)
          return true
        }
        default:
          return false
      }
    },

    onExit() {
      close()
    },
  }
}

/**
 * 四个 suggestion 扩展共用的 Suggestion 配置。
 *
 * `allowedPrefixes: null` 是关键：`@tiptap/suggestion` 默认
 * `allowedPrefixes = [" "]`（`index.cjs:586`），触发字符必须位于文本块开头
 * 或其前一个是空格。中文法律文书里词与词之间基本不加空格，于是从菜单插入的
 * `【` / `{` / `@` 落在中文中间时前缀是汉字，`findSuggestionMatch` 直接返回
 * null——用户点了"法条快速引用"，光标处多一个光秃秃的 `【`，浮层永远不出现。
 */
export function suggestionConfig({ char, items, render, pluginKey }) {
  return {
    char,
    items,
    render,
    // 关闭前缀限制：触发字符可以在任何位置生效
    allowedPrefixes: null,
    pluginKey,
  }
}
