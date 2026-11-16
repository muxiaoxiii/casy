import { createI18n } from 'vue-i18n'
import zhCN from './zh-CN.json'
import enUS from './en-US.json'
import { readStorage } from '../shared/utils/safeStorage'

// 原来是裸的 localStorage.getItem：这个模块在 main.js 顶部 import，
// 隐私模式下 storage 被禁用时读一下就让整个应用起不来（白屏，
// 且早于 window.onerror 的安装，连崩溃日志都没有）。现在读失败退回默认语言。
const savedLanguage = readStorage('casy_language') || 'zh-CN'

const i18n = createI18n({
  legacy: false, // use Composition API
  locale: savedLanguage,
  fallbackLocale: 'en-US',
  messages: {
    'zh-CN': zhCN,
    'en-US': enUS,
  },
})

export default i18n
