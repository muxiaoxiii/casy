<script setup>
import UiDataState from '../../../shared/ui/UiDataState.vue'
import EmptyState from '../../../shared/components/EmptyState.vue'
import HolidayImportReview from '../../../shared/components/HolidayImportReview.vue'
import { useRouter } from 'vue-router'
import { ref, computed, watch, onMounted, onUnmounted } from 'vue'
import { safeListen } from '../../../core/tauriEvents'
import { casyContext } from '../../../core/plugin/context'
import { AI_PROMPTS } from '../../../core/prompts'
import { todayLocalISO } from '../../../shared/utils/date'
import { useVoiceNote } from '../composables/useVoiceNote'
import { useCapture } from '../composables/useCapture'
import { isTauriRuntime } from '../../../core/mockData'
import { newOperationId } from '../../../core/services/capture'
import { ElMessage, ElMessageBox } from 'element-plus'
import { confirmAction } from '../../../shared/composables/useConfirmAction'
import CaseWizard from '../../cases/components/CaseWizard.vue'
import IntakeProposalPanel from '../components/IntakeProposalPanel.vue'
import InboxAssetPreview from '../components/InboxAssetPreview.vue'
import InboxExportDialog from '../components/InboxExportDialog.vue'
import CaptureAnnotationOverlay from '../../../shared/components/CaptureAnnotationOverlay.vue'
import {
  Folder,
  Finished,
  Calendar,
  Collection,
  Briefcase,
  Bell,
  Download,
  Plus,
  Close,
  Message,
  Phone,
  Picture,
  ArrowRight,
  CaretRight,
  UserFilled,
  Timer,
  MagicStick,
  Delete,
  Search,
  Filter,
  Check,
  Microphone,
  ChatDotRound,
  Paperclip,
  Clock,
  Warning,
  Refresh,
  QuestionFilled,
  Camera,
  Copy,
  Upload,
  Share,
} from '../../../shared/icons'

const {isRecording,isSaving:voiceSaving,recordingTime,startRecording,stopRecording,formatTime}=useVoiceNote()
const {captureClipboard}=useCapture()
async function captureText(){if(await captureClipboard())await loadItems()}
async function toggleRecording(){if(isRecording.value)stopRecording();else try{await startRecording()}catch(error){ElMessage.error(`无法录音：${error}`)}}
watch(voiceSaving,(saving,wasSaving)=>{if(wasSaving && !saving)void loadItems()})

const router = useRouter()
const holidayDraft = ref(null)
const holidayBusy = ref(false)
const receipt = ref(null)
const holidayCandidate = computed(() => /节假日|放假|调休|"holidays"/.test(selectedItem.value?.contentText || ''))
let receiptRequest = 0
async function confirmHolidays() {
  if (!holidayDraft.value || holidayBusy.value || processing.value || !selectedItem.value) return
  processing.value = true
  try {
    const result = await casyContext.inbox.confirmAction({ inboxItemId: selectedItem.value.id, action: 'update_holidays', intent: { ...holidayDraft.value } })
    if (!result.ok) throw new Error(result.error || '节假日写入失败')
    ElMessage.success(`已写入日历：放假 ${result.data.holidaysCount} 天，补班 ${result.data.workdaysCount} 天`)
    await loadItems()
    router.push({ path: '/calendar', query: { view: 'year', date: `${result.data.year}-01-01` } })
  } catch (error) { ElMessage.error(String(error)) }
  finally { processing.value = false }
}
const items = ref([])
const loading = ref(false)
const processing = ref(false)
const structuring = ref(false)
const selectedItemId = ref('')
const sourceFilter = ref('all')
// I3：搜索 / 排序 / 分页 / 多选批量
const inboxQuery = ref('')
const inboxSort = ref('newest') // newest | oldest
const checkedIds = ref([])
const batchBusy = ref(false)
const showCaseWizard = ref(false)
const casePrefill = ref(null)
const quickCaptureInputText = ref('')
const casesList = ref([])
const loadError = ref('')
const countError = ref('')
const caseError = ref('')
const statusFilter = ref('pending')
const clarifyTitle = ref('')
const clarifyWaitingFor = ref('')
const clarifyFollowUp = ref('')
const nativeFiles = isTauriRuntime()
// V2：捕获中状态 / 全库来源计数 / 拖放高亮
const captureBusy = ref('')
const facets = ref({})
const dragActive = ref(false)
const dragDepth = ref(0)
// V2 §5.3：多目标非终结「另存」。与下面的 GTD 澄清表单是两件事——
// 澄清表单走 confirm_inbox_action（终态、一条收件项一张收据）；
// 另存走 inbox_exports（非终态、可同时有多个目标，且不动 status）。
const showExportDialog = ref(false)

// V2 §7：应用内标注 / 暂存架。
// 标注做成覆盖层而不是新路由：用户一边看图一边画箭头，跳页面等于让他重新找那张图。
// 暂存只把资产摆进 capture_shelf_items，窗口由后端开（label 固定 capture-shelf，全局一扇）——
// 这里不自己拼 label，多开一扇只会让用户面对两份不同的"待处理"。
const annotatingAssetId = ref('')
const annotatingMediaType = ref('image/png')

// GTD 澄清状态
const clarifyAction = ref('action') // 'action' | 'delegate' | 'wait' | 'someday'
const clarifyContext = ref('office')
const clarifyMatter = ref('')
const clarifyCaseId = ref('')
const clarifyDoWhen = ref('today')
const clarifyDeadline = ref('')
const clarifyNotes = ref('')
const clarifyEstMinutes = ref(null)

const pendingItems = computed(() => items.value.filter((i) => i.status === 'pending'))
const filedItems = computed(() => items.value.filter((i) => i.status === 'filed'))
// 待处理总数走后端聚合：列表分页/截断时徽标仍然真实
const pendingCount = ref(0)
const filedCount = ref(0)

/**
 * 收件来源域（与 Rust 侧 add_inbox_item 的归一化 + db/schema.rs 的 CHECK 约束一致）：
 *   note / paste / file / email / sms / imap
 * 曾经这里有一个"微信"筛选项，但 source_type 的 CHECK 约束里根本没有 wechat——
 *  Rust 会把任何无法识别的来源归一成 note，所以那个筛选项在生产环境恒为 0，
 *  只有在浏览器 mock 数据（mockData.ts 里写死了 wechat）里才看起来是好的。
 *  现在筛选项从真实域生成，并额外给一个"其他"桶兜底，
 *  任何未来新增的 source_type 都能被筛到，不会再静默变成筛不动的孤儿。
 *
 * V2：**计数全部来自后端 `count_inbox_facets`（全库）**，不再用已加载数组长度。
 * 原来"待处理 347"的徽标是真的（走后端聚合），但来源筛选旁边的数字是
 * "当前加载的那一页里有几条"——用户会把 12 当成全库只有 12 条速记。
 */
const SOURCE_LABELS = {
  email: '邮件',
  imap: '邮件抓取',
  sms: '短信',
  note: '速记',
  paste: '粘贴',
  file: '文件',
}
const SOURCE_ICONS = {
  email: Message,
  imap: Message,
  sms: ChatDotRound,
  note: Phone,
  paste: Collection,
  file: Paperclip,
}
/** V2 新增的捕获类筛选。值同时是后端 `captureKind` 参数的取值。 */
const CAPTURE_FILTERS = [
  { value: 'screenshot', label: '截图', facet: 'screenshot', icon: Camera },
  { value: 'image', label: '图片', facet: 'image', icon: Picture },
  { value: 'clipboard_image', label: '剪贴板图', facet: 'clipboardImage', icon: Copy },
  { value: 'imported_file', label: '导入文件', facet: 'importedFile', icon: Upload },
]

