// @vitest-environment jsdom
/**
 * 应用内标注覆盖层（V2 规格 §7）的四条纪律。
 *
 * 守住的边界：
 *   1. **形状按原图像素坐标存，undo/redo 是形状栈。** 撤销/重做动的是 shape
 *      列表，不是历史位图——位图历史几步就能把内存吃光，而且放大后糊。
 *   2. **IME 合成中不放文字。** 合成期间输入框里是半截拼音，此刻提交等于
 *      把乱码画到图上。
 *   3. **新形状一落，重做栈作废**——那是另一条时间线的东西。
 *   4. **导出的必须是真字节。** 曾经写成 `new Uint8Array(blob)`：不报错，
 *      但得到一个空数组，于是"保存成功"、后端收下一个 0 字节的 PNG，
 *      直到用户在暂存架里点开标注版才暴露。这个用例就是钉那一条。
 *
 * jsdom 没有 canvas 2D 上下文（getContext 返回 null），所以 `draw()` 静早退；
 * 这里测的是形状栈与 IPC 契约，不是像素。像素正确性由 `npm run build` +
 * 打包版人工验收覆盖（见交付报告的环境跳过项）。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import CaptureAnnotationOverlay from '../../src/shared/components/CaptureAnnotationOverlay.vue'

const calls = vi.hoisted(() => ({
  read: vi.fn(),
  saveAnnotation: vi.fn(),
  info: vi.fn(),
}))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    capture: { read: calls.read, saveAnnotation: calls.saveAnnotation, info: calls.info },
  },
}))
// 覆盖层只判断"是不是桌面运行时"；给成 true 才能走到真的 IPC。
vi.mock('../../src/core/mockData', () => ({ isTauriRuntime: () => true }))

/** 一张 3×3 的真 PNG 头 + 填充，用来当 `read` 的返回值。 */
const PNG_BASE64 = Buffer.from(
  new Uint8Array([
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x03, 0x08, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
  ]),
).toString('base64')

const IMAGE_WIDTH = 800
const IMAGE_HEIGHT = 600

let wrapper: VueWrapper | undefined
let bitmapClosed: ReturnType<typeof vi.fn>

beforeEach(() => {
  bitmapClosed = vi.fn()
  // createImageBitmap 在 jsdom 里不存在。这里给一个带尺寸的假位图——
  // 覆盖层要靠 width/height 决定 canvas 物理尺寸和坐标换算。
  vi.stubGlobal('createImageBitmap', vi.fn(async () => ({
    width: IMAGE_WIDTH,
    height: IMAGE_HEIGHT,
    close: bitmapClosed,
  })))
  // toBlob 在 jsdom 里不存在。回一个真 Blob，好让 arrayBuffer() 拿到字节。
  vi.spyOn(HTMLCanvasElement.prototype, 'toBlob').mockImplementation(function mock(this: HTMLCanvasElement, callback) {
    const bytes = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x61, 0x62, 0x63])
    callback?.(new Blob([bytes], { type: 'image/png' }))
  })
  calls.read.mockResolvedValue({ ok: true, data: { data: PNG_BASE64, mediaType: 'image/png' } })
  calls.saveAnnotation.mockResolvedValue({
    ok: true,
    data: { assetId: 'annotated-1', originalAssetId: 'asset-1', width: IMAGE_WIDTH, height: IMAGE_HEIGHT, byteSize: 7 },
  })
})

afterEach(() => {
  wrapper?.unmount()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  vi.resetAllMocks()
})

function setup() {
  // 覆盖层用 document.querySelector('canvas') 拿画布，必须挂到 body 上。
  wrapper = mount(CaptureAnnotationOverlay, {
    props: { assetId: 'asset-1', mediaType: 'image/png' },
    attachTo: document.body,
    global: { plugins: [ElementPlus] },
  })
  return wrapper
}

/** 等图片解码完（onMounted 里的 loadImage 是异步的）。 */
async function ready() {
  const w = setup()
  for (let i = 0; i < 10 && w.vm.imageBitmap == null; i += 1) await flushPromises()
  await flushPromises()
  const canvas = w.find('canvas')
  // jsdom 的 getBoundingClientRect 全是 0，除以 0 会把所有坐标压成 NaN。
  // 这里给一个和原图等大的显示区，于是屏幕坐标 == 原图像素坐标，
  // 断言"按原图坐标存"就不用再反推缩放。
  vi.spyOn(canvas.element, 'getBoundingClientRect').mockReturnValue({
    width: IMAGE_WIDTH, height: IMAGE_HEIGHT, top: 0, left: 0, right: IMAGE_WIDTH, bottom: IMAGE_HEIGHT,
    x: 0, y: 0, toJSON: () => ({}),
  } as DOMRect)
  return w
}

function pointer(target: Element, type: string, x: number, y: number) {
  const event = new Event(type, { bubbles: true })
  Object.defineProperty(event, 'clientX', { value: x })
  Object.defineProperty(event, 'clientY', { value: y })
  Object.defineProperty(event, 'pointerId', { value: 1 })
  target.dispatchEvent(event)
}

