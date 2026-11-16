// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import CasePersonsPanel from '../../src/modules/persons/components/CasePersonsPanel.vue'
import PersonDetailDrawer from '../../src/modules/persons/components/PersonDetailDrawer.vue'
import { confirmAction, isUserDismissed } from '../../src/shared/composables/useConfirmAction'

/**
 * persons 模块（16）的交互缺陷。两类都指向同一件事：
 *
 * 1. **`tauriCall(...) ?? []` 把读取失败伪装成"没有数据"**。
 *    tauriCall 失败时返回 null，与合法的 `Ok(vec![])` 完全无法区分。
 *    于是涉案人员面板会显示"尚未挂载任何实体"、实体抽屉会显示
 *    "暂未关联案件"——用户被告知一件不存在的事实，且没有任何重试入口。
 * 2. **没有请求序号**。案件切换（watch caseId）和远程搜索（每个按键一发）
 *    都会并发，乱序返回就互相覆盖。
 *
 * 另外两处顺手修的：挂载对话框的取消按钮在请求在飞时没有守卫
 * （用户明确拒绝的动作静默写库），以及全模块四处的
 * `try { await confirm() } catch { return }` —— 它把"用户取消"和
 * "确认框没打开"混成一码，后者同样静默。
 */
const mocks = vi.hoisted(() => ({
  tauriCallSafe: vi.fn(),
  confirmBox: vi.fn(),
  messageError: vi.fn(),
  messageSuccess: vi.fn(),
  messageWarning: vi.fn(),
}))

vi.mock('../../src/core/tauriBridge', () => ({
  tauriCall: vi.fn(),
  tauriCallSafe: mocks.tauriCallSafe,
}))
vi.mock('vue-router', () => ({
  useRoute: () => ({ params: {}, query: {} }),
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
}))
// element-plus 是真装的（v-loading / el-dialog / el-button 都要用），
// 只把两个会弹东西的服务换成 mock
vi.mock('element-plus', async (importOriginal) => {
  const actual = await importOriginal<typeof import('element-plus')>()
  return {
    ...actual,
    ElMessageBox: { confirm: mocks.confirmBox },
    ElMessage: {
      ...actual.ElMessage,
      error: mocks.messageError,
      success: mocks.messageSuccess,
      warning: mocks.messageWarning,
    },
  }
})

const LINK_A = {
  linkId: 'l1',
  person: { id: 'p1', kind: 'judge', name: '张法官', org: '某法院' },
  role: '主审法官',
}
const LINK_B = {
  linkId: 'l2',
  person: { id: 'p2', kind: 'client', name: '甲公司', org: null },
  role: null,
}
const PERSON = {
  id: 'p1',
  kind: 'judge',
  name: '张法官',
  org: '某法院',
  phone: null,
  email: null,
  preferences: '上午开庭效率高',
  notes: null,
  createdAt: '2026-01-01 09:00',
  updatedAt: '2026-02-01 10:00',
  caseCount: 1,
}
const CASE_A = { linkId: 'l1', caseId: 'c1', caseName: '专利无效案', caseNo: '（2026）01', role: '主审法官' }
const CASE_B = { linkId: 'l2', caseId: 'c2', caseName: '侵权纠纷', caseNo: null, role: null }

/** 命令路由：按命令名分派，未命中的一律成功空返回 */
function route(table: Record<string, unknown>) {
  return async (command: string) => {
    if (command in table) return table[command]
    return { ok: true, data: null }
  }
}

type PanelVm = {
  links: unknown[]
  loadError: string
  attachVisible: boolean
  attachMode: string
  selectedPersonId: string
  attaching: boolean
  candidates: unknown[]
  searchError: string
  cancelAttach(): void
  confirmAttach(): Promise<void>
}
type DrawerVm = { cases: unknown[]; casesError: string; loadCases(id: string): Promise<void> }

let panel: ReturnType<typeof mount> | undefined
let drawer: ReturnType<typeof mount> | undefined

