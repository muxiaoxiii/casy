<script setup lang="ts">
/**
 * TaskRow —— 任务行核心表面（M-UI-0 · U-3 自绘组件起步）
 *
 * 自绘含义：行的结构、完成交互、动效全部由本组件负责（不再依赖
 * el-table/el-card 类封装；el-tag/el-icon/el-dropdown 仅作叶子控件）。
 *
 * 职责边界：
 * - 本组件只做"展示 + 语义事件"，不含任何 IPC / 业务规则（双路径铁律）
 * - 完成动画（Things3 式填充→对勾→划线）随组件迁移，样式自包含
 * - 案件/领域名称解析由父级注入（视图持有主数据）
 */
import { computed, ref, watch } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import { useLocalDay } from '../../../shared/useLocalDay'
import { AlarmClock, ArrowRight, Calendar, Check, Clock, Collection, Delete, Edit, Folder, Hide, Lock, More, Refresh, RefreshLeft, Star, Timer } from '../../../shared/icons'
import {
  isOverdue, formatDate, getWaitingDays, daysUntil,
  getTaskTypeLabel, getTaskTypeColor,
} from '../utils/taskDisplay'

import { taskPlanLabel } from '../../../shared/utils/taskSchedule'
import DeadlineChip from '../../../shared/ui/DeadlineChip.vue'

export interface RowTask {
  planDefined?: boolean
  plannedStartDate?: string | null
  plannedEndDate?: string | null
  id: string
  taskName: string
  completed: number
  taskType?: string | null
  caseId?: string | null
  areaId?: string | null
  flagged?: number | null
  blocked?: number | null
  dueDate?: string | null
  deadline?: string | null
  dueTime?: string | null
  estimatedMinutes?: number | null
  waitingFor?: string | null
  followUpDate?: string | null
  context?: string | null
  nextReviewDate?: string | null
  /** W2 推迟日（YYYY-MM-DD），未到期时今日/焦点透视隐藏 */
  deferUntil?: string | null
  [key: string]: unknown
}

const recurrenceSkips = ref<string[]>([])
/** 跳过日期读取失败的原因——不能静默变成"没有跳过记录" */
const recurrenceSkipsError = ref('')

const props = defineProps<{
  task: RowTask
  /** 当前透视 key：review 显示回顾操作，inbox 显示厘清入口 */
  perspective?: string
  snoozeOptions?: Array<{ value: string; label: string }>
  resolveCaseName?: (id: string) => string
  resolveAreaName?: (id: string) => string
  /** A1-4 子任务 */
  hasChildren?: boolean
  expanded?: boolean
}>()

const emit = defineEmits<{
  (e: 'toggle', task: RowTask): void
  (e: 'open', task: RowTask): void
  (e: 'triage', task: RowTask): void
  (e: 'move-today', task: RowTask): void
  (e: 'mark-waiting', task: RowTask): void
  (e: 'snooze', task: RowTask, option: string): void
  (e: 'delete', task: RowTask): void
  (e: 'reviewed', task: RowTask): void
  (e: 'follow-up', task: RowTask): void
  (e: 'toggle-expand', task: RowTask): void
  /** W2：推迟到某日（父级弹出日期选择） */
  (e: 'defer', task: RowTask): void
  /** 计划到指定日期（与"稍后"预设同一机制：snooze custom） */
  (e: 'snooze-custom', task: RowTask): void
  /** T3：跳过下一次重复 */
  (e: 'skip-recurrence', task: RowTask): void
  /** T3：撤销跳过 */
  (e: 'unskip-recurrence', task: RowTask, date: string): void
  /** W2：提前结束推迟 */
  (e: 'undefer', task: RowTask): void
}>()

const done = computed(() => props.task.completed === 1)
const dueText = computed(() => props.task.dueDate || props.task.deadline || '')

// ⚠️ useLocalDay() 必须在使用它的 computed 之前声明。
// 原实现把 `const todayStr = useLocalDay()` 放在文件第 139 行，而 overdue /
// deadlineDaysLeft / waitingDays 都在上面读 todayStr.value。之所以没炸，
// 纯粹因为 computed 是惰性的、模板求值发生在 setup 返回之后——这是运气不是设计。
// 任何提前求值（例如将来加一个 immediate watch、或把这几个 computed 传给
// 同步使用的工具函数）都会抛 TDZ ReferenceError。
const todayStr = useLocalDay()

