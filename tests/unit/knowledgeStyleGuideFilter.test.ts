// @vitest-environment jsdom
/**
 * KnowledgeStyleGuide「知识条目」列表的筛选口径。
 *
 * 守住的边界：`item.category === activeStyle.value` 两个词汇集根本不相交。
 * activeStyle 的取值是**文书类型**（complaint / defense_brief / legal_opinion /
 * lawyer_letter / reply_brief，与 WritingView 的文书类型下拉同一套），而
 * knowledge_items.category 的全集是**6 个职能分类**（inspiration / method /
 * reference / question / experience / log）。src/ 下没有任何一处会把 category
 * 写成那五个文书类型，后端 v23 起 category 也没有 CHECK
 * （src-tauri/src/db/schema.rs:481）。→ 五个页签下的列表**恒定**为空。
 *
 * 现在按标题 / 标签 / 正文匹配风格名。这三个用例钉住"匹配得到"与
 * "不相关的不出现"。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { createPinia } from 'pinia'
import ElementPlus from 'element-plus'
import i18n from '../../src/locales'

const state = vi.hoisted(() => ({ list: vi.fn() }))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    on: () => () => {},
    emit: () => {},
    knowledge: { list: state.list },
  },
}))

let wrapper: VueWrapper | undefined

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  vi.clearAllMocks()
})

const ITEMS = [
  { id: 'k1', title: '起诉状写作要点', content: '诉讼请求要明确', tags: '民事起诉', category: 'method' },
  { id: 'k2', title: '代理词结构', content: '论证分三层', tags: '庭审', category: 'experience' },
  { id: 'k3', title: '答辩状时效抗辩', content: '注意三年时效', tags: '', category: 'reference' },
  { id: 'k4', title: '通用检索技巧', content: '先用案号再用法条', tags: 'method', category: 'method' },
]

async function setup() {
  state.list.mockResolvedValue({ ok: true, data: ITEMS })
  const mod = await import('../../src/modules/knowledge/views/KnowledgeStyleGuide.vue')
  wrapper = mount(mod.default, {
    global: { plugins: [createPinia(), ElementPlus, i18n] },
    directives: { loading: () => {} },
  })
  for (let i = 0; i < 20; i += 1) await flushPromises()
  return wrapper
}

describe('文书风格指南的知识条目筛选', () => {
  it('matches on the style label, so a 起诉状-titled entry really shows up', async () => {
    const w = await setup()
    expect(w.vm.activeStyle).toBe('complaint')
    // 修前 filter(item => item.category === 'complaint') → 恒定 0 条
    expect(w.vm.filteredKnowledge.map((i: any) => i.id)).toEqual(['k1'])
  })

  it('switches the list when the style tab changes', async () => {
    const w = await setup()
    w.vm.selectStyle('reply_brief')
    await flushPromises()
    expect(w.vm.filteredKnowledge.map((i: any) => i.id)).toEqual(['k3'])

    w.vm.selectStyle('defense_brief')
    await flushPromises()
    expect(w.vm.filteredKnowledge.map((i: any) => i.id)).toEqual(['k2'])
  })

  it('does not leak unrelated entries into a style tab', async () => {
    const w = await setup()
    // k4 的 category 是 method（一个合法职能分类），但标题/标签/正文都不含
    // "起诉状"/"complaint"，不该出现在起诉状页签下
    expect(w.vm.filteredKnowledge.map((i: any) => i.id)).not.toContain('k4')
    w.vm.selectStyle('legal_opinion')
    await flushPromises()
    // 法律意见这一档没有任何条目 → 空态（文案不再指向不存在的右键菜单）
    expect(w.vm.filteredKnowledge).toEqual([])
    expect(w.text()).toContain('暂无法律意见风格的知识条目')
  })
})