const sourceFilters = computed(() => {
  const counts = facets.value || {}
  const rows = [
    { value: 'all', label: '全部', count: counts.all ?? items.value.length, icon: Collection },
  ]
  for (const value of Object.keys(SOURCE_LABELS)) {
    rows.push({ value, label: SOURCE_LABELS[value], count: counts[value] ?? 0, icon: SOURCE_ICONS[value] })
  }
  for (const filter of CAPTURE_FILTERS) {
    rows.push({
      value: filter.value,
      label: filter.label,
      count: counts[filter.facet] ?? 0,
      icon: filter.icon,
    })
  }
  // 兜底桶：后端将来加了新来源时，界面不许出现"筛不到也说不清为什么"的孤儿项。
  if ((counts.other ?? 0) > 0) {
    rows.push({ value: 'other', label: '其他', count: counts.other, icon: Warning })
  }
  // 待定归属靠正文里的案号正则判断，无法下推 SQL；这里明说它只统计已加载项。
  if (unassignedItems.value.length > 0) {
    rows.push({ value: 'unassigned', label: '待定归属', count: unassignedItems.value.length, icon: QuestionFilled })
  }
  return rows
})

/** 把当前筛选翻译成后端的 captureKind 参数。返回 null 表示不加这一条件。 */
function serverCaptureKind() {
  const value = sourceFilter.value
  if (!value || value === 'all' || value === 'unassigned' || value === 'other') return null
  return value
}

/** 客户端兜底筛选：只有无法下推 SQL 的两种（待定归属、未知来源桶）。 */
function applyClientFallback(list) {
  if (sourceFilter.value === 'unassigned') return unassignedItems.value
  if (sourceFilter.value === 'other') {
    const known = Object.keys(SOURCE_LABELS)
    return list.filter((item) => !known.includes(item.sourceType || 'note') && !item.captureKind)
  }
  return list
}

const filteredPendingItems = computed(() => {
  // 服务端已经按 status / captureKind / query / sort 过滤并排好序，
  // 这里只补两个无法下推的条件，并按原样保留后端次序（不再二次排序）。
  const base = statusFilter.value === 'pending' ? pendingItems.value : filedItems.value
  const list = applyClientFallback(base)
  return list
})

/**
 * 待定归属（I5，单用户语义）：内容里能看出案号、但既没有匹配到案件也没人工指定。
 * 不是"认领池"——没有多主体认领，只有"归属待定，等用户指定"。
 */
const CASE_NO_PATTERN = /[（(]\s*(?:20|19)\d{2}\s*[）)][^\s，。；,;]{2,40}?号/
function detectedCaseNo(item) {
  if (item?.linkedCaseId || item?.aiSuggestedCaseId) return ''
  const text = [item?.title, item?.contentText].filter(Boolean).join(' ')
  const match = text.match(CASE_NO_PATTERN)
  return match ? match[0] : ''
}
const unassignedItems = computed(() =>
  pendingItems.value.filter((item) => detectedCaseNo(item)),
)

/** 列表就是当前这一页（服务端已按 limit 截断），不再前端 slice。 */
const visibleItems = computed(() => filteredPendingItems.value)
const hasMore = computed(() => filteredPendingItems.value.length >= PAGE_SIZE)
const allVisibleChecked = computed(() => visibleItems.value.length > 0 && visibleItems.value.every((item) => checkedIds.value.includes(item.id)))

const selectedItem = computed(() => {
  const list = filteredPendingItems.value
  return list.find((item) => item.id === selectedItemId.value) || list[0] || null
})

watch(() => [selectedItem.value?.id, selectedItem.value?.status], async ([id, status]) => {
  const request = ++receiptRequest
  receipt.value = null; holidayDraft.value = null
  if (!id || status !== 'filed') return
  const result = await casyContext.inbox.actionResult(id)
  if (request === receiptRequest && result.ok) receipt.value = result.data
})



function selectSource(val) {
  sourceFilter.value = val
}

function selectItem(item) {
  selectedItemId.value = item.id
  resetClarification(item)
}
function resetClarification(item) {
  if (!item) return
  clarifyTitle.value = item.title || ''
  clarifyAction.value = 'action'
  clarifyContext.value = 'office'
  clarifyDoWhen.value = 'today'
  clarifyDeadline.value = ''
  clarifyWaitingFor.value = ''
  clarifyFollowUp.value = ''
  clarifyEstMinutes.value = null
  clarifyNotes.value = item.contentText || ''
  clarifyCaseId.value = item.linkedCaseId || item.aiSuggestedCaseId || item.caseId || ''
  const matched = casesList.value.find((c) => c.id === clarifyCaseId.value)
  clarifyMatter.value = matched?.displayName || matched?.caseName || item.caseName || ''
}
watch(() => selectedItem.value?.id, () => resetClarification(selectedItem.value))
/** 来源标签：认不出来时原样显示后端给的值，不冒充"收件项"把信息抹掉 */
function sourceLabel(type) { return SOURCE_LABELS[type] || type || '未知来源' }
function capturedAt(item) { return item.createdAt ? String(item.createdAt).replace('T', ' ').slice(0, 16) : '' }
/**
 * 捕获种类标签。`source_type` 都是 'file'，真正区分"这是截图/剪贴板图/导入文件"的
 * 是 capture_kind——列表里必须显示出来，否则用户看到三条一模一样的"文件"。
 */
const CAPTURE_KIND_LABELS = {
  screenshot: '截图',
  clipboard_image: '剪贴板图',
  imported_file: '导入文件',
}
function captureKindLabel(kind) {
  return CAPTURE_KIND_LABELS[kind] || kind || ''
}

function onClarifyCaseChange(caseId) {
  clarifyCaseId.value = caseId
  const matched = casesList.value.find((c) => c.id === caseId)
  clarifyMatter.value = matched?.displayName || matched?.caseName || ''
}

/** 已处理项的"去了哪里"：归卷去向 + 处理时间 */
const filedDestination = computed(() => {
  const item = selectedItem.value
  if (!item || item.status === 'pending') return null
  const processedAt = item.processedAt ? String(item.processedAt).replace('T', ' ').slice(0, 16) : ''
  if (item.filedTo) {
    const matched = casesList.value.find((c) => c.id === item.filedTo)
    return { kind: 'case', caseId: item.filedTo, label: matched?.displayName || matched?.caseName || '查看案件', category: item.filedAs || '', processedAt }
  }
  if (item.knowledgeMark) return { kind: 'knowledge', label: '已沉淀知识库', processedAt }
  return null
})
const categoryLabel = (value) => ({ summons: '传票通知书', evidence: '证据材料', submitted: '提交文件', received: '接收文件', internal: '内部文件', correspondence: '往来函件', other: '其他' }[value] || value)

// ============================================================
// 数据加载
// ============================================================
/** 每页条数。与后端 list_inbox_items 的 clamp(1,500) 对齐，取 100 兼顾首屏与单次 IPC 体积。 */
const PAGE_SIZE = 100

safeListen('inbox:new_item', () => { void loadItems() })
// V2：捕获完成只带 ID 刷新（规格 §5.2"数据库/资产是唯一真相，监听者不另建第二条记录"）
safeListen('capture:completed', () => { void loadItems() })
// 指针被拖出窗口：DOM dragleave 不保证到达，靠 Tauri 的 drag-leave 事件清高亮。
window.addEventListener('casy:drag-cancelled', onDragCancelled)
onUnmounted(() => window.removeEventListener('casy:drag-cancelled', onDragCancelled))
onMounted(async () => {
  window.addEventListener('casy:inbox-changed', loadItems)
  await loadItems()
  await loadCases()
  if (filteredPendingItems.value[0]) {
    selectItem(filteredPendingItems.value[0])
  }
})
onUnmounted(() => window.removeEventListener('casy:inbox-changed', loadItems))

