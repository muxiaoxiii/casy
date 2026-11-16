<script setup>
import { ref, onMounted, onUnmounted } from 'vue'
import { safeListen } from '../../core/tauriEvents'
import { casyContext } from '../../core/plugin/context'
import { ElMessage } from 'element-plus'
import { Bell, Check, Clock } from '../icons'

const visible = ref(false)
const queue = ref([]) // 提醒队列（后端可能一次触发多条）
const current = ref(null)
let unlisten = null

function showNext() {
  if (queue.value.length === 0) {
    visible.value = false
    current.value = null
    return
  }
  current.value = queue.value.shift()
  visible.value = true
  // 自动关闭（8 秒后如有下一条继续展示）
  setTimeout(() => {
    if (queue.value.length > 0) {
      showNext()
    } else {
      visible.value = false
      current.value = null
    }
  }, 8000)
}

async function setupListener() {
  try {
    unlisten = safeListen('reminder:triggered', (event) => {
      const payload = event.payload
      const msg = typeof payload === 'string' ? payload : payload?.message
      if (!msg) return
      queue.value.push({ message: msg, at: payload?.at || '', taskId: payload?.taskId || null, reminderLogId: payload?.reminderLogId || null })
      if (!visible.value) showNext()
      // 同时给一条系统级提示（不阻塞）
      ElMessage({
        message: '🔔 ' + msg.split('\n')[0],
        duration: 4000,
      })
    })
  } catch (e) {
    console.warn('[Casy] 提醒事件监听未建立:', e)
  }
}

function snooze() {
  visible.value = false
  ElMessage.info('已稍后提醒（本地）')
  recordFeedback('snoozed')
}
function dismiss() {
  visible.value = false
  current.value = null
  recordFeedback('dismissed')
}

// 提醒处理反馈回收 → reminded 行为事件（支撑"懂你的节奏"学习）
// casyContext.reminder 在浏览器预览/插件未注册时为 undefined（插件 Proxy 的 get
// 落到 Reflect.get → undefined，不抛错），读 .recordFeedback 是同步 TypeError。
// 这是本仓库的典型 P1 形状，两个调用点都必须挡住。
function recordFeedback(status) {
  const item = current.value
  if (!item) return
  const reminder = casyContext.reminder
  if (!reminder || typeof reminder.recordFeedback !== 'function') return
  Promise.resolve(reminder.recordFeedback({
    reminderLogId: item.reminderLogId || null,
    taskId: item.taskId || null,
    status,
  })).then((res) => {
    if (res && res.ok === false) console.warn('[Casy] 提醒反馈未记录:', res.error)
  }).catch((e) => {
    console.warn('[Casy] 提醒反馈记录失败:', e)
  })
}

onMounted(setupListener)
onUnmounted(() => { if (unlisten) unlisten() })
</script>

<template>
  <!-- 提醒触发面板：右上角浮层 -->
  <Transition name="reminder-pop">
    <div v-if="visible && current" class="reminder-toast">
      <div class="rt-head ui-row ui-mb-8">
        <el-icon class="rt-icon"><Bell /></el-icon>
        <span class="rt-title">Casy 期限提醒</span>
        <span class="rt-time">{{ current.at || '' }}</span>
      </div>
      <div class="rt-body">{{ current.message }}</div>
      <div class="rt-actions">
        <el-button size="small" @click="snooze">
          <el-icon><Clock /></el-icon> 稍后提醒
        </el-button>
        <el-button size="small" type="primary" @click="dismiss">
          <el-icon><Check /></el-icon> 知道了
        </el-button>
      </div>
    </div>
  </Transition>
</template>

<style scoped>
.reminder-toast {
  position: fixed;
  top: 56px;
  right: 20px;
  width: 340px;
  /* 修前写死 #fff：dark / docket-dark / solarized-dark 三套主题下
     .rt-body 的 color: var(--c-text) 是 #F5F7FA 级的近白字 → 近白字压纯白底，
     正文完全看不见。卡片底色必须走 --c-bg-card。 */
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-left: 3px solid var(--c-warning);
  border-radius: 8px;
  box-shadow: var(--shadow-lg);
  z-index: 3000;
  padding: 14px 16px;
}
.rt-icon { color: var(--c-warning); font-size: 16px; }
.rt-title { font-weight: 600; font-size: 13px; flex: 1; }
.rt-time { font-size: 11px; color: var(--gray-400); }
.rt-body {
  font-size: 13px;
  color: var(--c-text);
  line-height: 1.7;
  white-space: pre-line;
  background: var(--c-bg-subtle);
  border-radius: 6px;
  padding: 10px;
  margin-bottom: 10px;
}
.rt-actions { display: flex; justify-content: flex-end; gap: 8px; }

/* 修前是 `transition: all ... ease`：all 会把 z-index/padding 一起过渡，
   ease 不是本系统的缓动令牌。 */
.reminder-pop-enter-active {
  transition:
    opacity var(--motion-fast) var(--ease-out),
    transform var(--motion-fast) var(--ease-out);
}
.reminder-pop-leave-active {
  transition:
    opacity var(--motion-fast) var(--ease-in),
    transform var(--motion-fast) var(--ease-in);
}
.reminder-pop-enter-from { opacity: 0; transform: translateX(20px); }
.reminder-pop-leave-to { opacity: 0; transform: translateX(20px); }
</style>
