// @vitest-environment jsdom
/**
 * suggestionPopup —— 法条 / 案件字段 / 当事人 / 知识引用 四个补全浮层的共享工厂。
 *
 * 守住的边界：
 *   1. **浮层挂在 document.body 上，所以它的样式不能写在任何 <style scoped> 里。**
 *      scoped 块里的 :deep() 编译成 `[data-v-xxx] .docs-suggestion-popup`，
 *      要求祖先带 scope id，而 body 上没有——规则永远不匹配。修前这四份
 *      规则确实写在 WritingView.vue 的 scoped 块里，等于没写：浮层没有
 *      position:fixed（内联 top/left 对 static 元素完全无效），于是一堆
 *      透明文字落在 body 末尾的常规文档流里，也就是页面最底部、离光标几十屏。
 *      现在规则在 src/shared/ui/ui-utils.css（全局），这里钉住"内联兜底也在"。
 *   2. **定位必须钳在视口内。** 修前只有 bottom+4 / left 两个裸值。
 *   3. **兜底分支留下的 transform 必须被清掉**，否则之后一直向左偏半个身位。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { createSuggestionPopup } from '../../src/modules/docs/composables/suggestionPopup'

function rect(left: number, bottom: number) {
  return { left, bottom, right: left + 100, top: bottom - 20, width: 100, height: 20 } as DOMRect
}

function mountPopup(clientRect: (() => DOMRect) | null = null) {
  const popup = createSuggestionPopup({
    renderItem: (el, item) => { el.textContent = String(item.title) },
    emptyText: '没有匹配',
  })
  popup.onStart({
    items: [{ title: '起诉状' }, { title: '答辩状' }],
    clientRect,
    command: vi.fn(),
  } as any)
  return popup
}

afterEach(() => {
  document.body.innerHTML = ''
  vi.restoreAllMocks()
})

describe('浮层挂在 body 上，所以样式与定位都不能依赖 scoped CSS', () => {
  it('appends to document.body and pins position:fixed inline', () => {
    mountPopup()
    const el = document.querySelector('.docs-suggestion-popup') as HTMLElement
    expect(el, '浮层必须挂在 body 上，scoped 的 [data-v-xxx] 前缀才可能失效').toBeTruthy()
    expect(el.parentElement).toBe(document.body)
    // 没有这条，下面写的 top/left 对一个 static 元素完全无效
    expect(el.style.position).toBe('fixed')
    expect(el.style.zIndex).toBe('9999')
    // 祖先链上没有任何 scope id —— 这正是 scoped 规则够不到它的原因
    expect(el.closest('[data-v-]')).toBeNull()
  })

  it('renders the selected item and marks exactly one as selected', () => {
    mountPopup()
    const el = document.querySelector('.docs-suggestion-popup') as HTMLElement
    expect(el.textContent).toContain('起诉状')
    expect(el.querySelectorAll('[data-selected="true"]').length).toBe(1)
    expect(el.querySelector('[data-selected="true"]')?.textContent).toBe('起诉状')
  })
})

describe('定位必须钳在视口内', () => {
  it('keeps the popup inside the viewport when the cursor is near the right edge', () => {
    // 视口 1024 宽，光标贴在右缘（left=1000）
    Object.defineProperty(window, 'innerWidth', { value: 1024, configurable: true })
    Object.defineProperty(window, 'innerHeight', { value: 768, configurable: true })
    // jsdom 的 getBoundingClientRect 全是 0，所以这里给浮层一个假尺寸
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
      width: 260, height: 180, top: 0, left: 0, right: 260, bottom: 180,
    } as DOMRect)

    mountPopup(() => rect(1000, 700) as DOMRect)
    const el = document.querySelector('.docs-suggestion-popup') as HTMLElement
    // 修前 left 会是 1000px：浮层右边伸出屏幕 236px
    expect(Number.parseFloat(el.style.left)).toBeLessThanOrEqual(1024 - 260 - 8)
    // 底部同样要钳住：rect.bottom+4 = 704，768-180-8 = 580
    expect(Number.parseFloat(el.style.top)).toBeLessThanOrEqual(768 - 180 - 8)
  })

  it('falls back to a centred position instead of the bottom of the body', () => {
    Object.defineProperty(window, 'innerWidth', { value: 1024, configurable: true })
    Object.defineProperty(window, 'innerHeight', { value: 768, configurable: true })
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
      width: 260, height: 180, top: 0, left: 0, right: 260, bottom: 180,
    } as DOMRect)

    // clientRect() 返回 null：decoration 节点未布局 / pos 越界时会发生
    mountPopup(null)
    const el = document.querySelector('.docs-suggestion-popup') as HTMLElement
    expect(el.style.top).toBe('120px')
    // 居中，而不是留在 body 流末尾（那里 top/left 完全不生效）
    expect(Number.parseFloat(el.style.left)).toBeGreaterThan(0)
    expect(el.style.transform, '兜底分支不许再留 translateX(-50%)').toBe('')
  })
})

describe('Escape / 空列表不许吃掉按键', () => {
  it('does not swallow Enter or Tab when there is nothing to pick', () => {
    const popup = createSuggestionPopup({ renderItem: () => {}, emptyText: '没有匹配' })
    popup.onStart({ items: [], clientRect: null, command: vi.fn() } as any)
    const preventDefault = vi.fn()
    const handled = popup.onKeyDown({ event: { key: 'Enter', preventDefault } } as any)
    // 修前无条件 return true：刚敲出 `【` 还没搜出结果时按回车，
    // 换行插不进去，光标像卡住一样
    expect(handled).toBe(false)
    expect(preventDefault).not.toHaveBeenCalled()
  })

  it('picks the selected item on Enter and closes on Exit', () => {
    const command = vi.fn()
    const popup = createSuggestionPopup({ renderItem: () => {} })
    popup.onStart({ items: [{ title: '起诉状' }], clientRect: null, command } as any)

    popup.onKeyDown({ event: { key: 'ArrowDown', preventDefault: vi.fn() } } as any)
    // 只有一项，ArrowDown 绕回第 0 项
    popup.onKeyDown({ event: { key: 'Enter', preventDefault: vi.fn() } } as any)
    expect(command).toHaveBeenCalledTimes(1)

    popup.onExit()
    expect(document.querySelector('.docs-suggestion-popup')).toBeNull()
  })
})
