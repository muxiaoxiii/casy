<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import type { ScheduleOverviewItem } from '../../../types/bindings'

const props = defineProps<{
  modelValue: boolean
  cases: Array<{ id: string; caseName?: string | null; caseNo?: string | null; court?: string | null }>
  date: string
}>()
const emit = defineEmits<{ 'update:modelValue': [value: boolean] }>()

const loading = ref(false)
const error = ref('')
const items = ref<ScheduleOverviewItem[]>([])
const caseId = ref('')
const court = ref('')
const stage = ref('')

const STAGE_LABELS: Record<string, string> = {
  hearing: '庭审',
  deadline: '期限',
  event: '日程',
  task: '任务',
}

const visible = computed({
  get: () => props.modelValue,
  set: value => emit('update:modelValue', value),
})

const range = computed(() => {
  const fallback = new Date()
  const matched = /^(\d{4})-(\d{2})-\d{2}$/.exec(props.date)
  const year = matched ? Number(matched[1]) : fallback.getFullYear()
  const month = matched ? Number(matched[2]) : fallback.getMonth() + 1
  const pad = (value: number) => String(value).padStart(2, '0')
  const lastDay = new Date(year, month, 0).getDate()
  return { startDate: `${year}-${pad(month)}-01`, endDate: `${year}-${pad(month)}-${pad(lastDay)}` }
})

const caseOptions = computed(() => props.cases.map(item => ({ id: item.id, label: item.caseName || item.caseNo || item.id })))
const courtOptions = computed(() => {
  const courts = props.cases.map(item => item.court).filter((value): value is string => !!value)
  return [...new Set(courts)]
})
const stageOptions = computed(() => Object.entries(STAGE_LABELS).map(([value, label]) => ({ value, label })))

const grouped = computed(() => {
  const map = new Map<string, ScheduleOverviewItem[]>()
  for (const item of items.value) {
    if (!map.has(item.date)) map.set(item.date, [])
    map.get(item.date)!.push(item)
  }
  return [...map.entries()]
    .sort((a, b) => a[0].localeCompare(b[0]))
    .map(([date, list]) => ({ date, items: list }))
})

function stageLabel(item: ScheduleOverviewItem) {
  return STAGE_LABELS[item.stage] || item.stage
}

function daysLeftLabel(item: ScheduleOverviewItem) {
  if (item.daysLeft === null || item.daysLeft === undefined) return ''
  if (item.daysLeft < 0) return `已逾期 ${-item.daysLeft} 天`
  if (item.daysLeft === 0) return '今日届满'
  return `${item.daysLeft} 天`
}

async function load() {
  loading.value = true
  error.value = ''
  try {
    const result = await casyContext.calendar.scheduleOverview({
      startDate: range.value.startDate,
      endDate: range.value.endDate,
      caseIds: caseId.value ? [caseId.value] : [],
      courts: court.value ? [court.value] : [],
      stages: stage.value ? [stage.value] : [],
    })
    if (result.ok && Array.isArray(result.data)) {
      items.value = result.data
    } else {
      items.value = []
      error.value = result.error || '日程总览加载失败'
    }
  } catch (e) {
    // 没有 try/finally：筛选条件一变就重新 load，IPC 桥一抛 loading 永久为 true
    items.value = []
    error.value = e instanceof Error ? e.message : String(e)
  } finally {
    loading.value = false
  }
}

watch(() => props.modelValue, open => { if (open) void load() })
watch([caseId, court, stage], () => { if (props.modelValue) void load() })
</script>

<template>
  <el-drawer v-model="visible" title="日程总览" size="min(620px, 94vw)" :with-header="true">
    <div class="schedule-overview ui-col">
      <div class="filters ui-row ui-row--wrap">
        <label>案件
          <select v-model="caseId">
            <option value="">全部案件</option>
            <option v-for="item in caseOptions" :key="item.id" :value="item.id">{{ item.label }}</option>
          </select>
        </label>
        <label>法庭
          <select v-model="court">
            <option value="">全部法庭</option>
            <option v-for="item in courtOptions" :key="item" :value="item">{{ item }}</option>
          </select>
        </label>
        <label>阶段
          <select v-model="stage">
            <option value="">全部阶段</option>
            <option v-for="item in stageOptions" :key="item.value" :value="item.value">{{ item.label }}</option>
          </select>
        </label>
        <button type="button" @click="load" :disabled="loading">刷新</button>
      </div>

      <p v-if="error" role="alert" class="error">{{ error }}</p>
      <p v-else-if="loading" class="loading">加载中…</p>
      <p v-else-if="!grouped.length" class="empty">当前范围内没有日程事实。</p>

      <section v-for="group in grouped" :key="group.date" class="day-group">
        <header class="day-head">
          <strong>{{ group.date }}</strong>
          <span>{{ group.items.length }} 项</span>
        </header>
        <ul>
          <li v-for="item in group.items" :key="item.id" :class="{ completed: item.completed }">
            <span class="time">{{ item.startTime || '全天' }}</span>
            <span class="title">{{ item.title }}</span>
            <span class="stage">{{ stageLabel(item) }}</span>
            <span v-if="item.caseName" class="case">{{ item.caseName }}</span>
            <span v-if="item.court" class="court">{{ item.court }}</span>
            <span v-if="item.venue" class="venue">{{ item.venue }}</span>
            <span v-if="item.legalBasis" class="basis">{{ item.legalBasis }}</span>
            <span v-if="daysLeftLabel(item)" class="days">{{ daysLeftLabel(item) }}</span>
          </li>
        </ul>
      </section>
    </div>
  </el-drawer>
</template>

<style scoped>
.schedule-overview { gap: 16px; }
.filters { gap: 12px; align-items: end; }
.filters label { display: flex; flex-direction: column; gap: 6px; font-size: 12px; color: var(--c-text-secondary); }
.filters select { font: inherit; color: var(--c-text); background: var(--c-bg-card); border: 1px solid var(--c-border); border-radius: 6px; padding: 6px 8px; min-width: 140px; }
.filters button { font: inherit; color: var(--c-text); background: var(--c-bg-card); border: 1px solid var(--c-border); border-radius: 6px; padding: 7px 12px; cursor: pointer; }
.error { color: var(--c-danger); }
.loading, .empty { color: var(--c-text-secondary); }
.day-group { border: 1px solid var(--c-border); border-radius: 8px; }
.day-head { display: flex; justify-content: space-between; padding: 8px 12px; border-bottom: 1px solid var(--c-border); font-size: 13px; }
.day-group ul { list-style: none; margin: 0; padding: 0; }
.day-group li { display: flex; flex-wrap: wrap; gap: 8px; align-items: baseline; padding: 8px 12px; border-bottom: 1px solid var(--c-border); font-size: 13px; }
.day-group li:last-child { border-bottom: none; }
.day-group li.completed { color: var(--c-text-secondary); text-decoration: line-through; }
.time { font-variant-numeric: tabular-nums; color: var(--c-text-secondary); min-width: 48px; }
.title { font-weight: 600; }
.stage, .case, .court, .venue, .basis, .days { color: var(--c-text-secondary); font-size: 12px; }
.days { margin-left: auto; }
</style>
