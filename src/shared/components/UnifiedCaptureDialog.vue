<script setup lang="ts">
import { computed, nextTick, ref, watch, onMounted, onUnmounted } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import {
  Briefcase,
  Calendar,
  Collection,
  DocumentAdd,
  Finished,
  Folder,
  MagicStick,
  Paperclip,
  UploadFilled,
  Close,
  Check,
  Camera,
  Copy,
} from '../icons'
import { casyContext } from '../../core/plugin/context'
import { parseWhen } from '../nlp/parseWhen'
import type { IpcJsonObject } from '../../types/ipc'
import { isTauriRuntime } from '../../core/mockData'
import { confirmAction, promptAction } from '../composables/useConfirmAction'
import { newOperationId } from '../../core/services/capture'
import HolidayImportReview from './HolidayImportReview.vue'
import type { HolidayDraft } from '../holidayNotice'
import CaseWizard from '../../modules/cases/components/CaseWizard.vue'
import { newIntake, parseIntakeText } from '../../modules/cases/components/caseIntake'
import { useRouter } from 'vue-router'
const router = useRouter()
const nativeFiles = isTauriRuntime()
const caseLoading = ref(false)
const holidayDraft = ref<HolidayDraft | null>(null)
const holidayBusy = ref(false)
const reviewTitle = ref('')
const reviewDate = ref('')
const reviewTime = ref('')
const caseWizardOpen = ref(false)
const caseInitial = ref<Record<string, unknown>>({})

type CaptureAction = 'auto' | 'create_task' | 'create_event' | 'create_case' | 'create_project' | 'save_knowledge' | 'update_holidays' | 'service_delivery'

/**
 * V2 规格 §3.2：compose 阶段的入口是 `文字 | 截图 | 粘贴 | 文件` 四个页签，
 * 且**截图/粘贴与 Inbox 页共用同一个 capture service 和同一套 DTO**——
 * 两边各自实现一套持久化的后果是同一张图在两个入口落到两处目录、
 * 两套幂等语义，用户重试一次就多一条。
 */
type EntryTab = 'text' | 'screenshot' | 'paste' | 'file'

interface Recommendation {
  action: string
  reason?: string
  targetCaseId?: string | null
  targetCaseName?: string | null
  targetFolder?: string | null
  intent?: IpcJsonObject | null
}

/** 已暂存的捕获。capture service 一成功就已经写库了，这里只是"这批要一起处理"的清单。 */
interface StagedCapture {
  key: string
  kind: 'screenshot' | 'clipboard'
  label: string
  inboxItemId: string
  /** 文字类捕获没有资产；null 与 undefined 都按"没有"处理 */
  assetId?: string | null
  mediaType?: string
  /** 已从清单移除（用户改主意了），但收件箱里那条仍在 */
  removed?: boolean
}

const props = withDefaults(defineProps<{
  modelValue: boolean
  initialAction?: CaptureAction
}>(), {
  initialAction: 'auto',
})

const emit = defineEmits<{
  'update:modelValue': [value: boolean]
  captured: [payload: { ids: string[]; action: CaptureAction }]
}>()

const text = ref('')
const action = ref<CaptureAction>('auto')
const filePaths = ref<string[]>([])
const dragging = ref(false)
const saving = ref(false)
const stage = ref<'compose' | 'review' | 'done'>('compose')
const confirmed = ref(false)
const capturedIds = ref<string[]>([])
const savedInputs = new Map<string, string>()
const actionResult = ref<IpcJsonObject | null>(null)
const recommendations = ref<Recommendation[]>([])
const selectedRecommendation = ref<Recommendation | null>(null)
/** 快捷判断的强度/置信度：后端一直返回，前端此前整块丢弃 */
const judgeInfo = ref<{ strength: string; confidence: number; aiAnalyzed: boolean; aiAvailable: boolean } | null>(null)
/** "以上都不对"时用户手选的动作 */
const manualAction = ref<Exclude<CaptureAction, 'auto'> | ''>('')
/** 已记录的拒绝反馈（推荐 → 原因），供后端学习 */
const rejectedFeedback = ref<Array<{ action: string; reason: string }>>([])
/**
 * V2 规格 §3.2：内容已经存进 Inbox，但建议生成失败。
 * 这两种状态必须分开说——原来的实现只在 catch 里弹一个 error，
 * 用户既不知道内容其实已经存住了，也不知道能不能直接关掉窗口。
 */
const suggestionFailed = ref(false)
/** 选中的是"以上都不对"这一项 */
const noneSelected = computed(() => selectedRecommendation.value === null && recommendations.value.length > 0)
/** 当前生效的动作（推荐或手选） */
const effectiveAction = computed(() => selectedRecommendation.value?.action || (noneSelected.value ? manualAction.value : ''))
const selectedRecommendationIndex = computed({
  get: () => selectedRecommendation.value ? recommendations.value.indexOf(selectedRecommendation.value) : recommendations.value.length,
  set: (index: number) => {
    if (index >= recommendations.value.length) {
      selectedRecommendation.value = null
      manualAction.value = ''
      return
    }
    selectedRecommendation.value = recommendations.value[index] || null
    if (selectedRecommendation.value) manualAction.value = ''
  },
})
const strengthLabel = (value: string) => ({ strong: '强推荐', candidate: '候选', fallback: '兜底' } as Record<string, string>)[value] || '建议'

// ── V2：四入口页签与已暂存捕获 ────────────────────────────────────
const entry = ref<EntryTab>('text')
const captures = ref<StagedCapture[]>([])
const captureBusy = ref('')

const entryTabs: Array<{ value: EntryTab; label: string; icon: typeof Camera }> = [
  { value: 'text', label: '文字', icon: MagicStick },
  { value: 'screenshot', label: '截图', icon: Camera },
  { value: 'paste', label: '粘贴', icon: Copy },
  { value: 'file', label: '文件', icon: Paperclip },
]

/** 移除暂存卡只改"这批要不要一起处理"，不动收件箱里那条记录。 */
function removeCapture(key: string) {
  captures.value = captures.value.map((item) => (item.key === key ? { ...item, removed: true } : item))
}