const overdue = computed(() => !done.value && isOverdue(dueText.value))

/** 期限通道分级（bunny 10 第 4 步）：已完成 R4，3 日内 R1，7 日内 R2，其余 R3 */
const deadlineDaysLeft = computed(() => (done.value ? null : daysUntil(dueText.value)))
const deadlineLevel = computed<'R1' | 'R2' | 'R3' | 'R4' | null>(() => {
  if (!dueText.value) return null
  if (done.value) return 'R4'
  // daysUntil 对无效日期返回 null（见 shared/utils/date.ts）。
  // 原实现是 `new Date(\`${dueText.slice(0,10)}T00:00:00\`)` 后直接相减，
  // 遇到 '2026/09/25' 这类历史脏数据得到 Invalid Date → NaN，
  // 而 NaN <= 3 / NaN <= 7 全是 false，于是落到 'R3'，
  // DeadlineChip 就把字面量 "R3 · NaN 天"画在卡片上。
  const days = deadlineDaysLeft.value
  if (days === null) return null
  if (days <= 3) return 'R1'
  if (days <= 7) return 'R2'
  return 'R3'
})
const waitingDays = computed(() =>
  (props.task.taskType === 'waiting' ? getWaitingDays(props.task) : 0)
)

/** T3：重复规则的可读标签（与编辑表单的选项一致） */

// 跳过记录的读取序号：父级 loadTasks() 会整体替换 tasks 数组，
// 可能连着触发多次 watch，慢响应不能覆盖新响应。
let skipReadSeq = 0

/**
 * T3：已记录的跳过日期（仅重复任务有意义）。
 *
 * **watch 的是 task 对象本身，不只是 task.id。** 原实现 watch `props.task?.id`，
 * 而"跳过下一次重复"/"恢复重复"之后父级 `loadTasks()` 只换数组内容、
 * `:key="task.id"` 不变 → 组件实例复用、props.task.id 不变 → watch 不触发 →
 * 菜单里的跳过日期一直是旧的，要等这一行卸载重挂才刷新。
 */
watch(() => props.task, task => {
  const id = task?.id
  if (!id) { recurrenceSkips.value = []; recurrenceSkipsError.value = ''; return }
  const seq = ++skipReadSeq
  // 立刻清空：父级 TasksView 没有给 TaskRow 加 :key，实例会跨 id 复用，
  // 不清的话新 id 的菜单里会短暂挂着上一条任务的跳过日期，点下去
  // 就是"用新 id + 旧日期"去调 unskip-recurrence。
  recurrenceSkips.value = []
  recurrenceSkipsError.value = ''
  void casyContext.tasks.recurrenceSkips(id).then(result => {
    if (seq !== skipReadSeq) return
    // 原实现只判 result.ok && Array.isArray，没有 else 也没有 .catch：
    // 浏览器/mock 模式下 list_recurrence_skips 没有 mock 实现，
    // tauriCallSafe 返回 {ok:false}，整个失败被静默吞掉，
    // 用户看到的是"恢复某日的重复"菜单项永远不出现，且没有任何地方说明原因。
    if (result.ok && Array.isArray(result.data)) {
      recurrenceSkips.value = result.data
    } else {
      recurrenceSkips.value = []
      recurrenceSkipsError.value = result.error || '跳过记录读取失败'
      console.warn('读取重复跳过记录失败', id, result.error)
    }
  }).catch(error => {
    if (seq !== skipReadSeq) return
    recurrenceSkips.value = []
    recurrenceSkipsError.value = String(error)
    console.warn('读取重复跳过记录失败', id, error)
  })
}, { immediate: true })

const recurrenceLabel = computed(() => {
  const rule = String(props.task?.recurrenceRule || '')
  if (!rule) return ''
  if (rule === 'daily') return '每天'
  if (rule === 'weekdays') return '每工作日'
  if (rule.startsWith('weekly:')) {
    const day = Number(rule.split(':')[1])
    return ['周一', '周二', '周三', '周四', '周五', '周六', '周日'][day - 1] ? `每${['周一', '周二', '周三', '周四', '周五', '周六', '周日'][day - 1]}` : '每周'
  }
  if (rule.startsWith('monthly:')) return `每月 ${rule.split(':')[1]} 日`
  return rule
})

/** W2：推迟中（deferUntil 晚于今天，本地日期字符串比较即可） */
const deferActive = computed(
  () => !!props.task.deferUntil && props.task.deferUntil > todayStr.value
)