function renderPanel(caseId = 'c1') {
  panel = mount(CasePersonsPanel, {
    props: { caseId },
    attachTo: document.body,
    global: {
      plugins: [ElementPlus],
      // PersonFormDrawer 自己有 confirm 和 IPC，与这里的断言无关
      stubs: { PersonFormDrawer: true },
    },
  })
  return panel
}

function renderDrawer(modelValue = false, person: unknown = PERSON) {
  drawer = mount(PersonDetailDrawer, {
    props: { modelValue, person },
    attachTo: document.body,
    global: { plugins: [ElementPlus] },
  })
  return drawer
}

/** el-dialog 是 append-to-body 的，内容不在 wrapper 树里 */
function dialogButton(label: string): HTMLButtonElement | undefined {
  return Array.from(document.querySelectorAll<HTMLButtonElement>('.el-dialog__footer button')).find((b) =>
    b.textContent?.includes(label),
  )
}

beforeEach(() => {
  vi.clearAllMocks()
  mocks.confirmBox.mockResolvedValue(undefined)
  mocks.tauriCallSafe.mockImplementation(route({}))
})

afterEach(() => {
  document.body.innerHTML = ''
  panel?.unmount()
  drawer?.unmount()
  panel = undefined
  drawer = undefined
})

describe('CasePersonsPanel · 读取失败不再伪装成"没有挂载"', () => {
  it('list_case_persons 失败时出错误条和重试，而不是"尚未挂载任何实体"', async () => {
    mocks.tauriCallSafe.mockImplementation(
      route({ list_case_persons: { ok: false, error: '数据库已锁定' } }),
    )
    const wrapper = renderPanel()
    await flushPromises()

    expect(wrapper.text()).toContain('数据库已锁定')
    expect(wrapper.text()).not.toContain('尚未挂载任何实体')

    // 重试要真的能恢复
    mocks.tauriCallSafe.mockImplementation(route({ list_case_persons: { ok: true, data: [LINK_A] } }))
    await wrapper.find('.degraded-banner button').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('张法官')
    expect((wrapper.vm as unknown as PanelVm).loadError).toBe('')
  })

  it('空列表仍然显示空状态（转义没有把正常路径弄坏）', async () => {
    mocks.tauriCallSafe.mockImplementation(
      route({ list_case_persons: { ok: true, data: [] } }),
    )
    const wrapper = renderPanel()
    await flushPromises()
    expect(wrapper.text()).toContain('尚未挂载任何实体')
  })
})

describe('CasePersonsPanel · 请求序号', () => {
  it('切换案件时过期响应不许覆盖新案件的数据', async () => {
    let release: ((v: unknown) => void) | undefined
    mocks.tauriCallSafe
      .mockImplementationOnce(
        () => new Promise((resolve) => { release = resolve as (v: unknown) => void }),
      )
      .mockImplementation(route({ list_case_persons: { ok: true, data: [LINK_B] } }))

    const wrapper = renderPanel('c1')
    await flushPromises()
    await wrapper.setProps({ caseId: 'c2' })
    await flushPromises()
    expect((wrapper.vm as unknown as PanelVm).links).toEqual([LINK_B])

    release!({ ok: true, data: [LINK_A] })
    await flushPromises()
    expect((wrapper.vm as unknown as PanelVm).links).toEqual([LINK_B], 'c1 的迟到响应不能写进 c2 的面板')
  })

  it('远程搜索乱序返回时，后一次的结果留下', async () => {
    let release: ((v: unknown) => void) | undefined
    mocks.tauriCallSafe.mockImplementation(async (command: string, args?: { keyword?: string }) => {
      if (command === 'list_case_persons') return { ok: true, data: [] }
      if (command === 'list_persons') {
        // 只让"张"这一发挂住，模拟网络慢；"甲"立即返回
        if (args?.keyword === '张') {
          return new Promise((resolve) => { release = resolve as (v: unknown) => void })
        }
        return { ok: true, data: [{ id: 'p2', kind: 'client', name: '甲公司', org: null }] }
      }
      return { ok: true, data: null }
    })

    const wrapper = renderPanel()
    await flushPromises()
    const vm = wrapper.vm as unknown as PanelVm
    vm.attachVisible = true
    vm.attachMode = 'existing'
    await flushPromises()
    // 这一发故意挂着不 resolve，不能 await
    void vm.searchPersons('张')
    await vm.searchPersons('甲')
    await flushPromises()

    expect(vm.candidates).toHaveLength(1)
    expect((vm.candidates[0] as { name: string }).name).toBe('甲公司')

    release!({ ok: true, data: [{ id: 'p1', kind: 'judge', name: '张法官', org: null }] })
    await flushPromises()
    expect((vm.candidates[0] as { name: string }).name).toBe('甲公司', '迟到的旧搜索结果不能覆盖新结果')
  })
})

