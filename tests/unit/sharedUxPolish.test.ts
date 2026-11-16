// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import DegradedBanner from '../../src/shared/components/DegradedBanner.vue'
import {
  confirmAction,
  isUserDismissed,
  promptAction,
} from '../../src/shared/composables/useConfirmAction'
import { readStorage, removeStorage, writeStorage } from '../../src/shared/utils/safeStorage'

/**
 * 22 号模块（共享 UI/UX）的缺陷。
 *
 * 1. **`useConfirmAction` 还没铺开**。全仓库三十来处
 *    `try { await confirm() } catch { return }`（以及一批 catch 空着、
 *    注释却写着"用户取消：属预期"的）把两件事混成一码：
 *      a) 用户主动放弃 —— 本该静默；
 *      b) 确认框/输入框根本没打开 —— 按钮看着是死的，且没有任何提示。
 *    本轮把它们统一换成这个 composable。
 *
 * 2. **裸的 localStorage 在隐私模式下会抛**，而不是返回 null。
 *    其中两处落在启动路径上（`src/locales/index.ts` 在 main.js 顶部 import、
 *    `GlobalSearch.vue:57` 模块级常量、`App.vue` 的 setup 期读），
 *    抛一下就是白屏——而且早于 main.js 里 window.onerror 的安装，
 *    连崩溃日志都不留。新增 `shared/utils/safeStorage` 收敛。
 *
 * 3. **`DegradedBanner` 的 setup 期直读 localStorage**：它是 UiDataState 的
 *    子组件，而 UiDataState 用在十几个列表页上。
 */
const mocks = vi.hoisted(() => ({
  confirmBox: vi.fn(),
  promptBox: vi.fn(),
  messageError: vi.fn(),
}))

vi.mock('element-plus', async (importOriginal) => {
  const actual = await importOriginal<typeof import('element-plus')>()
  return {
    ...actual,
    ElMessageBox: { confirm: mocks.confirmBox, prompt: mocks.promptBox },
    ElMessage: { ...actual.ElMessage, error: mocks.messageError },
  }
})

const realLocalStorage = window.localStorage

/** 把 localStorage 换成"一访问就抛"的版本（Safari 无痕 / 站点数据被禁） */
function breakLocalStorage() {
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    get() {
      throw new Error('SecurityError: Failed to read the localStorage property from Window')
    },
  })
}

function restoreLocalStorage() {
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: realLocalStorage,
  })
}

beforeEach(() => {
  vi.clearAllMocks()
  restoreLocalStorage()
  realLocalStorage.clear()
  mocks.confirmBox.mockResolvedValue(undefined)
  mocks.promptBox.mockResolvedValue({ value: '' })
})

afterEach(() => {
  restoreLocalStorage()
})

describe('useConfirmAction · 铺开后新增的透传参数', () => {
  it('inputType / inputPattern / inputErrorMessage 一路带到 ElMessageBox.prompt', async () => {
    mocks.promptBox.mockResolvedValue({ value: '已和解' })
    const value = await promptAction('失效说明', '标记已失效', {
      inputType: 'textarea',
      inputPattern: /^确认$/,
      inputErrorMessage: '请输入 确认',
      confirmButtonText: '确认作废',
      cancelButtonText: '取消',
    })

    expect(value).toBe('已和解')
    expect(mocks.promptBox).toHaveBeenCalledWith(
      '失效说明',
      '标记已失效',
      expect.objectContaining({
        inputType: 'textarea',
        inputPattern: /^确认$/,
        inputErrorMessage: '请输入 确认',
        confirmButtonText: '确认作废',
        cancelButtonText: '取消',
      }),
    )
  })

  it('prompt 的返回值已 trim；留空不当成取消', async () => {
    mocks.promptBox.mockResolvedValue({ value: '  传票改期  ' })
    await expect(promptAction('改期依据', '标记改期')).resolves.toBe('传票改期')

    mocks.promptBox.mockResolvedValue({ value: '   ' })
    await expect(promptAction('改期依据', '标记改期')).resolves.toBe('')
  })

  it('prompt 用户取消返回 null 且不提示；框没打开才提示', async () => {
    mocks.promptBox.mockRejectedValue('cancel')
    await expect(promptAction('理由', '不采用')).resolves.toBeNull()
    expect(mocks.messageError).not.toHaveBeenCalled()

    mocks.messageError.mockClear()
    mocks.promptBox.mockRejectedValue(new Error('boom'))
    await expect(
      promptAction('理由', '不采用', { failureHint: '理由输入框未能打开，请重试' }),
    ).resolves.toBeNull()
    expect(mocks.messageError).toHaveBeenCalledWith('理由输入框未能打开，请重试')
  })

  it('confirmButtonClass 透传（破坏性操作要把确认键染色）', async () => {
    await confirmAction('删除？', '删除', { confirmButtonClass: 'el-button--danger' })
    expect(mocks.confirmBox).toHaveBeenCalledWith(
      '删除？',
      '删除',
      expect.objectContaining({ confirmButtonClass: 'el-button--danger' }),
    )
  })

  it('isUserDismissed 对 Element Plus 之外的错误一律不放过', () => {
    expect(isUserDismissed('cancel')).toBe(true)
    expect(isUserDismissed('close')).toBe(true)
    expect(isUserDismissed(new TypeError('Cannot read properties of undefined'))).toBe(false)
    expect(isUserDismissed(undefined)).toBe(false)
  })
})