function caseName(id: string | null | undefined): string {
  return id && props.resolveCaseName ? props.resolveCaseName(id) : ''
}
function areaName(id: string | null | undefined): string {
  return id && props.resolveAreaName ? props.resolveAreaName(id) : ''
}

/**
 * 行主体的回车 / 空格。
 *
 * `isComposing` 期间这两个键是输入法在确认候选字，不是"打开这一行"。
 * 本组件今天行内没有可编辑节点，所以这是个潜伏缺陷；但 `.task-content`
 * 一旦加进输入框（行内改名之类），立刻就会变成"选完字行被打开了"。
 * 与 AreasDialog / TasksView 的子步骤框同一口径。
 */
function onRowEnter(event: KeyboardEvent) {
  if (event.isComposing) return
  emit('open', props.task)
}
</script>

<template>
  <div
    class="task-card ui-row"
    :class="{
      overdue,
      'due-soon': task.dueSoon === 1,
      flagged: task.flagged === 1,
      blocked: task.blocked === 1,
    }"
  >
    <!-- 子任务展开钮（Things3 惯例：有子项时显示） -->
    <button
      v-if="hasChildren"
      type="button"
      class="twistie"
      :class="{ open: expanded }"
      :aria-expanded="expanded"
      aria-label="展开子任务"
      title="展开子任务"
      @click.stop="emit('toggle-expand', task)"
    >▸</button>
    <span v-else class="twistie-spacer" />

    <!-- 完成圆圈：Things3 式填充动画 -->
    <button type="button" role="checkbox" :aria-checked="done" :aria-label="task.taskName" class="task-check" :class="{ done }" @click="emit('toggle', task)">
      <el-icon v-if="done"><Check /></el-icon>
    </button>

    <!-- 任务内容 -->
    <!-- 不能带 role="button"：这一层里住着一个真的 <button>（催办），
         按钮套按钮-role 会让读屏软件把整行念成一个按钮、而它的子项也是按钮。
         保留 tabindex + aria-label，键盘照样到得了。回车/空格加 isComposing 守卫——
         合成期间回车是确认候选字，不是"打开"。 -->
    <div class="task-content" tabindex="0" :aria-label="'编辑任务：' + task.taskName" @keydown.enter.prevent="onRowEnter" @keydown.space.prevent="onRowEnter" @click="emit('open', task)">
      <div class="task-title ui-row">
        <span class="task-name-text" :class="{ struck: done }">{{ task.taskName }}</span>
        <span
          v-if="task.taskType && task.taskType !== 'action'"
          class="type-tag"
          :class="`is-${getTaskTypeColor(task.taskType)}`"
        >
          {{ getTaskTypeLabel(task.taskType) }}
        </span>
      </div>

      <div class="task-meta">
        <span v-if="task.caseId" class="meta-item case ui-row">
          <el-icon><Folder /></el-icon>
          {{ caseName(task.caseId) }}
        </span>

        <span v-if="task.areaId" class="meta-item area ui-row">
          <el-icon><Collection /></el-icon>
          {{ areaName(task.areaId) }}
        </span>

        <!-- T3：重复序列可见（此前只能看到下一实例，看不出这是重复任务） -->
        <span v-if="recurrenceLabel" class="meta-item recurrence ui-row" :title="`重复规则：${recurrenceLabel}`">
          <el-icon><Refresh /></el-icon>
          {{ recurrenceLabel }}
        </span>

        <span v-if="task.flagged === 1" class="meta-item flagged ui-row" title="已旗标">
          <el-icon><Star /></el-icon>
        </span>

        <span
          v-if="dueText"
          class="meta-item deadline ui-row"
          :class="{ overdue }"
        >
          <el-icon><Calendar /></el-icon>
          截止 {{ formatDate(dueText) }}{{ task.dueTime ? ' ' + task.dueTime : '' }}
          <DeadlineChip :level="deadlineLevel" :days-left="deadlineDaysLeft" />
        </span>

        <span v-if="task.planDefined" class="meta-item task-plan ui-row">{{ taskPlanLabel(task) }}</span>

        <span v-if="task.estimatedMinutes" class="meta-item estimated ui-row">
          <el-icon><Timer /></el-icon>
          {{ task.estimatedMinutes }}分钟
        </span>

        <span
          v-if="task.taskType === 'waiting' && task.waitingFor"
          class="meta-item waiting ui-row"
          :class="{ 'waiting-warning': waitingDays > 3 }"
        >
          <el-icon><Clock /></el-icon>
          等 {{ task.waitingFor }}
          <span v-if="waitingDays > 0" class="waiting-days">({{ waitingDays }}天)</span>
          <el-button
            v-if="waitingDays > 3"
            size="small"
            type="warning"
            plain
            class="follow-up-btn"
            @click.stop="emit('follow-up', task)"
          >
            催办
          </el-button>
        </span>

        <span v-if="task.context" class="meta-item context ui-row">@{{ task.context }}</span>

        <span v-if="task.blocked === 1" class="meta-item blocked ui-row">
          <el-icon><Lock /></el-icon>
          已锁定
        </span>

        <span v-if="task.deferUntil" class="meta-item deferred ui-row" :class="{ active: deferActive }">
          <el-icon><AlarmClock /></el-icon>
          {{ deferActive ? `推迟至 ${formatDate(task.deferUntil)}` : `曾推迟至 ${formatDate(task.deferUntil)}` }}
        </span>
      </div>
    </div>

    <!-- 操作区：Review 透视显示回顾闭环，其余为语义菜单 -->
    <div class="task-actions">
      <template v-if="perspective === 'review'">
        <span v-if="task.nextReviewDate" class="review-info">下次回顾 {{ formatDate(task.nextReviewDate) }}</span>
        <el-button size="small" type="primary" plain class="review-btn" @click="emit('reviewed', task)">
          已回顾
        </el-button>
      </template>
      <!-- W2：已推迟透视提供提前结束入口 -->
      <el-button
        v-if="perspective === 'deferred' && deferActive"
        size="small"
        plain
        class="undefer-btn"
        @click.stop="emit('undefer', task)"
      >
        <el-icon><RefreshLeft /></el-icon>
        提前结束推迟
      </el-button>
      <el-dropdown trigger="click">
        <el-button :icon="More" circle size="small" aria-label="任务操作" title="任务操作" />
        <template #dropdown>
          <el-dropdown-menu>
            <el-dropdown-item :icon="Edit" @click="emit('open', task)">编辑</el-dropdown-item>
            <!-- T3：重复任务的"跳过下一次" -->
            <el-dropdown-item
              v-if="recurrenceLabel"
              :icon="Refresh"
              @click="emit('skip-recurrence', task)"
            >
              跳过下一次重复
            </el-dropdown-item>
            <el-dropdown-item
              v-for="skipped in recurrenceSkips"
              :key="skipped"
              :icon="RefreshLeft"
              divided
              @click="emit('unskip-recurrence', task, skipped)"
            >
              恢复 {{ formatDate(skipped) }} 的重复
            </el-dropdown-item>
            <!-- 跳过记录读不到时说明原因，而不是让上面的菜单项凭空消失 -->
            <el-dropdown-item v-if="recurrenceSkipsError" disabled>
              <span style="color: var(--el-color-warning)">{{ recurrenceSkipsError }}</span>
            </el-dropdown-item>
            <el-dropdown-item
              v-if="perspective === 'inbox'"
              :icon="ArrowRight"
              @click="emit('triage', task)"
            >
              厘清
            </el-dropdown-item>
            <el-dropdown-item
              v-if="perspective !== 'today'"
              :icon="Calendar"
              @click="emit('move-today', task)"
            >
              移至今日
            </el-dropdown-item>
            <el-dropdown-item
              v-if="task.taskType !== 'waiting'"
              :icon="Clock"
              @click="emit('mark-waiting', task)"
            >
              标记等待
            </el-dropdown-item>
            <el-dropdown-item
              v-for="s in snoozeOptions ?? []"
              :key="s.value"
              :icon="Clock"
              divided
              @click="emit('snooze', task, s.value)"
            >
              稍后：{{ s.label }}
            </el-dropdown-item>
            <el-dropdown-item :icon="Calendar" divided @click="emit('snooze-custom', task)">
              计划到指定日期…
            </el-dropdown-item>
            <el-dropdown-item :icon="Hide" @click="emit('defer', task)">
              隐藏到某日再出现…
            </el-dropdown-item>
            <el-dropdown-item
              v-if="task.deferUntil"
              :icon="RefreshLeft"
              @click="emit('undefer', task)"
            >
              提前结束推迟
            </el-dropdown-item>
            <el-dropdown-item :icon="Delete" divided @click="emit('delete', task)">删除</el-dropdown-item>
          </el-dropdown-menu>
        </template>
      </el-dropdown>
    </div>
  </div>
