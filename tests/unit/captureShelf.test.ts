// @vitest-environment jsdom
/**
 * 截图暂存架（CaptureShelf）的边界。
 *
 * 守住的边界：
 *   1. **点缩略图真的会读图。** 修前 `openPreview()` 只做
 *      `preview.value = assetId`，而模板从来没读过 `preview`——点下去毫无反应，
 *      一整个 ref 加一个 handler 全是死的。现在按 ID 受控读取并渲染 `<img>`。
 *   2. **"加入当前截图"已移除。** 它读 URL 上的 `?asset=`，但后端
 *      `open_capture_shelf_window(app)` 不接受参数、只建 `shelf.html`，
 *      主窗口也没有把资产 ID 拼进 URL 的通道——按钮 100% 落到
 *      "没有指定要暂存的截图"。真实入口在主窗口的收件箱里，空态文案照这个说。
 *   3. **读取失败要单独说**，不能和"暂存架是空的"混在一起。
 *   4. **取出后开着的那条预览要收起**，不然预览区指向一个已经不在列表里的项。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import CaptureShelf from '../../src/modules/capture/CaptureShelf.vue'

const calls = vi.hoisted(() => ({
  listShelf: vi.fn(),
  read: vi.fn(),
  removeFromShelf: vi.fn(),
  openPinWindow: vi.fn(),
}))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    capture: {
      listShelf: calls.listShelf,
      read: calls.read,
      removeFromShelf: calls.removeFromShelf,
      openPinWindow: calls.openPinWindow,
    },
  },
}))

/** 1×1 透明 PNG 的 base64（真实字节）。 */
const PNG_BASE64 = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFAAH/q842iQAAAABJRU5ErkJggg=='

const SHELF_ITEMS = [
  { assetId: 'a1', mediaType: 'image/png', originalName: '传票截图.png', ordinal: 2 },
  { assetId: 'a2', mediaType: 'image/png', originalName: '标注版.png', ordinal: 1, originalAssetId: 'a0' },
  { assetId: 'a3', mediaType: 'image/png', originalName: '已丢失的图.png', ordinal: 0, missingSince: '2026-11-01 10:00:00' },
]

let wrapper: VueWrapper | undefined

beforeEach(() => {
  vi.stubGlobal('URL', {
    ...URL,
    createObjectURL: vi.fn(() => 'blob:shelf-preview'),
    revokeObjectURL: vi.fn(),
  })
  calls.listShelf.mockResolvedValue({ ok: true, data: SHELF_ITEMS })
  calls.read.mockResolvedValue({ ok: true, data: { data: PNG_BASE64, mediaType: 'image/png' } })
  calls.removeFromShelf.mockResolvedValue({ ok: true, data: SHELF_ITEMS.slice(0, 2) })
  calls.openPinWindow.mockResolvedValue({ ok: true, data: 'pin-a1' })
})

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  vi.clearAllMocks()
})

async function ready() {
  wrapper = mount(CaptureShelf, { global: { plugins: [ElementPlus] } })
  for (let i = 0; i < 10 && wrapper.vm.loading; i += 1) await flushPromises()
  await flushPromises()
  return wrapper
}

const thumbByText = (w: VueWrapper, text: string) =>
  w.findAll('button.shelf-thumb').find((node) => node.text().includes(text))!

describe('CaptureShelf', () => {
  it('lists every shelved capture with its derived/missing badges', async () => {
    const w = await ready()
    expect(w.vm.count).toBe(3)
    expect(w.findAll('.shelf-item')).toHaveLength(3)
    expect(w.text()).toContain('标注版')
    expect(w.text()).toContain('文件缺失')
    expect(w.findAll('.shelf-missing')).toHaveLength(1)
  })

  it('reads and shows the image when a thumbnail is clicked', async () => {
    const w = await ready()
    // 修前这里一次 read 都不会发生：preview 是个没人读的死 ref。
    expect(calls.read).not.toHaveBeenCalled()

    await thumbByText(w, '传票截图.png').trigger('click')
    await flushPromises()
    expect(calls.read).toHaveBeenCalledWith('a1')

    const image = w.get('.shelf-preview img')
    expect(image.attributes('src')).toBe('blob:shelf-preview')
    expect(image.attributes('alt')).toBe('传票截图.png')
    // 再点一次同一行 = 收起，不是又读一遍。
    await thumbByText(w, '传票截图.png').trigger('click')
    await flushPromises()
    expect(w.find('.shelf-preview').exists()).toBe(false)
    expect(calls.read).toHaveBeenCalledTimes(1)
  })

  it('says the read failed instead of showing an empty preview panel', async () => {
    calls.read.mockResolvedValue({ ok: false, error: 'CAS-3009|资产文件缺失' })
    const w = await ready()
    await thumbByText(w, '传票截图.png').trigger('click')
    await flushPromises()
    const alert = w.get('.shelf-preview [role="alert"]')
    expect(alert.text()).toContain('CAS-3009')
    expect(w.find('.shelf-preview img').exists()).toBe(false)
  })

  it('removes an item and closes the preview that was showing it', async () => {
    const w = await ready()
    await thumbByText(w, '传票截图.png').trigger('click')
    await flushPromises()
    expect(w.find('.shelf-preview').exists()).toBe(true)

    const remove = w.findAll('.shelf-item')[0].findAll('button').find((b) => b.text() === '取出')!
    await remove.trigger('click')
    await flushPromises()
    expect(calls.removeFromShelf).toHaveBeenCalledWith('a1')
    expect(w.vm.count).toBe(2)
    expect(w.find('.shelf-preview').exists()).toBe(false)
  })

  it('opens the pin window for an item and reports failures', async () => {
    const w = await ready()
    const pin = w.findAll('.shelf-item')[0].findAll('button').find((b) => b.text() === '贴屏')!
    await pin.trigger('click')
    await flushPromises()
    expect(calls.openPinWindow).toHaveBeenCalledWith('a1')

    calls.openPinWindow.mockResolvedValue({ ok: false, error: '贴屏失败：窗口已关闭' })
    const pinAgain = w.findAll('.shelf-item')[1].findAll('button').find((b) => b.text() === '贴屏')!
    await pinAgain.trigger('click')
    await flushPromises()
    // Element Plus 的 ElMessage 会挂到 body 上。
    expect(document.body.textContent).toContain('窗口已关闭')
  })

  it('has no dead "add current capture" entry and points at the real one', async () => {
    const w = await ready()
    // 后端从不给这扇窗传资产 ID，那个按钮 100% 失败，已删。
    expect(w.findAll('button').some((b) => b.text().includes('加入当前截图'))).toBe(false)
    // 空态要指对地方：主窗口收件箱里的「暂存」。
    calls.listShelf.mockResolvedValue({ ok: true, data: [] })
    const empty = await ready()
    expect(empty.text()).toContain('收件箱')
    expect(empty.text()).toContain('暂存')
  })

  it('reports a shelf read failure instead of claiming it is empty', async () => {
    calls.listShelf.mockResolvedValue({ ok: false, error: 'CAS-2010|数据库已锁定' })
    const w = await ready()
    const alert = w.get('[role="alert"]')
    expect(alert.text()).toContain('CAS-2010')
    expect(w.text()).not.toContain('暂存架是空的')
  })
})
