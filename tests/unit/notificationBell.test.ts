// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import NotificationBell from '../../src/modules/notifications/components/NotificationBell.vue'

/**
 * NotificationBell 的缺陷：
 *
 * 1. **每条通知的操作下拉整个是死的**。`el-dropdown` 在 Element Plus 里默认
 *    `teleported=true`，菜单挂在 `document.body` 上。点菜单项的 mousedown 因此落在
 *    `.nc-root` 外面，`onClickOutside` 先把面板连同 el-dropdown 一起卸载，
 *    菜单项的 click 永远到不了——"处理掉 / 1 小时后再次提醒"点下去只剩菜单一闪。
 *    （`.nc-panel` 是 `overflow:hidden`，所以 `:teleported="false"` 会把菜单裁掉，
 *      只能在 document 监听上认弹层。）
 * 2. **标记已读失败是静默的**。库里还是未读，下次打开通知中心这条会回到"待处理"。
 * 3. **乱序响应**：60s 轮询与事件刷新并发时慢的那个会回退角标；
 *    而 observeChanges 的 80ms 防抖刷新若发生在某次本地处理之前，
 *    它的快照会把用户刚"处理掉"的那条又放回列表。
 * 4. 空态文案在"已处理"页说"暂无待处理通知"。
 *
 * 另外钉住"全部清空"的语义：后端的条件只有 `dismissed_at IS NULL`，**不区分读没读**，
 * 所以前端也是整份清空（曾按"只清未读"改过，被 notifications.rs 的测试纠正回来）。
 */
const mocks = vi.hoisted(() => ({
  tauriCall: vi.fn(),
  tauriCallSafe: vi.fn(),
  on: vi.fn(() => vi.fn()),
  push: vi.fn(),
  messageError: vi.fn(),
  messageSuccess: vi.fn(),
}))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: { on: mocks.on },
}))
vi.mock('../../src/core/tauriBridge', () => ({
  tauriCall: mocks.tauriCall,
  tauriCallSafe: mocks.tauriCallSafe,
}))
vi.mock('vue-router', () => ({
  useRoute: () => ({ params: {}, query: {} }),
  useRouter: () => ({ push: mocks.push }),
}))
vi.mock('element-plus', async (importOriginal) => {
  const actual = await importOriginal<typeof import('element-plus')>()
  return {
    ...actual,
    ElMessage: { ...actual.ElMessage, error: mocks.messageError, success: mocks.messageSuccess },
  }
})

/** tauriCall 失败时的形态：返回 null */
const FAIL = Symbol('ipc-failed')
type Reply = unknown | typeof FAIL
let replies: Record<string, Reply> = {}

function notification(overrides: Record<string, unknown> = {}) {
  return {
    id: 'n1',
    type: 'reminder',
    title: '答辩期限',
    body: '明天截止',
    payloadJson: JSON.stringify({ caseId: 'c1' }),
    createdAt: '2026-11-15 09:00',
    readAt: null,
    ...overrides,
  }
}

let bell: ReturnType<typeof mount> | undefined

function render() {
  bell = mount(NotificationBell, {
    attachTo: document.body,
    global: { plugins: [ElementPlus] },
  })
  return bell
}

type Vm = {
  unreadCount: number
  panelOpen: boolean
  notifications: Array<Record<string, unknown>>
  refreshUnread(): Promise<void>
  loadList(): Promise<void>
  dismissOne(n: Record<string, unknown>): Promise<void>
  dismissAll(): Promise<void>
  openNotification(n: Record<string, unknown>): Promise<void>
  snoozeOne(n: Record<string, unknown>): Promise<void>
  onItemCommand(command: string, n: Record<string, unknown>): void
}

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((r) => {
    resolve = r
  })
  return { promise, resolve }
}

/** 打开面板（顶栏铃铛） */
async function openPanel(wrapper: ReturnType<typeof mount>) {
  await wrapper.find('.nc-bell-btn').trigger('click')
  await flushPromises()
}

beforeEach(() => {
  vi.clearAllMocks()
  replies = {}
  mocks.tauriCall.mockImplementation((command: string) => {
    const reply = replies[command]
    return Promise.resolve(reply === FAIL ? null : reply)
  })
  mocks.tauriCallSafe.mockImplementation((command: string) => {
    const reply = replies[command]
    return Promise.resolve(reply === FAIL ? { ok: false, error: '后端炸了' } : { ok: true, data: reply })
  })
  replies.unread_notification_count = 0
})

afterEach(() => {
  vi.useRealTimers()
  document.body.innerHTML = ''
  bell?.unmount()
  bell = undefined
})