const activeCaptures = computed(() => captures.value.filter((item) => !item.removed))
const removedCaptures = computed(() => captures.value.filter((item) => item.removed))

const actionOptions = [
  { value: 'auto', label: '自动判断', icon: MagicStick },
  { value: 'create_task', label: '任务', icon: Finished },
  { value: 'create_event', label: '日程', icon: Calendar },
  { value: 'create_case', label: '案件', icon: Briefcase },
  { value: 'create_project', label: '非案件项目', icon: Folder },
  { value: 'save_knowledge', label: '知识', icon: Collection },
  { value: 'update_holidays', label: '节假日', icon: Calendar },
  { value: 'service_delivery', label: '法院送达', icon: DocumentAdd },
] as const

/** 手动可选动作（不含"自动判断"） */
const manualActionOptions = actionOptions.filter((item) => item.value !== 'auto')

const canSubmit = computed(() => Boolean(text.value.trim() || filePaths.value.length || activeCaptures.value.length))

function reset() {
  holidayDraft.value = null
  holidayBusy.value = false
  targetCaseId.value = ''
  text.value = ''
  action.value = props.initialAction
  filePaths.value = []
  dragging.value = false
  saving.value = false
  stage.value = 'compose'
  confirmed.value = false
  capturedIds.value = []
  savedInputs.clear()
  actionResult.value = null
  caseWizardOpen.value = false
  recommendations.value = []
  selectedRecommendation.value = null
  judgeInfo.value = null
  manualAction.value = ''
  entry.value = 'text'
  captures.value = []
  captureBusy.value = ''
  suggestionFailed.value = false
}

interface CaseItem {
  id: string
  caseName: string
  caseNo?: string
  clientName?: string
}

const caseList = ref<CaseItem[]>([])
const targetCaseId = ref<string>('')
let caseRequestId = 0

async function loadCases(query = '') {
  const requestId = ++caseRequestId
  caseLoading.value = true
  const result = await casyContext.cases.list({ page: 1, perPage: 100, search: query || null })
  if (requestId !== caseRequestId) return
  caseLoading.value = false
  if (result.ok && result.data) {
    caseList.value = result.data.items.map(c => ({
      id: c.id,
      caseName: c.caseName,
      caseNo: c.caseNo || '',
      clientName: c.clientName || '',
    }))
  }
}

function onCaseChange(val: string) {
  targetCaseId.value = val
  if (selectedRecommendation.value) {
    selectedRecommendation.value.targetCaseId = val || null
    if (selectedRecommendation.value.intent) {
      selectedRecommendation.value.intent.caseId = val || null
    }
  }
}

watch(() => props.modelValue, async (visible) => {
  if (!visible) return
  reset()
  loadCases()
  await nextTick()
  document.querySelector<HTMLTextAreaElement>('.unified-capture-dialog textarea')?.focus()
})

watch(() => props.initialAction, (value) => {
  if (props.modelValue) action.value = value
})

async function close() {
  if (saving.value) return
  if (stage.value === 'compose' && canSubmit.value) {
    // 原来是 try/catch{ return }：确认框没能打开时"关闭"按钮像卡住，
    // 用户既关不掉也不知道为什么。
    if (!await confirmAction('尚未完成捕获，关闭后未保存的输入将被丢弃。', '关闭捕获', {
      confirmButtonText: '丢弃并关闭', cancelButtonText: '继续编辑', type: 'warning',
      failureHint: '关闭确认未能打开，请重试',
    })) return
  }
  emit('update:modelValue', false)
}

async function chooseFiles() {
  if (!nativeFiles) return
  try {
  const { open } = await import('@tauri-apps/plugin-dialog')
  const selected = await open({ multiple: true, directory: false })
  if (!selected) return
  const paths = Array.isArray(selected) ? selected : [selected]
  filePaths.value = [...new Set([...filePaths.value, ...paths])]
  } catch (error) { ElMessage.error(error instanceof Error ? error.message : '无法选择文件') }
}

function removeFile(path: string) {
  filePaths.value = filePaths.value.filter((item) => item !== path)
}

// ── V2：截图 / 粘贴 两个入口 ─────────────────────────────────────
/**
 * 区域截图。capture service 一返回成功，收件项和资产就已经落库了
 * （规格 §4.1 的可恢复协议），所以这里只把它加进"这批要一起处理"的清单。
 * 取消是正常结果，不弹错误。
 */
async function captureScreen(mode: 'region' | 'window' = 'region') {
  if (!nativeFiles || captureBusy.value) return
  captureBusy.value = 'screenshot'
  try {
    const result = await casyContext.capture.screen(newOperationId('dlg-shot'), mode)
    if (!result.ok) { ElMessage.error(result.error || '截图失败'); return }
    if (result.data?.status === 'cancelled') { ElMessage.info('已取消截图'); return }
    if (!result.data?.inboxItemId) { ElMessage.error('截图已保存但没拿到收件项标识，请在收件箱中查看'); return }
    captures.value = [...captures.value, {
      key: `shot:${result.data.inboxItemId}`,
      kind: 'screenshot',
      label: mode === 'window' ? '窗口截图' : '区域截图',
      inboxItemId: result.data.inboxItemId,
      assetId: result.data.assetId ?? undefined,
      mediaType: 'image/png',
    }]
    ElMessage.success('截图已暂存，可继续添加其它内容后一起存入')
  } finally {
    captureBusy.value = ''
  }
}

