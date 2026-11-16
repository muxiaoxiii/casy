// @vitest-environment jsdom
/**
 * 知识抽屉（KnowledgeSidebar）的检索与拖拽载荷。
 *
 * 这个文件守着两个 P0 级契约缺陷：
 *   1. `item.item_type` —— GlobalSearchResult 的线上键名是 `itemType`
 *      （bindings.ts:677 + Rust `#[serde(rename_all = "camelCase")]`）。
 *      写错键名的后果不是显示错一个标签：拖拽载荷 JSON.stringify 会把
 *      `type: undefined` 整个键丢掉，LegalEditor 于是走 else 分支，
 *      往文书里插一条 `data-ref-type="undefined"` 的死锚点。
 *   2. 检索失败时不清空候选 —— 上一次的结果留在屏幕上，没有任何错误提示，
 *      用户会以为那就是本次检索的答案。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'

const searchMock = vi.fn(async () => ({ ok: true, data: [] as Array<Record<string, unknown>> }))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    knowledge: {
      globalSearch: (...args: unknown[]) => searchMock(...(args as [string])),
    },
  },
}))

// mdBridge 会拉进 DOMPurify；这里只关心载荷与空态，打桩即可
vi.mock('../../src/shared/markdown/mdBridge', () => ({
  sanitizeInlineHtml: (raw: string) => raw,
}))

import KnowledgeSidebar from '../../src/modules/knowledge/components/KnowledgeSidebar.vue'

let wrapper: ReturnType<typeof mount> | undefined

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  vi.useRealTimers()
  document.body.innerHTML = ''
})

beforeEach(() => {
  vi.clearAllMocks()
  searchMock.mockImplementation(async () => ({ ok: true, data: [] }))
})

function render() {
  wrapper = mount(KnowledgeSidebar, {
    global: {
      stubs: {
        // v-model 在组件上编译成 modelValue + onUpdate:modelValue，
        // 只 emit 'input' 的话 searchQuery 永远不更新（el-input 额外支持的 @input 是另一回事）
        'el-input': {
          template: '<input :value="modelValue" @input="$emit(\'update:modelValue\', $event.target.value)" />',
          props: ['modelValue'],
          emits: ['update:modelValue'],
        },
        'el-icon': true,
        'el-button': true,
        'el-tag': { template: '<span class="el-tag-stub"><slot/></span>', props: ['size', 'type', 'effect'] },
        'el-alert': { template: '<div class="el-alert-stub">{{ title }}<slot/></div>', props: ['title', 'type', 'closable'] },
      },
      directives: { loading: () => {} },
    },
  })
  return wrapper
}

const fileHit = { itemType: 'file', id: 'f1', title: '判决书.pdf', category: '民事判决书', snippet: '命中片段' }
const noteHit = { itemType: 'knowledge', id: 'k1', title: '无效宣告答辩思路', category: 'method', snippet: '命中片段' }

describe('KnowledgeSidebar · 拖拽载荷', () => {
  it('案卷文件的标签与拖拽类型都用 itemType（camelCase），不是 item_type', async () => {
    searchMock.mockImplementation(async () => ({ ok: true, data: [fileHit, noteHit] }))
    const w = render()
    const input = w.find('input')
    await input.setValue('判决')
    await new Promise((r) => setTimeout(r, 350))
    await flushPromises()

    // 案卷必须是绿色 success 标签 + "案卷" 文案；写错键名时会显示成蓝色的"知识"
    expect(w.findAll('.el-tag-stub').length).toBe(2)
    expect(w.text()).toContain('案卷')
    expect(w.text()).toContain('知识')

    // 关键：拖拽载荷必须带上 type，否则 JSON.stringify 会把这个键整个丢掉
    const transferred: Record<string, string> = {}
    const dataTransfer = {
      setData: (key: string, value: string) => { transferred[key] = value },
      effectAllowed: '',
    }
    const card = w.findAll('.ks-result-item')[0]
    await card.trigger('dragstart', { dataTransfer })
    const payload = JSON.parse(transferred['application/x-casy-reference'])
    expect(payload).toMatchObject({ type: 'file', id: 'f1', title: '判决书.pdf' })
    expect('type' in payload).toBe(true)
  })

  it('知识条目的拖拽类型是 knowledge（编辑器据此走 insertBlockReference）', async () => {
    searchMock.mockImplementation(async () => ({ ok: true, data: [noteHit] }))
    const w = render()
    await w.find('input').setValue('无效')
    await new Promise((r) => setTimeout(r, 350))
    await flushPromises()

    const transferred: Record<string, string> = {}
    await w.find('.ks-result-item').trigger('dragstart', {
      dataTransfer: { setData: (k: string, v: string) => { transferred[k] = v }, effectAllowed: '' },
    })
    expect(JSON.parse(transferred['application/x-casy-reference']).type).toBe('knowledge')
  })
})

describe('KnowledgeSidebar · 失败与空态', () => {
  it('检索失败时给出错误并清空候选，而不是留着上一次的结果', async () => {
    searchMock.mockImplementation(async () => ({ ok: true, data: [noteHit] }))
    const w = render()
    await w.find('input').setValue('无效')
    await new Promise((r) => setTimeout(r, 350))
    await flushPromises()
    expect(w.findAll('.ks-result-item').length).toBe(1)

    searchMock.mockImplementation(async () => ({ ok: false, error: 'CAS-2001|检索服务不可用' }))
    await w.find('input').setValue('另一个词')
    await new Promise((r) => setTimeout(r, 350))
    await flushPromises()

    expect(w.findAll('.ks-result-item').length).toBe(0)
    expect(w.text()).toContain('检索服务不可用')
  })

  it('区分"还没搜过"和"搜过了但没命中"', async () => {
    const w = render()
    await flushPromises()
    expect(w.text()).toContain('输入关键词开始检索')

    searchMock.mockImplementation(async () => ({ ok: true, data: [] }))
    await w.find('input').setValue('不存在的词')
    await new Promise((r) => setTimeout(r, 350))
    await flushPromises()
    expect(w.text()).toContain('没有匹配的知识或案卷')
    expect(w.text()).not.toContain('输入关键词开始检索')
  })

  it('卸载后防抖定时器不再触发检索', async () => {
    const w = render()
    await w.find('input').setValue('判决')
    w.unmount()
    wrapper = undefined
    await new Promise((r) => setTimeout(r, 350))
    await flushPromises()
    expect(searchMock).not.toHaveBeenCalled()
  })
})
