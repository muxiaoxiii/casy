<script setup>
import { ref, computed } from 'vue'
import { Warning, Close, RefreshRight } from '../icons'

const props = defineProps({
  /** 降级原因 */
  reason: { type: String, default: '' },
  title: { type: String, default: 'AI 功能降级' },
  dismissible: { type: Boolean, default: true },
  /** 替代方案描述 */
  alternative: { type: String, default: '' },
  /** 功能名称（用于 localStorage key） */
  feature: { type: String, default: 'global' },
  /** 是否可重试 */
  retryable: { type: Boolean, default: true },
})

const emit = defineEmits(['retry', 'close'])

const storageKey = computed(() => `casy_degraded_dismissed_${props.feature}`)

const visible = ref(true)

// localStorage 在隐私模式 / 存储被禁用时会抛。兄弟组件 ListToolbar 和
// TasksView 的自定义透视都做了兜底，这里原来没有——而 DegradedBanner 是
// UiDataState 的子组件，setup 期抛异常会把整个列表页变成空白。
function readDismissed() {
  try {
    const dismissed = localStorage.getItem(storageKey.value)
    return dismissed ? parseInt(dismissed, 10) : null
  } catch { return null }
}
function writeDismissed(value) {
  try { localStorage.setItem(storageKey.value, value); return true } catch { return false }
}
function forgetDismissed() {
  try { localStorage.removeItem(storageKey.value) } catch { /* 忽略 */ }
}

// 初始化时检查是否已关闭
function checkDismissed() {
  const dismissed = readDismissed()
  if (dismissed === null || Number.isNaN(dismissed)) return
  // 24 小时内不再显示
  if (Date.now() - dismissed < 24 * 60 * 60 * 1000) {
    visible.value = false
  } else {
    forgetDismissed()
  }
}

if (props.dismissible) checkDismissed()

function handleClose() {
  visible.value = false
  // 写不进去（隐私模式/配额满）时也要照常通知调用方：横幅已经收起，
  // 静默失败会让调用方以为偏好已持久化，下次打开又弹一遍。
  writeDismissed(String(Date.now()))
  emit('close')
}

function handleRetry() {
  emit('retry')
}
</script>

<template>
  <Transition name="banner-slide">
    <div v-if="visible" class="degraded-banner" role="alert">
      <div class="banner-icon">
        <el-icon :size="16"><Warning /></el-icon>
      </div>

      <div class="banner-body">
        <span class="banner-title">{{ title }}</span>
        <span v-if="reason" class="banner-reason">{{ reason }}</span>
        <span v-if="alternative" class="banner-alt">
          当前使用：{{ alternative }}
        </span>
      </div>

      <div class="banner-actions">
        <el-button
          v-if="retryable"
          size="small"
          type="warning"
          text
          @click="handleRetry"
        >
          <el-icon class="retry-icon"><RefreshRight /></el-icon>
          重试
        </el-button>
        <el-button
          v-if="dismissible"
          size="small"
          text
          aria-label="关闭提示"
          @click="handleClose"
          :icon="Close"
        />
      </div>
    </div>
  </Transition>
</template>

<style scoped>
.degraded-banner {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  padding: 10px 16px;
  background: var(--c-warning-light);
  border-left: 3px solid var(--c-warning);
  border-radius: 0 6px 6px 0;
  margin-bottom: 12px;
}

.banner-icon {
  flex-shrink: 0;
  color: var(--c-warning-dark);
  margin-top: 1px;
}

.banner-body {
  flex: 1;
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.banner-title {
  font-size: 13px;
  font-weight: 600;
  color: var(--c-text);
}

.banner-reason {
  font-size: 12px;
  /* 修前 #A16207：--c-warning-light 在三个暗色主题里是 #3D3308 / #362912 /
     #342d1f（极深棕），深琥珀压深棕 ≈ 2.3:1，12px 正文读不了。
     --c-warning 自己会翻面（暗色主题里是 #f1c76e 一类亮琥珀），跟底色配。 */
  color: var(--c-warning);
  line-height: 1.4;
}

.banner-alt {
  font-size: 12px;
  color: var(--c-warning);
  line-height: 1.4;
}

.banner-actions {
  display: flex;
  align-items: center;
  gap: 4px;
  flex-shrink: 0;
}

.retry-icon {
  margin-right: 2px;
}

/* 过渡动画 —— 修前 transition: all：all 会把 margin-bottom / border-radius
   一起插值，横幅进出时整块内容跟着抖。改成显式属性列表。 */
.banner-slide-enter-active {
  transition: opacity var(--motion-base) var(--ease-out),
    transform var(--motion-base) var(--ease-out);
}

.banner-slide-leave-active {
  transition: opacity var(--motion-base) var(--ease-in),
    transform var(--motion-base) var(--ease-in);
}

.banner-slide-enter-from {
  opacity: 0;
  transform: translateY(-8px);
}

.banner-slide-leave-to {
  opacity: 0;
  transform: translateY(-8px);
}
</style>
