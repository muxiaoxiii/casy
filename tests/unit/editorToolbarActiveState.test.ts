// @vitest-environment jsdom
/**
 * EditorToolbar 的 `active(id)` —— 对齐三兄弟的高亮判据。
 *
 * 守住的边界：`active('left')` 原来走 `editor.isActive('left')`，
 * 那是在 schema 里找一个**名叫 "left" 的节点/标记**——不存在，于是恒为 false。
 * 点了"居中"按钮从来不高亮，用户不知道当前是对齐状态还是没点上。
 * TextAlign 把 textAlign 挂成 paragraph/heading 的全局属性，
 * 正确判据是 `isActive({ textAlign: 'left' })`。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { createPinia } from 'pinia'
import ElementPlus from 'element-plus'
import i18n from '../../src/locales'

vi.mock('../../src/core/plugin/context', () => ({ casyContext: { on: () => () => {}, emit: () => {} } }))

let wrapper: VueWrapper | undefined
afterEach(() => { wrapper?.unmount(); wrapper = undefined })

/** 一个只回答 isActive 的假 editor：按传入的查询对象判定 */
function fakeEditor(activeQueries: unknown[]) {
  return {
    chain: () => {
      const chain: any = new Proxy(() => chain, {
        get: (_t, prop) => (prop === 'run' ? () => true : () => chain),
        apply: () => chain,
      })
      return chain
    },
    focus: () => {},
    can: () => ({ undo: () => true, redo: () => true }),
    // 忠实复刻 tiptap 的两种签名：
    //   isActive(name)                  → 按节点/标记名判定
    //   isActive(name, attrs)           → 按 attrs 判定（节点名也要求匹配）
    //   isActive(attrs)                  → 纯属性匹配（TextAlign 走这条）
    isActive: (nameOrAttrs: unknown, attrs?: unknown) => {
      if (attrs !== undefined) {
        return activeQueries.some(
          (q) => typeof q === 'object' && q !== null && JSON.stringify(q) === JSON.stringify(attrs),
        )
      }
      return activeQueries.some((q) => JSON.stringify(q) === JSON.stringify(nameOrAttrs))
    },
  }
}

describe('EditorToolbar 对齐按钮的高亮判据', () => {
  it('treats left/center/right as textAlign attributes, not node names', async () => {
    const EditorToolbar = (await import('../../src/shared/editor/EditorToolbar.vue')).default
    const editor = fakeEditor([{ textAlign: 'center' }])
    wrapper = mount(EditorToolbar, {
      props: { editor: editor as any },
      global: { plugins: [createPinia(), ElementPlus, i18n] },
    })
    await flushPromises()

    // 修前 isActive('center') → false，三个按钮一个都不亮
    expect(wrapper.vm.active('center')).toBe(true)
    expect(wrapper.vm.active('left')).toBe(false)
    expect(wrapper.vm.active('right')).toBe(false)
  })

  it('still uses the heading matcher for H1-H4 and the node/mark matcher otherwise', async () => {
    const EditorToolbar = (await import('../../src/shared/editor/EditorToolbar.vue')).default
    const editor = fakeEditor([{ level: 2 }, 'bold'])
    wrapper = mount(EditorToolbar, {
      props: { editor: editor as any },
      global: { plugins: [createPinia(), ElementPlus, i18n] },
    })
    await flushPromises()

    expect(wrapper.vm.active('heading2')).toBe(true)
    expect(wrapper.vm.active('heading3')).toBe(false)
    expect(wrapper.vm.active('bold')).toBe(true)
    expect(wrapper.vm.active('italic')).toBe(false)
  })
})