/** 读取剪贴板。图文并存时后端会明确要求选择，这里转成选择框。 */
async function captureClipboard(preferred: 'auto' | 'text' | 'image' = 'auto') {
  if (!nativeFiles || captureBusy.value) return
  captureBusy.value = 'clipboard'
  try {
    let choice = preferred
    let result = await casyContext.capture.clipboard(newOperationId('dlg-clip'), choice)
    if (!result.ok && String(result.error || '').includes('同时含有文字和图片')) {
      try {
        const answer = await ElMessageBox.confirm('剪贴板里同时有文字和图片，要保存哪一种？', '选择剪贴板内容', {
          confirmButtonText: '保存图片', cancelButtonText: '保存文字', type: 'info', distinguishCancelAndClose: true,
        })
        choice = answer === 'confirm' ? 'image' : 'text'
      } catch { choice = 'text' }
      if (!choice) return
      result = await casyContext.capture.clipboard(newOperationId('dlg-clip'), choice)
    }
    if (!result.ok) { ElMessage.error(result.error || '剪贴板导入失败'); return }
    if (!result.data?.inboxItemId) { ElMessage.error('剪贴板内容已保存但没拿到收件项标识，请在收件箱中查看'); return }
    captures.value = [...captures.value, {
      key: `clip:${result.data.inboxItemId}`,
      kind: 'clipboard',
      label: result.data.kind === 'image' ? '剪贴板图片' : '剪贴板文字',
      inboxItemId: result.data.inboxItemId,
      assetId: result.data.assetId ?? undefined,
      mediaType: result.data.kind === 'image' ? 'image/png' : undefined,
    }]
    ElMessage.success('剪贴板内容已暂存，可继续添加其它内容后一起存入')
  } finally {
    captureBusy.value = ''
  }
}

function onDrop(event: DragEvent) {
  event.preventDefault()
  dragging.value = false
  if (saving.value) return
  const files = Array.from(event.dataTransfer?.files || [])
  const paths = files.map((file) => (file as File & { path?: string }).path).filter((path): path is string => Boolean(path?.startsWith('/')))
  if (files.length && !paths.length && !nativeFiles) ElMessage.warning('请在桌面应用中添加文件')
  filePaths.value = [...new Set([...filePaths.value, ...paths])]
}

function onNativeDrop(event: Event) {
  if (!props.modelValue || stage.value !== 'compose' || saving.value) return
  const paths = (event as CustomEvent<{ paths?: string[] }>).detail?.paths || []
  filePaths.value = [...new Set([...filePaths.value, ...paths])]
}
onMounted(() => window.addEventListener('casy:file-drop', onNativeDrop))
onUnmounted(() => window.removeEventListener('casy:file-drop', onNativeDrop))
watch(selectedRecommendation, async recommendation => {
  const intent = recommendation?.intent
  reviewTitle.value = String((recommendation?.action === 'create_case' ? intent?.caseName : recommendation?.action === 'create_task' ? intent?.taskName : intent?.title) || intent?.name || text.value)
  reviewDate.value = String(intent?.dueDate || intent?.eventDate || '')
  reviewTime.value = String(intent?.dueTime || intent?.startTime || '')
  if (!recommendation) return
  targetCaseId.value = recommendation.targetCaseId || ''
  const id = targetCaseId.value
  if (id && !caseList.value.some(item => item.id === id)) {
    const result = await casyContext.cases.get(id)
    if (result.ok && result.data && selectedRecommendation.value === recommendation && !caseList.value.some(item => item.id === id)) {
      caseList.value.push(result.data)
    }
  }
})
async function openInbox() { await close(); router.push('/inbox') }

function openCreated() {
  const result = actionResult.value
  const caseId = (result?.case as IpcJsonObject | undefined)?.id
  const knowledgeId = result?.knowledgeId
  close()
  if (typeof caseId === 'string') router.push({ name: 'case-detail', params: { id: caseId } })
  else if (typeof knowledgeId === 'string') router.push({ path: '/knowledge', query: { select: knowledgeId } })
  else router.push(selectedRecommendation.value?.action === 'create_event' ? '/calendar' : '/tasks')
}

function explicitRecommendation(value: Exclude<CaptureAction, 'auto'>): Recommendation {
  const content = text.value.trim()
  const parsed = parseWhen(content)
  const base = {
    name: content,
    title: value === 'create_event' ? parsed.taskName || content : content,
    content,
    taskName: parsed.taskName || content,
    dueDate: parsed.date,
    eventDate: parsed.date,
    startTime: parsed.time,
    caseId: targetCaseId.value || null,
  }
  const labels: Record<string, string> = {
    create_task: '按你的选择创建任务',
    create_event: '按你的选择创建日程',
    create_case: '按你的选择创建案件',
    create_project: '按你的选择创建非案件项目',
    save_knowledge: '按你的选择存入知识库',
    update_holidays: '解析法定节假日与调休安排，确认后更新日历',
    service_delivery: '按你的选择处理法院送达',
  }
  const intent = value === 'create_case' ? { ...base, ...parseIntakeText(content).fields } : base
  return { action: value, reason: labels[value], intent: intent as IpcJsonObject, targetCaseId: targetCaseId.value || null }
}

