<script setup>
import { computed, ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { useRouter } from 'vue-router'
import { casyContext } from '../../../core/plugin/context'
import { newOperationId } from '../../../core/services/capture'
import { todayLocalISO } from '../../../shared/utils/date'
import { isTauriRuntime } from '../../../core/mockData'
import InboxAssetPreview from './InboxAssetPreview.vue'

const props = defineProps({
  modelValue: { type: Boolean, default: false },
  item: { type: Object, default: null },
})
const emit = defineEmits(['update:modelValue', 'exported'])
const router = useRouter()

const KINDS = [
  { value: 'knowledge', label: '知识' },
  { value: 'case', label: '案件' },
  { value: 'task', label: '任务' },
  { value: 'event', label: '日程' },
]
const FILE_CATEGORIES = [
  { value: 'summons', label: '传票通知书' },
  { value: 'evidence', label: '证据材料' },
  { value: 'submitted', label: '提交文件' },
  { value: 'received', label: '接收文件' },
  { value: 'internal', label: '内部文件' },
  { value: 'correspondence', label: '往来函件' },
  { value: 'other', label: '其他' },
]

const kind = ref('knowledge')
const busy = ref(false)
const error = ref('')
const receipts = ref([])
const casesList = ref([])
const casesError = ref('')
/** 资产的真实 MIME（后端按魔数判定，不信扩展名）。知识目标靠它决定可不可用。 */
const assetMediaType = ref('')

const title = ref('')
const category = ref('case_note')
const tags = ref('')
const caseId = ref('')
const fileCategory = ref('evidence')
const taskName = ref('')
const dueDate = ref('')
const dueTime = ref('')
const eventTitle = ref('')
const eventDate = ref('')
const startTime = ref('')
const endTime = ref('')
const allDay = ref(false)
const location = ref('')
const notes = ref('')

const open = computed(() => props.modelValue)
const item = computed(() => props.item)
const visible = computed(() => Boolean(open.value && item.value))

/**
 * 知识目标需要一张能被解码成 PNG 的图。截图/剪贴板图/导入的 PNG/JPEG/GIF/WebP 都行；
 * HEIC/BMP 和 PDF 这类不行——后端会明确报错，但提前说清楚比让用户填完表单再撞错好。
 *
 * MIME 来自 `get_capture_asset_info`：后端按**魔数**判定，一个被改名成 .png 的 JPEG
 * 在这里仍然是 image/jpeg，不会因为扩展名而误判成可用。
 */
const knowledgeBlockedReason = computed(() => {
  const target = item.value
  if (!target?.assetId) return ''
  const media = assetMediaType.value
  if (!media) return ''
  if (media === 'image/png' || media === 'image/jpeg' || media === 'image/gif' || media === 'image/webp') return ''
  if (media.startsWith('image/')) return `该资产是 ${media}，当前无法转换为 PNG，知识目标不可用`
  return '该收件项不是图像，知识目标只接收图像'
})

function resetForm() {
  const target = item.value
  if (!target) return
  kind.value = target.assetId ? 'knowledge' : 'task'
  title.value = target.title || ''
  taskName.value = target.title || ''
  eventTitle.value = target.title || ''
  notes.value = target.contentText || ''
  eventDate.value = todayLocalISO()
  caseId.value = target.linkedCaseId || target.aiSuggestedCaseId || target.caseId || ''
  error.value = ''
}

// `immediate`：挂载时 modelValue 可能已经是 true（父组件用 v-if 控制组件本身，
// 或者把"打开"状态存在别处）。少了它，这种挂载方式下表单永远是初始空值、
// 回执列表和案件下拉都是空的，而用户看到的却是一个"能填"的对话框。
watch(visible, async (shown) => {
  if (!shown) return
  resetForm()
  await Promise.all([loadReceipts(), loadCases(), loadAssetMediaType()])
}, { immediate: true })

async function loadAssetMediaType() {
  assetMediaType.value = ''
  if (!item.value?.assetId) return
  const result = await casyContext.capture.info(item.value.assetId)
  if (result.ok && result.data?.mediaType) assetMediaType.value = String(result.data.mediaType)
}

async function loadReceipts() {
  if (!item.value) return
  const result = await casyContext.inbox.listExports(item.value.id)
  receipts.value = result.ok && Array.isArray(result.data) ? result.data : []
}
async function loadCases() {
  const result = await casyContext.cases.listAll()
  if (result.ok) { casesList.value = result.data || []; casesError.value = '' }
  else casesError.value = result.error || '案件加载失败'
}

/** 各目标的必填项。与后端 validate_target 同一套口径，缺一项就不发请求。 */
const canSubmit = computed(() => {
  if (busy.value) return false
  if (kind.value === 'knowledge') return !knowledgeBlockedReason.value
  if (kind.value === 'case') return Boolean(caseId.value)
  if (kind.value === 'task') return Boolean(taskName.value.trim())
  return Boolean(eventTitle.value.trim() && eventDate.value)
})

function buildTarget() {
  const common = {
    kind: kind.value,
    title: null,
    category: null,
    tags: null,
    caseId: null,
    fileCategory: null,
    taskName: null,
    dueDate: null,
    dueTime: null,
    eventDate: null,
    startTime: null,
    endTime: null,
    allDay: null,
    location: null,
    notes: null,
    relatedCaseId: null,
  }
  if (kind.value === 'knowledge') {
    return {
      ...common,
      title: title.value.trim() || item.value?.title || '收件项笔记',
      category: category.value || 'other',
      tags: tags.value.trim() || null,
    }
  }
  if (kind.value === 'case') {
    return { ...common, caseId: caseId.value, fileCategory: fileCategory.value }
  }
  if (kind.value === 'task') {
    return {
      ...common,
      taskName: taskName.value.trim(),
      dueDate: dueDate.value || null,
      dueTime: dueTime.value || null,
      caseId: caseId.value || null,
      notes: notes.value.trim() || null,
    }
  }
  return {
    ...common,
    title: eventTitle.value.trim(),
    eventDate: eventDate.value,
    startTime: allDay.value ? null : (startTime.value || null),
    endTime: allDay.value ? null : (endTime.value || null),
    allDay: allDay.value,
    location: location.value.trim() || null,
    caseId: caseId.value || null,
    notes: notes.value.trim() || null,
  }
}

async function submit() {
  const target = item.value
  if (!target || !canSubmit.value) return
  busy.value = true
  error.value = ''
  try {
    // 每一次用户明确意图的另存都是新 operationId。复用同一个会让第二次
    // "另存到另一个案件"被判成参数冲突——那是幂等键，不是目标键。
    const result = await casyContext.inbox.exportItem({
      operationId: newOperationId('exp'),
      inboxItemId: target.id,
      target: buildTarget(),
    })
    if (!result.ok) throw new Error(result.error || '另存失败')
    // 重放要单独说：后端没有创建第二个目标，用户以为又存了一份会去找不存在的东西。
    ElMessage.success(result.data?.replayed ? '这条收件项此前已另存到同一目标' : `已另存到${labelOf(result.data?.targetKind)}`)
    emit('exported', result.data)
    await loadReceipts()
  } catch (err) {
    error.value = String(err)
  } finally {
    busy.value = false
  }
}

function labelOf(kindValue) {
  return KINDS.find((entry) => entry.value === kindValue)?.label || kindValue || '目标'
}

/**
 * 打开已另存的目标。四类目标都要真的能打开（规格 §5.3「四类目标实际可打开」）。
 *
 * 参数名必须是**目标视图真的会读**的那一个，否则"打开"看着有反应、落点却是空白页：
 *  · 知识 → `/knowledge?select=<id>`（KnowledgeView / KnowledgeNotebookView 都读 select）
 *  · 案件 → `/cases/:id`
 *  · 任务 → `/tasks?edit=<id>`（TasksView.openTaskFromRoute 读 edit，会展开任务抽屉并清掉参数）
 *  · 日程 → `/calendar?event=<id>`（CalendarView 读 event，定位到那一天并展开详情）
 *
 * 曾经这里写的是 `/tasks?focus=` 和 `/calendar?focus=`，两个参数都没有任何视图读取——
 * 四个"打开"里有两个是死链，点完只留下一个空的查询参数。
 */
function openReceipt(receipt) {
  if (!receipt?.targetId) return
  if (receipt.targetKind === 'knowledge') router.push({ path: '/knowledge', query: { select: receipt.targetId } })
  else if (receipt.targetKind === 'case') router.push({ name: 'case-detail', params: { id: receipt.targetId } })
  else if (receipt.targetKind === 'task') router.push({ path: '/tasks', query: { edit: receipt.targetId } })
  else if (receipt.targetKind === 'event') router.push({ path: '/calendar', query: { event: receipt.targetId } })
}

function close() {
  emit('update:modelValue', false)
}

</script>

<template>
  <el-dialog
    v-if="item"
    :model-value="open"
    title="另存到…"
    width="640px"
    align-center
    :close-on-click-modal="false"
    @update:model-value="emit('update:modelValue', $event)"
  >
    <p class="dialog-hint">
      另存不会把这条收件项标记为已处理；同一条可以分别送进知识、案件、任务和日程。
    </p>
    <InboxAssetPreview
      v-if="item.assetId || item.sourcePath"
      :inbox-item-id="item.id"
      :asset-id="item.assetId"
      :title="item.title"
    />
    <el-radio-group v-model="kind" class="kind-picker" aria-label="另存目标">
      <el-radio-button v-for="entry in KINDS" :key="entry.value" :value="entry.value" :disabled="entry.value === 'knowledge' && Boolean(knowledgeBlockedReason)">{{ entry.label }}</el-radio-button>
    </el-radio-group>
    <p v-if="knowledgeBlockedReason && kind === 'knowledge'" class="blocked" role="alert">{{ knowledgeBlockedReason }}</p>

    <el-form v-if="kind === 'knowledge'" label-position="top" @submit.prevent>
      <el-form-item label="知识标题"><el-input v-model="title" aria-label="知识标题" /></el-form-item>
      <el-form-item label="分类"><el-input v-model="category" aria-label="知识分类" placeholder="case_note" /></el-form-item>
      <el-form-item label="标签"><el-input v-model="tags" aria-label="知识标签" placeholder="逗号分隔，可留空" /></el-form-item>
      <p class="field-hint">图片会转成真正的 PNG 后存入该知识自己的资产目录与 manifest，正文插入 <code>assets/&lt;sha&gt;.png</code> 引用。</p>
    </el-form>

    <el-form v-else-if="kind === 'case'" label-position="top" @submit.prevent>
      <el-form-item label="目标案件">
        <el-select v-model="caseId" filterable placeholder="选择案件" aria-label="目标案件">
          <el-option v-for="c in casesList" :key="c.id" :value="c.id" :label="c.caseNo ? `${c.caseName} · ${c.caseNo}` : c.caseName" />
        </el-select>
        <el-alert v-if="casesError" :title="`案件列表读取失败：${casesError}`" type="error" :closable="false"><el-button text @click="loadCases">重试</el-button></el-alert>
      </el-form-item>
      <el-form-item label="卷宗类别">
        <el-select v-model="fileCategory" aria-label="卷宗类别">
          <el-option v-for="entry in FILE_CATEGORIES" :key="entry.value" :value="entry.value" :label="entry.label" />
        </el-select>
      </el-form-item>
      <p class="field-hint">文件会真的复制进案件卷宗目录并登记为案件文件。归卷不会自动上传或排队 OCR——需要识别文字时，请到案件文件上单独发起。</p>
    </el-form>

    <el-form v-else-if="kind === 'task'" label-position="top" @submit.prevent>
      <el-form-item label="任务标题"><el-input v-model="taskName" aria-label="任务标题" /></el-form-item>
      <div class="form-grid">
        <el-form-item label="截止日期"><el-date-picker v-model="dueDate" type="date" value-format="YYYY-MM-DD" placeholder="未设置" aria-label="截止日期" /></el-form-item>
        <el-form-item label="截止时间"><el-time-picker v-model="dueTime" format="HH:mm" value-format="HH:mm" placeholder="未设置" aria-label="截止时间" /></el-form-item>
      </div>
      <el-form-item label="关联案件">
        <el-select v-model="caseId" filterable clearable placeholder="未关联案件" aria-label="关联案件">
          <el-option v-for="c in casesList" :key="c.id" :value="c.id" :label="c.caseNo ? `${c.caseName} · ${c.caseNo}` : c.caseName" />
        </el-select>
      </el-form-item>
      <el-form-item label="备注"><el-input v-model="notes" type="textarea" :autosize="{ minRows: 2, maxRows: 6 }" aria-label="备注" /></el-form-item>
      <p class="field-hint">截图会作为真实附件挂在任务上，任务详情里显示"附件（1）"并可预览。</p>
    </el-form>

    <el-form v-else label-position="top" @submit.prevent>
      <el-form-item label="日程标题"><el-input v-model="eventTitle" aria-label="日程标题" /></el-form-item>
      <div class="form-grid">
        <el-form-item label="日期"><el-date-picker v-model="eventDate" type="date" value-format="YYYY-MM-DD" aria-label="日程日期" /></el-form-item>
        <el-form-item label="地点"><el-input v-model="location" aria-label="地点" placeholder="可留空" /></el-form-item>
      </div>
      <el-checkbox v-model="allDay" aria-label="全天">全天</el-checkbox>
      <div v-if="!allDay" class="form-grid">
        <el-form-item label="开始"><el-time-picker v-model="startTime" format="HH:mm" value-format="HH:mm" aria-label="开始时间" /></el-form-item>
        <el-form-item label="结束"><el-time-picker v-model="endTime" format="HH:mm" value-format="HH:mm" aria-label="结束时间" /></el-form-item>
      </div>
      <el-form-item label="关联案件">
        <el-select v-model="caseId" filterable clearable placeholder="未关联案件" aria-label="关联案件">
          <el-option v-for="c in casesList" :key="c.id" :value="c.id" :label="c.caseNo ? `${c.caseName} · ${c.caseNo}` : c.caseName" />
        </el-select>
      </el-form-item>
      <el-form-item label="备注"><el-input v-model="notes" type="textarea" :autosize="{ minRows: 2, maxRows: 6 }" aria-label="备注" /></el-form-item>
    </el-form>

    <p v-if="error" class="dialog-error" role="alert">{{ error }}</p>

    <section v-if="receipts.length" class="receipts" aria-label="已另存目标">
      <h3>已另存到</h3>
      <ul>
        <li v-for="receipt in receipts" :key="receipt.receiptId">
          <span class="receipt-kind">{{ labelOf(receipt.targetKind) }}</span>
          <span class="receipt-label">{{ receipt.targetLabel || receipt.targetId }}</span>
          <span v-if="receipt.state === 'failed'" class="receipt-state is-failed">上次失败</span>
          <el-button text type="primary" :disabled="!receipt.targetId" @click="openReceipt(receipt)">打开</el-button>
        </li>
      </ul>
    </section>

    <template #footer>
      <span v-if="!isTauriRuntime()" class="dialog-hint">浏览器预览不会真的写入，请在 Casy 桌面应用中另存。</span>
      <el-button :disabled="busy" @click="close">取消</el-button>
      <el-button type="primary" :loading="busy" :disabled="!canSubmit" @click="submit">另存</el-button>
    </template>
  </el-dialog>
</template>

<style scoped>
.dialog-hint { margin: 0 0 12px; font-size: 12px; color: var(--c-text-secondary); line-height: 1.7; }
.field-hint { margin: 0 0 12px; font-size: 12px; color: var(--c-text-secondary); line-height: 1.7; }
.field-hint code { font-family: var(--font-mono, monospace); }
.blocked { margin: 0 0 12px; font-size: 12px; color: var(--c-danger); }
.dialog-error { margin: 0 0 12px; font-size: 12px; color: var(--c-danger); white-space: pre-wrap; }
.kind-picker { margin-bottom: 16px; }
.form-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
.receipts { margin-top: 20px; padding-top: 14px; border-top: 1px solid var(--c-border); }
.receipts h3 { margin: 0 0 8px; font-size: 12px; color: var(--c-text-secondary); font-weight: 600; }
.receipts ul { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
.receipts li { display: flex; align-items: center; gap: 8px; font-size: 12px; }
.receipt-kind { flex-shrink: 0; padding: 1px 6px; border-radius: 4px; background: var(--c-primary-light); color: var(--c-primary); }
.receipt-label { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.receipt-state.is-failed { color: var(--c-danger); }
</style>
