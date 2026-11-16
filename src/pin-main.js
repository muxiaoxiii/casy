import { createApp } from 'vue'
import { createPinia } from 'pinia'
import ElementPlus from 'element-plus'
import 'element-plus/dist/index.css'
import PinWindow from './modules/capture/PinWindow.vue'
import './style.css'
import './assets/theme.css'
import './shared/ui/ui-utils.css'
import { registerServices } from './core/services'

/**
 * 贴屏小窗入口（V2 规格 §7）。
 *
 * **不要往这里加东西。** 与 `sticky-main.js` 同理：不挂 router、不挂 App.vue、
 * 不初始化插件系统。贴屏窗只需要 ctx.capture（按 asset ID 读图）。
 */
const app = createApp(PinWindow)
app.config.errorHandler = (error, _instance, info) => {
  console.error(`[Casy pin] Vue ${info}:`, error)
}
app.use(createPinia())
app.use(ElementPlus)
registerServices()
  .then(() => app.mount('#app'))
  .catch((error) => {
    console.error('[Casy pin] 服务注册失败:', error)
    document.querySelector('#app').innerHTML =
      '<p style="padding:16px;font:13px/1.7 system-ui;color:#d93b3b">贴图服务启动失败，请重开此窗口。</p>'
  })