async function capture() {
  if (!canSubmit.value || saving.value) return
  saving.value = true
  suggestionFailed.value = false
  const ids: string[] = []

  // ── 第一段：把所有内容存进 Inbox ────────────────────────────────
  // 这一段失败时**留在 compose**：文字和附件清单都还在，用户改一下就能重试。
  // 已经存成功的部分由 savedInputs 记住，重试不会重复入库。
  try {
    if (text.value.trim()) {
      const key = `note:${text.value.trim()}`
      if (!savedInputs.has(key)) {
        const result = await casyContext.inbox.add('note', text.value.trim())
        if (!result.ok || !result.data) throw new Error(result.error || '文字捕获失败')
        savedInputs.set(key, result.data)
      }
      ids.push(savedInputs.get(key)!)
    }

    // 已暂存的捕获：capture service 早就写库了，这里只收集 ID。
    // savedInputs 仍然要记，防止同一次会话里重复提交同一条。
    for (const capture of activeCaptures.value) {
      const key = `capture:${capture.inboxItemId}`
      if (!savedInputs.has(key)) savedInputs.set(key, capture.inboxItemId)
      ids.push(capture.inboxItemId)
    }

    // 文件走统一的捕获协议（operation ID + 同盘暂存 + 哈希），
    // 不再走 inbox.add('file', path) 那一套临时目录 keep()：
    // 后者在 DB INSERT 与 keep() 之间死掉就留下一条指向已删路径的收件项。
    for (const path of filePaths.value) {
      const key = `file:${path}`
      if (!savedInputs.has(key)) {
        const result = await casyContext.capture.importFile(newOperationId('dlg-imp'), path)
        if (!result.ok || !result.data) throw new Error(result.error || `文件捕获失败：${path}`)
        savedInputs.set(key, result.data.inboxItemId)
      }
      ids.push(savedInputs.get(key)!)
    }
  } catch (error) {
    // 部分成功也要如实说：不然用户以为整个批次都没进去，会把文字再写一遍。
    if (ids.length) {
      capturedIds.value = ids
      window.dispatchEvent(new Event('casy:inbox-changed'))
      ElMessage.warning(`已保存 ${ids.length} 项，剩余内容未保存：${error instanceof Error ? error.message : String(error)}`)
    } else {
      ElMessage.error(error instanceof Error ? error.message : String(error))
    }
    return
  } finally {
    saving.value = false
  }

  capturedIds.value = ids
  window.dispatchEvent(new Event('casy:inbox-changed'))
  emit('captured', { ids, action: action.value })

  if (!text.value.trim()) {
    stage.value = 'done'
    return
  }

  // ── 第二段：生成处理建议 ──────────────────────────────────────
  // 规格 §3.2：这一段失败时内容**已经**在 Inbox 里了，必须明确写
  // "已存入 Inbox，建议生成失败"，允许用户直接离开、也允许重试，
  // 不能弹一个红色错误让人以为什么都没发生，也不敢关窗口。
  saving.value = true
  try {
    if (action.value === 'auto') {
      const judged = await casyContext.inbox.quickJudge(ids[0])
      if (!judged.ok) throw new Error(judged.error || '暂时无法生成处理建议，请重试')
      const data = judged.ok ? judged.data as { recommendations?: Recommendation[] } & Partial<{ strength: string; confidence: number; aiAnalyzed: boolean; aiAvailable: boolean }> : null
      recommendations.value = data?.recommendations || []
      judgeInfo.value = {
        strength: String(data?.strength || 'fallback'),
        confidence: Number(data?.confidence || 0),
        aiAnalyzed: Boolean(data?.aiAnalyzed),
        aiAvailable: data?.aiAvailable !== false,
      }
    } else if (action.value === 'update_holidays' || action.value === 'service_delivery') {
      const judged = await casyContext.inbox.quickJudge(ids[0])
      const data = judged.ok ? judged.data as { recommendations?: Recommendation[] } & Partial<{ strength: string; confidence: number; aiAnalyzed: boolean; aiAvailable: boolean }> : null
      const matched = data?.recommendations?.find(item => item.action === action.value)
      recommendations.value = [matched || explicitRecommendation(action.value)]
      judgeInfo.value = {
        strength: String(data?.strength || 'fallback'),
        confidence: Number(data?.confidence || 0),
        aiAnalyzed: Boolean(data?.aiAnalyzed),
        aiAvailable: data?.aiAvailable !== false,
      }
    } else {
      recommendations.value = [explicitRecommendation(action.value)]
      judgeInfo.value = null
    }

    selectedRecommendation.value = recommendations.value[0] || null
    targetCaseId.value = selectedRecommendation.value?.targetCaseId || targetCaseId.value
    stage.value = recommendations.value.length ? 'review' : 'done'
  } catch (error) {
    suggestionFailed.value = true
    stage.value = 'done'
    ElMessage.warning(error instanceof Error ? error.message : String(error))
  } finally {
    saving.value = false
  }
}

/**
 * 记录"不采用"（A2）：后端 inbox_feedback 与 service 一直齐全，但 UI 从不调用，
 * 推荐系统因此收不到任何拒绝信号。
 */
async function rejectRecommendation(recommendation: Recommendation) {
  const inboxItemId = capturedIds.value[0]
  if (!inboxItemId) return
  let reason = '未说明'
  // promptAction 把"输入框没打开"和"用户取消"分开：前者要点出来，
  // 否则"不采用"按钮看着是死的，推荐系统也收不到拒绝信号。
  const input = await promptAction('这条建议为什么不适用？你的选择会用于改进后续推荐（可留空）', '不采用该建议', {
    confirmButtonText: '记录',
    cancelButtonText: '取消',
    inputType: 'textarea',
    inputPlaceholder: '例如：这不是传票 / 开庭日期已经变了 / 应归入另一个案件',
    failureHint: '理由输入框未能打开，请重试',
  })
  if (input === null) return
  reason = input || '未说明'
  const result = await casyContext.inbox.rejectRecommendation({ inboxItemId, action: recommendation.action, reason, intent: recommendation.intent ?? null })
  if (!result.ok) { ElMessage.error(result.error || '记录失败'); return }
  rejectedFeedback.value.push({ action: recommendation.action, reason })
  ElMessage.success('已记录，后续推荐会参考这个判断')
}

