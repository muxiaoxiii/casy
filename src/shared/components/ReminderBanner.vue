<script setup>
import { ref, onMounted, onUnmounted } from 'vue'
import { useRouter } from 'vue-router'
import { safeListen } from '../../core/tauriEvents'
import { Warning, Close, ArrowRight } from '../icons'

const router = useRouter()

const visible = ref(false)
const banner = ref(null) // { level, message, caseName, type, color }
let unlisten = null

// ============================================================
// 解析提醒消息
// ============================================================
function parseMessage(message) {
  const result = { caseName: '', type: '', dueDate: '', daysLeft: null }
  const lines = message.split('\n')
  for (const line of lines) {
    if (line.startsWith('案件:')) result.caseName = line.replace('案件:', '').trim()
    if (line.startsWith('期限:')) result.type = line.replace('期限:', '').trim()
    if (line.startsWith('任务:')) result.type = line.replace('任务:', '').trim()
    if (line.startsWith('庭审:')) result.type = line.replace('庭审:', '').trim()
    if (line.startsWith('截止日期:')) result.dueDate = line.replace('截止日期:', '').trim()
    if (line.startsWith('剩余:')) {
      const m = line.match(/-?\d+/)
      if (m) result.daysLeft = parseInt(m[0])
    }
  }
  return result
}

function classifyLevel(daysLeft) {
  if (daysLeft === null) return null
  if (daysLeft < 0) return 'R4'
  if (daysLeft === 0) return 'R3'
  if (daysLeft <= 1) return 'R2'
  return null // R1 不触发横幅
}

// ============================================================
// 事件监听
// ============================================================
async function setupListener() {
  try {
    unlisten = safeListen('reminder:triggered', (event) => {
      const payload = event.payload
      const msg = typeof payload === 'string' ? payload : payload?.message
      if (!msg) return

      // 优先使用后端已提供的结构化字段（审查 P1-8）；缺失时回退到文本解析（兼容旧数据）。
      const structured = typeof payload === 'string' ? {} : (payload || {})
      const structuredDaysLeft = typeof structured.daysLeft === 'number'
        ? structured.daysLeft
        : null
      const structuredLevel = structured.level

      const parsed = parseMessage(msg)
      const effectiveDaysLeft = structuredDaysLeft !== null ? structuredDaysLeft : parsed.daysLeft

      // 后端字段优先；仅在缺失时用文本解析出的天数推算等级。
      const level =
        (structuredLevel && ['R1', 'R2', 'R3', 'R4'].includes(structuredLevel))
          ? structuredLevel
          : classifyLevel(effectiveDaysLeft)

      // 仅 R2/R3 显示横幅，R4 也会显示（逾期更紧急）
      if (level === 'R2' || level === 'R3' || level === 'R4') {
        // 修前 colorMap 里写死 9 个 hex（#FDF6EC/#E6A23C/#FEF0F0/#F56C6C/#FDE2E2/#C00000）：
        // 在 dark / docket-dark / solarized-dark 三套主题下，深色界面顶部会横过一条
        // 亮粉/亮橙板，和整套 UI 的明度完全脱节。
        // 现在全部走语义令牌；R3/R4 同属 danger 色系，用**底边粗细**区分严重度
        // （R4 3px > R3 2px），等级语义仍由 label 文案与 el-tag 承担。
        const colorMap = {
          R2: { bg: 'var(--bg-warning-weak)', border: 'var(--c-warning)', text: 'var(--c-warning)', label: '提醒', weight: 2 },
          R3: { bg: 'var(--bg-risk-weak)', border: 'var(--c-danger)', text: 'var(--c-danger)', label: '强提醒', weight: 2 },
          R4: { bg: 'var(--bg-risk-weak)', border: 'var(--c-danger)', text: 'var(--c-danger)', label: '逾期', weight: 3 },
        }
        banner.value = {
          level,
          message: msg,
          ...parsed,
          // 结构化字段优先于文本解析结果
          caseName: structured.caseName ?? parsed.caseName,
          type: structured.type ?? parsed.type,
          dueDate: structured.dueDate ?? parsed.dueDate,
          daysLeft: effectiveDaysLeft,
          ...colorMap[level],
        }
        visible.value = true

        // R3/R4 不自动关闭，R2 10 秒后关闭
        if (level === 'R2') {
          setTimeout(() => {
            if (banner.value?.level === 'R2') {
              visible.value = false
            }
          }, 10000)
        }
      }
    })
  } catch (e) {
    console.warn('[Casy] ReminderBanner 事件监听未建立:', e)
  }
}

