// @vitest-environment jsdom
/**
 * AI 对话面板 @ 引用选择器的两个缺陷。
 *
 * 1. 类型坍缩：global_search 的 item_type 有五种（case / hearing / deadline /
 *    knowledge / file），旧代码 `r.itemType === 'file' ? 'file' : 'knowledge'`
 *    把案件也标成 knowledge。而 context_refs 的 "knowledge" 臂按
 *    knowledge_items.id 查——案件 id 永远查不中，resolve_one 返回 Ok(None)，
 *    build_controlled_context 只 log::debug! 一行。结果是模型侧零上下文注入，
 *    chip 上还写着错误的"知识"标签，"引用来源"里也看不到这一项。
 *
 * 2. 引用数量不设上限：context_refs::MAX_REFS = 10，后端直接 take(10)。
 *    提示条却照报"已引用 14 项上下文"，第 11 项起既不解析也不出现在 usedRefs 里。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { ref } from 'vue'

const globalSearch = vi.fn(async () => ({ ok: true, data: [] as Array<Record<string, unknown>> }))
const searchTasks = vi.fn(async () => ({ ok: true, data: [] }))
const searchCases = vi.fn(async () => ({ ok: true, data: [] }))

vi.mock('../../src/core/tauriBridge', () => ({
  tauriCallSafe: vi.fn(async (command: string) => {
    if (command === 'global_search') return globalSearch()
    if (command === 'search_tasks') return searchTasks()
    if (command === 'search_cases') return searchCases()
    return { ok: true, data: [] }
  }),
  tauriCall: vi.fn(async () => []),
}))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    getProviders: () => [],
    getTools: () => [],
    getTool: () => undefined,
    getToolPolicy: () => ({ disabled: [], writeApproval: {} }),
    executeTool: vi.fn(async () => ({ ok: true, data: {} })),
    emit: () => {},
    on: () => () => {},
    replaceProviders: () => {},
  },
}))

vi.mock('../../src/core/ai/tool-caller', () => ({
  aiToolCaller: {
    setModel: () => {},
    chatWithTools: vi.fn(async () => ({
      content: '答复', toolCalls: [], toolResults: [], proposals: [], usedRefs: [],
    })),
    getPendingProposal: () => undefined,
    discardProposal: () => {},
    approveProposalAndExecute: vi.fn(async () => ({ ok: true })),
  },
}))

import AIChatPanel from '../../src/modules/ai/components/AIChatPanel.vue'

let wrapper: ReturnType<typeof mount> | undefined

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  vi.clearAllMocks()
})

beforeEach(() => {
  globalSearch.mockImplementation(async () => ({ ok: true, data: [] }))
  searchTasks.mockImplementation(async () => ({ ok: true, data: [] }))
  searchCases.mockImplementation(async () => ({ ok: true, data: [] }))
})

// el-input 必须渲染真的 textarea：桩成 true 时不渲染默认插槽，
// v-model 编译成 modelValue + onUpdate:modelValue，setValue 就没有落脚点。
// 面板的 getTextarea() 读的是 inputRef.value?.textarea（Element Plus 对
// type="textarea" 暴露的内层 DOM 节点），所以桩里必须把这个名字暴露出来，
// 否则 syncMentionState 第一行就 return，整个 @ 链路不会启动。
const elInputStub = {
  // 注意 ref 名必须是 setup 返回的那个键名：字符串 ref 命中 setupState 同名属性时才
  // 写进返回的 ref，否则只落到 owner.refs 上，面板的 getTextarea() 读到的还是 null，
  // syncMentionState 第一行就 return——整个 @ 链路静默不启动。
  // onInput 还必须回吐 update:modelValue，否则 v-model 不更新 inputMessage，
  // syncMentionState 里 slice(0, caret) 永远拿到空串，lastIndexOf('@') 恒为 -1。
  template:
    '<textarea ref="textarea" :value="modelValue" @input="onInput" ' +
    '@keyup="$emit(\'keyup\', $event)" @keydown="$emit(\'keydown\', $event)" ' +
    '@click="$emit(\'click\', $event)"></textarea>',
  props: ['modelValue'],
  emits: ['update:modelValue', 'input', 'keyup', 'keydown', 'click'],
  setup(_, { emit }) {
    const textarea = ref(null)
    // 必须两个都发：v-model 走 update:modelValue，而面板的 @input="syncMentionState"
    // 挂在组件上、桩里又声明了 emits: ['input']，这个监听就只认 $emit('input')。
    // 只发 update:modelValue 的话输入框有值、@ 链路却永远不启动。
    return {
      textarea,
      onInput: (e) => {
        emit('update:modelValue', e.target.value)
        emit('input', e)
      },
    }
  },
}

const stubs = {
  'el-input': elInputStub,
  'el-select': true,
  'el-option': true,
  'el-button': true,
  'el-icon': true,
  'el-tag': true,
  'el-link': true,
  'el-switch': true,
  'el-radio-group': true,
  'el-radio-button': true,
  EmptyState: { template: '<div class="empty-stub"><slot/></div>' },
  ProposalDiffCard: true,
}

function mountPanel() {
  return mount(AIChatPanel, {
    global: {
      stubs,
      directives: { loading: () => {} },
      mocks: { $route: { query: {} }, $router: { push: () => {} } },
    },
  })
}

/** 直接把面板的 mention 搜索跑一遍，绕开输入框事件 */
async function search(query: string) {
  const vm = wrapper!.vm as unknown as { runMentionSearch?: (q: string) => Promise<void> }
  // <script setup> 不暴露内部函数，改用 textarea 输入触发真实链路
  const ta = wrapper!.find('textarea')
  await ta.setValue('@' + query)
  // syncMentionState 读的是 ta.selectionStart；jsdom 里它默认是 0，
  // 光标停在 0 时 before 是空串，lastIndexOf('@') 直接 -1 → 立刻 closeMention。
  const el = ta.element as HTMLTextAreaElement
  el.selectionStart = el.selectionEnd = el.value.length
  await ta.trigger('input')
  await new Promise(r => setTimeout(r, 260))
  await flushPromises()
}