// 搜索/排序/筛选/状态任一变都重新问后端——不再本地截断后冒充全库结果。
watch([inboxQuery, inboxSort, sourceFilter, statusFilter], () => { void loadItems() })

async function loadItems() {
  // 同一时间只允许一次加载：连续点击刷新/多来源事件会让两次请求交叉返回，
  // 后到的旧响应覆盖新响应，列表就停留在过去某一刻。
  if (loading.value) return
  loading.value = true
  loadError.value = ''
  const result = await casyContext.inbox.list({
    status: statusFilter.value,
    limit: PAGE_SIZE,
    cursor: null,
    captureKind: serverCaptureKind(),
    query: inboxQuery.value.trim() || null,
    sort: inboxSort.value === 'oldest' ? 'oldest' : 'newest',
  })
  if (result.ok && Array.isArray(result.data)) {
    items.value = result.data
  } else {
    loadError.value = result.error || '收件箱加载失败'
  }
  // 两个状态都走后端聚合计数。列表本身被后端 LIMIT 100 截断，
  // 用已加载数组长度当徽标会在超过 100 项时少报——那是谎。
  // 来源筛选旁边的数字同样走全库 facets，口径与列表 WHERE 一致。
  const [pending, filed, facetResult] = await Promise.all([
    casyContext.inbox.count('pending'),
    casyContext.inbox.count('filed'),
    casyContext.inbox.facets(inboxQuery.value.trim() || undefined),
  ])
  if (pending.ok && typeof pending.data === 'number') { pendingCount.value = pending.data; countError.value = '' }
  else countError.value = pending.error || '待处理数量读取失败'
  if (filed.ok && typeof filed.data === 'number') filedCount.value = filed.data
  if (facetResult.ok && facetResult.data) facets.value = facetResult.data
  loading.value = false
}

async function loadCases() {
  // 分页取全量（审查 N10）：原来 list({}) 只用后端默认一页，案件下拉被截断在 50 条
  const result = await casyContext.cases.listAll()
  if (result.ok) {
    casesList.value = result.data || []
    caseError.value = ''
  } else {
    // 失败反馈：否则澄清面板的案件下拉静默空白，用户无法归卷
    caseError.value = result.error || '案件加载失败'
  }
}

// ============================================================
// GTD 澄清处理 (Turn to Action)
// ============================================================
async function fileCurrentItem(action) {
  const item=selectedItem.value
  if(!item || processing.value)return
  if(action==='file_to_case' && !clarifyCaseId.value)return ElMessage.warning('请先选择归属案件')
  // 归属告警前置（借鉴 OA"未设置合同目录将存根目录，是否确认上传"）：
  // 内容里识别不出材料类型时会归入「其他」，先问一句，别静默兜底。
  const category = String(item.aiCategory || '').trim()
  if(action==='file_to_case' && !category){
    // 原来是 catch{return}：确认框没能打开时"归卷"按钮看着死了，
    // 而这一步是在替用户决定材料归到哪个目录。
    if(!await confirmAction('未能从内容中识别这份材料的类型，将归入案件卷宗的「其他」目录。是否继续？','归属确认',{type:'warning',confirmButtonText:'继续归入其他',cancelButtonText:'取消',confirmButtonClass:'el-button--warning',failureHint:'归属确认未能打开，请重试'}))return
  }
  processing.value=true
  try {
    const result=await casyContext.inbox.confirmAction({inboxItemId:item.id,action,targetCaseId:clarifyCaseId.value || null,targetCategory:category||'other',intent:{title:clarifyTitle.value || item.title,content:clarifyNotes.value || item.contentText || ''}})
    if(!result.ok)throw new Error(result.error || '处理失败')
    ElMessage.success(action==='file_to_case'?'已归卷至案件':'已保存到知识库')
    await loadItems()
  } catch(error){ElMessage.error(String(error))}finally{processing.value=false}
}

async function processCurrentItem(actionType = clarifyAction.value) {
  const item = selectedItem.value
  if (!item || processing.value) return
  if (!clarifyTitle.value.trim()) return ElMessage.warning('请填写任务标题')

  processing.value = true

  const taskIntent = {
    taskName: clarifyTitle.value.trim(),
    description: clarifyNotes.value || item.contentText || '',
    taskType: actionType === 'delegate' || actionType === 'wait' ? 'waiting' : 'action',
    startBucket: actionType === 'someday' ? 'someday' : clarifyDoWhen.value,
    dueDate: clarifyDeadline.value || null,
    startDate: clarifyDoWhen.value === 'today' ? todayLocalISO() : null,
    waitingFor: ['delegate', 'wait'].includes(actionType) ? clarifyWaitingFor.value.trim() || null : null,
    followUpDate: ['delegate', 'wait'].includes(actionType) ? clarifyFollowUp.value || null : null,
    context: clarifyContext.value || null,
    estimatedMinutes: clarifyEstMinutes.value || null,
  }

  const confirmResult = await casyContext.inbox.confirmAction({
    inboxItemId: item.id,
    action: 'create_task',
    targetCaseId: clarifyCaseId.value || null,
    intent: taskIntent,
  })
  if (!confirmResult.ok) {
    processing.value = false
    ElMessage.error(confirmResult.error || '操作失败，收件项未被归档')
    return
  }

  const successMessages = {
    action: '已创建任务',
    delegate: '已建立委派跟踪任务',
    wait: '已记入外部等待列表',
    someday: '已归入将来也许清单',
  }
  ElMessage.success(successMessages[actionType] || '处理完成')

  processing.value = false
  await loadItems()
  if (filteredPendingItems.value[0]) selectItem(filteredPendingItems.value[0])
}

// AI 结构化解析
async function structureWithAI() {
  const item = selectedItem.value
  // 没有正文时按钮看着能按却什么都不发生——说清楚，别静默返回。
  if (!item) return ElMessage.warning('请先选择一条收件项')
  if (!item.contentText?.trim()) return ElMessage.warning('这条收件项没有可解析的正文（可能是纯附件）')
  if (structuring.value) return
  structuring.value = true
  let result
  try {
    result = await casyContext.ai.askAi(
      `${AI_PROMPTS.INBOX_STRUCTURING}\n\n[待解析文本]: ${item.contentText}`
    )
  } catch (e) {
    // askAi 自己走 tauriCallSafe、不抛；会抛的是 casyContext.ai 解析失败
    // （插件 Proxy 返回 undefined → TypeError）。修前这里只有 finally：
    // structuring 确实清掉了，但异常直接变成 unhandled rejection——
    // 用户看到的是"点了 AI 结构化解析，什么都没发生，也没有任何提示"。
    ElMessage.error(e instanceof Error && e.message ? e.message : 'AI 解析失败')
    return
  } finally {
    structuring.value = false
  }
  if (result.ok && result.text) {
    try {
      // 尝试匹配 JSON
      const jsonStr = result.text.match(/\{[\s\S]*\}/)?.[0] || result.text
      const data = JSON.parse(jsonStr)
      
      if (data.events && data.events.length > 0) {
        clarifyAction.value = 'action'
        clarifyDeadline.value = data.events[0].time || ''
        clarifyNotes.value = `[AI 提取事件]: ${data.events[0].name} @ ${data.events[0].location || '未知地点'}\n` + clarifyNotes.value
      }
      
      if (data.tasks && data.tasks.length > 0) {
        clarifyAction.value = 'action'
        clarifyNotes.value = `[AI 提取任务]:\n${data.tasks.map(t => '- ' + t).join('\n')}\n` + clarifyNotes.value
      }
      
      if (data.notes) {
        clarifyNotes.value += `\n[AI 提取关键信息]: ${data.notes}`
      }
      
      ElMessage.success('AI 结构化解析完成')
    } catch (e) {
      clarifyNotes.value = `[AI 辅助分析]:\n${result.text}\n\n` + clarifyNotes.value
      ElMessage.success('已应用 AI 辅助分析')
    }
  } else {
    ElMessage.error(result.error || 'AI 解析失败')
  }
}

