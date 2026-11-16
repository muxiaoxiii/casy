import { createApp } from 'vue'
import { createPinia } from 'pinia'
import ElementPlus from 'element-plus'
import 'element-plus/dist/index.css'
import StickyNoteWindow from './modules/sticky/StickyNoteWindow.vue'
import './style.css'
import './assets/theme.css'
import './shared/ui/ui-utils.css'

/**
 * 便签独立小窗入口（V2 规格 §6.1）。
 *
 * **不要往这里加东西。** 这个入口刻意不挂：
 *   · `router` —— 便签窗没有路由，它的 note ID 来自 URL query；
 *   · `App.vue` —— 那会重复挂侧栏、托盘菜单和全局拖放 handler，
 *     于是每开一张便签就多一份监听器，一次拖放会往 Inbox 里塞 N 条；
 *   · `initializePluginSystem()` —— 插件会把 AI 工具、托盘广播一股脑注册进来。
 *
 * 数据通路不走插件系统：`casyContext` 的服务实例由 `registerServices()` 提供，
 * 便签窗只需要 `sticky` / `capture` / `cases` 三个。
 */
import { registerServices } from './core/services'
import { casyContext } from './core/plugin/context'

const app = createApp(StickyNoteWindow)
app.config.errorHandler = (error, _instance, info) => {
  console.error(`[Casy sticky] Vue ${info}:`, error)
}
app.use(createPinia())
app.use(ElementPlus)

// 服务注册失败不能让便签窗白屏：至少要能看到"读取失败"而不是空窗。
registerServices()
  .then(() => {
    app.mount('#app')
  })
  .catch((error) => {
    console.error('[Casy sticky] 服务注册失败:', error)
    document.querySelector('#app').innerHTML =
      '<p style="padding:16px;font:13px/1.7 system-ui;color:#d93b3b">便签服务启动失败，请重开此窗口。</p>'
  })