</template>

<style scoped>
/* ── 子任务展开钮 ──
   原来是裸 <span> + @click：键盘到不了，全局 focus-visible 环也不吃它
   （workspace.css 那条选择器只覆盖 button/a/input/[tabindex]）。 */
.twistie {
  width: 14px;
  flex-shrink: 0;
  text-align: center;
  font-size: 11px;
  color: var(--c-text-secondary);
  background: transparent;
  border: 0;
  padding: 0;
  font-family: inherit;
  cursor: pointer;
  transition: transform var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out);
  user-select: none;
}
.twistie.open { transform: rotate(90deg); }
.twistie:hover { color: var(--c-text); }
.twistie-spacer { width: 14px; flex-shrink: 0; }

/* ── 行容器 ── */
.task-card {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-left: 3px solid var(--c-border-strong);
  border-radius: var(--c-radius-lg);
  padding: var(--density-row-pad-y) var(--density-row-pad-x);
  transition:
    box-shadow var(--motion-fast) var(--ease-out),
    border-color var(--motion-fast) var(--ease-out),
    opacity var(--motion-base) var(--ease-out);
}
.task-card:hover { box-shadow: var(--shadow-sm); border-color: var(--c-border-strong); }
.task-card.overdue { border-left-color: var(--status-risk); }
.task-card.due-soon { border-left-color: var(--status-warning); }
.task-card.flagged { background: var(--bg-warning-weak); }
.task-card.blocked { border-left-color: var(--c-text-secondary); opacity: 0.85; }