// 快速捕获
async function submitQuickCapture() {
  const text = quickCaptureInputText.value.trim()
  if (!text || processing.value) return
  processing.value = true
  const result = await casyContext.inbox.add('note', text)
  processing.value = false
  if (result.ok) {
    ElMessage.success('已快速捕获到收件箱')
    quickCaptureInputText.value = ''
    await loadItems()
    statusFilter.value = 'pending'
    sourceFilter.value = 'all'
    selectedItemId.value = result.data || ''
  } else {
    ElMessage.error(result.error || '捕获失败')
  }
}

// ============================================================
// V2 捕获入口：截图 / 剪贴板图片 / 文件导入
// ============================================================
/**
 * 区域截图 → Inbox。
 *
 * 三条纪律（规格 §5.1 / §5.2）：
 *  · 每次用户动作生成**新的** operationId，后端据此幂等。超时/断网后重试同一个 ID
 *    不会多出一条收件项；换个 ID 才是用户明确要再存一份。
 *  · `status:'cancelled'` 是用户按了 Esc，**不是错误**，不弹错误框。
 *  · 没有后台剪贴板监听、没有轮询系统截图目录——只有点了这个按钮才捕获。
 */
async function startScreenshot(mode = 'region') {
  if (!nativeFiles || captureBusy.value) return
  captureBusy.value = 'screenshot'
  try {
    const result = await casyContext.capture.screen(newOperationId('shot'), mode)
    if (!result.ok) {
      ElMessage.error(result.error || '截图失败')
      return
    }
    if (result.data?.status === 'cancelled') {
      // 取消是正常结果：给一句轻提示，不报错、不刷新空列表。
      ElMessage.info('已取消截图')
      return
    }
    if (result.data?.assetId) {
      statusFilter.value = 'pending'
      // 区域/窗口截图在后端是同一种 capture_kind='screenshot'，筛选值只有一个。
      sourceFilter.value = 'screenshot'
      selectedItemId.value = result.data.inboxItemId || ''
    }
    await loadItems()
    if (result.data?.inboxItemId) ElMessage.success('截图已存入收件箱')
  } finally {
    captureBusy.value = ''
  }
}

/** 剪贴板导入。`preferred:'auto'` 时后端发现图文并存会返回"请选择"，这里转成选择框。 */
async function captureClipboardItem(preferred = 'auto') {
  if (!nativeFiles || captureBusy.value) return
  captureBusy.value = 'clipboard'
  try {
    let choice = preferred
    let result = await casyContext.capture.clipboard(newOperationId('clip'), choice)
    // 图文并存是后端的明确错误（capture_clipboard_item 的 auto 分支），不是失败：
    // 转成一次选择，然后用同一个用户动作重新问一次。
    if (!result.ok && String(result.error || '').includes('同时含有文字和图片')) {
      choice = await chooseClipboardKind()
      if (!choice) return
      result = await casyContext.capture.clipboard(newOperationId('clip'), choice)
    }
    if (!result.ok) {
      ElMessage.error(result.error || '剪贴板导入失败')
      return
    }
    await loadItems()
    if (result.data?.inboxItemId) {
      selectedItemId.value = result.data.inboxItemId
      ElMessage.success(choice === 'image' ? '剪贴板图片已存入收件箱' : '剪贴板文字已存入收件箱')
    }
  } finally {
    captureBusy.value = ''
  }
}

/** 图文并存时让用户选。返回 '' 表示取消。 */
async function chooseClipboardKind() {
  try {
    const answer = await ElMessageBox.confirm(
      '剪贴板里同时有文字和图片，要保存哪一种？',
      '选择剪贴板内容',
      {
        confirmButtonText: '保存图片',
        cancelButtonText: '保存文字',
        type: 'info',
        distinguishCancelAndClose: true,
      },
    )
    return answer === 'confirm' ? 'image' : 'text'
  } catch (action) {
    // 用户点了"以上都不对"式的关闭（close）：什么都不保存，也不算取消文字。
    if (action === 'cancel') return 'text'
    return ''
  }
}

async function importFile() {
  if (!nativeFiles || processing.value) return
  try {
  const { open } = await import('@tauri-apps/plugin-dialog')
  const selected = await open({ multiple: true })
  if (!selected) return

  const files = Array.isArray(selected) ? selected : [selected]
  processing.value = true
  let okCount = 0
  const errors = []
  for (const file of files) {
    // 每个文件一个 operationId：一个失败不影响其余，重试单个文件也不会重复入库。
    const res = await casyContext.capture.importFile(newOperationId('imp'), file)
    if (res.ok) okCount++
    else errors.push(res.error || file)
  }
  processing.value = false
  // 汇总真实结果：部分失败时不再虚假报成功
  if (errors.length && okCount === 0) {
    return ElMessage.error(`导入失败：${errors.join('；')}`)
  }
  if (errors.length) {
    ElMessage.warning(`成功 ${okCount} 个，失败 ${errors.length} 个：${errors.join('；')}`)
  } else {
    ElMessage.success(`已导入 ${files.length} 个文件`)
  }
  await loadItems()
  } catch (error) {
    processing.value = false
    ElMessage.error(error instanceof Error ? error.message : '文件导入失败')
  }
}

// ============================================================
// 拖放导入（规格 §3.1：顶部拖放提示区域 + App 全局 drop 只允许一个消费者）
// ============================================================
/**
 * 用 depth 计数而不是布尔值：子元素的 dragenter/dragleave 会成对冒泡，
 * 布尔值会在指针移到子元素上时误判为"离开"，高亮闪一下就没
 * 了——用户以为拖放区坏了。
 */
function onDragEnter() {
  if (!nativeFiles) return
  dragDepth.value += 1
  dragActive.value = true
}
function onDragOver(event) {
  if (!nativeFiles) return
  // 必须 preventDefault，否则浏览器直接把文件当导航打开。
  event.preventDefault()
  // dataTransfer 在少数环境（jsdom、合成的 drag 事件）里是空的；
  // 为了设一个 dropEffect 把整个处理器炸掉不值得。
  if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy'
  dragActive.value = true
}
function onDragLeave() {
  dragDepth.value = Math.max(0, dragDepth.value - 1)
  if (dragDepth.value === 0) dragActive.value = false
}
/** 指针被拖出窗口：DOM 的 dragleave 不一定到得了，靠 Tauri 的 drag-leave 兜底。 */
function onDragCancelled() {
  dragDepth.value = 0
  dragActive.value = false
}

/**
 * 从 DOM 的 DataTransfer 里取真实路径。
 * Tauri 的 WKWebView 会给 File 对象注入 `path`；浏览器里没有这个字段，
 * 这时只有文件名、导入必失败，所以要明确提示而不是把文件名当路径传下去。
 */