describe('safeStorage · 隐私模式下不许把应用带崩', () => {
  it('localStorage 抛异常时读返回 null、写返回 false', () => {
    breakLocalStorage()
    expect(readStorage('casy_language')).toBeNull()
    expect(writeStorage('casy_language', 'en-US')).toBe(false)
    expect(removeStorage('casy_language')).toBe(false)
  })

  it('正常路径照旧读写删', () => {
    expect(readStorage('casy_sidebar_collapsed')).toBeNull()
    expect(writeStorage('casy_sidebar_collapsed', '1')).toBe(true)
    expect(readStorage('casy_sidebar_collapsed')).toBe('1')
    expect(removeStorage('casy_sidebar_collapsed')).toBe(true)
    expect(readStorage('casy_sidebar_collapsed')).toBeNull()
  })

  it('storage 整体不可用时（连属性都取不到）也走同一套兜底', () => {
    const original = Object.getOwnPropertyDescriptor(window, 'localStorage')
    delete (window as unknown as { localStorage?: Storage }).localStorage
    try {
      expect(readStorage('x')).toBeNull()
      expect(writeStorage('x', '1')).toBe(false)
      expect(removeStorage('x')).toBe(false)
    } finally {
      if (original) Object.defineProperty(window, 'localStorage', original)
    }
  })
})

describe('DegradedBanner · storage 不可用时仍要渲染出来', () => {
  it('setup 期读 localStorage 抛异常不会让组件渲染失败', async () => {
    breakLocalStorage()
    const wrapper = mount(DegradedBanner, {
      props: { reason: 'AI 网关超时', dismissible: true, feature: 'home-daily-brief' },
      attachTo: document.body,
      global: { plugins: [ElementPlus] },
    })
    await flushPromises()

    expect(wrapper.find('.degraded-banner').exists(), '存储被禁用也要看得到降级原因').toBe(true)
    expect(wrapper.text()).toContain('AI 网关超时')
    expect(wrapper.text()).toContain('重试')
    wrapper.unmount()
  })

  it('storage 恢复后，"已关闭"的状态照样被记住', async () => {
    writeStorage('casy_degraded_dismissed_ai', String(Date.now()))
    const wrapper = mount(DegradedBanner, {
      props: { reason: 'x', feature: 'ai' },
      attachTo: document.body,
      global: { plugins: [ElementPlus] },
    })
    await flushPromises()
    expect(wrapper.find('.degraded-banner').exists()).toBe(false)
    wrapper.unmount()
  })

  it('过期（超过 24 小时）的关闭记录要清掉并重新显示', async () => {
    writeStorage('casy_degraded_dismissed_ai', String(Date.now() - 25 * 60 * 60 * 1000))
    const wrapper = mount(DegradedBanner, {
      props: { reason: 'x', feature: 'ai' },
      attachTo: document.body,
      global: { plugins: [ElementPlus] },
    })
    await flushPromises()
    expect(wrapper.find('.degraded-banner').exists()).toBe(true)
    wrapper.unmount()
  })
})
