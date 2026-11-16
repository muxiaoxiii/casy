<script setup>
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import { useRouter } from 'vue-router'
import { useAiSettingsStore } from '../../stores/aiSettings'
import { Cpu, ArrowRight } from '../icons'
import { tauriCallSafe } from '../../core/tauriBridge'

const router = useRouter()
const settingsStore = useAiSettingsStore()

// 今日调用次数/配额
const todayUsed = ref(null)
const usageError = ref('')
const dailyLimit = ref(0)
const failedToday = ref(0)
const consecutiveFailed = ref(0)

// AI 状态：available / disabled / degraded。
// degraded = 已配置但连续失败（此前这个分支永不返回，AI 挂了用户完全看不出区别）。
const aiStatus = computed(() => {
  if (!settingsStore.config.activeId) return 'disabled'
  return consecutiveFailed.value >= 2 ? 'degraded' : 'available'
})

const statusLabel = computed(() => {
  switch (aiStatus.value) {
    case 'available': return 'AI 已配置'
    case 'disabled': return 'AI 已关闭'
    case 'degraded': return 'AI 降级'
    default: return 'AI 未知'
  }
})

const dotClass = computed(() => {
  switch (aiStatus.value) {
    case 'available': return 'dot-available'
    case 'disabled': return 'dot-disabled'
    case 'degraded': return 'dot-degraded'
    default: return 'dot-disabled'
  }
})

const remaining = computed(() => Math.max(0, dailyLimit.value - (todayUsed.value || 0)))

// Popover 可见性
const popoverVisible = ref(false)

function goToAISettings() {
  popoverVisible.value = false
  router.push({ name: 'settings', query: { tab: 'ai' } })
}

async function loadUsage() {
  usageError.value = ''
  try {
    const result = await tauriCallSafe('get_ai_usage', {})
    if (result.ok && result.data) {
      todayUsed.value = result.data.usedToday
      dailyLimit.value = result.data.dailyLimit
      failedToday.value = Number(result.data.failedToday || 0)
      consecutiveFailed.value = Number(result.data.consecutiveFailed || 0)
    } else {
      todayUsed.value = null
      usageError.value = result.error || '调用次数暂不可用'
    }
  } catch {
    todayUsed.value = null
    usageError.value = '调用次数暂不可用'
  }
}
onMounted(loadUsage)
watch(popoverVisible, visible => { if (visible) void loadUsage() })
// 每分钟刷新一次：连续失败/恢复都要及时反映在徽章上
let usageTimer = 0
onMounted(() => { usageTimer = window.setInterval(() => void loadUsage(), 60000) })
onUnmounted(() => window.clearInterval(usageTimer))
</script>

<template>
  <el-popover
    v-model:visible="popoverVisible"
    placement="bottom-end"
    :width="220"
    trigger="click"
  >
    <template #reference>
      <button type="button" class="ai-badge" title="AI 调用情况" aria-label="AI 调用情况">
        <span class="badge-dot" :class="dotClass"></span>
        <span class="badge-label">调用情况</span>
      </button>
    </template>

    <div class="ai-popover ui-col">
      <div class="popover-header">
        <div class="popover-status ui-row">
          <span class="popover-dot" :class="dotClass"></span>
          <span class="popover-status-text">{{ statusLabel }}</span>
        </div>
        <button
          type="button"
          class="popover-settings-icon"
          aria-label="打开 AI 设置"
          @click="goToAISettings"
        >
          <el-icon :size="14"><Cpu /></el-icon>
        </button>
      </div>

      <p v-if="aiStatus === 'degraded'" class="popover-degraded">
        AI 接口连续失败，已自动回退到规则版处理（分类、意图判断仍可用，只是不含 AI 增强）。
        <el-button text type="primary" size="small" @click="goToAISettings">检查 AI 设置</el-button>
      </p>
      <div class="quota-row">
        <span class="quota-label">今日失败</span>
        <span class="quota-value" :class="{ 'quota-low': failedToday > 0 }">{{ failedToday }}</span>
      </div>
      <div v-if="aiStatus === 'available'" class="popover-quota">
        <div class="quota-row">
          <span class="quota-label" title="已发出的请求次数，包含失败请求">今日请求</span>
          <span class="quota-value">{{ todayUsed ?? '--' }}</span>
        </div>
        <div class="quota-row">
          <span class="quota-label">剩余配额</span>
          <span class="quota-value" :class="{ 'quota-low': todayUsed !== null && dailyLimit > 0 && remaining <= 5 }">{{ todayUsed === null ? '--' : dailyLimit === 0 ? '不限' : remaining }}</span>
        </div>
        <el-progress
          v-if="todayUsed !== null"
          :percentage="dailyLimit === 0 ? 0 : Math.min(100, (todayUsed / dailyLimit) * 100)"
          :stroke-width="4"
          :show-text="false"
          :color="remaining <= 5 ? 'var(--c-warning)' : 'var(--c-primary)'"
        />
        <p v-if="usageError" role="status">{{ usageError }}</p>
      </div>

      <!-- 降级/关闭时配额块整体隐藏，错误原因也随之看不见。
           补一条同口径的说明，别让"调用次数暂不可用"静默消失。 -->
      <p v-else-if="usageError" role="status">{{ usageError }}</p>

      <div v-if="aiStatus === 'disabled'" class="popover-hint">
        <p>AI 功能已关闭，当前使用规则版替代方案。</p>
        <el-button size="small" type="primary" text @click="goToAISettings">
          前往开启 <el-icon><ArrowRight /></el-icon>
        </el-button>
      </div>

      <div v-if="aiStatus === 'degraded'" class="popover-hint">
        <p>AI 服务暂时不可用，已自动切换到规则版方案。</p>
        <el-button size="small" type="primary" text @click="goToAISettings">
          查看详情 <el-icon><ArrowRight /></el-icon>
        </el-button>
      </div>
    </div>
  </el-popover>