function pathsFromDataTransfer(dataTransfer) {
  const files = Array.from(dataTransfer?.files || [])
  const paths = files
    .map((file) => file.path)
    .filter((path) => typeof path === 'string' && path.startsWith('/'))
  return { files, paths }
}

async function onDrop(event) {
  if (!nativeFiles) return
  event.preventDefault()
  dragDepth.value = 0
  dragActive.value = false
  const { files, paths } = pathsFromDataTransfer(event.dataTransfer)
  if (files.length && !paths.length) {
    ElMessage.warning('浏览器里拿不到文件路径，请在桌面应用中拖放，或改用「附件」按钮选择文件')
    return
  }
  if (!paths.length) {
    ElMessage.warning('没有拿到可导入的文件路径，请改用「附件」按钮选择文件')
    return
  }
  let okCount = 0
  const errors = []
  for (const path of paths) {
    // 每个文件一个 operationId：一个失败不影响其余，重试单个文件也不会重复入库。
    const res = await casyContext.capture.importFile(newOperationId('drop'), path)
    if (res.ok) okCount++
    else errors.push(res.error || path)
  }
  await loadItems()
  reportBatch('导入', okCount, errors.map((error) => ({ id: '', error })))
}

/** 按检测到的案号预填新建案件（I5：归属待定时给一条明确出路） */
/** CaseWizard 提交：创建后把新案件设为归卷目标 */
async function submitNewCase(payload) {
  const result = await casyContext.cases.create(payload)
  if (!result.ok) return result
  const id = result.data?.id
  if (id) {
    await loadCases()
    clarifyCaseId.value = id
    onClarifyCaseChange(id)
  }
  return result
}

function createCaseFromDetected() {
  const caseNo = detectedCaseNo(selectedItem.value)
  if (!caseNo) return
  casePrefill.value = { caseNo, caseName: selectedItem.value?.title || caseNo }
  showCaseWizard.value = true
}

function toggleCheck(item) {
  checkedIds.value = checkedIds.value.includes(item.id)
    ? checkedIds.value.filter((id) => id !== item.id)
    : [...checkedIds.value, item.id]
}
function toggleCheckAll() {
  const ids = visibleItems.value.map((item) => item.id)
  checkedIds.value = allVisibleChecked.value ? [] : ids
}

/** 批量忽略（X3：逐项成败明细） */
async function batchDismiss() {
  if (!checkedIds.value.length || batchBusy.value) return
  batchBusy.value = true
  const succeeded = []
  const failed = []
  for (const id of checkedIds.value) {
    const res = await casyContext.inbox.dismiss(id)
    if (res.ok) succeeded.push(id)
    else failed.push({ id, error: res.error || '忽略失败' })
  }
  batchBusy.value = false
  checkedIds.value = []
  await loadItems()
  reportBatch('忽略', succeeded.length, failed)
}

/** 批量结果明细（X3）：不弹一次就算了，逐项列成败 */
function reportBatch(label, okCount, failed) {
  if (!failed.length) { ElMessage.success(`已${label} ${okCount} 项`); return }
  ElMessageBox.alert(
    `已${label} ${okCount} 项，${failed.length} 项失败：\n${failed.map((item) => `· ${item.id.slice(0, 8)}… ${item.error}`).join('\n')}`,
    '批量操作结果',
    { confirmButtonText: '知道了', type: 'warning', customClass: 'batch-result-dialog' },
  )
}

/**
 * 另存成功后的收尾。
 *
 * 刻意**不**在这里跳页面：四个目标各有各的"打开"入口（对话框里已列出回执），
 * 替用户决定跳去哪会把他正在看的收件箱抢走。只刷新列表和计数——
 * 另存不改 status，所以徽标本来就不该变，但来源筛选的计数口径要重新问一遍。
 * 失败的情况对话框内部已经显示，不在这里重复弹一次。
 */
/**
 * 打开应用内标注覆盖层（V2 §7）。
 *
 * 先问一次资产信息拿 mediaType：同一份标注覆盖层要能画 PNG/JPG/WebP，
 * 而把 PNG 字节硬塞进 `image/jpeg` 的 Blob 会得到一张空白图——这个失败
 * 在浏览器里只表现为"打不开"，不会报错。
 */
async function onAnnotate(assetId) {
  if (!assetId) return
  annotatingMediaType.value = 'image/png'
  const info = await casyContext.capture.info(assetId)
  if (info.ok && info.data?.mediaType) annotatingMediaType.value = info.data.mediaType
  annotatingAssetId.value = assetId
}

/**
 * 标注保存后的收尾。
 *
 * 刻意**不**刷新列表、不动 status：标注产出的是一个新资产
 * （后端记 original_asset_id，原资产字节不动），当前收件项本身没变。
 * 想接着用标注版，用户自己到暂存架或另存目标里打开。
 */
function onAnnotationSaved() {
  annotatingAssetId.value = ''
}

/** 打开暂存架小窗（后端保证 label 唯一，重复调用只是聚焦已开的那扇）。 */
async function onShelfRequested() {
  const result = await casyContext.capture.openShelfWindow()
  if (!result.ok) ElMessage.error(result.error || '打开暂存架失败')
}

async function onItemExported() {
  // 三个计数各自可能失败（也可能因为服务没起来而同步抛）。Promise.all 后面必须接
  // catch：否则一个拒绝就成了 unhandled rejection，而用户看到的"什么也没发生"。
  try {
    const [pending, filed, facetResult] = await Promise.all([
      casyContext.inbox.count('pending'),
      casyContext.inbox.count('filed'),
      casyContext.inbox.facets(inboxQuery.value.trim() || undefined),
    ])
    if (pending.ok && typeof pending.data === 'number') { pendingCount.value = pending.data; countError.value = '' }
    else countError.value = pending.error || '待处理数量读取失败'
    if (filed.ok && typeof filed.data === 'number') filedCount.value = filed.data
    if (facetResult.ok && facetResult.data) facets.value = facetResult.data
  } catch (error) {
    countError.value = error instanceof Error ? error.message : '计数刷新失败'
  }
}

async function dismissItem(item) {
  if (item.id) {
    const res = await casyContext.inbox.dismiss(item.id)
    // 后端失败：报错并退出，不弹成功
    if (!res.ok) return ElMessage.error(res.error || '忽略失败')
  }
  ElMessage.success('已忽略此项')
  await loadItems()
}
</script>

