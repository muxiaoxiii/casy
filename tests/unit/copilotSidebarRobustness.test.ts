// @vitest-environment jsdom
import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import CopilotSidebar from '../../src/modules/docs/components/CopilotSidebar.vue'

/**
 * CopilotSidebar 的健壮性。
 *
 * `searchResults` 的 prop 类型是裸 `Object`，没有形状校验，调用方完全可以
 * 只传 `{ paragraphs: [...] }`。模板里直接 `searchResults.laws.length` 会抛
 * "Cannot read properties of undefined (reading 'length')"——整个侧栏白屏，
 * 连搜索框都点不到。
 */
describe('CopilotSidebar · 不完整的 searchResults', () => {
  it('缺 laws/cases 键时不白屏，三个分区都按 0 渲染', () => {
    const view = mount(CopilotSidebar, {
      global: { plugins: [ElementPlus] },
      props: {
        searchQuery: '证据',
        searchResults: { paragraphs: [{ id: 'p', title: '证据清单', content: '正文' }] } as never,
      },
    })
    const counts = view.findAll('.section-count').map(el => el.text())
    expect(counts).toEqual(['1', '0', '0'])
    expect(view.text()).toContain('未找到相关法条')
    expect(view.text()).toContain('未找到相关判例')
    view.unmount()
  })

  it('searchResults 整个缺省时也不白屏', () => {
    const view = mount(CopilotSidebar, {
      global: { plugins: [ElementPlus] }, props: { searchQuery: '证据' } })
    const counts = view.findAll('.section-count').map(el => el.text())
    expect(counts).toEqual(['0', '0', '0'])
    view.unmount()
  })

  it('三个键都不是数组时按 0 渲染', () => {
    const view = mount(CopilotSidebar, {
      global: { plugins: [ElementPlus] },
      props: {
        searchQuery: '证据',
        searchResults: { paragraphs: 'nope', laws: null, cases: 42 } as never,
      },
    })
    const counts = view.findAll('.section-count').map(el => el.text())
    expect(counts).toEqual(['0', '0', '0'])
    view.unmount()
  })
})

describe('CopilotSidebar · 相关度分数', () => {
  function scoreOf(score: unknown): string {
    const view = mount(CopilotSidebar, {
      global: { plugins: [ElementPlus] },
      props: {
        searchQuery: '证据',
        searchResults: {
          paragraphs: [{ id: 'p', title: '证据清单', content: '正文', score }],
          laws: [],
          cases: [],
        } as never,
      },
    })
    const el = view.find('.card-score')
    const text = el.exists() ? el.text() : ''
    view.unmount()
    return text
  }

  it('NaN 不印成 "NaN"', () => {
    // 原来只查 typeof === 'number'，NaN 会走到 NaN.toFixed(2) → "NaN"
    expect(scoreOf(Number.NaN)).toBe('')
  })

  it('Infinity 不印成 "Infinity"', () => {
    expect(scoreOf(Number.POSITIVE_INFINITY)).toBe('')
  })

  it('后端偶发把分数序列化成字符串时不印成 "NaN"', () => {
    expect(scoreOf('0.42')).toBe('')
  })

  it('负数按 0% 显示，不出现 "-3%"', () => {
    expect(scoreOf(-0.03)).toBe('0%')
  })

  it('正常小数映射为百分比', () => {
    expect(scoreOf(0.42)).toBe('42%')
  })

  it('大于等于 1 的值保留两位小数', () => {
    expect(scoreOf(3.14159)).toBe('3.14')
  })

  it('0 显示 0%', () => {
    expect(scoreOf(0)).toBe('0%')
  })
})

describe('CopilotSidebar · 检索失败横幅', () => {
  it('有失败原因且不在检索中时显示横幅', () => {
    const view = mount(CopilotSidebar, {
      global: { plugins: [ElementPlus] },
      props: { searchQuery: '证据', searchError: 'fts5 索引损坏' },
    })
    expect(view.find('.sidebar-search-error').exists()).toBe(true)
    expect(view.text()).toContain('fts5 索引损坏')
    view.unmount()
  })

  it('检索进行中不显示失败横幅（旧错误不该抢最新一次的状态）', () => {
    const view = mount(CopilotSidebar, {
      global: { plugins: [ElementPlus] },
      props: { searchQuery: '证据', searchError: '上一次失败了', searching: true },
    })
    expect(view.find('.sidebar-search-error').exists()).toBe(false)
    view.unmount()
  })

  it('没有失败原因时不显示横幅', () => {
    const view = mount(CopilotSidebar, {
      global: { plugins: [ElementPlus] }, props: { searchQuery: '证据' } })
    expect(view.find('.sidebar-search-error').exists()).toBe(false)
    view.unmount()
  })
})
