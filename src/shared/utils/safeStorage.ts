/**
 * localStorage 的安全读写。
 *
 * 为什么需要它：`localStorage` 在 Safari 无痕模式、Chromium 的"阻止第三方
 * Cookie"、以及企业策略禁用站点数据时会**抛异常**，而不是返回 null。
 * 而仓库里十几处 `localStorage.getItem(...)` 是裸的——
 * 其中两处落在应用启动路径上：
 *
 *   · `src/locales/index.ts` 在 `main.js` 顶部 import，模块求值期抛错
 *     → Vue 从未 mount，白屏；
 *   · `App.vue` 的 `sidebarCollapsed` 在 setup 期读 → 同样白屏。
 *
 * 更糟的是这两处都早于 `main.js` 里 `window.onerror` 的安装
 * （ES import 先于模块体求值），所以连前端崩溃日志都不会留下。
 *
 * 兄弟组件 `ListToolbar.vue` 和 `TasksView` 的自定义透视已经各自兜了底，
 * 但每家一份写法会漂移，收到这里一份。
 *
 * 语义约定：
 * - `readStorage` 读失败按"没有这个键"处理（返回 null）；
 * - `writeStorage` / `removeStorage` 返回**是否真的写进去了**。
 *   不能写成 `storage()?.setItem(...)` 就 `return true`：可选链在 storage
 *   取不到时会静默短路，"存储被禁用"会被报成"写成功了"，调用方据此提示
 *   "已保存"就是在说谎。这一条由本文件的测试钉住。
 * - 写失败**不抛**——调用方自己决定要不要告诉用户（TasksView 的自定义
 *   透视就是在写失败时报"删除未持久化"，见该文件注释）。
 */
function storage(): Storage | null {
  try {
    return window.localStorage ?? null
  } catch {
    // 某些环境连访问 window.localStorage 这个属性本身都会抛
    return null
  }
}

export function readStorage(key: string): string | null {
  const store = storage()
  if (!store) return null
  try {
    return store.getItem(key)
  } catch {
    return null
  }
}

export function writeStorage(key: string, value: string): boolean {
  const store = storage()
  if (!store) return false
  try {
    store.setItem(key, value)
    return true
  } catch {
    return false
  }
}

export function removeStorage(key: string): boolean {
  const store = storage()
  if (!store) return false
  try {
    store.removeItem(key)
    return true
  } catch {
    return false
  }
}
