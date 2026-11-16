// @vitest-environment jsdom
/**
 * 收件项图片预览（InboxAssetPreview）的边界。
 *
 * 守住的边界：
 *   1. **联网 OCR 必须先说清楚图会发到哪里，而且只能发一次。**
 *      曾经的写法是"先跑一次 recognizeText 当探针拿 endpoint，再拿去问用户"——
 *      后端没有任何"只探测不上传"的分支，探针本身就是一次真实上传：
 *      图先出去了，才轮到用户同意。规格 §7 要求的是"**在执行前**明确显示
 *      发送的图片与服务"。现在 endpoint 从设置里读（不联网），确认之后只发一次。
 *   2. **没配外部 OCR 地址就一次都不发**，并说清楚去哪配。
 *   3. **本机识别不弹确认框**（不联网，没有需要用户知情的东西）。
 *   4. 读图失败有错误态 + 重试；没有资产的行明说"没有可预览的图片"。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import InboxAssetPreview from '../../src/modules/inbox/components/InboxAssetPreview.vue'

const calls = vi.hoisted(() => ({
  read: vi.fn(),
  info: vi.fn(),
  recognizeText: vi.fn(),
  settingsGet: vi.fn(),
}))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    capture: {
      read: calls.read,
      info: calls.info,
      recognizeText: calls.recognizeText,
    },
    settings: { get: calls.settingsGet },
    emit: vi.fn(),
  },
}))

let wrapper: VueWrapper | undefined
afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  vi.restoreAllMocks()
  vi.clearAllMocks()
})

/** 1×1 透明 PNG 的 base64（真实字节，避免"编出来其实是空"的假绿）。 */
const PNG_BASE64 = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFAAH/q842iQAAAABJRU5ErkJggg=='

function setup(options: { settings?: Record<string, unknown>; readError?: string } = {}) {
  calls.settingsGet.mockResolvedValue({ ok: true, data: options.settings ?? {} })
  calls.read.mockResolvedValue({ ok: true, data: { data: PNG_BASE64, mediaType: 'image/png' } })
  if (options.readError) calls.read.mockResolvedValue({ ok: false, error: options.readError })
  wrapper = mount(InboxAssetPreview, {
    props: { inboxItemId: 'i1', assetId: 'a1', title: '一张截图', showActions: true, showDesktopActions: true },
    global: { plugins: [ElementPlus] },
  })
  return wrapper
}

const buttonByText = (w: VueWrapper, text: string) =>
  w.findAll('button').find((node) => node.text() === text)!

describe('InboxAssetPreview', () => {
  beforeEach(() => {
    // jsdom 没有 objectURL；给个假的，否则加载成功路径直接抛。
    vi.stubGlobal('URL', {
      ...URL,
      createObjectURL: vi.fn(() => 'blob:preview'),
      revokeObjectURL: vi.fn(),
    })
  })

  it('配了外部地址时先确认、并且只发送一次', async () => {
    const w = setup({ settings: { 'ocr.api_base_url': 'https://ocr.example.com/v1' } })
    await flushPromises()
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(true)
    calls.recognizeText.mockResolvedValue({
      ok: true,
      data: { assetId: 'a1', text: '识别出的文字', engine: 'api', networked: true, endpoint: 'https://ocr.example.com/v1', empty: false },
    })

    await buttonByText(w, '联网识别').trigger('click')
    await flushPromises()

    // 确认框必须出现在发送之前，并且带着地址（规格 §7"执行前明确显示服务"）。
    expect(confirm).toHaveBeenCalledTimes(1)
    expect(String(confirm.mock.calls[0][0])).toContain('https://ocr.example.com/v1')
    // 只发一次：探针+实跑是两次上传，等于没问过用户就把图送出去两遍。
    expect(calls.recognizeText).toHaveBeenCalledTimes(1)
    expect(calls.recognizeText).toHaveBeenCalledWith('a1', 'api')
    expect(w.text()).toContain('识别出的文字')
  })

  it('用户取消确认时一次都不发送', async () => {
    const w = setup({ settings: { 'ocr.api_base_url': 'https://ocr.example.com/v1' } })
    await flushPromises()
    vi.spyOn(window, 'confirm').mockReturnValue(false)

    await buttonByText(w, '联网识别').trigger('click')
    await flushPromises()

    expect(calls.recognizeText).not.toHaveBeenCalled()
  })

  it('没有配置外部地址时一次都不发送，并说清楚去哪配', async () => {
    const w = setup({ settings: {} })
    await flushPromises()
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(true)

    await buttonByText(w, '联网识别').trigger('click')
    await flushPromises()

    expect(confirm).not.toHaveBeenCalled()
    expect(calls.recognizeText).not.toHaveBeenCalled()
    expect(w.text()).toContain('尚未配置外部 OCR 服务')
  })

  it('本机识别不弹确认框，直接发一次', async () => {
    const w = setup()
    await flushPromises()
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
    calls.recognizeText.mockResolvedValue({
      ok: true,
      data: { assetId: 'a1', text: '本机文字', engine: 'local', networked: false, endpoint: null, empty: false },
    })

    await buttonByText(w, '识别文字').trigger('click')
    await flushPromises()

    expect(confirm).not.toHaveBeenCalled()
    expect(calls.recognizeText).toHaveBeenCalledTimes(1)
    expect(calls.recognizeText).toHaveBeenCalledWith('a1', 'local')
    expect(w.text()).toContain('本机')
  })

  it('读取失败有错误态和重试入口', async () => {
    const w = setup({ readError: '资产文件缺失' })
    await flushPromises()
    expect(w.text()).toContain('资产文件缺失')
    calls.read.mockResolvedValue({ ok: true, data: { data: PNG_BASE64, mediaType: 'image/png' } })
    await w.get('.asset-preview__retry').trigger('click')
    await flushPromises()
    expect(w.find('.asset-preview__error').exists()).toBe(false)
  })

  it('没有资产的行明说没有可预览的图片，不留空占位', async () => {
    wrapper = mount(InboxAssetPreview, {
      props: { inboxItemId: 'i1', assetId: null, title: '旧附件' },
      global: { plugins: [ElementPlus] },
    })
    await flushPromises()
    expect(wrapper.text()).toContain('没有可预览的图片')
    expect(wrapper.find('img').exists()).toBe(false)
    expect(calls.read).not.toHaveBeenCalled()
  })
})