/* ── 完成圆圈：Things3 式填充动画 ── */
.task-check {
  padding: 0;
  width: 18px;
  height: 18px;
  border-radius: 50%;
  border: 2px solid var(--c-border-strong);
  background: var(--c-bg-card);
  cursor: pointer;
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  box-sizing: border-box;
  position: relative;
  overflow: hidden;
  box-shadow: var(--shadow-sm);
  transition:
    border-color var(--motion-fast) var(--ease-out),
    background-color var(--motion-fast) var(--ease-out),
    transform var(--motion-fast) var(--ease-out);
}

.task-card.overdue .task-check {
  border-color: var(--status-risk);
  background: var(--c-bg-card);
}

.task-card.flagged .task-check {
  border-color: var(--status-warning);
  background: var(--c-bg-card);
}

.task-card.due-soon .task-check {
  border-color: var(--status-warning);
  background: var(--c-bg-card);
}

.task-check::before {
  content: '';
  position: absolute;
  inset: 1px;
  border-radius: 50%;
  background: var(--c-success);
  transform: scale(0);
  transition: transform var(--motion-base) var(--ease-spring);
}
.task-check .el-icon {
  position: relative;
  z-index: 1;
  font-size: 11px;
  /* 对勾画在 --c-success 的填充上：写死 #ffffff 在三个暗色主题下是
     1.8~3.2:1（docket-dark #83d3ae / solarized-dark #A2B62D / dark #5E9E80），
     整行唯一的"已完成"记号几乎看不见。 */
  color: var(--c-success-contrast);
  opacity: 0;
  transform: scale(0.4) rotate(-30deg);
  transition:
    opacity var(--motion-fast) var(--ease-out),
    transform var(--motion-base) var(--ease-spring);
}
.task-check:hover {
  border-color: var(--c-primary);
  transform: scale(1.1);
}
.task-check:active { transform: scale(0.92); }
.task-check.done {
  border-color: var(--c-success) !important;
  background: var(--c-success) !important;
}
.task-check.done::before { transform: scale(1); }
.task-check.done .el-icon {
  opacity: 1;
  transform: none;
  transition-delay: 60ms;
}

/* ── 内容区 ── */
/* `.task-content` 是这一行的主点击目标（cursor:pointer + @click），但自己没有任何
    hover 反馈——唯一的暗示来自父级 TasksView 的 `:deep(.task-card:hover)`，
   换个宿主（案件详情、GlobalSearch 结果）就把这个控件变成一块没有反应的板。
   这里补一层自己的背景过渡，不抢 `.task-card` 的边框/阴影那条。 */
.task-content {
  flex: 1;
  min-width: 0;
  cursor: pointer;
  border-radius: var(--c-radius);
  padding: 2px 4px;
  margin: -2px -4px;
  transition: background var(--motion-fast) var(--ease-out);
}
.task-content:hover { background: var(--c-bg-hover); }