async function confirmRecommendation() {
  // "以上都不对"时按用户手选的动作走显式推荐路径
  const recommendation = selectedRecommendation.value
    ?? (noneSelected.value && manualAction.value ? explicitRecommendation(manualAction.value) : null)
  const inboxItemId = capturedIds.value[0]
  if (!recommendation || !inboxItemId || saving.value || holidayBusy.value) return
  if (recommendation.action === 'update_holidays' && !holidayDraft.value) { ElMessage.error('请先核对有效的节假日日期预览'); return }
  if (recommendation.action === 'create_case') {
    const initial = { ...newIntake(), ...recommendation.intent, ...parseIntakeText(text.value).fields }
    initial.caseName = reviewTitle.value.trim()
    initial.notes ||= text.value
    if (typeof initial.thirdParties === 'string') {
      try { initial.thirdParties = JSON.parse(initial.thirdParties) } catch { initial.thirdParties = [] }
    }
    if (typeof initial.attorneys === 'string') initial.attorneys = initial.attorneys.split(/[、,，;；]/).filter(Boolean)
    caseInitial.value = initial
    caseWizardOpen.value = true
    return
  }
  if (['create_task', 'create_event', 'create_case', 'save_knowledge'].includes(recommendation.action) && !reviewTitle.value.trim()) {
    ElMessage.warning('请填写标题')
    return
  }
  if (recommendation.action === 'create_event' && !reviewDate.value) {
    ElMessage.warning('请选择日程日期')
    return
  }
  saving.value = true
  try {
  const intent: IpcJsonObject = recommendation.action === 'update_holidays'
    ? { ...holidayDraft.value! } : { ...recommendation.intent, caseId: targetCaseId.value || null }
  if (['create_task', 'create_event', 'create_case', 'save_knowledge'].includes(recommendation.action)) {
    Object.assign(intent, { taskName: reviewTitle.value.trim(), title: reviewTitle.value.trim(), name: reviewTitle.value.trim() })
  }
  if (recommendation.action === 'create_case') intent.caseName = reviewTitle.value.trim()
  if (recommendation.action === 'create_task') Object.assign(intent, { dueDate: reviewDate.value || null, dueTime: reviewTime.value || null })
  if (recommendation.action === 'create_event') Object.assign(intent, { eventDate: reviewDate.value || null, startTime: reviewTime.value || null })
  const result = await casyContext.inbox.confirmAction({
    inboxItemId,
    action: recommendation.action,
    targetCaseId: targetCaseId.value || null,
    targetCategory: recommendation.targetFolder,
    intent,
  })
  if (!result.ok) {
    ElMessage.error(result.error || '执行失败，内容仍保留在收件箱')
    return
  }
  await fileCapturedAttachments(result.data as IpcJsonObject, targetCaseId.value)
  confirmed.value = true
  actionResult.value = result.data as IpcJsonObject
  stage.value = 'done'
  window.dispatchEvent(new Event('casy:inbox-changed'))
  ElMessage.success('已完成处理')
  } catch (error) {
    // 附件归卷失败的明细已经由 reportAttachmentBatch 弹过一次框了，这里别再叠
    // 一条红字。但 stage 停在 review：用户要能直接再点一次"确认处理"把剩下的
    // 附件归卷，而不是被推到"处理完成"页以为全都好了。
    if (error && typeof error === 'object' && (error as { attachmentFilingFailed?: boolean }).attachmentFilingFailed) return
    ElMessage.error(error instanceof Error ? error.message : '执行失败，内容仍保留在收件箱')
  } finally {
    saving.value = false
  }
}

async function submitCapturedCase(payload: IpcJsonObject) {
  const result = await casyContext.inbox.confirmAction({ inboxItemId: capturedIds.value[0], action: 'create_case', intent: payload })
  if (result.ok) {
    // 案件已经建成了：附件归卷失败不能把抽屉留着——再点一次"保存"就是第二个
    // 同名案件。所以这里只报告明细，不往外抛。
    await fileCapturedAttachments(result.data as IpcJsonObject, '', { rethrow: false })
    confirmed.value = true
    actionResult.value = result.data as IpcJsonObject
    stage.value = 'done'
    window.dispatchEvent(new Event('casy:inbox-changed'))
  }
  return result
}

/**
 * 把其余收件项归到新建/选中的案件下。
 *
 * 原来是 `for` 里第一个失败就 `throw`：后面的附件**一个都不再尝试**，错误信息也
 * 不说清了是哪个文件、还剩几个没归档。现在逐个试完再汇总——但只要有一个失败，
 * 仍然要让调用方**停在 review 页**（`confirmRecommendation` 的用户要靠重试把剩下
 * 的附件归卷），所以失败时照旧抛，只是抛之前先把明细说清楚。
 *
 * `options.rethrow === false` 用于"主操作已经成功"的场合（向导里新建案件）：
 * 案件已经落库了，再抛会让向导保持打开，用户点第二次保存就多出一个同名案件。
 * 那种场合只报告，不抛。
 */
async function fileCapturedAttachments(result: IpcJsonObject, selectedCase = '', options: { rethrow?: boolean } = {}) {
  const caseId = (result?.case as IpcJsonObject | undefined)?.id || selectedCase
  if (typeof caseId !== 'string' || !caseId) return
  const succeeded: string[] = []
  const failed: Array<{ id: string; error: string }> = []
  for (const id of capturedIds.value.slice(1)) {
    const filed = await casyContext.inbox.confirmAction({ inboxItemId: id, action: 'file_to_case', targetCaseId: caseId, targetCategory: 'other' })
    if (filed.ok) succeeded.push(id)
    else failed.push({ id, error: filed.error || '归档失败' })
  }
  if (!failed.length) return
  reportAttachmentBatch(succeeded, failed)
  if (options.rethrow === false) return
  throw Object.assign(new Error(`${failed.length} 个附件归卷失败`), { attachmentFilingFailed: true })
}

/** 附件归档结果逐项报告：不弹一次"失败"就装作没事，也不假装全部成功。 */
function reportAttachmentBatch(succeeded: string[], failed: Array<{ id: string; error: string }>) {
  if (!failed.length) return
  const detail = failed.map((item) => `· ${itemLabel(capturedIds.value.indexOf(item.id))}：${item.error}`).join('\n')
  ElMessageBox.alert(
    `已归档 ${succeeded.length} 个附件，${failed.length} 个失败：\n${detail}\n\n失败的内容仍保留在收件箱，可稍后手动归卷。`,
    '附件归档结果',
    { confirmButtonText: '知道了', type: 'warning', customClass: 'batch-result-dialog' },
  )
}

function fileName(path: string) {
  return path.split(/[\\/]/).pop() || path
}

/**
 * 完成页里第 index 项是什么。顺序与 capture() 里收集 ID 的顺序一致：
 * 文字 → 已暂存捕获 → 文件。
 */
function itemLabel(index: number) {
  const rows: string[] = []
  if (text.value.trim()) rows.push('文字记录')
  for (const capture of activeCaptures.value) rows.push(capture.label)
  for (const path of filePaths.value) rows.push(fileName(path))
  return rows[index] || `第 ${index + 1} 项`
}

function actionLabel(value: string) {
  return actionOptions.find((item) => item.value === value)?.label || '建议动作'
}
</script>