<template>
  <div class="inbox-page">
    <header class="inbox-header">
      <div><h1>收件箱</h1><span>{{ pendingCount }} 项待处理</span></div>
      <el-button :icon="Refresh" circle :loading="loading" title="刷新收件箱" aria-label="刷新收件箱" @click="loadItems" />
    </header>
    <el-alert v-if="countError" :title="`待处理数量读取失败：${countError}`" type="error" :closable="false"><el-button text @click="loadItems">重试</el-button></el-alert>
    <!--
      拖放提示区：整个顶部条就是落点。离开/取消恢复原状（dragDepth 归零才取消高亮），
      批量结果逐条报告。与 App 的全局 tauri://drag-drop 协调：这里只在指针真的落在
      收件箱页面上时消费，不额外挂一个全局监听去和主窗口抢同一次拖放。
    -->
    <div
      class="drop-zone inbox-drop-zone"
      :class="{ 'is-active': dragActive }"
      @dragenter.prevent="onDragEnter"
      @dragover="onDragOver"
      @dragleave="onDragLeave"
      @drop="onDrop"
    >
      <form class="quick-capture" @submit.prevent="submitQuickCapture">
        <el-icon><Plus /></el-icon>
        <el-button v-if="nativeFiles" :icon="Microphone" :type="isRecording?'danger':'default'" :disabled="voiceSaving" @click="toggleRecording">{{ isRecording ? `停止 ${formatTime(recordingTime)}` : voiceSaving ? '保存录音…' : '录音' }}</el-button>
        <!-- 截图 ▾：默认点击进入区域截图；菜单附窗口截图。 -->
        <el-dropdown v-if="nativeFiles" trigger="click" :disabled="Boolean(captureBusy)" @command="(command) => startScreenshot(command)">
          <el-button :icon="Camera" :loading="captureBusy === 'screenshot'" :disabled="Boolean(captureBusy)">
            {{ captureBusy === 'screenshot' ? '等待选择区域…' : '截图' }}<el-icon class="el-icon--right"><CaretRight /></el-icon>
          </el-button>
          <template #dropdown>
            <el-dropdown-menu>
              <el-dropdown-item command="region">区域截图</el-dropdown-item>
              <el-dropdown-item command="window">窗口截图</el-dropdown-item>
            </el-dropdown-menu>
          </template>
        </el-dropdown>
        <!-- 粘贴 ▾：检测文本/图片，二者并存时让用户选；不在用户没触发时读剪贴板。 -->
        <el-dropdown v-if="nativeFiles" trigger="click" :disabled="Boolean(captureBusy)" @command="(command) => captureClipboardItem(command)">
          <el-button :icon="Collection" :loading="captureBusy === 'clipboard'" :disabled="Boolean(captureBusy)">
            粘贴<el-icon class="el-icon--right"><CaretRight /></el-icon>
          </el-button>
          <template #dropdown>
            <el-dropdown-menu>
              <el-dropdown-item command="auto">自动检测</el-dropdown-item>
              <el-dropdown-item command="text">读取文字</el-dropdown-item>
              <el-dropdown-item command="image">读取图片</el-dropdown-item>
            </el-dropdown-menu>
          </template>
        </el-dropdown>
        <!-- 非桌面环境没有 capture service 的剪贴板通道，退回原来的文字读取。 -->
        <el-button v-else :icon="Copy" :disabled="processing" @click="captureText">粘贴文字</el-button>
        <input v-model="quickCaptureInputText" aria-label="快速记录" placeholder="记录一件待办或想法…" :disabled="processing" />
        <el-button :icon="Paperclip" text circle :disabled="!nativeFiles || processing" :title="nativeFiles ? '导入文件' : '请在桌面应用中导入文件'" aria-label="导入文件" @click="importFile" />
        <el-button :icon="ArrowRight" type="primary" native-type="submit" :disabled="!quickCaptureInputText.trim()" :loading="processing" aria-label="存入收件箱" title="存入收件箱" />
      </form>
      <p v-if="dragActive" class="drop-zone__hint">松开即导入到收件箱</p>
    </div>
    <IntakeProposalPanel />
    <div class="inbox-layout">
      <section class="inbox-list">
        <div class="list-controls">
          <el-radio-group v-model="statusFilter" size="small" aria-label="处理状态">
            <el-radio-button value="pending">待处理 {{ pendingCount }}</el-radio-button>
            <el-radio-button value="filed">已处理 {{ filedCount }}</el-radio-button>
          </el-radio-group>
          <div class="list-tools">
            <el-input v-model="inboxQuery" size="small" clearable placeholder="搜索标题/正文/案件" style="width: 200px" aria-label="搜索收件箱" />
            <el-select v-model="inboxSort" size="small" style="width: 118px" aria-label="排序方式">
              <el-option value="newest" label="最新优先" />
              <el-option value="oldest" label="最早优先" />
            </el-select>
            <el-checkbox :model-value="allVisibleChecked" :label="`全选本页 (${visibleItems.length})`" size="small" @change="toggleCheckAll" />
            <el-button v-if="checkedIds.length" size="small" type="danger" plain :loading="batchBusy" @click="batchDismiss">忽略所选 {{ checkedIds.length }} 项</el-button>
          </div>
          <nav class="source-filters" aria-label="收件来源">
            <button v-for="source in sourceFilters" :key="source.value" type="button" :class="{ active: sourceFilter === source.value }" :aria-pressed="sourceFilter === source.value" @click="selectSource(source.value)">{{ source.label }}<span>{{ source.count }}</span></button>
          </nav>
        </div>
        <div class="item-list">
          <UiDataState :loading="loading" :error="loadError" :count="visibleItems.length" :filtered="sourceFilter !== 'all'"
            :empty-title="statusFilter === 'pending' ? '暂无待处理事项' : '暂无已处理事项'"
            empty-description="新增收件会在这里显示，可从上方输入、截图或添加文件。" @retry="loadItems" @clear="selectSource('all')">
          <button v-for="item in visibleItems" :key="item.id" class="inbox-item" :class="{ selected: selectedItem?.id === item.id }" :aria-pressed="selectedItem?.id === item.id" @click="selectItem(item)">
            <span class="item-check" @click.stop="toggleCheck(item)"><el-checkbox :model-value="checkedIds.includes(item.id)" @click.stop="" /></span>
            <!-- 图像项显示缩略图而非绝对路径：路径既泄内部布局，用户也认不出是哪张图。 -->
            <span v-if="item.assetId" class="item-thumb" aria-hidden="true"><el-icon><Picture /></el-icon></span>
            <span v-else class="item-icon" aria-hidden="true"><el-icon><component :is="SOURCE_ICONS[item.sourceType] || Folder" /></el-icon></span>
            <span class="item-meta"><span>{{ sourceLabel(item.sourceType) }}</span><span v-if="item.captureKind">{{ captureKindLabel(item.captureKind) }}</span><span v-if="capturedAt(item)">{{ capturedAt(item) }}</span></span>
            <strong>{{ item.title || '未命名收件项' }}</strong>
            <span class="item-snippet">{{ item.contentText || (item.assetId ? '图片附件' : '') || item.sourcePath || item.filePath || '附件' }}</span>
            <span v-if="item.caseName" class="item-case"><el-icon><Briefcase /></el-icon>{{ item.caseName }}</span>
          </button>
          </UiDataState>
          <div v-if="hasMore" class="list-more">
            <span class="list-more-hint">已显示本页 {{ visibleItems.length }} 项，请用搜索或来源筛选缩小范围</span>
          </div>
        </div>
      </section>
      <section v-if="selectedItem" class="clarify-panel">
        <header class="clarify-header">
          <span>{{ selectedItem.status === 'pending' ? '整理收件项' : '已处理收件项' }}</span>
          <div class="header-actions">
            <!-- 另存：非终态，四个目标任选，不替代下面的"完成整理"流程。 -->
            <el-button :icon="Share" text :disabled="processing" aria-label="另存到知识、案件、任务或日程" @click="showExportDialog = true">另存</el-button>
            <template v-if="selectedItem.status === 'pending'">
              <el-button :icon="MagicStick" text circle :loading="structuring" :disabled="processing" title="AI 提取待办信息" aria-label="AI 提取待办信息" @click="structureWithAI" />
              <el-button :icon="Delete" text circle :disabled="processing" title="忽略此项" aria-label="忽略此项" @click="dismissItem(selectedItem)" />
            </template>
          </div>
        </header>
        <div class="clarify-body">
          <!--
            上半部：图像/文件预览（规格 §3.1）。经授权的 asset ID 受控读取，
            不把库里的路径暴露给 WebView。

            渲染条件刻意包含"只有 sourcePath 没有 assetId"的旧库行：那正是
            备份换根目录后会裂图、需要重新导入的一批，必须由组件里的空状态
            明说"没有可预览的资产"，而不是让用户对着一张永远加载不出来的
            占位图猜。纯文本速记（无资产、无路径）不渲染，直接进下面的表单。
          -->
          <InboxAssetPreview
            v-if="selectedItem.assetId || selectedItem.sourcePath || selectedItem.filePath"
            :inbox-item-id="selectedItem.id"
            :asset-id="selectedItem.assetId"
            :title="selectedItem.title"
            show-actions
            show-desktop-actions
            @annotate="onAnnotate"
            @shelf="onShelfRequested"
          />
          <CaptureAnnotationOverlay
            v-if="annotatingAssetId"
            :asset-id="annotatingAssetId"
            :media-type="annotatingMediaType"
            @saved="onAnnotationSaved"
            @close="annotatingAssetId = ''"
          />
          <template v-if="selectedItem.status === 'pending'">
            <HolidayImportReview v-if="holidayCandidate" :content="selectedItem.contentText" :disabled="processing" @change="holidayDraft = $event" @busy="holidayBusy = $event" />
            <el-button v-if="holidayCandidate" type="primary" :disabled="!holidayDraft || holidayBusy || processing" @click="confirmHolidays">确认节假日并更新日历</el-button>
            <el-form label-position="top" :disabled="processing" @submit.prevent>
              <el-form-item label="任务标题"><el-input v-model="clarifyTitle" type="textarea" :autosize="{ minRows: 1, maxRows: 3 }" aria-label="任务标题" /></el-form-item>
              <el-form-item label="处理方式">
                <el-radio-group v-model="clarifyAction" class="action-options" aria-label="处理方式">
                  <el-radio-button value="action">行动</el-radio-button><el-radio-button value="delegate">委派</el-radio-button><el-radio-button value="wait">等待</el-radio-button><el-radio-button value="someday">将来也许</el-radio-button>
                </el-radio-group>
              </el-form-item>
              <el-alert v-if="detectedCaseNo(selectedItem)" class="unassigned-hint" type="warning" :closable="false">
                <template #title>
                  <span>检测到案号 <strong class="mono">{{ detectedCaseNo(selectedItem) }}</strong>，但收件箱里没有对应案件。指定归卷案件，或先按该案号新建案件。</span>
                </template>
                <el-button size="small" type="primary" plain @click="createCaseFromDetected">按此案号新建案件</el-button>
              </el-alert>
              <el-form-item label="关联案件">
                <el-select v-model="clarifyCaseId" filterable clearable placeholder="未关联案件" aria-label="关联案件" @change="onClarifyCaseChange">
                  <el-option v-for="item in casesList" :key="item.id" :value="item.id" :label="item.caseNo ? item.caseName + ' · ' + item.caseNo : item.caseName" />
                </el-select>
                <el-alert v-if="caseError" :title="`案件列表读取失败：${caseError}`" type="error" :closable="false"><el-button text @click="loadCases">重试</el-button></el-alert>
              </el-form-item>
              <div class="form-grid ui-grid">
                <el-form-item label="开始安排">
                  <el-select v-model="clarifyDoWhen" aria-label="开始安排" :disabled="clarifyAction === 'someday'">
                    <el-option label="今天" value="today" /><el-option label="随时" value="anytime" /><el-option label="将来也许" value="someday" />
                  </el-select>
                </el-form-item>
                <el-form-item label="截止日期"><el-date-picker v-model="clarifyDeadline" type="date" value-format="YYYY-MM-DD" placeholder="未设置" aria-label="截止日期" /></el-form-item>
              </div>
              <div v-if="['delegate', 'wait'].includes(clarifyAction)" class="form-grid">
                <el-form-item :label="clarifyAction === 'delegate' ? '委派给' : '等待对象'"><el-input v-model="clarifyWaitingFor" placeholder="未指定" aria-label="等待对象" /></el-form-item>
                <el-form-item label="跟进日期"><el-date-picker v-model="clarifyFollowUp" type="date" value-format="YYYY-MM-DD" placeholder="未设置" aria-label="跟进日期" /></el-form-item>
              </div>
              <div class="form-grid ui-grid">
                <el-form-item label="执行场景"><el-select v-model="clarifyContext" aria-label="执行场景"><el-option label="办公室" value="office" /><el-option label="电话" value="phone" /><el-option label="法庭" value="court" /><el-option label="电脑" value="computer" /><el-option label="外出" value="outside" /></el-select></el-form-item>
                <el-form-item label="预估时长（分钟）"><el-input-number v-model="clarifyEstMinutes" :min="0" :max="1440" :step="15" controls-position="right" placeholder="未填写" aria-label="预估时长" /></el-form-item>
              </div>
              <el-form-item label="备注"><el-input v-model="clarifyNotes" type="textarea" :autosize="{ minRows: 4, maxRows: 10 }" aria-label="备注" /></el-form-item>
            </el-form>
          </template>
          <template v-else><div v-if="receipt?.action === 'holidays_updated'" class="holiday-receipt"><strong>日历写入回执</strong><p>{{ receipt.year }} 年 · 放假 {{ receipt.holidaysCount }} 天 · 补班 {{ receipt.workdaysCount }} 天</p><p v-if="receipt.changedDates === 0">导入日期与已有日历一致，无新增变动。</p><p v-else-if="receipt.changedDates != null">实际更新 {{ receipt.changedDates }} 个日期。</p><p v-if="receipt.holidays?.length">放假：{{ receipt.holidays.join('、') }}</p><p v-if="receipt.workdays?.length">补班：{{ receipt.workdays.join('、') }}</p><el-button @click="router.push({ path: '/calendar', query: { view: 'year', date: `${receipt.year}-01-01` } })">查看日历</el-button></div>
            <div v-if="filedDestination" class="filed-destination">
              <template v-if="filedDestination.kind === 'case'">
                <span class="destination-label">已归卷至案件</span>
                <el-button text type="primary" @click="router.push({ name: 'case-detail', params: { id: filedDestination.caseId } })">{{ filedDestination.label }}</el-button>
                <span class="destination-meta">类别：{{ categoryLabel(filedDestination.category) }}<span v-if="filedDestination.processedAt"> · {{ filedDestination.processedAt }}</span></span>
              </template>
              <template v-else>
                <span class="destination-label">{{ filedDestination.label }}</span>
                <span class="destination-meta" v-if="filedDestination.processedAt">{{ filedDestination.processedAt }}</span>
              </template>
            </div>
            <h2>{{ selectedItem.title }}</h2><p class="original-content">{{ selectedItem.contentText || selectedItem.sourcePath || selectedItem.filePath }}</p></template>
        </div>
        <footer v-if="selectedItem.status === 'pending'" class="clarify-footer ui-row ui-row--between">
          <span>{{ sourceLabel(selectedItem.sourceType) }}</span>
          <el-button v-if="selectedItem.sourcePath" :disabled="processing || !clarifyCaseId" @click="fileCurrentItem('file_to_case')">归卷至案件</el-button>
          <el-button :disabled="processing" @click="fileCurrentItem('save_knowledge')">沉淀知识库</el-button>
          <el-button type="primary" :loading="processing" :disabled="!clarifyTitle.trim()" @click="processCurrentItem()">{{ clarifyAction === 'delegate' ? '建立委派任务' : clarifyAction === 'wait' ? '转为等待任务' : clarifyAction === 'someday' ? '归入将来也许' : '转为任务' }}</el-button>
        </footer>
      </section>
      <section v-else class="clarify-empty"><EmptyState type="custom" compact hide-action title="暂无待整理的内容" /></section>
    </div>
    <CaseWizard v-if="showCaseWizard" v-model="showCaseWizard" :initial-case="casePrefill || {}" title="按案号新建案件" :submit="submitNewCase" />
    <InboxExportDialog v-model="showExportDialog" :item="selectedItem" @exported="onItemExported" />
  </div>