describe('NotificationBell · 读取失败有出口', () => {
  it('列表读取失败时显示错误和重试，不渲染成"暂无待处理通知"', async () => {
    replies.list_notifications = FAIL
    const wrapper = render()
    await openPanel(wrapper)

    expect(wrapper.find('.nc-error').exists()).toBe(true)
    expect(wrapper.find('.nc-error').text()).toContain('通知列表读取失败')
    expect(wrapper.text()).not.toContain('暂无待处理通知')

    replies.list_notifications = [notification()]
    await wrapper.find('.nc-error button').trigger('click')
    await flushPromises()
    expect(wrapper.find('.nc-error').exists()).toBe(false)
    expect(wrapper.text()).toContain('答辩期限')
  })

  it('角标读取失败时给出可重试的 ! 标记，不静默显示 0', async () => {
    replies.unread_notification_count = FAIL
    const wrapper = render()
    await flushPromises()

    expect(wrapper.find('.nc-count-error').exists(), '角标失败必须看得见').toBe(true)
    expect(wrapper.find('.nc-badge').exists(), '失败时不许拿角标冒充"没有待办"').toBe(false)

    replies.unread_notification_count = 3
    await wrapper.find('.nc-count-error').trigger('click')
    await flushPromises()
    expect(wrapper.find('.nc-count-error').exists()).toBe(false)
    expect(wrapper.find('.nc-badge').text()).toBe('3')
  })
})

describe('NotificationBell · 乱序响应', () => {
  it('角标轮询：慢的那个响应不许回退数字', async () => {
    const wrapper = render()
    await flushPromises()

    const slow = deferred<number>()
    const fast = deferred<number>()
    mocks.tauriCall.mockImplementationOnce(() => slow.promise)
    mocks.tauriCall.mockImplementationOnce(() => fast.promise)
    const vm = wrapper.vm as unknown as Vm
    void vm.refreshUnread()
    void vm.refreshUnread()

    fast.resolve(0)
    await flushPromises()
    slow.resolve(5, )
    await flushPromises()

    expect(vm.unreadCount, '慢的是过期响应，回来必须被丢掉').toBe(0)
    expect(wrapper.find('.nc-badge').exists()).toBe(false)
  })

  it('过期列表快照不许把刚"处理掉"的通知放回来', async () => {
    replies.list_notifications = [notification(), notification({ id: 'n2', title: '另一条' })]
    const wrapper = render()
    await flushPromises()
    await (wrapper.vm as unknown as Vm).loadList()
    await flushPromises()

    // observeChanges 的 80ms 防抖刷新：请求发生在用户处理之前
    const stale = deferred<unknown[]>()
    mocks.tauriCall.mockImplementationOnce(() => stale.promise)
    void (wrapper.vm as unknown as Vm).loadList()

    // 用户在面板上处理掉第一条（这份请求还在飞）
    await (wrapper.vm as unknown as Vm).dismissOne(notification())
    await flushPromises()

    // 快照回来了，里面还有那条——它比 dismissOne 旧，不许覆盖本地状态
    stale.resolve([notification(), notification({ id: 'n2', title: '另一条' })])
    await flushPromises()

    const ids = (wrapper.vm as unknown as Vm).notifications.map((n) => n.id)
    expect(ids, '刚处理掉的那条会自己长回来').not.toContain('n1')
    expect(ids).toContain('n2')
  })
})

describe('NotificationBell · 全部清空', () => {
  it('待处理和已处理一起清掉，与后端 dismiss_all 的实际范围一致', async () => {
    replies.list_notifications = [notification(), notification({ id: 'n2', title: '已看过的', readAt: '2026-11-15 08:00' })]
    const wrapper = render()
    await openPanel(wrapper)
    const vm = wrapper.vm as unknown as Vm

    await vm.dismissAll()
    await flushPromises()

    expect(mocks.tauriCallSafe).toHaveBeenCalledWith('dismiss_all_notifications', {})
    expect(vm.notifications, '后端把两类都清了，本地也必须一起清').toHaveLength(0)
    expect(wrapper.text()).toContain('待处理 0')
    expect(wrapper.text()).toContain('已处理 0')
    expect(wrapper.text()).toContain('一切就绪，暂无待处理通知')
    expect(wrapper.find('.nc-badge').exists()).toBe(false)
  })

  it('清空失败时整份列表和角标都回滚', async () => {
    replies.list_notifications = [notification(), notification({ id: 'n2', title: '已看过的', readAt: '2026-11-15 08:00' })]
    replies.dismiss_all_notifications = FAIL
    const wrapper = render()
    await openPanel(wrapper)

    await (wrapper.vm as unknown as Vm).dismissAll()
    await flushPromises()

    expect(mocks.messageError).toHaveBeenCalledWith('清空失败，请重试')
    expect(wrapper.text()).toContain('答辩期限')
    await wrapper.findAll('.nc-tabs button')[1].trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已看过')
  })
})

describe('NotificationBell · 空态文案跟着页签走', () => {
  it('有待处理但无已处理时，已处理页说"暂无已处理通知"', async () => {
    replies.list_notifications = [notification()]
    const wrapper = render()
    await openPanel(wrapper)

    const tabs = wrapper.findAll('.nc-tabs button')
    await tabs[1].trigger('click')
    await flushPromises()

    expect(wrapper.text()).toContain('暂无已处理通知')
    expect(wrapper.text()).not.toContain('暂无待处理通知')
  })

  it('一条都没有时说"一切就绪"', async () => {
    replies.list_notifications = []
    const wrapper = render()
    await openPanel(wrapper)
    expect(wrapper.text()).toContain('一切就绪，暂无待处理通知')
  })
})

