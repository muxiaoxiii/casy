// @vitest-environment jsdom
import { describe, it, expect, vi, beforeEach } from 'vitest'
import { shallowMount, flushPromises } from '@vue/test-utils'
import DocumentEngineSettings from '../../src/modules/settings/components/DocumentEngineSettings.vue'

const ipc = vi.hoisted(() => ({ call: vi.fn() }))
const confirmMock = vi.hoisted(() => vi.fn().mockResolvedValue(undefined))
vi.mock('../../src/core/tauriBridge', () => ({ tauriCallSafe: ipc.call }))
vi.mock('element-plus', async (importOriginal) => {
  const actual = await importOriginal<Record<string, unknown>>()
  return {
    ...actual,
    ElMessage: { success: vi.fn(), error: vi.fn(), warning: vi.fn() },
    ElMessageBox: { confirm: confirmMock },
  }
})

const ENGINE_STATUS = {
  available: true,
  version: '0.1.3',
  provider: 'builtin',
  rendererAvailable: true,
  coordinateModelAvailable: true,
  koreanModelAvailable: true,
  layoutModelAvailable: true,
  searchablePdfAvailable: true,
  missing: [],
}

function stubIpc(overrides = {}) {
  ipc.call.mockImplementation((command: string) => {
    if (command === 'get_document_engine_status') return Promise.resolve({ ok: true, data: ENGINE_STATUS })
    if (command === 'get_settings') return Promise.resolve({ ok: true, data: overrides.settings ?? {} })
    if (command === 'save_settings') return Promise.resolve({ ok: true })
    if (command === 'test_ocr_api') return Promise.resolve(overrides.testOcr ?? { ok: true, data: { ok: true, message: '连接成功' } })
    return Promise.resolve({ ok: true, data: {} })
  })
}

const stubs = {
  ElButton: { template: '<button :disabled="$attrs.disabled" @click="$emit(\'click\')"><slot /></button>' },
  ElForm: { template: '<form><slot /></form>' },
  ElFormItem: { props: ['label'], template: '<div><span>{{ label }}</span><slot /></div>' },
  ElInput: { template: '<input />' },
  ElRadioGroup: { template: '<div><slot /></div>' },
  ElRadio: { template: '<label><slot /></label>' },
  ElSelect: { template: '<div><slot /></div>' },
  ElOption: { template: '<div><slot /></div>' },
  ElAlert: { template: '<div><slot /></div>' },
  ElIcon: { template: '<i />' },
}

function mount() {
  return shallowMount(DocumentEngineSettings, {
    global: { stubs, renderStubDefaultSlot: true },
  })
}

beforeEach(() => {
  ipc.call.mockReset()
  confirmMock.mockReset()
  confirmMock.mockResolvedValue(undefined)
  stubIpc()
})

describe('DocumentEngineSettings OCR provider', () => {
  it('默认展示内置引擎，不展开 API 表单', async () => {
    const view = mount()
    await flushPromises()
    expect(view.text()).toContain('内置引擎（本地）')
    expect(view.text()).toContain('兼容 API（远端）')
    // builtin：只显示提示文案，没有 endpoint/key 表单
    expect(view.text()).not.toContain('API 地址（endpoint）')
    view.unmount()
  })

  it('切到 API 模式需确认隐私告知，确认后才展开配置表单', async () => {
    const view = mount()
    await flushPromises()
    // 直接驱动组件的 provider 变更（radio stub 不联动 v-model）
    view.vm.provider = 'api'
    await view.vm.onProviderChange('api')
    await flushPromises()
    expect(confirmMock).toHaveBeenCalledOnce()
    expect(view.text()).toContain('API 地址（endpoint）')
    expect(view.text()).toContain('API Key')
    // 二次切换同一会话不重复弹窗
    await view.vm.onProviderChange('api')
    expect(confirmMock).toHaveBeenCalledOnce()
    view.unmount()
  })

  it('取消隐私确认时回滚到内置引擎', async () => {
    confirmMock.mockRejectedValueOnce(new Error('cancel'))
    const view = mount()
    await flushPromises()
    view.vm.provider = 'api'
    await view.vm.onProviderChange('api')
    await flushPromises()
    expect(view.vm.provider).toBe('builtin')
    expect(view.text()).not.toContain('API 地址（endpoint）')
    view.unmount()
  })

  it('密钥已配置时显示留空保留的占位（不明文回显）', async () => {
    stubIpc({ settings: { 'ocr.provider': 'api', 'ocr.api_base_url': 'https://ocr.example.com', 'ocr.api_key_configured': true } })
    const view = mount()
    await flushPromises()
    expect(view.vm.provider).toBe('api')
    expect(view.vm.apiKeyConfigured).toBe(true)
    expect(view.vm.apiBaseUrl).toBe('https://ocr.example.com')
    const inputs = view.findAll('input')
    expect(inputs.length).toBeGreaterThan(0)
    // 输入框不回填密钥本体（占位文案在模板里，stub 渲染不到 attrs，至少确认无明文状态泄漏）
    expect(view.vm.apiKeyInput).toBe('')
    view.unmount()
  })

  it('测试连接失败时展示可读错误', async () => {
    stubIpc({ settings: { 'ocr.provider': 'api', 'ocr.api_base_url': 'https://ocr.example.com' } })
    const view = mount()
    await flushPromises()
    ipc.call.mockClear()
    stubIpc({ testOcr: { ok: true, data: { ok: false, error: '无法连接 OCR API 服务（https://ocr.example.com）' } } })
    await view.vm.testOcrConnection()
    await flushPromises()
    expect(ipc.call).toHaveBeenCalledWith('test_ocr_api', {})
    expect(view.vm.ocrTestResult.ok).toBe(false)
    expect(view.text()).toContain('无法连接 OCR API 服务')
    view.unmount()
  })

  it('保存时不带空密钥（留空保留已存 key）', async () => {
    stubIpc({ settings: { 'ocr.provider': 'api', 'ocr.api_base_url': 'https://ocr.example.com', 'ocr.api_key_configured': true } })
    const view = mount()
    await flushPromises()
    ipc.call.mockClear()
    view.vm.apiTimeoutMs = '300000'
    await view.vm.saveOcrSettings()
    await flushPromises()
    const saveCall = ipc.call.mock.calls.find(([command]) => command === 'save_settings')
    expect(saveCall).toBeTruthy()
    const payload = saveCall![1].settings
    expect(payload['ocr.provider']).toBe('api')
    expect(payload['ocr.api_timeout_ms']).toBe('300000')
    expect(payload['ocr.api_key']).toBeUndefined()
    view.unmount()
  })
})