</template>

<style scoped>
.inbox-page { display: flex; flex-direction: column; height: 100%; min-height: 0; max-width: 1440px; margin: 0 auto; padding: 28px 32px 0; color: var(--c-text); }
.inbox-header { display: flex; justify-content: space-between; align-items: center; gap: 16px; margin-bottom: 20px; }
.inbox-header h1 { font-size: var(--text-3xl); line-height: 1.4; margin: 0 0 4px; }
.inbox-header span { color: var(--c-text-secondary); font-size: 12px; }
.quick-capture { display: flex; align-items: center; gap: 10px; padding: 6px 8px 6px 14px; background: var(--c-bg-card); border: 1px solid var(--c-border-strong); border-radius: 8px; margin-bottom: 24px; }
.quick-capture:focus-within { border-color: var(--c-primary); box-shadow: 0 0 0 2px var(--c-primary-light); }
.quick-capture > .el-icon { color: var(--c-text-secondary); }
.quick-capture input { min-width: 0; flex: 1; border: 0; background: transparent; color: var(--c-text); outline: 0; font: inherit; padding: 4px 0; }
.quick-capture input::placeholder { color: var(--c-text-secondary); }
.quick-capture .el-button + .el-button { margin-left: 0; }
/* 拖放提示区：默认是一条几乎看不见的细框，拖入才"涨"出来——
   常驻一大块虚线框会让速记条看起来不能直接打字。 */