</template>

<style scoped>
.ai-badge {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 4px 10px;
  border-radius: 16px;
  /* 修前 background:#F9FAFB + border:1px solid #E5E7EB：一颗近白胶囊钉在
     顶栏上，三个暗色主题（solarized-dark / dark / docket-dark）里是一块白斑。 */
  background: var(--c-bg-subtle);
  border: 1px solid var(--c-border);
  cursor: pointer;
  /* 修前 transition: all：all 会把 padding/border-radius 一起插值 */
  transition: background var(--motion-fast) var(--ease-out),
    border-color var(--motion-fast) var(--ease-out);
  user-select: none;
}

.ai-badge:hover {
  background: var(--c-bg-hover);
  border-color: var(--c-border-strong);
}

.ai-badge:active {
  transform: translateY(1px);
}

.ai-badge:focus-visible {
  outline: 2px solid var(--c-primary);
  outline-offset: 2px;
}

.badge-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  flex-shrink: 0;
}

.dot-available {
  background: var(--c-success);
  box-shadow: 0 0 0 2px color-mix(in srgb, var(--c-success) 20%, transparent);
}

.dot-disabled {
  background: var(--c-border-strong);
}

.dot-degraded {
  background: var(--c-warning);
  box-shadow: 0 0 0 2px color-mix(in srgb, var(--c-warning) 20%, transparent);
  animation: amber-pulse 2s ease-in-out infinite;
}

@keyframes amber-pulse {
  0%, 100% { opacity: 1; }
  50% { opacity: 0.6; }
}

.badge-label {
  font-size: 12px;
  font-weight: 600;
  color: var(--c-text-secondary);
  letter-spacing: 0.5px;
}

/* Popover 内容：布局走共享 .ui-col，此处只保留 12px 间距 */
.ai-popover { gap: 12px; }
.popover-degraded { margin: 0 0 8px; padding: 8px; border-radius: 6px; background: var(--c-warning-light); color: var(--c-warning); font-size: 12px; line-height: 1.6; }

.popover-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.popover-status { gap: 6px; }

.popover-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
}

.popover-dot.dot-available { background: var(--c-success); }
.popover-dot.dot-disabled { background: var(--c-border-strong); }
.popover-dot.dot-degraded { background: var(--c-warning); }

.popover-status-text {
  font-size: 13px;
  font-weight: 600;
  color: var(--c-text);
}

/* 修前是 el-icon 渲染出来的 <i>：挂 @click 但没有 role/tabindex/@keydown，
   也没有 aria-label——"前往 AI 设置"这条出路键盘和读屏都摸不到。
   现在模板里是真正的 <button>。 */
.popover-settings-icon {
  display: inline-flex;
  align-items: center;
  padding: 4px;
  border: none;
  border-radius: var(--c-radius-sm);
  background: transparent;
  cursor: pointer;
  color: var(--slate-gray-light);
  transition: color var(--motion-fast) var(--ease-out),
    background var(--motion-fast) var(--ease-out);
}

.popover-settings-icon:hover {
  color: var(--c-text);
  background: var(--c-bg-hover);
}

.popover-settings-icon:active {
  transform: translateY(1px);
}

.popover-settings-icon:focus-visible {
  outline: 2px solid var(--c-primary);
  outline-offset: 1px;
}

/* 配额区域 */
.popover-quota {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding-top: 8px;
  /* 修前 border-top: 1px solid #F3F4F6：暗色主题里一条近白分隔线 */
  border-top: 1px solid var(--c-border-light);
}

.quota-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

.quota-label {
  font-size: 12px;
  /* 修前 #9CA3AF：暗色主题下与深色背景对比不足 */
  color: var(--c-text-secondary);
  min-width: 0;
}

.quota-value {
  font-size: 13px;
  font-weight: 600;
  color: var(--c-text);
  flex-shrink: 0;
}

.quota-value.quota-low {
  /* 修前 #F59E0B */
  color: var(--c-warning);
}

/* 提示区域 */
.popover-hint {
  padding-top: 8px;
  border-top: 1px solid var(--c-border-light);
}

.popover-hint p {
  font-size: 12px;
  color: var(--c-text-secondary);
  margin-bottom: 8px;
  line-height: 1.5;
}
</style>
