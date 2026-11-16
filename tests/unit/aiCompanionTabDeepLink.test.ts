// @vitest-environment jsdom
/**
 * AICompanionView 的 tab 深链 —— 修好后不能被 refreshTools 弹回去。
 *
 * 守住的边界（本模块 P1，100% 可复现）：
 *   validTabs 是个 computed，每次求值返回**新的数组字面量**；refreshTools() 又是
 *   无条件 `tools.value = casyContext.getTools().filter(...)`（新数组引用）。
 *   于是 tools 换引用 → toolStats 重算 → validTabs 重算 → 那个多源 watch
 *   `[() => route.query.tab, validTabs]` 按元素 Object.is 比较，新数组恒判定为"变了"
 *   → 回调第一行 `if (validTabs.value.includes(tab)) activeTab.value = tab`
 *   把 **URL 里的旧 tab** 重新盖回用户刚选中的 tab。activeTab 从不回写 URL，
 *   所以这个覆盖看不出来源。
 *
 *   触发点：onMounted 里的 `setTimeout(refreshTools, 600)`（确定性）、
 *   `tools:policy-changed`（设置页改工具策略）。
 *
 *   症状：从「决策复核」横幅进 /ai?tab=decisions，点「AI 对话」，
 *   600ms 后被无条件弹回「决策记录」；每次改工具策略也重现。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { createPinia } from 'pinia'
import { createRouter, createWebHashHistory } from 'vue-router'
import ElementPlus from 'element-plus'
import i18n from '../../src/locales'

const state = vi.hoisted(() => ({ tools: [] as any[] }))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    on: () => () => {},
    emit: () => {},
    getTools: () => state.tools,
    settings: {
      aiConfig: vi.fn().mockResolvedValue({ ok: true, data: { mode: 'ollama', dailyLimit: 50 } }),
      aiUsage: vi.fn().mockResolvedValue({ ok: true, data: { usedToday: 1 } }),
    },
    ai: {
      todayRecommendations: vi.fn().mockResolvedValue({ ok: true, data: { recommendations: [], followupSuggestions: [] } }),
      learningAnalysis: vi.fn().mockResolvedValue({ ok: true, data: null }),
      pendingMemories: vi.fn().mockResolvedValue({ ok: true, data: [] }),
      pendingInsights: vi.fn().mockResolvedValue({ ok: true, data: [] }),
      listSummaries: vi.fn().mockResolvedValue({ ok: true, data: [] }),
    },
  },
}))

let wrapper: VueWrapper | undefined

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  state.tools = []
  vi.clearAllMocks()
})

/** 带写策略的工具：toolStats/validTabs 只在有这类工具时才多出 'tools' 页签 */
function writeTools(n: number) {
  return Array.from({ length: n }, (_, i) => ({
    name: `write_tool_${i}`,
    description: '写',
    category: 'tasks',
    policy: { write: true, level: 'L2' },
    parameters: { type: 'object', properties: {} },
    execute: vi.fn(),
  }))
}

async function mountWith(query: string) {
  const router = createRouter({
    history: createWebHashHistory(),
    routes: [{ path: '/ai', name: 'ai', component: { template: '<div/>' } }],
  })
  await router.push('/ai' + query)
  await router.isReady()
  const mod = await import('../../src/modules/ai/views/AICompanionView.vue')
  wrapper = mount(mod.default, {
    global: {
      plugins: [createPinia(), ElementPlus, i18n, router],
      stubs: { AIChatPanel: true, AIAuditView: true, DecisionsView: true, Teleport: true },
    },
  })
  for (let i = 0; i < 30; i += 1) await flushPromises()
  return wrapper
}

describe('AICompanionView 深链 tab 不会被 refreshTools 弹回', () => {
  it('keeps the user-selected tab when the 600ms fallback re-reads the SAME tool set', async () => {
    vi.useFakeTimers()
    try {
      // 关键：进场时工具**已经就绪**。此时 validTabs 已经是含 'tools' 的那一档，
      // 600ms 兜底 refreshTools 读到的还是同样两个工具。
      // 修前：无条件赋新数组 → validTabs 换引用 → watch 必然重跑 →
      //       activeTab 被 route.query.tab（decisions）盖回去。
      state.tools = writeTools(2)
      const w = await mountWith('?tab=decisions')
      expect(w.vm.activeTab).toBe('decisions')

      w.vm.activeTab = 'chat'
      await flushPromises()
      expect(w.vm.activeTab).toBe('chat')

      await vi.advanceTimersByTimeAsync(700)
      await flushPromises()
      expect(w.vm.activeTab, '工具集没变，600ms 兜底刷新不该把 tab 弹回 URL').toBe('chat')
    } finally {
      vi.useRealTimers()
    }
  })

  it('still applies the deep link when the tool set genuinely appears', async () => {
    vi.useFakeTimers()
    try {
      // 反向兜底：进场时没有工具（插件系统异步初始化，toolStats.total === 0），
      // 深链 /ai?tab=tools 本该无效（那一档 validTabs 里没有 tools）→ 落 chat。
      // 插件就绪后工具真的出现，validTabs 真的变了 —— 这时**应该**重新应用 URL。
      // （这正是原注释 :60-62 描述的场景，不能一起修坏。）
      state.tools = []
      const w = await mountWith('?tab=tools')
      expect(w.vm.activeTab).toBe('chat')

      state.tools = writeTools(2)
      await vi.advanceTimersByTimeAsync(700)
      await flushPromises()
      expect(w.vm.activeTab, '工具真的就绪了，深链要生效').toBe('tools')
    } finally {
      vi.useRealTimers()
    }
  })
})
