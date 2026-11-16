<script setup lang="ts">
import { ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { casyContext } from '../../../core/plugin/context'
import type { DeadlineResult } from '../../../types/bindings'

const props = defineProps<{ modelValue: boolean }>()
const emit = defineEmits<{ 'update:modelValue': [value: boolean]; materialized: [] }>()

const loading = ref(false)
const error = ref('')
const items = ref<DeadlineResult[]>([])
const busyKey = ref('')

const SOURCE_LABELS: Record<string, string> = {
  statutory: '法定',
  recommended: '建议',
  manual: '手动',
  internal: '内部',
  opponent: '对方',
  unconfirmed_calendar: '待核对日历',
  unconfirmed: '待核对',
}

const visible = ref(props.modelValue)
watch(() => props.modelValue, value => { visible.value = value; if (value) void load() })

function sourceLabel(item: DeadlineResult) {
  return SOURCE_LABELS[item.deadlineSource] || item.deadlineSource
}

function daysLeftLabel(item: DeadlineResult) {
  if (item.daysLeft < 0) return `已逾期 ${-item.daysLeft} 天`
  if (item.daysLeft === 0) return '今日届满'
  return `${item.daysLeft} 天`
}

async function load() {
  loading.value = true
  error.value = ''
  try {
    const result = await casyContext.calendar.deadlineWarnings()
    if (result.ok && Array.isArray(result.data)) {
      items.value = result.data
    } else {
      items.value = []
      error.value = result.error || '期限引擎读取失败'
    }
  } catch (e) {
    items.value = []
    error.value = e instanceof Error ? e.message : String(e)
  } finally {
    loading.value = false
  }
}

async function materialize(item: DeadlineResult) {
  if (busyKey.value) return
  busyKey.value = `${item.caseId}:${item.ruleName}:${item.dueDate}`
  try {
    const result = await casyContext.calendar.materializeDeadline({
      caseId: item.caseId,
      ruleId: item.ruleId,
      ruleName: item.ruleName,
      dueDate: item.dueDate,
      legalBasis: item.legalBasis,
      deadlineSource: item.deadlineSource,
    })
    if (!result.ok) {
      ElMessage.error(result.error || '转为正式期限失败')
      return
    }
    if (result.data?.alreadyExisted) {
      ElMessage.info('已是正式期限，未重复建立')
    } else {
      ElMessage.success('已转为正式期限')
    }
    emit('materialized')
    await load()
  } finally {
    busyKey.value = ''
  }
}
</script>

<template>
  <el-drawer :model-value="visible" title="期限引擎转正" size="min(560px, 94vw)" :with-header="true" @update:model-value="emit('update:modelValue', $event)">
    <div class="deadline-engine ui-col">
      <p class="hint">期限引擎算出的预估期限可一键落为正式案件期限；同案件、同名称、同截止日的既有期限不会重复建立。</p>
      <p v-if="error" role="alert" class="error">{{ error }}</p>
      <p v-else-if="loading" class="loading">加载中…</p>
      <p v-else-if="!items.length" class="empty">当前没有进行中的期限预警。</p>

      <ul v-else class="engine-list">
        <li v-for="item in items" :key="`${item.caseId}:${item.ruleName}:${item.dueDate}`">
          <div class="row-main">
            <strong class="name">{{ item.ruleName }}</strong>
            <span class="case">{{ item.caseName }}</span>
            <span class="due">{{ String(item.dueDate).slice(0, 10) }}</span>
            <span class="days" :class="{ overdue: item.daysLeft < 0, urgent: item.daysLeft >= 0 && item.daysLeft <= 3 }">{{ daysLeftLabel(item) }}</span>
            <span class="source">{{ sourceLabel(item) }}</span>
          </div>
          <p v-if="item.legalBasis" class="basis">{{ item.legalBasis }}</p>
          <el-button
            size="small"
            type="primary"
            :loading="busyKey === `${item.caseId}:${item.ruleName}:${item.dueDate}`"
            @click="materialize(item)"
          >
            转为正式期限
          </el-button>
        </li>
      </ul>
    </div>
  </el-drawer>
</template>

<style scoped>
.deadline-engine { gap: 14px; }
.hint { color: var(--c-text-secondary); font-size: 12px; line-height: 1.7; }
.error { color: var(--c-danger); }
.loading, .empty { color: var(--c-text-secondary); }
.engine-list { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 10px; }
.engine-list li { border: 1px solid var(--c-border); border-radius: 8px; padding: 10px 12px; display: flex; flex-direction: column; gap: 8px; }
.row-main { display: flex; flex-wrap: wrap; gap: 8px; align-items: baseline; font-size: 13px; }
.name { font-weight: 600; }
.case, .due, .days, .source { color: var(--c-text-secondary); font-size: 12px; }
.due { font-variant-numeric: tabular-nums; }
.days.overdue { color: var(--c-danger); }
.days.urgent { color: var(--c-warning); }
.source { margin-left: auto; }
.basis { margin: 0; color: var(--c-text-secondary); font-size: 12px; line-height: 1.6; }
</style>