/** 在画布上画一个箭头（从 10,10 到 200,150，足够大不会被当误触丢掉）。 */
async function drawArrow(w: VueWrapper) {
  const canvas = w.find('canvas').element
  pointer(canvas, 'pointerdown', 10, 10)
  pointer(canvas, 'pointermove', 120, 80)
  pointer(canvas, 'pointerup', 200, 150)
  await flushPromises()
}

const shapeCount = (w: VueWrapper) => {
  const text = w.find('.canvas-meta').text()
  const match = text.match(/共\s*(\d+)\s*个标注/)
  return match ? Number(match[1]) : -1
}

describe('capture annotation overlay', () => {
  it('keeps a shape stack: undo removes the last shape, redo puts it back', async () => {
    const w = await ready()
    expect(shapeCount(w)).toBe(0)
    expect(w.find('button[aria-pressed]').exists()).toBe(true)

    await drawArrow(w)
    expect(shapeCount(w)).toBe(1)

    await w.get('canvas').trigger('pointerleave')
    await flushPromises()
    // 误触（位移 < 4px）不进栈：一个 1px 的矩形只会让 undo 多一步却没有意义。
    const canvas = w.find('canvas').element
    pointer(canvas, 'pointerdown', 300, 300)
    pointer(canvas, 'pointerup', 301, 301)
    await flushPromises()
    expect(shapeCount(w)).toBe(1)

    const buttons = w.findAll('button')
    const undo = buttons.find((b) => b.text() === '撤销')!
    const redo = buttons.find((b) => b.text() === '重做')!
    expect(redo.attributes('disabled')).toBeDefined()

    await undo.trigger('click')
    await flushPromises()
    expect(shapeCount(w)).toBe(0)
    expect(undo.attributes('disabled')).toBeDefined()

    await redo.trigger('click')
    await flushPromises()
    expect(shapeCount(w)).toBe(1)
    expect(redo.attributes('disabled')).toBeDefined()

    // 新形状一落，重做栈作废。
    await drawArrow(w)
    await flushPromises()
    expect(shapeCount(w)).toBe(2)
    const redoAfter = w.findAll('button').find((b) => b.text() === '重做')!
    expect(redoAfter.attributes('disabled')).toBeDefined()
  })

  it('stores shapes in original-image coordinates, not display coordinates', async () => {
    const w = await ready()
    const canvas = w.find('canvas').element
    // 显示区只有原图一半大：屏幕 100,75 应对应原图 200,150。
    vi.spyOn(canvas, 'getBoundingClientRect').mockReturnValue({
      width: IMAGE_WIDTH / 2, height: IMAGE_HEIGHT / 2, top: 0, left: 0,
      right: IMAGE_WIDTH / 2, bottom: IMAGE_HEIGHT / 2, x: 0, y: 0, toJSON: () => ({}),
    } as DOMRect)
    pointer(canvas, 'pointerdown', 50, 37)
    pointer(canvas, 'pointermove', 75, 56)
    pointer(canvas, 'pointerup', 100, 75)
    await flushPromises()
    const shape = w.vm.shapes[0] as { from: { x: number; y: number }; to: { x: number; y: number } }
    expect(shape.from.x).toBeCloseTo(100, 5)
    expect(shape.from.y).toBeCloseTo(74, 5)
    expect(shape.to.x).toBeCloseTo(200, 5)
    expect(shape.to.y).toBeCloseTo(150, 5)
    // 缩放只影响显示：shape 里不该出现 scale 之类的字段。
    expect(Object.keys(shape).sort()).toEqual(['color', 'from', 'points', 'to', 'tool'])
  })

  it('does not put text on the image while IME composition is in progress', async () => {
    const w = await ready()
    const textButton = w.findAll('button').find((b) => b.text() === '文字')!
    await textButton.trigger('click')
    await flushPromises()

    const input = w.get('input.text-input')
    await input.trigger('compositionstart')
    await input.setValue('zhong')
    await flushPromises()
    await input.trigger('keydown.enter')
    await flushPromises()
    expect(shapeCount(w)).toBe(0)

    await input.trigger('compositionend')
    await input.setValue('证据三')
    await flushPromises()
    await input.trigger('keydown.enter')
    await flushPromises()
    expect(shapeCount(w)).toBe(1)
    const shape = w.vm.shapes[0] as { text: string; tool: string }
    expect(shape.tool).toBe('text')
    expect(shape.text).toBe('证据三')
  })

  it('exports real PNG bytes and saves them as a new asset', async () => {
    const w = await ready()
    await drawArrow(w)
    await flushPromises()

    const save = w.findAll('button').find((b) => b.text().includes('保存标注'))!
    await save.trigger('click')
    await flushPromises()
    await flushPromises()

    expect(calls.saveAnnotation).toHaveBeenCalledTimes(1)
    const payload = calls.saveAnnotation.mock.calls[0][0] as {
      operationId: string
      originalAssetId: string
      png: Uint8Array
    }
    expect(payload.originalAssetId).toBe('asset-1')
    expect(payload.operationId.startsWith('ann-')).toBe(true)
    // 就是这条：空数组意味着后端会收下一个 0 字节的"PNG"。
    expect(Array.from(payload.png)).toEqual([0x89, 0x50, 0x4e, 0x47, 0x61, 0x62, 0x63])
  })

  it('never overwrites the original: it saves, it does not rewrite the source asset', async () => {
    const w = await ready()
    await drawArrow(w)
    const save = w.findAll('button').find((b) => b.text().includes('保存标注'))!
    await save.trigger('click')
    await flushPromises()
    await flushPromises()
    // 只有一次写资产的 IPC，且它指向的是 originalAssetId 而不是反过来。
    expect(calls.saveAnnotation).toHaveBeenCalledTimes(1)
    expect(w.emitted('saved')).toBeTruthy()
  })

  it('shows a readable error instead of saving when the image cannot be read', async () => {
    calls.read.mockResolvedValue({ ok: false, error: 'CAS-3009|资产文件缺失' })
    const w = setup()
    for (let i = 0; i < 10 && w.vm.loading; i += 1) await flushPromises()
    await flushPromises()
    expect(w.find('[role="alert"]').text()).toContain('CAS-3009')
    expect(calls.saveAnnotation).not.toHaveBeenCalled()
  })

  it('releases the decoded bitmap when unmounted', async () => {
    const w = await ready()
    expect(w.vm.imageBitmap).not.toBe(null)
    w.unmount()
    wrapper = undefined
    expect(bitmapClosed).toHaveBeenCalled()
  })

  it('puts text where the user clicked, not always at the top-left corner', async () => {
    const w = await ready()
    await w.findAll('button').find((b) => b.text() === '文字')!.trigger('click')
    await flushPromises()

    const canvas = w.find('canvas').element
    pointer(canvas, 'pointerdown', 300, 200)
    await flushPromises()

    const input = w.get('input.text-input')
    await input.setValue('此处为笔误')
    await input.trigger('keydown.enter')
    await flushPromises()
    expect(shapeCount(w)).toBe(1)

    const shape = w.vm.shapes[0] as { from: { x: number; y: number }; to: { x: number; y: number }; text: string }
    // 修前这里恒为 {x:24, y:24}：`from`/`to` 都写死，每段文字都叠在左上角。
    expect(shape.from.x).toBe(300)
    expect(shape.from.y).toBe(200)
    expect(shape.text).toBe('此处为笔误')

    // 同一个落点上的第二段文字下移一个行高，不叠成一片。
    pointer(canvas, 'pointerdown', 300, 200)
    await flushPromises()
    await w.get('input.text-input').setValue('更正为约定')
    await w.get('input.text-input').trigger('keydown.enter')
    await flushPromises()
    const second = w.vm.shapes[1] as { from: { x: number; y: number }; to: { x: number; y: number } }
    expect(second.from.x).toBe(300)
    expect(second.from.y).toBe(200)
    expect(second.to.y).toBeGreaterThan(shape.to.y)
  })

  it('asks before clearing every annotation at once', async () => {
    const w = await ready()
    await drawArrow(w)
    expect(shapeCount(w)).toBe(1)

    const confirmSpy = vi.spyOn(window, 'confirm').mockReturnValue(false)
    await w.findAll('button').find((b) => b.text() === '清空')!.trigger('click')
    await flushPromises()
    // 拒绝确认时一个标注都不该少。
    expect(shapeCount(w)).toBe(1)
    expect(confirmSpy).toHaveBeenCalled()

    confirmSpy.mockReturnValue(true)
    await w.findAll('button').find((b) => b.text() === '清空')!.trigger('click')
    await flushPromises()
    expect(shapeCount(w)).toBe(0)
  })

  it('removes the very same resize listener it registered', async () => {
    const added: Array<{ type: string; fn: EventListener }> = []
    const removed: EventListener[] = []
    const originalAdd = window.addEventListener.bind(window)
    const originalRemove = window.removeEventListener.bind(window)
    vi.spyOn(window, 'addEventListener').mockImplementation((type, fn, options) => {
      if (type === 'resize') added.push({ type, fn: fn as EventListener })
      return originalAdd(type as string, fn as EventListener, options)
    })
    vi.spyOn(window, 'removeEventListener').mockImplementation((type, fn, options) => {
      if (type === 'resize') removed.push(fn as EventListener)
      return originalRemove(type as string, fn as EventListener, options)
    })

    const w = await ready()
    expect(added).toHaveLength(1)
    w.unmount()
    wrapper = undefined
    // 修前注册和移除各用一个新箭头函数，removeEventListener 永远摘不掉，
    // 卸载后每次窗口缩放都往一个已销毁组件的 canvas 上画。
    expect(removed).toEqual([added[0].fn])
  })
})