function close() {
  visible.value = false
}

function goDetail() {
  visible.value = false
  router.push({ name: 'reminder' })
}

onMounted(setupListener)
onUnmounted(() => { if (unlisten) unlisten() })
</script>

<template>
  <Transition name="banner-slide">
    <div
      v-if="visible && banner"
      class="reminder-banner"
      :style="{
        background: banner.bg,
        borderBottom: `${banner.weight}px solid ${banner.border}`,
      }"
    >
      <div class="banner-icon" :style="{ color: banner.text }">
        <el-icon :size="18"><Warning /></el-icon>
      </div>

      <div class="banner-body">
        <el-tag
          :type="banner.level === 'R3' || banner.level === 'R4' ? 'danger' : 'warning'"
          size="small"
          effect="dark"
          round
        >
          {{ banner.label }}
        </el-tag>
        <span class="banner-case">{{ banner.caseName || '未知案件' }}</span>
        <span class="banner-type" v-if="banner.type">— {{ banner.type }}</span>
        <span class="banner-date" v-if="banner.dueDate">
          截止 {{ banner.dueDate }}
          <template v-if="banner.daysLeft !== null">
            （{{ banner.daysLeft < 0 ? `逾期 ${Math.abs(banner.daysLeft)} 天` : banner.daysLeft === 0 ? '今天到期' : `剩余 ${banner.daysLeft} 天` }}）
          </template>
        </span>
      </div>

      <div class="banner-actions">
        <el-button size="small" type="primary" text @click="goDetail">
          查看详情 <el-icon><ArrowRight /></el-icon>
        </el-button>
        <el-button size="small" text @click="close" :icon="Close" />
      </div>
    </div>
  </Transition>
</template>

<style scoped>
.reminder-banner {
  position: fixed;
  top: 0;
  /* 修前 left: 48px，注释说"侧栏折叠态宽 48px（App.vue）"——三个数字全错：
     · 折叠态是 **68px**（App.vue 的 .app-sidebar.collapsed），不是 48px；
     · --sidebar-width 是 **216px**（docket.css:81，最后加载所以它说了算），
       theme.css:139 写 240、workspace.css:3 写 232，都是被覆盖的旧值；
     · 这两条横幅是 .app-shell 的**兄弟节点**（App.vue:513-514），
       没有任何东西把它们限定在主列里。
     z-index: 2000 压过侧栏的 50，而 --bg-risk-weak 不透明：
     提醒挂着的时候，x∈[48,216] 被一条不透明横幅盖住——
     品牌区和今日/收件箱/便签等前 5 个导航项藏在后面；
     top: 0 还顺便盖住顶栏左侧。即使折叠态也还压进侧栏 20px。
     正确的左偏移由 App.vue 用行内样式按折叠态下发（见那里的注释），
     这里只保留结构。 */
  left: var(--app-banner-left, 68px);
  right: 0;
  z-index: 2000;
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 20px;
  box-shadow: var(--shadow-md);
}

.banner-icon {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  animation: pulse-icon 1.5s infinite;
}

@keyframes pulse-icon {
  0%, 100% { opacity: 1; }
  50% { opacity: 0.5; }
}

.banner-body {
  flex: 1;
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  flex-wrap: wrap;
}

/* 修前 #303133 / #606266：墨色系主题下是两块死黑的字。 */
.banner-case {
  font-size: 13px;
  font-weight: 600;
  color: var(--c-text);
}

.banner-type {
  font-size: 13px;
  color: var(--c-text-secondary);
}

.banner-date {
  font-size: 12px;
  color: var(--gray-400);
}

.banner-actions {
  display: flex;
  align-items: center;
  gap: 4px;
  flex-shrink: 0;
}

/* 过渡动画 —— 修前 `transition: all`，且 ease-out/ease-in 写成了裸关键字 */
.banner-slide-enter-active {
  transition:
    transform var(--motion-base) var(--ease-out),
    opacity var(--motion-base) var(--ease-out);
}

.banner-slide-leave-active {
  transition:
    transform var(--motion-base) var(--ease-in),
    opacity var(--motion-base) var(--ease-in);
}

.banner-slide-enter-from {
  transform: translateY(-100%);
  opacity: 0;
}

.banner-slide-leave-to {
  transform: translateY(-100%);
  opacity: 0;
}
</style>