<template>
  <el-dialog :model-value="modelValue && !caseWizardOpen" width="min(600px, calc(100vw - 24px))" append-to-body class="unified-capture-dialog"
    :show-close="false" :close-on-click-modal="false" :close-on-press-escape="!saving" :before-close="close">
    <template #header>
      <div class="capture-heading">
        <h2>{{ stage === 'compose' ? '快速捕获' : stage === 'review' ? '确认处理' : '已保存' }}</h2>
        <el-button :icon="Close" text circle aria-label="关闭捕获" title="关闭" :disabled="saving" @click="close" />
      </div>
    </template>
    <!--
      三个阶段（compose → review → done）之间用同一个淡入位移预设。
      原来三个阶段是裸 v-if 硬切：用户点完"存入收件箱"，整个对话框内容瞬间换掉，
      没有任何"刚才那一下成功了"的视觉承接。用 vslide（theme.css:660-663）而不是
      自造时长，reduced-motion 由 theme.css:690 的全局兜底接管。
      mode="out-in" 避免两个阶段在 180ms 里重叠。
    -->
    <Transition name="vslide" mode="out-in">
      <div v-if="stage === 'compose'" key="compose" class="capture-composer">
      <!-- V2 规格 §3.2：入口就是 文字 | 截图 | 粘贴 | 文件 四个页签。 -->
      <div class="entry-tabs" role="tablist" aria-label="捕获方式">
        <button
          v-for="tab in entryTabs"
          :key="tab.value"
          type="button"
          role="tab"
          class="entry-tab"
          :class="{ active: entry === tab.value }"
          :aria-selected="entry === tab.value"
          :disabled="saving"
          @click="entry = tab.value"
        >
          <el-icon><component :is="tab.icon" /></el-icon>{{ tab.label }}
        </button>
      </div>

      <div v-if="entry === 'text'" class="capture-surface" :class="{ dragging }" @dragenter.prevent="dragging = true" @dragover.prevent @dragleave.prevent="dragging = false" @drop="onDrop">
        <textarea v-model="text" aria-label="捕获内容" rows="5" :disabled="saving" placeholder="记录待办、想法或待整理的材料…" @keydown.meta.enter.prevent="capture" @keydown.ctrl.enter.prevent="capture" />
      </div>

      <div v-else-if="entry === 'screenshot'" class="capture-panel">
        <p class="capture-panel__hint">选择屏幕区域后直接暂存；保存前可以继续添加文字或文件，一起存入收件箱。</p>
        <div class="capture-panel__actions">
          <el-button :icon="Camera" type="primary" :loading="captureBusy === 'screenshot'" :disabled="!nativeFiles || saving" @click="captureScreen('region')">区域截图</el-button>
          <el-button :icon="Camera" :loading="captureBusy === 'screenshot'" :disabled="!nativeFiles || saving" @click="captureScreen('window')">窗口截图</el-button>
        </div>
        <p v-if="!nativeFiles" class="capture-panel__note">请在桌面应用中截图</p>
      </div>

      <div v-else-if="entry === 'paste'" class="capture-panel">
        <p class="capture-panel__hint">读取剪贴板内容；文字和图片同时存在时会询问保存哪一种。</p>
        <div class="capture-panel__actions">
          <el-button :icon="Copy" type="primary" :loading="captureBusy === 'clipboard'" :disabled="!nativeFiles || saving" @click="captureClipboard('auto')">读取剪贴板</el-button>
          <el-button :icon="Copy" :loading="captureBusy === 'clipboard'" :disabled="!nativeFiles || saving" @click="captureClipboard('text')">只要文字</el-button>
          <el-button :icon="Copy" :loading="captureBusy === 'clipboard'" :disabled="!nativeFiles || saving" @click="captureClipboard('image')">只要图片</el-button>
        </div>
        <p v-if="!nativeFiles" class="capture-panel__note">请在桌面应用中读取剪贴板</p>
      </div>

      <div v-else class="capture-surface" :class="{ dragging }" @dragenter.prevent="dragging = true" @dragover.prevent @dragleave.prevent="dragging = false" @drop="onDrop">
        <p class="capture-panel__hint">把文件拖到这里，或点击下方按钮选择。支持 PDF、图片、文书等任意类型。</p>
        <div class="attachment-toolbar">
          <el-button :icon="Paperclip" text :disabled="!nativeFiles || saving" :title="nativeFiles ? '添加附件' : '请在桌面应用中添加文件'" @click="chooseFiles">添加附件</el-button>
          <span v-if="filePaths.length">{{ filePaths.length }} 个附件</span>
        </div>
      </div>

      <!-- 已暂存的捕获：可移除的小缩略卡。移除只影响"这批要不要一起处理"，
           收件箱里那条记录不动（规格 §3.2）。 -->
      <div v-if="captures.length" class="capture-list">
        <div v-for="capture in captures" :key="capture.key" class="capture-chip" :class="{ removed: capture.removed }">
          <el-icon><Camera /></el-icon>
          <span :title="capture.label">{{ capture.label }}</span>
          <el-button
            v-if="!capture.removed"
            :icon="Close"
            text
            circle
            :aria-label="'从本次捕获中移除 ' + capture.label"
            :disabled="saving"
            @click="removeCapture(capture.key)"
          />
          <span v-else class="capture-chip__removed">已移出本次</span>
        </div>
      </div>

      <div v-if="filePaths.length" class="file-list">
        <div v-for="path in filePaths" :key="path" class="file-chip">
          <el-icon><Paperclip /></el-icon><span :title="fileName(path)">{{ fileName(path) }}</span>
          <el-button :icon="Close" text circle :aria-label="'移除 ' + fileName(path)" :disabled="saving" @click="removeFile(path)" />
        </div>
      </div>
      <div class="capture-fields">
        <label><span>处理方式</span><el-select v-model="action" aria-label="处理方式" :disabled="saving">
          <el-option v-for="option in actionOptions" :key="option.value" :value="option.value" :label="option.label"><el-icon><component :is="option.icon" /></el-icon> {{ option.label }}</el-option>
        </el-select></label>
        <label v-if="['create_task', 'create_event', 'save_knowledge'].includes(action)"><span>关联案件</span>
          <el-select v-model="targetCaseId" aria-label="关联案件" filterable remote :remote-method="loadCases" :loading="caseLoading" clearable placeholder="未关联" :disabled="saving">
            <el-option v-for="c in caseList" :key="c.id" :value="c.id" :label="c.caseName" />
          </el-select>
        </label>
      </div>
    </div>
      <div v-else-if="stage === 'review'" key="review" class="review-stage">
      <div class="saved-status"><el-icon><Check /></el-icon>原始内容已存入收件箱</div>
      <div v-if="judgeInfo" class="judge-summary">
        <el-tag size="small" :type="judgeInfo.strength === 'strong' ? 'success' : judgeInfo.strength === 'candidate' ? 'warning' : 'info'">{{ strengthLabel(judgeInfo.strength) }}</el-tag>
        <span class="judge-meta">置信度 {{ Math.round(judgeInfo.confidence * 100) }}% · {{ judgeInfo.aiAnalyzed ? 'AI 分析' : judgeInfo.aiAvailable ? '规则判断' : 'AI 未开启 · 规则判断' }}</span>
        <span v-if="judgeInfo.strength !== 'strong'" class="judge-hint">建议不确定，可改选其他处理方式，或手动指定</span>
      </div>
      <el-radio-group v-model="selectedRecommendationIndex" class="recommendations-list" aria-label="处理建议">
        <div v-for="(recommendation, index) in recommendations" :key="index" class="recommendation-row">
          <el-radio :value="index" :disabled="saving">{{ actionLabel(recommendation.action) }}</el-radio>
          <el-button text size="small" :disabled="saving" @click="rejectRecommendation(recommendation)">不采用</el-button>
        </div>
        <el-radio :value="recommendations.length" :disabled="saving">以上都不对，手动选择</el-radio>
      </el-radio-group>
      <div v-if="noneSelected" class="manual-action">
        <span>处理方式</span>
        <el-select v-model="manualAction" placeholder="请选择处理方式" :disabled="saving">
          <el-option v-for="item in manualActionOptions" :key="item.value" :value="item.value" :label="item.label" />
        </el-select>
      </div>
      <p v-if="selectedRecommendation?.reason" class="recommendation-reason">{{ selectedRecommendation.reason }}</p>
      <HolidayImportReview v-if="effectiveAction === 'update_holidays'" :content="text" :disabled="saving" @change="holidayDraft = $event" @busy="holidayBusy = $event" />
      <el-form label-position="top" class="review-form">
        <el-form-item v-if="['create_task', 'create_event', 'create_case', 'save_knowledge', 'create_project'].includes(effectiveAction)" label="标题">
          <el-input v-model="reviewTitle" aria-label="标题" :disabled="saving" />
        </el-form-item>
        <div v-if="['create_task', 'create_event'].includes(effectiveAction)" class="review-time">
          <el-form-item :label="effectiveAction === 'create_event' ? '日程日期' : '截止日期'"><el-date-picker v-model="reviewDate" aria-label="日期" type="date" value-format="YYYY-MM-DD" placeholder="未设置" :disabled="saving" /></el-form-item>
          <el-form-item label="时间"><el-time-picker v-model="reviewTime" aria-label="时间" format="HH:mm" value-format="HH:mm" clearable placeholder="未设置" :disabled="saving" /></el-form-item>
        </div>
        <el-form-item v-if="!['update_holidays', 'create_case'].includes(effectiveAction)" label="关联案件">
          <el-select v-model="targetCaseId" filterable remote :remote-method="loadCases" :loading="caseLoading" clearable placeholder="未关联案件" :disabled="saving" @change="onCaseChange">
            <el-option v-for="c in caseList" :key="c.id" :value="c.id" :label="c.caseNo ? c.caseName + ' · ' + c.caseNo : c.caseName" />
          </el-select>
        </el-form-item>
      </el-form>
      </div>
      <div v-else key="done" class="done-stage">
      <el-icon :size="32"><Check /></el-icon>
      <h3>{{ confirmed ? '处理完成' : suggestionFailed ? '已存入 Inbox，建议生成失败' : '已存入收件箱' }}</h3>
      <p v-if="suggestionFailed" class="done-stage__warn">内容已经安全存进收件箱，只是没能生成处理建议。可以直接关闭，稍后在收件箱里手动整理或重试。</p>
      <!-- 一次性提交多项时逐条报告：原来只有一个总数，用户不知道哪条进去了 -->
      <ul v-if="capturedIds.length" class="done-stage__items">
        <li v-for="(id, index) in capturedIds" :key="id">
          <el-icon><Check /></el-icon>
          <span>{{ itemLabel(index) }}</span>
        </li>
      </ul>
      <p v-if="confirmed && capturedIds.length > 1 && !targetCaseId && !actionResult?.case">{{ capturedIds.length - 1 }} 个附件待整理</p>
      <el-button v-if="confirmed && ['create_task','create_event','create_case','save_knowledge','create_project'].includes(effectiveAction)" type="primary" @click="openCreated">查看{{ actionLabel(effectiveAction) }}</el-button>
      <template v-if="confirmed && actionResult?.action === 'holidays_updated'">
        <p>已写入日历：放假 {{ actionResult.holidaysCount }} 天，补班 {{ actionResult.workdaysCount }} 天。<span v-if="actionResult.changedDates === 0">这些日期与现有日历一致，无新增变动。</span><span v-else-if="actionResult.changedDates != null">实际更新 {{ actionResult.changedDates }} 个日期。</span></p>
        <el-button type="primary" @click="close(); router.push({ path: '/calendar', query: { view: 'year', date: `${actionResult.year}-01-01` } })">查看导入后的日历</el-button>
      </template>
      <el-button text @click="openInbox">查看收件箱</el-button>
      </div>
      </Transition>
    <template #footer>
      <div class="capture-footer">
        <el-button :disabled="saving" @click="close">{{ stage === 'compose' ? '取消' : stage === 'review' ? '稍后处理' : '关闭' }}</el-button>
        <el-button v-if="stage === 'compose'" type="primary" :disabled="!canSubmit" :loading="saving" @click="capture">{{ action === 'auto' ? '存入收件箱' : '继续' }}</el-button>
        <el-button v-else-if="stage === 'review'" type="primary" :disabled="!effectiveAction || holidayBusy || (effectiveAction === 'update_holidays' && !holidayDraft)" :loading="saving" @click="confirmRecommendation">{{ effectiveAction === 'create_case' ? '完善案件信息' : '确认处理' }}</el-button>
      </div>
    </template>
  </el-dialog>
  <CaseWizard v-if="caseWizardOpen" v-model="caseWizardOpen" title="新建案件" :initial-case="caseInitial" :submit="submitCapturedCase" />