.drop-zone { border-radius: 10px; border: 1px dashed transparent; transition: border-color var(--motion-fast), background var(--motion-fast); }
.drop-zone.is-active { border-color: var(--c-primary); background: var(--c-primary-light); }
.drop-zone__hint { margin: 0 0 16px; padding: 6px 0 0; text-align: center; font-size: 12px; color: var(--c-primary); }
.inbox-layout { display: grid; grid-template-columns: minmax(250px, .85fr) minmax(340px, 1.15fr); grid-template-rows: minmax(0, 1fr); flex: 1; min-height: 0; border-top: 1px solid var(--c-border); }
.inbox-list { min-width: 0; display: flex; flex-direction: column; border-right: 1px solid var(--c-border); }
.list-controls { padding: 20px 20px 0 0; }
.list-tools { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; }
.item-check { display: inline-flex; align-items: center; margin-right: 2px; }
.list-more { display: flex; justify-content: center; padding: 12px 0 4px; }
.list-more-hint { font-size: 12px; color: var(--c-text-secondary); }
.unassigned-hint { margin-bottom: 12px; }
.unassigned-hint .mono { font-family: var(--font-mono, monospace); }
:deep(.batch-result-dialog) { white-space: pre-wrap; font-size: 12px; line-height: 1.7; }
.source-filters { display: flex; gap: 14px; overflow-x: auto; margin-top: 16px; }
.source-filters button { display: inline-flex; align-items: center; gap: 5px; flex-shrink: 0; padding: 6px 0 10px; border: 0; border-bottom: 2px solid transparent; background: transparent; color: var(--c-text-secondary); font: inherit; font-size: 12px; cursor: pointer; transition: color var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out); }
.source-filters button:hover { color: var(--c-text); }
.source-filters button.active { color: var(--c-primary); border-bottom-color: var(--c-primary); }
.source-filters button span { font-variant-numeric: tabular-nums; }
.item-list { overflow-y: auto; flex: 1; min-height: 0; padding-right: 20px; }
.inbox-item { display: flex; flex-direction: column; gap: 7px; width: 100%; border: 0; border-bottom: 1px solid var(--c-border-light); background: transparent; padding: 16px 12px; color: var(--c-text); font: inherit; text-align: left; cursor: pointer; transition: background var(--motion-fast); }
.inbox-item:hover { background: var(--c-bg-hover); }
.inbox-item.selected { background: var(--c-primary-light); box-shadow: inset 3px 0 var(--c-primary); }
.item-meta { display: flex; flex-wrap: wrap; justify-content: space-between; gap: 8px; font-size: 11px; color: var(--c-text-secondary); }
/* 图像项用缩略图标占位。这里不放真实位图：列表一次渲染上百条，
   每条都去读一次资产会让 IPC 被打满；要看原图在右侧预览区。 */
.item-thumb { display: inline-flex; align-items: center; align-self: flex-start; padding: 4px; border-radius: 4px; background: var(--c-primary-light); color: var(--c-primary); }
.item-thumb .el-icon { font-size: 13px; }
/* 长标题最多两行：一条收件项把列表撑成参差不齐的长条时，右侧预览被挤到屏幕外。
   截断用 title 属性补全文（模板里同一元素已有 hover 提示由浏览器原生给出）。 */
.inbox-item strong { font-size: var(--text-base); font-weight: 600; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; overflow-wrap: anywhere; }
.item-snippet { display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; color: var(--c-text-secondary); font-size: 12px; line-height: 1.7; overflow-wrap: anywhere; }
.item-case { display: flex; align-items: center; gap: 5px; color: var(--c-primary); font-size: 11px; overflow-wrap: anywhere; }
.clarify-panel { display: flex; flex-direction: column; min-width: 0; min-height: 0; padding-left: 24px; }
.clarify-header { display: flex; align-items: center; justify-content: space-between; min-height: 58px; flex-shrink: 0; gap: 8px; font-size: 13px; font-weight: 600; }
.clarify-header .header-actions { display: flex; align-items: center; gap: 2px; }
.clarify-body { overflow-y: auto; min-height: 0; flex: 1; padding-right: 4px; }
.form-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; }
.clarify-body :deep(.el-date-editor), .clarify-body :deep(.el-input-number), .clarify-body :deep(.el-select) { width: 100%; }
.action-options { display: flex; flex-wrap: wrap; }
.clarify-footer { gap: 12px; padding: 16px 0; flex-shrink: 0; border-top: 1px solid var(--c-border); background: var(--c-bg-page); }
.clarify-footer > span { color: var(--c-text-secondary); font-size: 12px; }
.clarify-empty { display: flex; flex-direction: column; justify-content: center; align-items: center; gap: 12px; color: var(--c-text-secondary); font-size: 13px; }
.original-content { white-space: pre-wrap; overflow-wrap: anywhere; line-height: 1.8; }
.clarify-body h2 { font-size: var(--text-2xl); margin: 16px 0; }
.empty-state { font-size: 13px; padding: 32px 0; }
@container (max-width: 700px) {
  .inbox-page { height: auto; padding: 20px 16px 0; }
  .inbox-layout { grid-template-columns: minmax(0, 1fr); grid-template-rows: auto; }
  .inbox-list { border: 0; }
  .list-controls, .item-list { padding-right: 0; }
  .item-list { max-height: 280px; flex: none; }
  .clarify-panel { padding-left: 0; border-top: 1px solid var(--c-border); }
  /* 窄窗堆叠时右侧表单很长：头部操作（另存 / AI / 忽略）跟着吸顶，
     否则整理一长串备注时要点回顶部。底部按钮本来就已是吸底的。 */
  .clarify-header { position: sticky; top: 0; z-index: 2; padding: 4px 0; background: var(--c-bg-page); }
  .clarify-empty { min-height: 160px; }
  .clarify-footer { position: sticky; bottom: 0; }
}

</style>