describe('CasePersonsPanel · 挂载对话框', () => {
  it('请求在飞时取消按钮置灰，用户拒绝的动作不会静默写库', async () => {
    mocks.tauriCallSafe.mockImplementation(async (command: string) => {
      if (command === 'list_case_persons') return { ok: true, data: [] }
      if (command === 'list_persons') return { ok: true, data: [{ id: 'px', kind: 'judge', name: '李法官', org: null }] }
      // attach_person_to_case 永不 resolve，模拟在途请求
      return new Promise(() => {})
    })

    const wrapper = renderPanel()
    await flushPromises()
    const vm = wrapper.vm as unknown as PanelVm
    vm.attachVisible = true
    vm.attachMode = 'existing'
    vm.selectedPersonId = 'px'
    await flushPromises()

    expect(dialogButton('取消')?.disabled, '空闲时可以取消').toBe(false)
    const confirmBtn = dialogButton('挂载')
    confirmBtn?.click()
    await flushPromises()
    expect(vm.attaching).toBe(true)
    expect(dialogButton('取消')?.disabled, '写库在飞时不许取消——取消了请求照样执行').toBe(true)

    vm.cancelAttach()
    expect(vm.attachVisible, 'attaching 期间 cancelAttach 是空操作').toBe(true)
  })

  it('实体搜索失败时记住错误，不清空候选、也不显示"无可挂载的实体"', async () => {
    mocks.tauriCallSafe.mockImplementation(async (command: string) => {
      if (command === 'list_case_persons') return { ok: true, data: [] }
      if (command === 'list_persons') return { ok: false, error: '实体索引不可用' }
      return { ok: true, data: null }
    })

    const wrapper = renderPanel()
    await flushPromises()
    const vm = wrapper.vm as unknown as PanelVm
    vm.attachVisible = true
    await flushPromises()
    await vm.searchPersons('张')
    await flushPromises()

    expect(vm.searchError).toBe('实体索引不可用')
    expect(vm.candidates).toEqual([])
    expect(document.body.textContent).not.toContain('无可挂载的实体')
  })
})