describe('AIChatPanel · @ 引用类型', () => {
  it('案件结果保留 case 类型，不坍缩成 knowledge', async () => {
    globalSearch.mockImplementation(async () => ({
      ok: true,
      data: [{ id: 'case-1', title: '张三诉李四', itemType: 'case', category: 'patent' }],
    }))
    wrapper = mountPanel()
    await flushPromises()
    await search('张三')

    const vm = wrapper!.vm as unknown as { refChips: Array<{ kind: string; id: string }> }
    // 选中第一条，看 chip 上的 kind
    await (wrapper!.vm as unknown as { pickMention: (i: unknown) => void }).pickMention(
      (wrapper!.vm as unknown as { mention: { results: Array<{ kind: string; id: string; title: string }> } }).mention.results[0],
    )
    expect(vm.refChips).toEqual([{ kind: 'case', id: 'case-1', title: '张三诉李四' }])
  })

  it('hearing / deadline 类型不进候选（后端根本不解析这两个 kind）', async () => {
    globalSearch.mockImplementation(async () => ({
      ok: true,
      data: [
        { id: 'h-1', title: '庭期一', itemType: 'hearing', category: null },
        { id: 'd-1', title: '期限一', itemType: 'deadline', category: null },
        { id: 'k-1', title: '笔记一', itemType: 'knowledge', category: 'method' },
      ],
    }))
    wrapper = mountPanel()
    await flushPromises()
    await search('一')

    const results = (wrapper!.vm as unknown as { mention: { results: Array<{ kind: string; id: string }> } }).mention.results
    expect(results.map(r => r.kind)).toEqual(['knowledge'])
    expect(results.map(r => r.id)).toEqual(['k-1'])
  })

  it('三路搜索全失败时报错，不渲染成"无匹配结果"', async () => {
    globalSearch.mockImplementation(async () => ({ ok: false, error: 'CAS-6001|库被锁' }))
    searchTasks.mockImplementation(async () => ({ ok: false, error: 'CAS-6001|库被锁' }))
    searchCases.mockImplementation(async () => ({ ok: false, error: 'CAS-6001|库被锁' }))
    wrapper = mountPanel()
    await flushPromises()
    await search('anything')

    const mention = (wrapper!.vm as unknown as { mention: { error: string; results: unknown[] } }).mention
    expect(mention.error).toContain('库被锁')
    expect(mention.results).toEqual([])
    expect(wrapper!.text()).toContain('搜索失败')
    expect(wrapper!.text()).not.toContain('无匹配结果')
  })

  it('引用数量达到 10 后不再添加（后端 MAX_REFS=10，多出来的静默丢弃）', async () => {
    // 单路 global_search 被 slice(0,6) 砍到 6 条，凑不满 10。三路一起给：
    // 6 + 5 + 5 = 16 条候选，mention.results 再 slice(0,12) → 12 条，
    // 依次 pick 时第 11、12 条应被前端的 10 项上限挡住。
    const many = Array.from({ length: 6 }, (_, i) => ({
      id: `k-${i}`, title: `笔记${i}`, itemType: 'knowledge', category: null,
    }))
    globalSearch.mockImplementation(async () => ({ ok: true, data: many }))
    searchTasks.mockImplementation(async () => ({
      ok: true,
      data: Array.from({ length: 5 }, (_, i) => ({ id: `t-${i}`, taskName: `任务${i}`, dueDate: null })),
    }))
    searchCases.mockImplementation(async () => ({
      ok: true,
      data: Array.from({ length: 5 }, (_, i) => ({ id: `c-${i}`, caseName: `案件${i}`, clientName: null })),
    }))
    wrapper = mountPanel()
    await flushPromises()
    await search('一')

    const vm = wrapper!.vm as unknown as {
      mention: { results: Array<{ kind: string; id: string; title: string }> }
      refChips: Array<{ kind: string; id: string }>
    }
    expect(vm.mention.results.length).toBe(12)
    for (const item of vm.mention.results) {
      ;(wrapper!.vm as unknown as { pickMention: (i: unknown) => void }).pickMention(item)
    }
    expect(vm.refChips).toHaveLength(10)
  })

  it('弹窗已关后迟到的搜索结果不回填（竞态防护）', async () => {
    // 用户输入 @ 后 200ms 内按了 Esc：弹窗关了，但三个 search 还在飞。
    // 旧代码在回填前不检查 visible，迟到的响应会把 results 塞回去——
    // 下一次 syncMentionState 把 visible 置 true 时，屏幕上是上一次查询的旧结果，
    // 而且 200ms 内还能被 Enter 选中一个用户根本没搜的东西。
    let resolveSearch: ((v: unknown) => void) | undefined
    globalSearch.mockImplementation(() => new Promise((res) => { resolveSearch = res }))
    wrapper = mountPanel()
    await flushPromises()
    const ta = wrapper!.find('textarea')
    await ta.setValue('@张三')
    const el = ta.element as HTMLTextAreaElement
    el.selectionStart = el.selectionEnd = el.value.length
    await ta.trigger('input')
    // 先让 200ms 防抖真的把搜索发出去（三个 search 进入飞行状态），再按 Esc
    await new Promise(r => setTimeout(r, 230))
    expect(globalSearch).toHaveBeenCalled()
    await ta.trigger('keydown', { key: 'Escape' })

    const vm = wrapper!.vm as unknown as { mention: { visible: boolean; results: unknown[] } }
    expect(vm.mention.visible).toBe(false)

    resolveSearch!({ ok: true, data: [{ id: 'k-1', title: '迟到的结果', itemType: 'knowledge' }] })
    await flushPromises()

    expect(vm.mention.visible).toBe(false)
    expect(vm.mention.results).toEqual([])
  })
})