/* 任务类型徽标：`--c-*-light` 底 + `--c-*` 字。原来是 el-tag + effect="dark"
   + EP palette 的 hex，白字压 #E6A23C 只有 2.2:1，且那四个 hex 不属于任何主题。 */
.type-tag {
  flex-shrink: 0;
  padding: 0 6px;
  border-radius: 4px;
  font-size: 11px;
  line-height: 18px;
  background: var(--c-bg-subtle);
  color: var(--c-text-secondary);
}
.type-tag.is-warning { background: var(--c-warning-light); color: var(--c-warning); }
.type-tag.is-info { background: var(--c-info-light); color: var(--c-info); }
.type-tag.is-secondary { background: var(--c-bg-subtle); color: var(--c-text-secondary); }

.task-title {
  font-size: 14px;
  font-weight: 500;
  color: var(--c-text);
  margin-bottom: 4px;
}

/* 划线过渡：background-size 0→100%（可动画的删除线） */
.task-name-text {
  overflow-wrap: anywhere;
  background-image: linear-gradient(currentColor, currentColor);
  background-size: 0% 1px;
  background-repeat: no-repeat;
  background-position: 0 55%;
  transition:
    background-size var(--motion-base) var(--ease-out),
    color var(--motion-base) var(--ease-out);
}
.task-name-text.struck {
  background-size: 100% 1px;
  color: var(--c-text-secondary);
}

.task-meta {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  font-size: 12px;
  color: var(--c-text-secondary);
}
.meta-item { gap: 3px; }
/* 下面这些 `var(--c-x, #EPhex)` 的回退值永远不可能生效——8 套主题每一个都定义了
   这些 token。留着只会让人以为缺 token 时会落到 EP 的亮色 palette 上，
   而真缺的时候 silent 降级比报错更糟。 */
.meta-item.case { color: var(--c-primary); }
.meta-item.area { color: var(--c-success); }
.meta-item.deadline.overdue { color: var(--c-danger); }
.meta-item.waiting { color: var(--c-warning); }
.meta-item.flagged { color: var(--c-warning); }
.meta-item.estimated { color: var(--c-text-secondary); }
.meta-item.blocked { color: var(--c-text-secondary); }

.waiting-days { color: var(--c-danger); white-space: nowrap; }
/* #F59E0B 是 Element Plus 的 amber，8 套主题里没有一个等于它；而上一行
   `.meta-item.waiting` 用的是 --c-warning，于是"等了 3 天以上"的等待任务
   会在同一行里并排显示两种不同的黄。 */
.waiting-warning { color: var(--c-warning); font-weight: 500; }
.follow-up-btn { margin-left: 8px; font-size: 11px; padding: 2px 6px; transition: color var(--motion-fast) var(--ease-out), background var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out); }
.meta-item.context {
  color: var(--c-text-secondary);
  background: var(--c-bg-subtle);
  padding: 1px 5px;
  border-radius: 3px;
}
.meta-item.deferred { color: var(--c-text-secondary); }
/* #5b7a9e 是第 9 种"主题"里才有的蓝：8 套主题一个都不等于它，暗色卡片上只有 3.8:1。
   语义上这就是 info（"被推迟了"是提示而不是危险），用 --c-info。 */
.meta-item.deferred.active {
  color: var(--c-info);
  background: var(--c-info-light);
  padding: 1px 6px;
  border-radius: 4px;
}

.undefer-btn {
  margin-right: 8px;
  font-size: 12px;
  padding: 4px 10px;
  --el-button-border-color: var(--c-info);
  --el-button-text-color: var(--c-info);
  --el-button-hover-border-color: var(--c-info);
  --el-button-hover-text-color: var(--c-info-contrast);
  --el-button-hover-bg-color: var(--c-info);
}

/* ── 操作区 ── */
.task-actions { flex-shrink: 0; }

.review-info {
  font-size: 11px;
  color: var(--c-text-secondary);
  margin-right: 8px;
  white-space: nowrap;
}
.review-btn {
  margin-right: 8px;
  font-size: 12px;
  padding: 4px 10px;
  --el-button-border-color: var(--c-info);
  --el-button-text-color: var(--c-info);
  --el-button-hover-border-color: var(--c-info);
  --el-button-hover-text-color: var(--c-info-contrast);
  --el-button-hover-bg-color: var(--c-info);
}
</style>
