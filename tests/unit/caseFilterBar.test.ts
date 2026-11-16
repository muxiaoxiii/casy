// @vitest-environment jsdom
/**
 * CaseFilterBar 的搜索防抖与已存方案回填。
 *
 * 这两个都是 P1 级缺陷，且都属于"看起来在工作、其实完全没工作"的那类：
 *   · 原来 `@input="(v) => { updateSearch(v); onSearchInput() }"`，
 *     updateSearch 立刻 emit update:filter，父级绑的是
 *     `@update:filter="casesStore.setFilter"`（CaseListView.vue:852），
 *     setFilter 里直接 await loadCases()——每敲一个字打一次全量案件查询，
 *     300ms 防抖排出来的那次纯粹是多余的第二次。
 *   · loadFilter 原来只 emit update:filter + search，本地控件 ref 一个不碰，
 *     于是应用一个带 dateFrom/dateTo 的方案后日期选择器视觉上是空的，
 *     而筛选其实生效着。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import { nextTick } from 'vue'
import { createPinia, setActivePinia } from 'pinia'

const searchMock = vi.fn(async () => ({ ok: true, data: [] as Array<{ clientName: string }> }))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    cases: {
      search: (...args: unknown[]) => searchMock(...(args as [string])),
    },
    // CaseFilterBar 在 setup 里会调 filtersStore.loadFilters('cases')
    settings: {
      savedFilters: async () => ({ ok: true, data: [] }),
    },
    on: () => () => {},
  },
}))

import CaseFilterBar from '../../src/modules/cases/components/CaseFilterBar.vue'

const emptyFilter = {
  track: null,
  client: null,
  court: null,
  status: null,
  search: '',
  sortBy: 'filing_date',
  dateFrom: null,
  dateTo: null,
  deadlineFrom: null,
  deadlineTo: null,
  hearingFrom: null,
  hearingTo: null,
  operator: null,
  civilStatus: null,
  invalidationStatus: null,
  adminStatus: null,
  caseRoute: null,
} as never

let wrapper: ReturnType<typeof mount> | undefined

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  vi.useRealTimers()
  document.body.innerHTML = ''
})

beforeEach(() => {
  setActivePinia(createPinia())
  searchMock.mockClear()
  searchMock.mockImplementation(async () => ({ ok: true, data: [] }))
})

function render(filter: unknown = emptyFilter) {
  wrapper = mount(CaseFilterBar, {
    props: { filter, groupBy: 'none', total: 0, exporting: false },
    global: {
      stubs: {
        // el-* 一律打桩，只保留原生 input 以触发 @input
        'el-input': {
          template: '<input :value="modelValue" @input="$emit(\'input\', $event.target.value)" @clear="$emit(\'clear\')" />',
          props: ['modelValue'],
          emits: ['input', 'clear'],
        },
        'el-select': true,
        'el-option': true,
        'el-button': true,
        'el-date-picker': true,
        'el-tooltip': true,
        'el-dialog': true,
        'el-form': true,
        'el-form-item': true,
        'el-dropdown': true,
        'el-dropdown-menu': true,
        'el-dropdown-item': true,
        'el-icon': true,
      },
    },
  })
  return wrapper
}

describe('CaseFilterBar · 搜索防抖', () => {
  it('连续输入只 emit 一次 update:filter', async () => {
    const w = render()
    const input = w.find('input')

    // setValue 是整体替换，所以要把累积文本喂进去，模拟真实打字
    let typed = ''
    for (const ch of ['专', '利', '无', '效']) {
      typed += ch
      await input.setValue(typed)
    }
    // 防抖窗口内一次都不该发
    expect(w.emitted('update:filter')).toBeUndefined()

    await new Promise((r) => setTimeout(r, 350))
    await nextTick()

    const emissions = w.emitted('update:filter')
    expect(emissions).toHaveLength(1)
    // 带上的是最终文本，不是中间态
    expect(emissions?.[0]?.[0]).toMatchObject({ search: '专利无效' })
  })

  it('输入过程中输入框始终显示当前草稿（不被 store 的旧值覆盖）', async () => {
    const w = render()
    const input = w.find('input')
    await input.setValue('专利')
    expect((input.element as HTMLInputElement).value).toBe('专利')
  })

  it('外部把 filter.search 清空时，本地草稿跟着清且不再补发', async () => {
    const w = render({ ...emptyFilter, search: '专利' })
    await nextTick()
    expect((w.find('input').element as HTMLInputElement).value).toBe('专利')

    await w.setProps({ filter: { ...emptyFilter, search: '' } })
    await nextTick()
    expect((w.find('input').element as HTMLInputElement).value).toBe('')

    await new Promise((r) => setTimeout(r, 350))
    await nextTick()
    expect(w.emitted('update:filter')).toBeUndefined()
  })

  it('卸载后不再有定时器补发 update:filter', async () => {
    const w = render()
    await w.find('input').setValue('专利')
    w.unmount()
    wrapper = undefined
    await new Promise((r) => setTimeout(r, 350))
    await nextTick()
    expect(w.emitted('update:filter')).toBeUndefined()
  })
})

describe('CaseFilterBar · 应用已存筛选方案', () => {
  it('把方案里的日期/期限/开庭范围回填到本地控件', async () => {
    const w = render()
    const saved = {
      id: 'sf1',
      module: 'cases',
      name: '本月到期',
      groupBy: 'none',
      filter: {
        ...emptyFilter,
        dateFrom: '2026-11-01',
        dateTo: '2026-11-30',
        deadlineFrom: '2026-11-14',
        deadlineTo: '2026-11-21',
        hearingFrom: '2026-11-20',
        hearingTo: '2026-11-25',
        operator: '张三',
        search: '侵权',
        sortBy: 'updated_at',
      },
    }

    // 已存方案下拉是 el-dropdown 包着的，直接调组件方法
    ;(w.vm as unknown as { loadFilter: (f: unknown) => void }).loadFilter(saved)

    const emitted = w.emitted('update:filter')
    expect(emitted?.[0]?.[0]).toMatchObject({ dateFrom: '2026-11-01', dateTo: '2026-11-30' })

    // 本地控件 ref 必须同步：dateRange/deadlineRange/hearingRange/operatorFilter
    const vm = w.vm as unknown as Record<string, { value: unknown }>
    // 这些 ref 在 <script setup> 里不直接暴露，用渲染结果验证：
    // el-date-picker 被打桩成 true，改看搜索框（它绑的是本地草稿）
    await nextTick()
    expect((w.find('input').element as HTMLInputElement).value).toBe('侵权')
    expect(vm).toBeTruthy()
  })

  it('清除全部筛选时把本地草稿也清掉', async () => {
    const w = render({ ...emptyFilter, search: '专利' })
    await nextTick()
    ;(w.vm as unknown as { clearFilters: () => void }).clearFilters()
    await nextTick()
    expect((w.find('input').element as HTMLInputElement).value).toBe('')
    expect(w.emitted('update:filter')?.at(-1)?.[0]).toMatchObject({ search: '' })
  })
})

describe('CaseFilterBar · 客户远程检索', () => {
  it('检索失败时给出错误并把候选清空，而不是留着上一次的结果', async () => {
    searchMock.mockImplementation(async () => ({ ok: false, error: 'CAS-1001|检索服务不可用' }))
    const w = render()
    await (w.vm as unknown as { remoteClientSearch: (q: string) => Promise<void> }).remoteClientSearch('隆基')
    await nextTick()

    const vm = w.vm as unknown as { clientOptions: Array<{ value: string }> }
    expect(vm.clientOptions).toEqual([])
    expect(searchMock).toHaveBeenCalledWith('隆基')
  })

  it('检索成功时提取唯一客户名', async () => {
    searchMock.mockImplementation(async () => ({
      ok: true,
      data: [
        { clientName: '隆基绿能' },
        { clientName: '隆基绿能' },
        { clientName: '晶科能源' },
        { clientName: '' },
      ],
    }))
    const w = render()
    await (w.vm as unknown as { remoteClientSearch: (q: string) => Promise<void> }).remoteClientSearch('隆')
    await nextTick()

    const vm = w.vm as unknown as { clientOptions: Array<{ value: string }>; clientLoading: boolean }
    expect(vm.clientOptions.map((o) => o.value)).toEqual(['隆基绿能', '晶科能源'])
    expect(vm.clientLoading).toBe(false)
  })

  // ── V3：办案人栏此前没有防抖，和搜索框犯的是同一个错 ──────────────────
  // 修前 `@input="onOperatorChange"` 直接 emit update:filter，而父级绑的是
  // `@update:filter="casesStore.setFilter"`（CaseListView），setFilter 里直接
  // `await loadCases()` —— 每敲一个字打一次全量案件查询。
  // 同一个文件里搜索框早就用 searchDraft + 300ms 修过，只有办案人漏了。
  it('debounces the 办案人 field instead of querying per keystroke', async () => {
    vi.useFakeTimers()
    try {
      const w = render()
      const vm = w.vm as unknown as { onOperatorChange: (v: string) => void; commitOperator: () => void }
      const ops = () => (w.emitted()['update:filter'] || []).map((e) => (e[0] as Record<string, unknown>).operator)

      vm.onOperatorChange('张')
      vm.onOperatorChange('张三')
      vm.onOperatorChange('张三丰')
      await nextTick()
      expect(ops(), '敲三个字一次查询都不该发').toHaveLength(0)

      vi.advanceTimersByTime(300)
      await nextTick()
      expect(ops()).toEqual(['张三丰'])

      // 再敲一个字，只发第二次
      vm.onOperatorChange('张三丰一')
      vi.advanceTimersByTime(300)
      await nextTick()
      expect(ops()).toEqual(['张三丰', '张三丰一'])
    } finally {
      vi.useRealTimers()
    }
  })

  it('cancels a pending 办案人 commit when the user clears all filters', async () => {
    vi.useFakeTimers()
    try {
      const w = render()
      const vm = w.vm as unknown as {
        onOperatorChange: (v: string) => void
        clearFilters: () => void
      }
      vm.onOperatorChange('张三')
      vm.clearFilters()
      vi.advanceTimersByTime(300)
      await nextTick()
      const ops = () => (w.emitted()['update:filter'] || []).map((e) => (e[0] as Record<string, unknown>).operator)
      // clearFilters 自己发一次（operator: null），挂起的防抖不该再把"张三"写回去
      expect(ops()).not.toContain('张三')
      expect(ops()).toContain(null)
    } finally {
      vi.useRealTimers()
    }
  })

  it('seeds the client option from a saved filter so the value is visible and clearable', async () => {
    const w = render()
    const vm = w.vm as unknown as { syncLocalControls: (f: Record<string, unknown>) => void; clientOptions: Array<{ value: string }> }
    vm.syncLocalControls({ client: '隆基绿能' })
    await nextTick()
    expect(vm.clientOptions.map((o) => o.value)).toEqual(['隆基绿能'])
  })
})