describe('NotificationBell · 点击跳转', () => {
  it('标记已读并跳到案件', async () => {
    replies.list_notifications = [notification()]
    const wrapper = render()
    await openPanel(wrapper)
    const vm = wrapper.vm as unknown as Vm

    // 传数组里那个对象：openNotification 是就地写 readAt 的，
    // 传一份新建的复本就看不到页签迁移
    await vm.openNotification(vm.notifications[0])
    await flushPromises()

    expect(mocks.tauriCallSafe).toHaveBeenCalledWith('mark_notification_read', { id: 'n1' })
    expect(mocks.push).toHaveBeenCalledWith('/cases/c1')
    expect(vm.notifications.filter((n) => n.readAt), '点过就从待处理移到已处理').toHaveLength(1)
    expect(vm.panelOpen, '跳转前先收起面板').toBe(false)
  })

  it('标记已读失败时告诉用户它可能回潮，但照样跳转', async () => {
    replies.list_notifications = [notification()]
    replies.mark_notification_read = FAIL
    const wrapper = render()
    await openPanel(wrapper)

    await (wrapper.vm as unknown as Vm).openNotification((wrapper.vm as unknown as Vm).notifications[0])
    await flushPromises()

    expect(mocks.messageError).toHaveBeenCalledWith('标记已读失败，重新打开通知中心时它可能仍显示为未读')
    expect(mocks.push, '跳转不能因为标记失败被卡住').toHaveBeenCalledWith('/cases/c1')
  })
})

describe('NotificationBell · 稍后提醒', () => {
  it('dismiss 失败时不本地移除，也不建定时器', async () => {
    replies.list_notifications = [notification()]
    replies.dismiss_notification = FAIL
    const wrapper = render()
    await openPanel(wrapper)

    await (wrapper.vm as unknown as Vm).snoozeOne(notification())
    await flushPromises()

    expect(mocks.messageError).toHaveBeenCalledWith('稍后提醒设置失败，请重试')
    expect(wrapper.text()).toContain('答辩期限', '后端没清掉，前端不许假装清掉了')
  })

  it('1 小时后补建失败必须给提示，不能默默丢掉这声提醒', async () => {
    vi.useFakeTimers()
    replies.list_notifications = [notification()]
    replies.create_notification = FAIL
    const wrapper = render()
    await openPanel(wrapper)

    await (wrapper.vm as unknown as Vm).snoozeOne(notification())
    await flushPromises()
    expect(mocks.messageSuccess).toHaveBeenCalled()

    await vi.advanceTimersByTimeAsync(60 * 60 * 1000 + 10)
    await flushPromises()

    expect(mocks.tauriCallSafe).toHaveBeenCalledWith(
      'create_notification',
      expect.objectContaining({ kind: 'reminder', title: '答辩期限', payloadJson: JSON.stringify({ caseId: 'c1' }) }),
    )
    expect(mocks.messageError).toHaveBeenCalledWith('稍后提醒的通知未能重新创建，请在通知中心手动核对')
  })
})

describe('NotificationBell · 传送出去的弹层不算"点到外面"', () => {
  it('点 el-dropdown 菜单时不关面板，菜单项的指令还能送到', async () => {
    replies.list_notifications = [notification()]
    const wrapper = render()
    await openPanel(wrapper)

    // Element Plus 的 el-dropdown 默认 teleported=true，菜单挂在 body 上
    const menu = document.createElement('div')
    menu.className = 'el-popper'
    const item = document.createElement('div')
    item.className = 'el-dropdown-menu'
    item.textContent = '处理掉'
    menu.appendChild(item)
    document.body.appendChild(menu)

    item.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }))
    await flushPromises()

    expect((wrapper.vm as unknown as Vm).panelOpen, '面板被提前卸载的话，菜单项的 click 永远到不了').toBe(true)
    expect(wrapper.find('.nc-panel').exists()).toBe(true)

    // 面板还在，指令才送得出去
    ;(wrapper.vm as unknown as Vm).onItemCommand('dismiss', notification())
    await flushPromises()
    expect(mocks.tauriCallSafe).toHaveBeenCalledWith('dismiss_notification', { id: 'n1' })
  })

  it('点面板外面（且不在任何弹层里）时照常关面板', async () => {
    replies.list_notifications = [notification()]
    const wrapper = render()
    await openPanel(wrapper)
    expect((wrapper.vm as unknown as Vm).panelOpen).toBe(true)

    document.body.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }))
    await flushPromises()

    expect((wrapper.vm as unknown as Vm).panelOpen).toBe(false)
    expect(wrapper.find('.nc-panel').exists()).toBe(false)
  })
})