describe('PersonDetailDrawer · 关联案件读取失败', () => {
  it('list_person_cases 失败时出错误和重试，而不是"暂未关联案件"', async () => {
    mocks.tauriCallSafe.mockImplementation(
      route({ list_person_cases: { ok: false, error: '案件索引损坏' } }),
    )
    const wrapper = renderDrawer(true)
    await flushPromises()

    expect(wrapper.text()).toContain('案件索引损坏')
    expect(wrapper.text()).not.toContain('暂未关联案件')

    mocks.tauriCallSafe.mockImplementation(
      route({ list_person_cases: { ok: true, data: [CASE_A] } }),
    )
    await wrapper.find('.case-error button').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('专利无效案')
    expect((wrapper.vm as unknown as DrawerVm).casesError).toBe('')
  })

  it('person 为 null 时不渲染页脚的死按钮', async () => {
    const wrapper = renderDrawer(true, null)
    await flushPromises()
    expect(wrapper.text()).not.toContain('编辑')
    expect(wrapper.text()).not.toContain('删除')
  })

  it('连续切换实体时过期响应不许覆盖新实体的案件', async () => {
    let release: ((v: unknown) => void) | undefined
    mocks.tauriCallSafe.mockImplementation(async (command: string) => {
      if (command !== 'list_person_cases') return { ok: true, data: null }
      if (!release) return new Promise((resolve) => { release = resolve as (v: unknown) => void })
      return { ok: true, data: [CASE_B] }
    })

    const wrapper = renderDrawer(true, PERSON)
    await flushPromises()
    await wrapper.setProps({ person: { ...PERSON, id: 'p2', name: '甲公司' } })
    await flushPromises()
    expect((wrapper.vm as unknown as DrawerVm).cases).toEqual([CASE_B])

    release!({ ok: true, data: [CASE_A] })
    await flushPromises()
    expect((wrapper.vm as unknown as DrawerVm).cases).toEqual([CASE_B], 'p1 的迟到响应不能写进 p2 的抽屉')
  })
})

describe('useConfirmAction · 取消与"确认框没打开"不是一回事', () => {
  it('用户取消/关闭时返回 false 且不打扰用户', async () => {
    mocks.confirmBox.mockRejectedValue('cancel')
    await expect(confirmAction('删除？', '删除')).resolves.toBe(false)
    mocks.confirmBox.mockRejectedValue('close')
    await expect(confirmAction('删除？', '删除')).resolves.toBe(false)
    expect(mocks.messageError).not.toHaveBeenCalled()
  })

  it('确认框本身失败时返回 false 并给出提示', async () => {
    mocks.confirmBox.mockRejectedValue(new Error('boom'))
    await expect(confirmAction('删除？', '删除')).resolves.toBe(false)
    expect(mocks.messageError).toHaveBeenCalledWith('操作确认未能打开，请重试')

    mocks.messageError.mockClear()
    mocks.confirmBox.mockRejectedValue(new Error('boom'))
    await expect(
      confirmAction('删除？', '删除', { failureHint: '删除确认未能打开，请重试' }),
    ).resolves.toBe(false)
    expect(mocks.messageError).toHaveBeenCalledWith('删除确认未能打开，请重试')
  })

  it('确认后返回 true', async () => {
    await expect(confirmAction('删除？', '删除')).resolves.toBe(true)
    expect(mocks.confirmBox).toHaveBeenCalledWith('删除？', '删除', expect.objectContaining({ type: 'warning' }))
  })

  it('isUserDismissed 只认 Element Plus 的两种拒绝', () => {
    expect(isUserDismissed('cancel')).toBe(true)
    expect(isUserDismissed('close')).toBe(true)
    expect(isUserDismissed(new Error('boom'))).toBe(false)
    expect(isUserDismissed('')).toBe(false)
  })

  it('CasePersonsPanel：用户取消解除时不发 IPC', async () => {
    mocks.tauriCallSafe.mockImplementation(
      route({ list_case_persons: { ok: true, data: [LINK_A] } }),
    )
    const wrapper = renderPanel()
    await flushPromises()

    mocks.confirmBox.mockRejectedValue('cancel')
    await (wrapper.vm as unknown as { detach(item: unknown): Promise<void> }).detach(LINK_A)
    await flushPromises()
    expect(mocks.tauriCallSafe).not.toHaveBeenCalledWith(
      'detach_person_from_case',
      expect.anything(),
    )

    // 确认框打不开时也不能静默
    mocks.confirmBox.mockClear()
    mocks.confirmBox.mockRejectedValue(new Error('boom'))
    await (wrapper.vm as unknown as { detach(item: unknown): Promise<void> }).detach(LINK_A)
    await flushPromises()
    expect(mocks.messageError).toHaveBeenCalledWith('解除确认未能打开，请重试')
    expect(mocks.tauriCallSafe).not.toHaveBeenCalledWith(
      'detach_person_from_case',
      expect.anything(),
    )
  })
})