</template>

<style scoped>
.capture-heading { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
.capture-heading h2 { font-size: var(--text-2xl); line-height: 1.4; color: var(--c-text-heading); margin: 0; }
/* 四入口页签：跟下面的内容区在视觉上是一体的，不另起一个卡片。 */
.entry-tabs { display: flex; gap: 4px; padding: 3px; border-radius: 8px; background: var(--c-bg-subtle); }
.entry-tab { display: inline-flex; align-items: center; gap: 5px; flex: 1; justify-content: center; padding: 7px 10px; border: 0; border-radius: 6px; background: transparent; color: var(--c-text-secondary); font: inherit; font-size: 13px; cursor: pointer; transition: background var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out); }
.entry-tab:hover:not(:disabled) { color: var(--c-text); }
.entry-tab.active { background: var(--c-bg-card); color: var(--c-primary); box-shadow: 0 1px 3px rgb(0 0 0 / 8%); }
.entry-tab:active:not(:disabled) { transform: scale(0.98); }
.entry-tab:disabled { opacity: .5; cursor: not-allowed; }
.capture-surface { border: 1px solid var(--c-border-strong); border-radius: 8px; background: var(--c-bg-card); transition: border-color var(--motion-fast) var(--ease-out), box-shadow var(--motion-fast) var(--ease-out); }
.capture-surface:focus-within, .capture-surface.dragging { border-color: var(--c-primary); box-shadow: 0 0 0 2px var(--c-primary-light); }
.capture-surface textarea { display: block; width: 100%; min-height: 160px; max-height: 320px; resize: vertical; border: 0; outline: 0; background: transparent; color: var(--c-text); padding: 16px; font: inherit; font-size: 14px; line-height: 1.7; }
.capture-surface textarea::placeholder { color: var(--c-text-secondary); }
.attachment-toolbar { display: flex; justify-content: space-between; align-items: center; gap: 8px; padding: 4px 8px; border-top: 1px solid var(--c-border-light); }
.attachment-toolbar > span { font-size: 12px; color: var(--c-text-secondary); }
.file-list { padding: 0 12px 10px; display: flex; flex-direction: column; gap: 4px; }
.file-chip { display: flex; align-items: center; gap: 8px; padding: 2px 8px; border-radius: 4px; background: var(--c-bg-subtle); color: var(--c-text-regular); font-size: 12px; }
.file-chip > span { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
/* 截图/粘贴页签的面板 */
.capture-panel { padding: 16px; border: 1px solid var(--c-border-strong); border-radius: 8px; background: var(--c-bg-card); }
.capture-panel__hint { margin: 0 0 14px; font-size: 12px; line-height: 1.7; color: var(--c-text-secondary); }
.capture-panel__actions { display: flex; flex-wrap: wrap; gap: 8px; }
.capture-panel__note { margin: 12px 0 0; font-size: 12px; color: var(--c-warning); }
/* 已暂存捕获：可移除的小卡 */
.capture-list { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 12px; }
.capture-chip { display: inline-flex; align-items: center; gap: 6px; padding: 4px 8px; border: 1px solid var(--c-primary); border-radius: 6px; background: var(--c-primary-light); color: var(--c-text); font-size: 12px; transition: border-color var(--motion-fast) var(--ease-out), background var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out), opacity var(--motion-fast) var(--ease-out); }
.capture-chip.removed { border-color: var(--c-border); background: var(--c-bg-subtle); color: var(--c-text-secondary); text-decoration: line-through; }
.capture-chip__removed { font-size: 11px; }
.done-stage__warn { max-width: 42ch; margin: 0 auto; font-size: 12px; line-height: 1.7; color: var(--c-warning); }
.done-stage__items { margin: 12px 0 0; padding: 0; list-style: none; display: flex; flex-direction: column; gap: 4px; font-size: 12px; color: var(--c-text-regular); }
.done-stage__items li { display: flex; align-items: center; gap: 6px; justify-content: center; }
.done-stage__items .el-icon { color: var(--c-success); }
.capture-fields, .review-time { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; margin-top: 20px; }
.capture-fields label { display: flex; flex-direction: column; gap: 6px; min-width: 0; }
.capture-fields label > span { font-size: 12px; color: var(--c-text-secondary); }
.saved-status { display: flex; align-items: center; gap: 8px; color: var(--c-success); font-size: 13px; padding: 0 0 16px; border-bottom: 1px solid var(--c-border); }
.judge-summary { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; padding: 10px 0 0; }
.judge-meta { font-size: 12px; color: var(--c-text-secondary); }
.judge-hint { font-size: 12px; color: var(--c-warning); }
.manual-action { display: flex; align-items: center; gap: 8px; margin-top: 12px; }
.manual-action > span { font-size: 12px; color: var(--c-text-secondary); }
.manual-action .el-select { width: 200px; }
.recommendations-list { margin-top: 12px; }
.recommendation-row { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.recommendation-row .el-radio { flex: 1; min-width: 0; margin-right: 0; }
.recommendation-reason { color: var(--c-text-secondary); font-size: 12px; line-height: 1.6; margin: 0 0 16px; }
.review-time { margin: 0; }
.review-form :deep(.el-date-editor), .review-form :deep(.el-select) { width: 100%; }
.done-stage { padding: 24px 0; text-align: center; color: var(--c-success); }
.done-stage h3 { font-size: 16px; color: var(--c-text); margin: 12px 0; }
.capture-footer { display: flex; justify-content: flex-end; gap: 8px; padding-top: 12px; border-top: 1px solid var(--c-border); }

</style>
<style>
.unified-capture-dialog { max-height: calc(100dvh - min(15vh, 48px) - 16px); margin-top: min(15vh, 48px); display: flex; flex-direction: column; }
.unified-capture-dialog > .el-dialog__body { min-height: 0; overflow-y: auto; }
.unified-capture-dialog > .el-dialog__header, .unified-capture-dialog > .el-dialog__footer { flex-shrink: 0; }
</style>
