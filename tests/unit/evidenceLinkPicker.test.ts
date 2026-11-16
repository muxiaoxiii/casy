// @vitest-environment jsdom
import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest'
import { mount } from '@vue/test-utils'
import { nextTick } from 'vue'
import ElementPlus from 'element-plus'
import EvidenceLinkPicker from '../../src/modules/docs/components/EvidenceLinkPicker.vue'

/**
 * EvidenceLinkPicker 的候选列表通路。
 *
 * 修前两个缺陷：
 *  1. **案件分支是死的。** `displayEntities` 的 case 分支读 `caseOptions`
 *     （本地过滤），而 `searchEntities` 的 case 分支把 `search_cases` 的结果
 *     写进 `searchResults`——那个数组在 case 类型下根本没人读。于是用户在
 *     案件搜索框按回车是一次看不见的 IPC 往返，界面毫无变化。
 *  2. **读取失败显示成"没有候选"。** `list_case_files` 失败时 `caseFiles`
 *     停在旧值（或空），区块里显示"未检索到匹配结果"，用户以为库里真没有。
 */
const h = vi.hoisted(() => {
  const tauriCall = vi.fn(async () => null)
  return { tauriCall }
})

vi.mock('../../src/core/tauriBridge', () => ({
  tauriCall: h.tauriCall,
  tauriCallSafe: vi.fn(),
}))

const CASES = [
  { id: 'c1', caseName: '专利无效宣告案', caseNo: '(2026)京01行初123号' },
  { id: 'c2', caseName: '著作权纠纷', caseNo: '(2026)沪73民终456号' },
]

function picker(props: Record<string, unknown> = {}) {
  // el-dialog 带 append-to-body，内容被传送到 body 下；
  // attachTo 之后才能用 document 级查询找到它。
  const view = mount(EvidenceLinkPicker, {
    attachTo: document.body,
    global: { plugins: [ElementPlus] },
    props: {
      modelValue: true,
      sourceId: 'doc-1',
      caseId: null,
      allCases: CASES,
      ...props,
    },
  })
  return view
}

// el-dialog 的 append-to-body 会把内容传送到 document.body 下，
// unmount 不一定清得干净——不清就会串到下一个测试（.type-card 越攒越多）。
afterEach(() => {
  document.body.innerHTML = ''
})

const q = <T extends Element = HTMLElement>(sel: string) => document.querySelector(sel) as T | null
const qa = (sel: string) => Array.from(document.querySelectorAll(sel))

/** el-dialog 带 destroy-on-close + 过渡动画，内容要等一两拍才挂上来 */
async function waitForDialog() {
  await vi.waitFor(() => expect(qa('.type-card').length).toBeGreaterThanOrEqual(4))
}

/** 打开对话框并切到指定目标类型 */
async function openAs(view: ReturnType<typeof picker>, type: string) {
  await waitForDialog()
  const labels = ['卷宗文件', '知识条目', '任务', '案件']
  const cards = qa('.type-card')
  await cards[labels.indexOf(type)]?.dispatchEvent(new MouseEvent('click', { bubbles: true }))
  await nextTick()
}

async function setQuery(view: ReturnType<typeof picker>, value: string) {
  await vi.waitFor(() => expect(q('.search-row .el-input input')).not.toBeNull())
  const input = q('.search-row .el-input input') as HTMLInputElement
  input.value = value
  await input.dispatchEvent(new Event('input', { bubbles: true }))
  await nextTick()
  return input
}

describe('EvidenceLinkPicker · 案件选择', () => {
  beforeEach(() => {
    h.tauriCall.mockClear()
    h.tauriCall.mockImplementation(async () => null)
  })

  it('案件走本地过滤：输入关键词立刻收窄，不发任何 IPC', async () => {
    const view = picker()
    await openAs(view, '案件')
    await view.find('.entity-list').exists()

    await setQuery(view, '著作权')

    const names = qa('.entity-item .entity-name').map(el => el.textContent)
    expect(names).toEqual(['著作权纠纷'])
    expect(h.tauriCall).not.toHaveBeenCalled()
    view.unmount()
  })

  it('案件类型下不再调用 search_cases（那条分支的结果没人读）', async () => {
    const view = picker()
    await openAs(view, '案件')
    const input = await setQuery(view, '专利')
    await input.dispatchEvent(new KeyboardEvent('keyup', { key: 'Enter', bubbles: true }))
    await nextTick()
    await Promise.resolve()

    expect(h.tauriCall).not.toHaveBeenCalled()
    view.unmount()
  })

  it('案件列表为空时提示"暂无案件数据"而不是"无匹配案件"', async () => {
    const view = picker({ allCases: [] })
    await openAs(view, '案件')
    expect(q('.entity-empty')?.textContent).toBe('暂无案件数据')
    view.unmount()
  })
})

describe('EvidenceLinkPicker · 候选列表失败必须可见', () => {
  beforeEach(() => {
    h.tauriCall.mockClear()
  })

  it('案件文件读取失败时显示原因和重试，而不是"未检索到匹配结果"', async () => {
    h.tauriCall.mockImplementation(async () => null)
    const view = picker({ caseId: 'c1' })
    await openAs(view, '卷宗文件')
    await vi.waitFor(() => expect(q('.entity-empty--error')).not.toBeNull())

    expect(q('.entity-empty--error')?.textContent).toContain('案件文件读取失败')
    // 不能再把故障说成"这个案件下没有文件"
    expect(q('.entity-empty')?.textContent).not.toContain('该案件下暂无登记文件')
    view.unmount()
  })

  it('读取成功后错误横幅消失', async () => {
    h.tauriCall.mockImplementation(async () => null)
    const view = picker({ caseId: 'c1' })
    await openAs(view, '卷宗文件')
    await vi.waitFor(() => expect(q('.entity-empty--error') !== null).toBe(true))

    h.tauriCall.mockImplementation(async () => [
      { id: 'f1', caseId: 'c1', fileName: '起诉状.pdf', category: '起诉材料', fileType: 'pdf', fileSize: 1, createdAt: null },
    ])
    q<HTMLButtonElement>('.entity-empty--error button')?.click()
    await vi.waitFor(() => expect(q('.entity-empty--error')).toBeNull())
    expect(qa('.entity-item .entity-name').map(el => el.textContent)).toEqual(['起诉状.pdf'])
    view.unmount()
  })

  it('知识检索失败时显示原因，不显示"未检索到匹配结果"', async () => {
    h.tauriCall.mockImplementation(async () => null)
    const view = picker()
    await openAs(view, '知识条目')
    await setQuery(view, '专利权')
    q<HTMLButtonElement>('.search-row button')?.click()
    await vi.waitFor(() => expect(q('.entity-empty--error')).not.toBeNull())

    expect(q('.entity-empty--error')?.textContent).toContain('知识检索失败')
    view.unmount()
  })

  it('任务检索失败时显示原因', async () => {
    h.tauriCall.mockImplementation(async () => null)
    const view = picker()
    await openAs(view, '任务')
    await setQuery(view, '提交意见')
    q<HTMLButtonElement>('.search-row button')?.click()
    await vi.waitFor(() => expect(q('.entity-empty--error')).not.toBeNull())

    expect(q('.entity-empty--error')?.textContent).toContain('任务检索失败')
    view.unmount()
  })
})
