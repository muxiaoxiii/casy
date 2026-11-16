// ============================================================
// 拖放落点判定（V2 规格 §3.1）
// ============================================================
// 一次拖放会有两个信号同时到达：
//  1. WebKit 派发的 DOM `drop` 事件 —— 带 WebView 内 CSS 像素坐标；
//  2. Tauri 的 `tauri://drag-drop` —— 带**物理像素**的屏幕坐标。
// 二者到达顺序不固定，所以不能靠"谁先到算谁的"。唯一可靠的裁决依据是
// **落点**：把两个坐标系统一到同一处函数里换算，App 的全局监听和页内
// 拖放区据此各自判断该不该消费。
// 否则一次拖放会同时被 InboxView 的拖放区和 App 的全局监听消费，
// 产生两条 Inbox 记录——用户看到的是"拖一个文件进了两遍"。
// ============================================================

export interface CssPoint {
  x: number
  y: number
}

export interface PhysicalPoint {
  x: number
  y: number
}

/**
 * 把 Tauri 的物理屏幕坐标换算成 WebView 内 CSS 像素坐标。
 *
 * 近似之处要说明白：`window.screenX/Y` 是 CSS 像素、相对主屏左上角，
 * 而多屏非零偏移、窗口跨屏、系统缩放与 WebView 缩放不完全一致时会有
 * 几像素误差。所以判定区域要留 `slack` 余量，且**判错的方向是安全的**：
 * 误判为"落在页内"只少一个对话框，误判为"落在页外"会多一条记录。
 */
export function physicalToCss(point: PhysicalPoint, slack = 0): CssPoint {
  const scale = window.devicePixelRatio || 1
  return {
    x: point.x / scale - (window.screenX || 0) + slack,
    y: point.y / scale - (window.screenY || 0) + slack,
  }
}

/** 该点是否落在元素内（含 slack 容差）。元素不在文档里时返回 false。 */
export function isPointInside(element: Element | null, point: CssPoint, slack = 0): boolean {
  if (!element || typeof element.getBoundingClientRect !== 'function') return false
  const rect = element.getBoundingClientRect()
  if (!rect.width && !rect.height) return false
  return (
    point.x >= rect.left - slack &&
    point.x <= rect.right + slack &&
    point.y >= rect.top - slack &&
    point.y <= rect.bottom + slack
  )
}

/** 页面级拖放区选择器。Inbox 页与 App 全局监听用同一个常量，避免两处写死两份。 */
export const INBOX_DROP_ZONE_SELECTOR = '.inbox-drop-zone'

/**
 * 这次拖放的落点是否在收件箱拖放区里。
 * 找不到元素（不在收件箱路由、组件未挂载）时返回 false——交回全局处理。
 */
export function isDropInsideInboxZone(physical: PhysicalPoint, slack = 8): boolean {
  if (!physical || typeof physical.x !== 'number' || typeof physical.y !== 'number') return false
  const zone = document.querySelector(INBOX_DROP_ZONE_SELECTOR)
  return isPointInside(zone, physicalToCss(physical, slack), slack)
}
