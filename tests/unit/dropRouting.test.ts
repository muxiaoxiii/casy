// @vitest-environment jsdom
/**
 * 拖放落点判定（V2 规格 §3.1「只能有一个消费者」）
 *
 * 守住的边界：一次拖放会同时产生 DOM `drop`（WebView 内 CSS 像素）和
 * Tauri `tauri://drag-drop`（物理像素屏幕坐标），两者到达顺序不固定。
 * 裁决必须看落点而不是看时序——否则 InboxView 的拖放区和 App 的全局监听
 * 会同时消费，用户拖一个文件进两遍收件箱。
 */
import { afterEach, describe, expect, it } from 'vitest'
import {
  INBOX_DROP_ZONE_SELECTOR,
  isDropInsideInboxZone,
  isPointInside,
  physicalToCss,
} from '../../src/core/dropRouting'

function makeZone(rect: { left: number; top: number; width: number; height: number }) {
  const element = document.createElement('div')
  element.className = 'inbox-drop-zone'
  element.getBoundingClientRect = () =>
    ({ left: rect.left, top: rect.top, width: rect.width, height: rect.height, right: rect.left + rect.width, bottom: rect.top + rect.height, x: rect.left, y: rect.top, toJSON: () => ({}) }) as DOMRect
  document.body.appendChild(element)
  return element
}

const originalDpr = window.devicePixelRatio

afterEach(() => {
  document.body.innerHTML = ''
  Object.defineProperty(window, 'devicePixelRatio', { value: originalDpr, configurable: true })
  Object.defineProperty(window, 'screenX', { value: 0, configurable: true })
  Object.defineProperty(window, 'screenY', { value: 0, configurable: true })
})

describe('physicalToCss', () => {
  it('按 devicePixelRatio 换算并扣掉窗口在主屏上的偏移', () => {
    Object.defineProperty(window, 'devicePixelRatio', { value: 2, configurable: true })
    Object.defineProperty(window, 'screenX', { value: 100, configurable: true })
    Object.defineProperty(window, 'screenY', { value: 50, configurable: true })
    // 物理 (1000, 500) → 逻辑 (500, 250) → 扣掉窗口原点 (100, 50) → WebView 内 (400, 200)
    expect(physicalToCss({ x: 1000, y: 500 })).toEqual({ x: 400, y: 200 })
  })

  it('缩放为 1 时是恒等换算（扣掉窗口原点）', () => {
    Object.defineProperty(window, 'devicePixelRatio', { value: 1, configurable: true })
    Object.defineProperty(window, 'screenX', { value: 20, configurable: true })
    Object.defineProperty(window, 'screenY', { value: 10, configurable: true })
    expect(physicalToCss({ x: 120, y: 60 })).toEqual({ x: 100, y: 50 })
  })
})

describe('isPointInside', () => {
  it('点在矩形内为真，矩形外为假', () => {
    const element = makeZone({ left: 10, top: 20, width: 100, height: 40 })
    expect(isPointInside(element, { x: 50, y: 30 })).toBe(true)
    expect(isPointInside(element, { x: 5, y: 30 })).toBe(false)
    expect(isPointInside(element, { x: 50, y: 70 })).toBe(false)
  })

  it('允许容差：判错的方向必须是"少一个对话框"，不能是"多一条记录"', () => {
    const element = makeZone({ left: 10, top: 20, width: 100, height: 40 })
    // 差 5px 落在区外，slack=8 时算区内——宁可少弹一次对话框，
    // 也不能把落在列表区的拖放当成落在拖放区。
    expect(isPointInside(element, { x: 6, y: 30 }, 8)).toBe(true)
    expect(isPointInside(element, { x: 1, y: 30 }, 8)).toBe(false)
  })

  it('元素不在文档里时返回 false，交回全局处理', () => {
    const element = document.createElement('div')
    expect(isPointInside(element, { x: 0, y: 0 })).toBe(false)
    expect(isPointInside(null, { x: 0, y: 0 })).toBe(false)
  })
})

describe('isDropInsideInboxZone', () => {
  it('落点在拖放区内：这一次拖放归 InboxView 消费', () => {
    Object.defineProperty(window, 'devicePixelRatio', { value: 1, configurable: true })
    Object.defineProperty(window, 'screenX', { value: 0, configurable: true })
    Object.defineProperty(window, 'screenY', { value: 0, configurable: true })
    makeZone({ left: 0, top: 0, width: 800, height: 120 })
    expect(isDropInsideInboxZone({ x: 400, y: 60 })).toBe(true)
  })

  it('落点在列表/详情区：不归拖放区，交给 App 的全局监听', () => {
    Object.defineProperty(window, 'devicePixelRatio', { value: 1, configurable: true })
    Object.defineProperty(window, 'screenX', { value: 0, configurable: true })
    Object.defineProperty(window, 'screenY', { value: 0, configurable: true })
    makeZone({ left: 0, top: 0, width: 800, height: 120 })
    expect(isDropInsideInboxZone({ x: 400, y: 600 })).toBe(false)
  })

  it('不在收件箱路由（没有拖放区元素）时返回 false', () => {
    expect(isDropInsideInboxZone({ x: 0, y: 0 })).toBe(false)
  })

  it('坐标缺失/非法时不猜，返回 false', () => {
    makeZone({ left: 0, top: 0, width: 800, height: 120 })
    expect(isDropInsideInboxZone(undefined as never)).toBe(false)
    expect(isDropInsideInboxZone({ x: Number.NaN, y: 10 })).toBe(false)
  })

  it('选择器是共享常量，避免 App 和 InboxView 各写死一份', () => {
    expect(INBOX_DROP_ZONE_SELECTOR).toBe('.inbox-drop-zone')
  })
})
