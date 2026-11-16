import { createApp } from 'vue'
import { createPinia } from 'pinia'
import ElementPlus from 'element-plus'
import 'element-plus/dist/index.css'
import CaptureShelf from './modules/capture/CaptureShelf.vue'
import './style.css'
import './assets/theme.css'
import './shared/ui/ui-utils.css'
import { registerServices } from './core/services'

/**
 * 截图暂存架入口（V2 规格 §7 的角落堆栈）。
 *
 * 与 `sticky-main.js` / `pin-main.js` 同一套纪律：不挂 router、不挂 App.vue、
 * 不初始化插件系统——暂存架是一扇独立小窗，重复注册全局监听会让一次拖放
 * 触发多份处理。
 */
const app = createApp(CaptureShelf)
app.config.errorHandler = (error, _instance, info) => {
  console.error(`[Casy shelf] Vue ${info}:`, error)
}
app.use(createPinia())
app.use(ElementPlus)
registerServices()
  .then(() => app.mount('#app'))
  .catch((error) => {
    console.error('[Casy shelf] 服务注册失败:', error)
    document.querySelector('#app').innerHTML =
      '<p style="padding:16px;font:13px/1.7 system-ui;color:#d93b3b">暂存架服务启动失败，请重开此窗口。</p>'
  })
