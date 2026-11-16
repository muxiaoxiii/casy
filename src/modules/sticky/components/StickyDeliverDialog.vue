<script setup>
/**
 * StickyDeliverDialog —— 便签"送入…"（V2 规格 §6.4）。
 *
 * 四个目标：Inbox / 知识库 / 任务 / 日程。
 *
 * 三条纪律：
 *  · **送入 Inbox 是快照。** 后端在那一刻把正文写成 `content_text`、
 *    图片挂成收件项的资产关联。之后便签再改，不会回来改写这条收件项。
 *  · **同一个 operationId 重试不新增第二份。** 后端按 operationId 幂等；
 *    返回 `replayed` 时要说"此前已送过"，不能又弹一个"已保存"。
 *  · **只建关系，不改状态。** 送进任务/日程不顺手把案件或任务状态改掉。
 */
import { computed, ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { casyContext } from '../../../core/plugin/context'
import { newOperationId } from '../../../core/services/capture'
import { todayLocalISO } from '../../../shared/utils/date'

const props = defineProps({
  note: { type: Object, default: null },
})
const emit = defineEmits(['close', 'delivered'])

const KINDS = [
  { value: 'inbox', label: 'Inbox' },
  { value: 'knowledge', label: '知识' },
  { value: 'task', label: '任务' },
  { value: 'event', label: '日程' },
]

const kind = ref('inbox')
const busy = ref(false)
const error = ref('')
const title = ref('')
const taskName = ref('')
const eventDate = ref(todayLocalISO())
const startTime = ref('')
const endTime = ref('')
const allDay = ref(false)
const caseId = ref('')
const casesList = ref([])
const casesError = ref('')
const receipts = ref([])
const receiptsError = ref('')

const visible = computed(() => Boolean(props.note))

watch(visible, async (shown) => {
  if (!shown) return
  reset()
  await Promise.all([loadCases(), loadReceipts()])
}, { immediate: true })

function reset() {
  kind.value = 'inbox'
  busy.value = false
  error.value = ''
  title.value = props.note?.title || ''
  taskName.value = props.note?.title || ''
  eventDate.value = todayLocalISO()
  startTime.value = ''
  endTime.value = ''
  allDay.value = false
  caseId.value = ''
}

/**
 * 案件下拉。失败要单独说：原来失败时 `casesList = []`，用户看到的是一个
 * 空下拉，会以为"这个库里还没有案件"，然后放弃关联——而真相只是没读到。
 */
async function loadCases() {
  casesError.value = ''
  const result = await casyContext.cases.listAll()
  if (result.ok) { casesList.value = result.data || []; casesError.value = '' }
  else casesError.value = result.error || '案件列表读取失败'
}

async function loadReceipts() {
  if (!props.note) return
  receiptsError.value = ''
  const result = await casyContext.sticky.deliveries(props.note.id)
  if (result.ok && Array.isArray(result.data)) { receipts.value = result.data; receiptsError.value = '' }
  else receiptsError.value = result.error || '投递记录读取失败'
}

const canSubmit = computed(() => {
  if (busy.value) return false
  if (kind.value === 'task') return Boolean(taskName.value.trim())
  if (kind.value === 'event') return Boolean(eventDate.value)
  return true
})

function buildTarget() {
  const common = {
    kind: kind.value,
    title: null,
    taskName: null,
    eventDate: null,
    startTime: null,
    endTime: null,
    allDay: null,
    caseId: null,
    category: null,
    notes: null,
  }
  if (kind.value === 'knowledge') return { ...common, title: title.value.trim() || null }
  if (kind.value === 'task') {
    return {
      ...common,
      taskName: taskName.value.trim(),
      caseId: caseId.value || null,
    }
  }
  if (kind.value === 'event') {
    return {
      ...common,
      title: title.value.trim() || null,
      eventDate: eventDate.value,
      startTime: allDay.value ? null : (startTime.value || null),
      endTime: allDay.value ? null : (endTime.value || null),
      allDay: allDay.value,
      caseId: caseId.value || null,
    }
  }
  return common
}

async function submit() {
  if (!props.note || !canSubmit.value) return
  busy.value = true
  error.value = ''
  try {
    const result = await casyContext.sticky.deliver(
      newOperationId('sd'),
      props.note.id,
      buildTarget(),
    )
    if (!result.ok) throw new Error(result.error || '送入失败')
    ElMessage.success(result.data?.replayed ? '此前已送入同一目标，未重复创建' : '已送入')
    emit('delivered', result.data?.targetKind, result.data?.targetId)
  } catch (e) {
    error.value = String(e)
  } finally {
    busy.value = false
  }
}

function labelOf(value) {
  return KINDS.find((entry) => entry.value === value)?.label || value || '目标'
}

/**
 * 打开已经送入的目标。参数名必须是目标视图真的会读的那一个，与
 * `InboxExportDialog.openReceipt` / `StickyListView.openTarget` 同一口径：
 * 知识 `?select=`、任务 `?edit=`、日程 `?event=`。
 */
function openReceipt(receipt) {
  if (!receipt?.targetId) return
  emit('delivered', receipt.targetKind, receipt.targetId)
}
</script>

<template>
  <el-dialog
    v-if="note"
    :model-value="visible"
    title="送入…"
    width="560px"
    align-center
    :close-on-click-modal="false"
    @update:model-value="emit('close')"
  >
    <p class="dialog-hint">
      送入会创建一条新记录，并把这便签此刻的内容作为快照带过去。之后便签再改，不会改写已经送出的记录；删除便签也不会删掉它们。
    </p>

    <el-radio-group v-model="kind" class="kind-picker" aria-label="送入目标">
      <el-radio-button v-for="entry in KINDS" :key="entry.value" :value="entry.value">{{ entry.label }}</el-radio-button>
    </el-radio-group>

    <el-form v-if="kind === 'knowledge' || kind === 'event'" label-position="top" @submit.prevent>
      <el-form-item :label="kind === 'knowledge' ? '知识标题' : '日程标题'">
        <el-input v-model="title" :aria-label="kind === 'knowledge' ? '知识标题' : '日程标题'" />
      </el-form-item>
    </el-form>

    <el-form v-if="kind === 'task'" label-position="top" @submit.prevent>
      <el-form-item label="任务标题"><el-input v-model="taskName" aria-label="任务标题" /></el-form-item>
      <el-form-item label="关联案件">
        <el-select v-model="caseId" filterable clearable placeholder="未关联案件" aria-label="关联案件">
          <el-option v-for="c in casesList" :key="c.id" :value="c.id" :label="c.caseNo ? `${c.caseName} · ${c.caseNo}` : c.caseName" />
        </el-select>
        <el-alert v-if="casesError" :title="`案件列表读取失败：${casesError}`" type="error" :closable="false"><el-button text @click="loadCases">重试</el-button></el-alert>
      </el-form-item>
    </el-form>

    <el-form v-if="kind === 'event'" label-position="top" @submit.prevent>
      <div class="form-grid">
        <el-form-item label="日期"><el-date-picker v-model="eventDate" type="date" value-format="YYYY-MM-DD" aria-label="日程日期" /></el-form-item>
        <el-form-item label="关联案件">
          <el-select v-model="caseId" filterable clearable placeholder="未关联案件" aria-label="关联案件">
            <el-option v-for="c in casesList" :key="c.id" :value="c.id" :label="c.caseNo ? `${c.caseName} · ${c.caseNo}` : c.caseName" />
          </el-select>
          <el-alert v-if="casesError" :title="`案件列表读取失败：${casesError}`" type="error" :closable="false"><el-button text @click="loadCases">重试</el-button></el-alert>
        </el-form-item>
      </div>
      <el-checkbox v-model="allDay" aria-label="全天">全天</el-checkbox>
      <div v-if="!allDay" class="form-grid">
        <el-form-item label="开始"><el-time-picker v-model="startTime" format="HH:mm" value-format="HH:mm" aria-label="开始时间" /></el-form-item>
        <el-form-item label="结束"><el-time-picker v-model="endTime" format="HH:mm" value-format="HH:mm" aria-label="结束时间" /></el-form-item>
      </div>
    </el-form>

    <p v-if="kind === 'knowledge'" class="field-hint">会新建一条知识，便签里的图片转成 PNG 复制进该知识自己的资产目录与 manifest。</p>
    <p v-if="kind === 'task' || kind === 'event'" class="field-hint">便签里的图片会作为真实附件挂到目标上，在便签和目标详情里都能看到。</p>

    <p v-if="error" class="dialog-error" role="alert">{{ error }}</p>
    <p v-if="receiptsError" class="dialog-error" role="alert">{{ receiptsError }}</p>

    <section v-if="receipts.length" class="receipts" aria-label="已送入目标">
      <h3>已送入</h3>
      <ul>
        <li v-for="receipt in receipts" :key="receipt.operationId">
          <span class="receipt-kind">{{ labelOf(receipt.targetKind) }}</span>
          <span class="receipt-label" :title="receipt.targetLabel || receipt.targetId">{{ receipt.targetLabel || receipt.targetId }}</span>
          <span class="receipt-state" :class="{ 'is-failed': receipt.state === 'failed' }">
            {{ receipt.state === 'failed' ? '上次失败' : '已完成' }}
          </span>
          <el-button
            v-if="receipt.state !== 'failed' && receipt.targetId"
            text
            type="primary"
            @click="openReceipt(receipt)"
          >打开</el-button>
        </li>
      </ul>
      <p v-if="receipts.some((receipt) => receipt.state === 'failed')" class="receipts-hint">
        有失败的投递：那条记录没有真正创建，可以直接再送一次（同一个 operationId 会幂等，不会重复）。
      </p>
    </section>

    <template #footer>
      <el-button :disabled="busy" @click="emit('close')">取消</el-button>
      <el-button type="primary" :loading="busy" :disabled="!canSubmit" @click="submit">送入</el-button>
    </template>
  </el-dialog>
</template>

<style scoped>
.dialog-hint { margin: 0 0 12px; font-size: 12px; color: var(--c-text-secondary); line-height: 1.7; }
.field-hint { margin: 0 0 12px; font-size: 12px; color: var(--c-text-secondary); line-height: 1.7; }
.dialog-error { margin: 0 0 12px; font-size: 12px; color: var(--c-danger); white-space: pre-wrap; }
.kind-picker { margin-bottom: 16px; }
.form-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
.receipts { margin-top: 16px; padding-top: 12px; border-top: 1px solid var(--c-border); }
.receipts h3 { margin: 0 0 8px; font-size: 12px; color: var(--c-text-secondary); font-weight: 600; }
.receipts ul { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
.receipts li { display: flex; align-items: center; gap: 8px; font-size: 12px; }.receipt-kind { flex-shrink: 0; padding: 1px 6px; border-radius: 4px; background: var(--c-primary-light); color: var(--c-primary); }
.receipt-label { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.receipt-state.is-failed { color: var(--c-danger); }
.receipts-hint { margin: 8px 0 0; font-size: 11px; color: var(--c-text-secondary); line-height: 1.7; }
</style>
