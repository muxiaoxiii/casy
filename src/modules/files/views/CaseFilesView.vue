<script setup>
import { useReturnOrigin } from '../../../composables/useReturnOrigin'
import EmptyState from '../../../shared/components/EmptyState.vue'
import { ref, onMounted, onUnmounted, computed, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useCasesStore } from '../../../stores/cases'
import { casyContext } from '../../../core/plugin/context'
import { tauriCall, tauriCallSafe } from '../../../core/tauriBridge'
import { ElMessage, ElMessageBox } from 'element-plus'
import {
  ArrowLeft, Folder, Message, Paperclip, Upload, Download, Document,
  ChatLineRound, Files, Refresh, Search, FolderOpened, MagicStick, Close, EditPen, FolderAdd, RefreshLeft, Reading
} from '../../../shared/icons'
import ReasoningSearchPanel from '../components/ReasoningSearchPanel.vue'
import DocumentSourceViewer from '../components/DocumentSourceViewer.vue'
import BacklinksPanel from '../../knowledge/components/BacklinksPanel.vue'
import ListToolbar from '../../../shared/components/ListToolbar.vue'
import ViewSchemePicker from '../../../shared/components/ViewSchemePicker.vue'
import { confirmAction, promptAction } from '../../../shared/composables/useConfirmAction'

const route = useRoute()
const router = useRouter()
const returnToOrigin = useReturnOrigin(() => caseId.value ? `/cases/${caseId.value}` : '/cases')
const casesStore = useCasesStore()

const caseId = computed(() => String(route.params.caseId || ''))
const caseChoices = ref([])
const caseChoiceLoading = ref(false)
const caseChoiceError = ref('')
let caseChoiceRevision = 0
async function searchCaseChoices(search = '') {
  const revision = ++caseChoiceRevision
  caseChoiceLoading.value = true
  const result = await casyContext.cases.list({ search, page: 1, perPage: 100 })
  if (disposed || revision !== caseChoiceRevision) return
  caseChoiceLoading.value = false
  if (result.ok) { caseChoices.value = result.data?.items || []; caseChoiceError.value = '' }
  else caseChoiceError.value = result.error || '案件列表加载失败'
}
function chooseCase(id) { if (id) router.push({ name: 'files', params: { caseId: id } }) }
const caseData = ref(null)
const loading = ref(false)
const activeCategory = ref('all')
const fileSearch = ref('')
/** X1：共享工具栏——排序与高级筛选 */
const fileSort = ref('newest')
const FILE_SORT_OPTIONS = [
  { key: 'newest', label: '最新登记' },
  { key: 'oldest', label: '最早登记' },
  { key: 'name', label: '按名称' },
  { key: 'size', label: '按大小' },
]
const categoryFilter = ref('')
const dirFilter = ref('')
const selectedFile = ref(null)
const fileInspector = ref(null)
const files = ref([])
const filesLoading = ref(false)
const uploading = ref(false)
const mutating = ref(false)
const batchOcrBusy = ref(false)
const knowledgeBusy = ref(false)
const loadError = ref('')
const caseError = ref('')
const directories = ref([])
const selectedDir = ref('__all__')
const removedFiles = ref([])
const showRemoved = ref(false)
const selectedIds = ref([])
const moveOpen = ref(false)
const moveIds = ref([])
const moveDir = ref('')
let loadRevision = 0
let lastIdlePoll = 0
let disposed = false

/**
 * 忙碌标志的 try/finally 包装。
 *
 * 这个视图里每一个异步操作都是 `flag = true; await ...; flag = false` 的写法，
 * 没有一处 try/finally。`tauriCallSafe` 正常不抛，但只要有一处抛了
 * （IPC 桥接层反序列化失败、mock 回退里的意外、`Promise.all` 里某一个 reject），
 * 对应的标志就**永真**：
 *   - `mutating` 永真 → 视图里每一个写操作开头都有 `if (mutating.value) return`，
 *     于是整个卷宗的增删改移全部永久锁死，只能刷新页面；
 *   - `filesLoading` 永真 → 列表永久骨架，空态永远不出现；
 *   - `uploading` / `metaSaving` / `batchOcrBusy` 永真 → 对应按钮永久转圈并禁用。
 * 用这个助手把"置位—执行—复位"收成一处，抛错也一定复位。
 */
async function withBusy(flag, run) {
  if (flag.value) return
  flag.value = true
  try {
    return await run()
  } finally {
    flag.value = false
  }
}

function selectFile(file) {
  selectedFile.value = file
  if (window.matchMedia('(max-width: 1120px)').matches) {
    requestAnimationFrame(() => fileInspector.value?.scrollIntoView({ behavior: 'smooth', block: 'start' }))
  }
}

const showReasoningPanel = ref(false)
const sourceViewer = ref(null)
const sourceViewerOpen = ref(false)

// W5 · OCR 状态（徽标 / 立即识别 / 查看文本）
const ocrStates = ref({}) // fileId -> { status, hasText }
const ocrBusy = ref({}) // fileId -> boolean
const ocrTextDialog = ref(false)
const ocrTextContent = ref('')
const ocrTextTitle = ref('')
const documentJobs = ref({})
const documentEngine = ref(null)
const engineBusy = ref(false)
let documentPollTimer = null

const OCR_BADGES = {
  pending: { label: '待识别', cls: 'pending', tip: '等待 OCR 识别' },
  processing: { label: '识别中', cls: 'processing', tip: 'OCR 识别进行中' },
  completed: { label: '已完成', cls: 'completed', tip: 'OCR 已完成，可在详情中查看文本' },
  failed: {
    label: '失败',
    cls: 'failed',
    tip: '文档识别失败，可在详情中查看原因并重试',
  },
}

function isOcrCandidateFile(file) {
  const ext = String(file?.fileType || file?.fileName?.split('.').pop() || '')
    .replace('.', '').toLowerCase()
  return ['pdf', 'png', 'jpg', 'jpeg', 'tif', 'tiff', 'bmp', 'webp', 'gif', 'md', 'markdown', 'txt', 'doc', 'docx', 'docm', 'rtf', 'odt'].includes(ext)
}

function isTextDocument(file) {
  return /\.(md|markdown|txt|doc|docx|docm|rtf|odt)$/i.test(file?.fileName || '')
}

function formatProcessingDuration(seconds) {
  const value = Math.max(0, Math.round(Number(seconds) || 0))
  return value < 60 ? `${value} 秒` : `${Math.floor(value / 60)} 分 ${value % 60} 秒`
}

function documentPhase(phase) {
  return ({ preparing:'准备文件',rendering:'渲染页面',recognizing:'识别文字',analyzing_layout:'分析复杂版面',finalizing:'整理结果' })[phase] || '处理中'
}

const INDEX_BADGES = {
  pending: { label: '待索引', cls: 'pending', tip: '等待建立全文索引' },
  processing: { label: '索引中', cls: 'processing', tip: '正在建立全文索引' },
  completed: { label: '已索引', cls: 'completed', tip: '已可被全局检索命中' },
  failed: { label: '索引失败', cls: 'failed', tip: '全文索引失败，可重新处理' },
}

/** 索引徽章：识别完成但索引失败时单独可见（O2） */
function indexBadge(file) {
  const state = ocrStates.value[file.id]
  const status = state?.indexStatus || 'pending'
  if (status === 'completed') return null
  if (!isOcrCandidateFile(file)) return null
  // 识别都没做时不显示索引态，避免一枚文件两颗"待处理"
  if ((state?.status || 'pending') === 'pending') return null
  return INDEX_BADGES[status] || INDEX_BADGES.pending
}

function ocrBadge(file) {
  if (!isOcrCandidateFile(file)) return null
  const job = documentJobs.value[file.id]
  if (job) {
    if (job.status === 'queued') return { ...OCR_BADGES.pending, label: '已排队', tip: '等待本地文档引擎处理' }
    if (job.status === 'running') return { ...OCR_BADGES.processing, label: `${Math.round((job.progress || 0) * 100)}%`, tip: job.totalPages ? `已识别 ${job.currentPage} / ${job.totalPages} 页` : '正在准备文档识别' }
    if (job.status === 'completed') return { ...OCR_BADGES.completed, label: '可搜索', tip: job.searchablePdfPath ? '已生成可搜索 PDF 和文字备份' : '正文索引及 Markdown 备份已就绪' }
    if (job.status === 'failed') return { ...OCR_BADGES.failed, tip: job.errorMessage || '文档处理失败' }
    if (job.status === 'cancelled') return { ...OCR_BADGES.pending, label: '已取消', tip: '任务已取消，可重新处理' }
  }
  const state = ocrStates.value[file.id]
  return OCR_BADGES[state?.status || 'pending']
}

/** O5：校订版本链——该文件全部 OCR 版本（含校订版），新的在前 */
const jobVersions = ref([])
const versionBusy = ref(false)

async function loadJobVersions(fileId) {
  // 必须是 per-file 的 list_document_jobs。原来用的是
  // list_case_document_jobs——它的 SQL 里写着
  // `j.rowid=(SELECT max(newer.rowid) ... WHERE newer.file_id=j.file_id)`，
  // **每个文件只保留 rowid 最大的那一行**。于是 filter 之后最多一条，
  // 模板上的 `v-if="jobVersions.length > 1"` 永远为假：O5 的校订版本链
  // 和"回退到此版"按钮从来就渲染不出来，用户无法切回早先的 OCR 版本。
  const jobs = await tauriCall('list_document_jobs', { fileId }, { silent: true })
  if (!Array.isArray(jobs)) { jobVersions.value = []; return }
  jobVersions.value = jobs
    .slice()
    // 与后端解析"当前生效版本"的口径一致：pinned 优先，然后 rowid 倒序。
    // 后端（page_index / retrieval / workspace_sync / document_intelligence）
    // 一律用 `ORDER BY pinned DESC, rowid DESC`，前端排序必须跟同一个规则，
    // 否则"当前生效"标记会挂在另一条上。
    .sort((a, b) => Number(b.pinned ? 1 : 0) - Number(a.pinned ? 1 : 0) || String(b.createdAt || '').localeCompare(String(a.createdAt || '')))
}

async function pinVersion(job) {
  const file = selectedFile.value
  if (!file) return
  await withBusy(versionBusy, async () => {
    const result = await casyContext.files.pinDocumentJob(file.id, job.id)
    if (!result.ok) { ElMessage.error(result.error || '切换版本失败'); return }
    ElMessage.success(job.pinned ? '已回到该版本' : '已切换到该版本，检索索引将随之更新')
    await loadJobVersions(file.id)
    await loadDocumentJobs()
    await loadOcrStates()
  })
}

async function loadDocumentJobs() {
  const target = caseId.value
  const jobs = await tauriCall('list_case_document_jobs', { caseId: target }, { silent: true })
  if (disposed || target !== caseId.value || !Array.isArray(jobs)) return
  documentJobs.value = Object.fromEntries(jobs.map(job => [job.fileId, job]))
}

async function loadDocumentEngine() {
  documentEngine.value = await tauriCall('get_document_engine_status', {}, { silent: true })
}

// 引擎状态原来是 onMounted 时的一次性快照：本视图没有 keep-alive，
// 正常"去设置里配好再回来"会重新挂载、重新探测；但用户在另一个窗口里
// 把远端 Myna 拉起来、或在本页直接改完配置时，这一屏仍然显示"引擎未就绪"，
// 且没有任何办法重新探测。补一个显式的"重新检测"。
async function refreshEngine() {
  await withBusy(engineBusy, loadDocumentEngine)
}

async function loadOcrStates() {
  if (!caseId.value) return
  const target = caseId.value
  const data = await tauriCall('list_case_ocr_states', { caseId: target }, { silent: true })
  if (disposed || target !== caseId.value || !Array.isArray(data)) return
  const map = {}
  for (const item of data) {
    // indexStatus 必须一起带回来。后端 FileOcrStateDto 一直发这个字段
    // （smart_rules.rs:394，rename_all 之后线上名就是 indexStatus），
    // 但原来这里只取 ocrStatus / hasText，于是 indexBadge() 读到的
    // state.indexStatus 恒为 undefined → status 退成 'pending' →
    // `if (status === 'completed') return null` 那道提前返回永远不成立。
    // 后果：每一个识别完成的文件都挂一枚"待索引"徽章（哪怕已经可检索），
    // 而"已索引"/"索引失败"两种状态永远显示不出来——O2 的
    // "索引失败可重新处理"提示也跟着失效。
    map[item.fileId] = {
      status: item.ocrStatus,
      indexStatus: item.indexStatus,
      hasText: item.hasText,
    }
  }
  ocrStates.value = map
}

async function ocrNow(file) {
  // ocrBusy 是 fileId → boolean 的字典，不是单个 ref，用不了 withBusy；
  // 但 try/finally 本来就写对了，缺的只是 catch——补上。
  if (ocrBusy.value[file.id]) return
  ocrBusy.value = { ...ocrBusy.value, [file.id]: true }
  try {
    const result = await tauriCallSafe('queue_document_processing', { fileId: file.id })
    if (!result.ok) ElMessage.error(result.error || '无法创建文档处理任务')
    else ElMessage.success(result.data.status === 'completed' ? '已复用识别结果' : '已加入本地文档处理队列')
    await loadDocumentJobs()
    await loadOcrStates()
  } catch (e) {
    ElMessage.error(e instanceof Error && e.message ? e.message : '无法创建文档处理任务')
  } finally {
    ocrBusy.value = { ...ocrBusy.value, [file.id]: false }
  }
}

/** 批量入队 OCR（O3 + X3：逐项成败明细，不用一次 toast 糊过去） */
async function batchOcr() {
  const ids = selectedIds.value
  if (!ids.length || batchOcrBusy.value || mutating.value) return
  await withBusy(batchOcrBusy, async () => {
    const succeeded = []
    const failed = []
    for (const id of ids) {
      const file = filteredFiles.value.find((item) => item.id === id)
      // 只对可识别类型入队；文本类与已删除的直接记为跳过原因
      if (!file || !isOcrCandidateFile(file)) {
        failed.push({ name: file?.fileName || id.slice(0, 8), error: '不是可识别类型' })
        continue
      }
      const result = await tauriCallSafe('queue_document_processing', { fileId: id })
      if (result.ok) succeeded.push(file.fileName)
      else failed.push({ name: file.fileName, error: result.error || '入队失败' })
    }
    await loadDocumentJobs()
    await loadOcrStates()
    if (!failed.length) {
      ElMessage.success(`已加入识别队列 ${succeeded.length} 项`)
      selectedIds.value = []
      return
    }
    await ElMessageBox.alert(
      `成功 ${succeeded.length} 项，失败 ${failed.length} 项：\n${failed.map((item) => `· ${item.name}：${item.error}`).join('\n')}`,
      '批量识别结果',
      { confirmButtonText: '知道了', type: 'warning', customClass: 'batch-result-dialog' },
    )
    selectedIds.value = []
  })
}

/** K2：把卷宗文件沉淀为知识条目（带原件出处，而不是一段无主文字） */
/** X1：重置卷宗筛选 */
function clearFileFilters() {
  categoryFilter.value = ''
  dirFilter.value = ''
  fileSearch.value = ''
}

/** C7：卷宗视图状态 */
const fileViewState = computed(() => ({
  query: fileSearch.value,
  sort: fileSort.value,
  category: categoryFilter.value,
  dir: dirFilter.value,
  activeCategory: activeCategory.value,
  selectedDir: selectedDir.value,
}))
function applyFileViewScheme(state) {
  const value = state || {}
  fileSearch.value = String(value.query ?? '')
  fileSort.value = String(value.sort ?? 'newest')
  categoryFilter.value = String(value.category ?? '')
  dirFilter.value = String(value.dir ?? '')
  if (typeof value.activeCategory === 'string' && value.activeCategory) onCategoryChange(value.activeCategory)
  if (typeof value.selectedDir === 'string' && value.selectedDir) selectedDir.value = value.selectedDir
}

async function saveFileAsKnowledge(file) {
  if (!file?.id) return
  knowledgeBusy.value = true
  try {
    // 有 OCR 正文则摘录前 1500 字，否则只留出处说明
    let excerpt = ''
    const text = await tauriCallSafe('get_file_ocr_text', { fileId: file.id })
    if (text.ok && text.data) excerpt = String(text.data).replace(/\s+\n/g, '\n').trim().slice(0, 1500)
    const citation = [
      `> 出处：${file.fileName}`,
      file.filePath ? `> 路径：${file.filePath}` : null,
      `> 分类：${categoryLabel(file.category)}${file.createdAt ? ` · 登记于 ${formatDate(file.createdAt)}` : ''}`,
      caseData.value?.caseName ? `> 案件：${caseData.value.caseName}${caseData.value?.caseNo ? `（${caseData.value.caseNo}）` : ''}` : null,
    ].filter(Boolean).join('\n')
    const body = [citation, '', excerpt ? `${excerpt}${excerpt.length >= 1500 ? '\n\n（正文较长，已截取前 1500 字；完整内容见原件）' : ''}` : '（该文件尚未识别正文，可先执行 OCR 后再补充）'].join('\n')
    const result = await casyContext.knowledge.create({
      title: file.fileName,
      category: 'reference',
      content: body,
      tags: file.category,
      sourceType: 'case_file',
      sourceId: file.id,
      linkedCaseId: file.caseId || caseId.value,
      blockType: 'page',
      status: 'current',
    })
    if (!result.ok) { ElMessage.error(result.error || '沉淀知识库失败'); return }
    ElMessage.success('已沉淀到知识库，可在知识库中继续整理')
  } finally {
    knowledgeBusy.value = false
  }
}

async function openMarkdownBackup(file) {
  const path = documentJobs.value[file.id]?.markdownPath
  if (!path) return
  // 原来模板里直接写 `@click="casyContext.files.openDefault(...)"`，
  // Promise 的结果被整个丢掉：系统没有关联程序 / 权限被拒时
  // 点下去什么都不发生，也没有任何提示。
  const result = await casyContext.files.openDefault(path)
  if (!result.ok) ElMessage.error(result.error || '无法打开 Markdown 备份')
}

async function openSearchablePdf(file) {
  const path = documentJobs.value[file.id]?.searchablePdfPath
  if (!path) return
  const result = await casyContext.files.openDefault(path)
  if (!result.ok) ElMessage.error(result.error || '无法打开可搜索 PDF')
}

async function retryDocument(file) {
  const job = documentJobs.value[file.id]
  if (!job) return ocrNow(file)
  if (job.status === 'completed') {
    // 重新识别会建新版本，确认框没能打开要点出来，否则按钮看着没反应。
    if (!await confirmAction('使用当前引擎重新识别并建立新版本。旧结果保留；新识别不会自动继承旧版的手工校订。', '重新识别', {
      confirmButtonText: '生成新版本', cancelButtonText: '取消',
      failureHint: '重新识别确认未能打开，请重试',
    })) return
  }
  const result = await tauriCallSafe('retry_document_job', { jobId: job.id })
  if (!result.ok) ElMessage.error(result.error || '重试失败')
  // R-06：已有完成结果（同文件同内容）时后端复用，不重跑
  else ElMessage.success(result.data?.reused ? '已存在完成的处理结果，已复用' : '已重新加入处理队列')
  await loadDocumentJobs()
  await loadOcrStates()
}

async function cancelDocument(file) {
  const job = documentJobs.value[file.id]
  if (!job) return
  const result = await tauriCallSafe('cancel_document_job', { jobId: job.id })
  if (!result.ok) ElMessage.error(result.error || '取消失败')
  await loadDocumentJobs()
  await loadOcrStates()
}

async function viewOcrText(file) {
  // get_file_ocr_text 的后端签名是 Result<Option<String>, String>：后端明确说
  // "这个文件没有 OCR 文本"（Ok(None)）和"读失败"（Err）是两回事。原来用
  // tauriCall + `if (text === null) return`，两种情形都塌成 null——
  // Ok(None) 时对话框根本不打开、也没有任何提示（下面那句
  // '（该文件暂无 OCR 文本）' 是死代码），Err 时只有 tauriCall 内部弹的
  // 一句 `get_file_ocr_text 失败`。改成与本文件其余命令一致的
  // tauriCallSafe + !result.ok 分支，两种情形各自有明确反馈。
  const result = await tauriCallSafe('get_file_ocr_text', { fileId: file.id })
  if (!result.ok) { ElMessage.error(result.error || '读取 OCR 文本失败'); return }
  ocrTextContent.value = result.data || '（该文件暂无 OCR 文本）'
  ocrTextTitle.value = file.fileName
  ocrTextDialog.value = true
}

const categories = [
  { key: 'all', label: '全部文件', icon: Folder },
  { key: 'summons', label: '传票 / 通知书', icon: Message },
  { key: 'evidence', label: '证据材料', icon: Paperclip },
  { key: 'submitted', label: '提交文件', icon: Upload },
  { key: 'received', label: '接收文件', icon: Download },
  { key: 'internal', label: '内部文件', icon: Document },
  { key: 'correspondence', label: '往来函件', icon: ChatLineRound },
  { key: 'other', label: '其他', icon: Files },
]

const currentCategory = computed(() =>
  showRemoved.value ? { label: '已移除登记' } : categories.find(category => category.key === activeCategory.value) || categories[0]
)

async function loadCase() {
  if (!caseId.value) return
  const target = caseId.value
  await withBusy(loading, async () => {
    const result = await casesStore.loadCase(target)
    if (disposed || target !== caseId.value) return
    if (result.ok) { caseData.value = result.data; caseError.value = '' }
    // 案件头加载失败（审查 N10）：此前静默留空，改为与卷宗错误并列展示在同一错误条上
    else caseError.value = result.error || '案件加载失败'
  })
}

async function loadFiles() {
  if (!caseId.value) return
  const target = caseId.value
  const revision = ++loadRevision
  await withBusy(filesLoading, async () => {
  const [result, removed, dirs] = await Promise.all([
    casyContext.files.list(target), casyContext.files.removed(target), casyContext.files.listCaseDirs(target),
  ])
  if (disposed || target !== caseId.value || revision !== loadRevision) return
  loadError.value = [result, removed, dirs].filter(item => !item.ok).map(item => item.error || '读取卷宗失败').join('；')
  if (removed.ok) removedFiles.value = removed.data || []
  if (dirs.ok) directories.value = dirs.data || []
  if (result.ok) {
    files.value = Array.isArray(result.data) ? result.data : []
    selectedIds.value = selectedIds.value.filter(id => files.value.some(file => file.id === id))
    // W4: 消费证据链接跳转约定 ?select=<fileId>&anchor=page:N（消费后即清除，避免粘性污染后续刷新）
    const wantId = route.query.select
    if (wantId) {
      const fromQuery = files.value.find(file => file.id === wantId)
      if (fromQuery) {
        showRemoved.value = false
        activeCategory.value = 'all'
        selectedDir.value = '__all__'
        selectedFile.value = fromQuery
        if (route.query.anchor) {
          ElMessage.info(`已定位到证据链接出处（${route.query.anchor}）`)
        }
      } else {
        ElMessage.warning('证据链接指向的文件不在本案卷宗中（可能已移除）')
      }
      router.replace({ query: {} })
    } else {
      const retained = filteredFiles.value.find(file => file.id === selectedFile.value?.id)
      selectedFile.value = retained || filteredFiles.value[0] || null
    }
    loadOcrStates()
    loadDocumentJobs()
  }
  })
}

async function uploadFile() {
  if (uploading.value || mutating.value) return
  const target = caseId.value
  const dir = selectedDir.value === '__all__' ? null : selectedDir.value
  const category = activeCategory.value === 'all' ? 'other' : activeCategory.value

  let selected
  try {
    // 动态 import 在非 Tauri 运行时（浏览器/mock）会直接 reject。
    // 原来没有任何 catch：点"上传文件"什么都不发生，也不报错，
    // 用户只会以为按钮是坏的。
    const { open } = await import('@tauri-apps/plugin-dialog')
    selected = await open({ multiple: true })
  } catch (e) {
    ElMessage.error(e instanceof Error && e.message ? e.message : '无法打开文件选择器')
    return
  }
  if (!selected) return

  await withBusy(uploading, async () => {
    const paths = Array.isArray(selected) ? selected : [selected]
    const result = await casyContext.files.importToCase(target, dir, paths, category)
    if (!result.ok) ElMessage.error(result.error || '文件添加失败')
    else ElMessage.success(`已登记 ${result.data?.length ?? 0} 个文件`)
    await loadFiles()
  })
}

async function deleteFile(file) {
  if (mutating.value) return
  // 注释写着"用户取消：属预期"，但裸 catch 也吃掉确认框没能打开的情况。
  if (!await confirmAction(
    `移除「${file.fileName}」的登记？磁盘文件保留，可从已移除列表恢复。`,
    '移除文件',
    { type: 'warning', confirmButtonText: '移除登记', cancelButtonText: '取消',
      failureHint: '移除确认未能打开，请重试' }
  )) return
  await withBusy(mutating, async () => {
    const result = await casyContext.files.remove(file.id)
    if (result.ok) {
      selectedFile.value = null
      ElMessage.success('已移除登记')
      await loadFiles()
    } else ElMessage.error(result.error || '移除失败')
  })
}

async function restoreFile(file) {
  if (mutating.value) return
  await withBusy(mutating, async () => {
    const result = await casyContext.files.restore(file.id)
    if (!result.ok) return ElMessage.error(result.error || '恢复失败')
    showRemoved.value = false
    activeCategory.value = 'all'
    selectedDir.value = '__all__'
    selectedFile.value = file
    await loadFiles()
    ElMessage.success('文件登记已恢复')
  })
}

async function renameFile(file) {
  if (mutating.value) return
  const target = caseId.value
  // promptAction 已做 trim，且把"输入框没打开"和"用户取消"分开。
  const renamed = await promptAction('文件名', '重命名文件', {
    inputValue: file.fileName, confirmButtonText: '重命名', cancelButtonText: '取消',
    inputValidator: v => !!v?.trim() || '请输入文件名',
    failureHint: '重命名输入框未能打开，请重试',
  })
  if (renamed === null) return
  if (disposed || target !== caseId.value) return
  await withBusy(mutating, async () => {
    const result = await casyContext.files.applyRenames(target, [{ id: file.id, newName: renamed }])
    if (!result.ok) return ElMessage.error(result.error || '重命名失败')
    const warning = result.data?.find(item => item.warning)?.warning
    if (warning) ElMessage.warning(warning)
    else ElMessage.success('文件已重命名')
    await loadFiles()
  })
}

function openMove(ids) {
  moveIds.value = [...ids]
  moveDir.value = selectedDir.value === '__all__' ? '' : selectedDir.value
  moveOpen.value = true
}

async function moveFiles() {
  if (mutating.value) return
  await withBusy(mutating, async () => {
    const result = await casyContext.files.move(caseId.value, moveIds.value, moveDir.value || null)
    if (!result.ok) return ElMessage.error(result.error || '移动失败')
    const warning = result.data?.find(item => item.warning)?.warning
    if (warning) ElMessage.warning(warning)
    else ElMessage.success(`已移动 ${result.data?.length || 0} 个文件`)
    selectedDir.value = moveDir.value
    selectedIds.value = []
    moveOpen.value = false
    await loadFiles()
  })
}

async function createDirectory() {
  if (mutating.value) return
  const target = caseId.value
  const parent = selectedDir.value === '__all__' ? '' : selectedDir.value
  const created = await promptAction('文件夹名称', '新建文件夹', {
    confirmButtonText: '新建', cancelButtonText: '取消',
    failureHint: '新建文件夹输入框未能打开，请重试',
  })
  if (created === null) return
  if (disposed || target !== caseId.value) return
  await withBusy(mutating, async () => {
    const result = await casyContext.files.createSubdir(target, parent || null, created)
    if (!result.ok) return ElMessage.error(result.error || '新建文件夹失败')
    await loadFiles()
    if (!disposed && target === caseId.value) selectedDir.value = [parent, created.trim()].filter(Boolean).join('/')
  })
}

/** O7：文件轻量元数据（备注/文档日期/关键词） */
/** C5：当前所选目录的用途说明 */
const currentDirPurpose = computed(() => {
  if (selectedDir.value === '__all__') return ''
  return directories.value.find((dir) => dir.relPath === selectedDir.value)?.purpose || ''
})

const metaForm = ref({ documentDate: '', summary: '', keywords: '' })
const metaSaving = ref(false)
// 用户在"备注/关键词/文档日期"里输入到一半时，3 秒轮询中的 loadFiles() 会用
// 后端旧值把表单覆盖掉：loadFiles 结束时 selectedFile 被换成一个**新对象**
// （哪怕 id 没变），下面那个 watch(selectedFile) 随即用 file.knowledgeSummary
// 等字段重置 metaForm——于是备注框里打字超过 3 秒就被吞回去，而 OCR 任务
// 运行期间轮询恰好最活跃。保存失败时更糟：错误提示还在，用户已经打完的字
// 却被后端旧值冲掉。
//
// 用 metaDirty 挡住"同一个文件"的刷新；换文件、保存成功后照常重新装载。
const metaDirty = ref(false)

watch(selectedFile, (file, prev) => {
  if (!file) return
  if (metaDirty.value && file.id === prev?.id) return
  metaDirty.value = false
  metaForm.value = {
    documentDate: file.documentDate || '',
    summary: file.knowledgeSummary || '',
    keywords: file.knowledgeKeywords || '',
  }
  if (file) void loadJobVersions(file.id)
}, { immediate: true })

async function saveMeta() {
  const file = selectedFile.value
  if (!file) return
  await withBusy(metaSaving, async () => {
    const result = await casyContext.files.setMeta(file.id, {
      documentDate: metaForm.value.documentDate || null,
      summary: metaForm.value.summary || null,
      keywords: metaForm.value.keywords || null,
    })
    if (!result.ok) { ElMessage.error(result.error || '保存元数据失败'); return }
    // 保存成功后才让随后的 loadFiles() 用服务端值重置表单；失败时保持
    // metaDirty，用户打完的字不会被轮询冲掉，可以改完再存。
    metaDirty.value = false
    await loadFiles()
  })
}

async function changeCategory(file, value) {
  if (mutating.value) return
  await withBusy(mutating, async () => {
    const result = await casyContext.files.setCategory(file.id, value)
    if (!result.ok) return ElMessage.error(result.error || '修改分类失败')
    await loadFiles()
  })
}

function toggleSelection(id, checked) {
  selectedIds.value = checked ? [...new Set([...selectedIds.value, id])] : selectedIds.value.filter(value => value !== id)
}

function showRemovedFiles() {
  showRemoved.value = true
  selectedIds.value = []
  selectedFile.value = filteredFiles.value[0] || null
}

async function openFile(file) {
  const result = await casyContext.files.openDefault(file.filePath)
  if (!result.ok) ElMessage.error(result.error || '打开失败')
}

async function revealFile(file) {
  const result = await casyContext.files.reveal(file.filePath)
  if (!result.ok) ElMessage.error(result.error || '定位失败')
}

function formatSize(bytes) {
  if (bytes === null || bytes === undefined) return '未知大小'
  if (bytes < 1024) return bytes + ' B'
  if (bytes < 1024 * 1024) return (bytes / 1024).toFixed(1) + ' KB'
  return (bytes / (1024 * 1024)).toFixed(1) + ' MB'
}

function formatDate(value) {
  if (!value) return '未记录'
  return String(value).replace('T', ' ').slice(0, 16)
}

function fileExtension(file) {
  const source = file?.fileType || file?.fileName?.split('.').pop() || ''
  return String(source).replace('.', '').toUpperCase() || 'FILE'
}

function fileTone(file) {
  const extension = fileExtension(file).toLowerCase()
  if (extension === 'pdf') return 'pdf'
  if (['png', 'jpg', 'jpeg', 'gif', 'webp'].includes(extension)) return 'image'
  if (['doc', 'docx', 'wps', 'rtf'].includes(extension)) return 'document'
  if (['zip', 'rar', '7z'].includes(extension)) return 'archive'
  return 'other'
}

const categoryCounts = computed(() => {
  const counts = { all: files.value.length }
  for (const category of categories.slice(1)) {
    counts[category.key] = files.value.filter(file => file.category === category.key).length
  }
  return counts
})

const filteredFiles = computed(() => {
  const query = fileSearch.value.trim().toLowerCase()
  const directory = directories.value.find(dir => dir.relPath === selectedDir.value)?.absolutePath?.replaceAll('\\', '/')
  const list = (showRemoved.value ? removedFiles.value : files.value).filter(file => {
    const matchesCategory = showRemoved.value || activeCategory.value === 'all' || file.category === activeCategory.value
    const normalized = file.filePath.replaceAll('\\', '/')
    const matchesDir = showRemoved.value || selectedDir.value === '__all__' || normalized.slice(0, normalized.lastIndexOf('/')) === directory
    // X1：高级筛选里的分类与目录（与左侧导航的分类/目录筛选是"或"关系，任一命中即可）
    const matchesAdvCategory = !categoryFilter.value || file.category === categoryFilter.value
    const matchesAdvDir = !dirFilter.value || normalized.slice(0, normalized.lastIndexOf('/')) === directories.value.find(dir => dir.relPath === dirFilter.value)?.absolutePath?.replaceAll('\\', '/')
    const matchesSearch = !query || file.fileName?.toLowerCase().includes(query)
    return matchesCategory && matchesDir && matchesAdvCategory && matchesAdvDir && matchesSearch
  })
  // X1：排序（原先列表序即后端序）
  const sorted = list.slice()
  if (fileSort.value === 'oldest') sorted.sort((a, b) => String(a.createdAt || '').localeCompare(String(b.createdAt || '')))
  else if (fileSort.value === 'name') sorted.sort((a, b) => String(a.fileName || '').localeCompare(String(b.fileName || ''), 'zh-CN'))
  else if (fileSort.value === 'size') sorted.sort((a, b) => Number(b.fileSize || 0) - Number(a.fileSize || 0))
  else sorted.sort((a, b) => String(b.createdAt || '').localeCompare(String(a.createdAt || '')))
  return sorted
})

function categoryLabel(key) {
  return categories.find(category => category.key === key)?.label || key || '未分类'
}

function onCategoryChange(key) {
  showRemoved.value = false
  selectedIds.value = []
  activeCategory.value = key
  selectedFile.value = filteredFiles.value[0] || null
}

watch(selectedDir, () => { selectedIds.value = []; selectedFile.value = filteredFiles.value[0] || null })
watch(() => route.query.select, id => { if (id) loadFiles() })
watch(caseId, () => {
  files.value = []; removedFiles.value = []; directories.value = []; selectedIds.value = []
  selectedFile.value = null; caseData.value = null; documentJobs.value = {}; ocrStates.value = {}
  caseError.value = ''
  selectedDir.value = '__all__'; activeCategory.value = 'all'; showRemoved.value = false; moveOpen.value = false
  loadCase(); loadFiles()
}, { immediate: true })

onMounted(() => {
  searchCaseChoices()
  loadDocumentEngine()
  let polling = false
  documentPollTimer = window.setInterval(async () => {
    if (polling || disposed) return
    // Idle pages should not keep two IPC calls every 3s forever.
    const jobs = Object.values(documentJobs.value)
    const hasActive = jobs.some(job => job.status === 'running' || job.status === 'queued')
    if (!hasActive && jobs.length > 0 && !route.query.select) {
      // Stretch idle polling instead of hammering IPC; still refresh occasionally.
      if (Date.now() - lastIdlePoll < 30_000) return
    }
    lastIdlePoll = Date.now()
    polling = true
    try {
      const before = JSON.stringify(Object.values(documentJobs.value).map(job => [job.id, job.status, job.searchablePdfPath]))
      await loadDocumentJobs()
      await loadOcrStates()
      if (before !== JSON.stringify(Object.values(documentJobs.value).map(job => [job.id, job.status, job.searchablePdfPath]))) await loadFiles()
    } finally {
      polling = false
    }
  }, 3000)
})
onUnmounted(() => { disposed = true; ++loadRevision; if (documentPollTimer) window.clearInterval(documentPollTimer) })
</script>

<template>
  <div class="case-files-view" v-loading="loading">
    <header class="workspace-header">
      <div class="workspace-identity">
        <button class="back-button" type="button" aria-label="返回来源页面" @click="returnToOrigin">
          <el-icon><ArrowLeft /></el-icon>
        </button>
        <div>
          <div class="workspace-eyebrow">案件卷宗</div>
          <div class="workspace-title-row">
            <h1>卷宗</h1>
            <el-select :model-value="caseId || undefined" filterable remote :remote-method="searchCaseChoices" :loading="caseChoiceLoading" placeholder="选择或搜索案件" aria-label="选择卷宗所属案件" class="dossier-case-picker" @change="chooseCase">
              <el-option v-if="caseData && !caseChoices.some(item => item.id === caseId)" :value="caseId" :label="caseData.caseName" />
              <el-option v-for="item in caseChoices" :key="item.id" :value="item.id" :label="[item.internalNo || item.caseNo, item.caseName].filter(Boolean).join(' · ')" />
            </el-select>
            <span v-if="caseData?.caseNo" class="case-number">{{ caseData.caseNo }}</span>
          </div>
        </div>
      </div>

      <div class="workspace-actions">
        <!-- X1：共享列表工具栏；卷宗特有的目录选择与上传等走 actions 插槽 -->
        <ListToolbar
          :query="fileSearch"
          :sort="fileSort"
          :sort-options="FILE_SORT_OPTIONS"
          search-placeholder="搜索当前卷宗"
          advanced-key="files"
          :total-label="`${filteredFiles.length} 项`"
          @update:query="fileSearch = $event"
          @update:sort="fileSort = $event"
        >
          <template #actions>
            <ViewSchemePicker module-key="files" :state="fileViewState" @apply="applyFileViewScheme" />
            <el-button :disabled="!caseId" @click="loadFiles" circle title="刷新文件" aria-label="刷新文件">
              <el-icon><Refresh /></el-icon>
            </el-button>
            <el-button type="primary" plain @click="showReasoningPanel = true" class="deep-search-btn" :disabled="!caseId || showRemoved">
              <el-icon><Search /></el-icon> 卷宗检索
            </el-button>
            <el-button type="primary" @click="uploadFile" :loading="uploading" :disabled="!caseId || mutating || showRemoved">
              <el-icon><Upload /></el-icon>
              上传文件
            </el-button>
          </template>
          <template #advanced>
            <span class="advanced-label">分类</span>
            <el-select v-model="categoryFilter" size="small" clearable placeholder="全部分类" style="width: 150px" aria-label="按分类筛选">
              <el-option v-for="item in categories.slice(1)" :key="item.key" :value="item.key" :label="item.label" />
            </el-select>
            <span class="advanced-label">目录</span>
            <el-select v-model="dirFilter" size="small" clearable filterable placeholder="所有文件夹" style="width: 180px" aria-label="按目录筛选">
              <el-option v-for="dir in directories" :key="dir.relPath" :value="dir.relPath" :label="dir.name" />
            </el-select>
            <el-button size="small" text @click="clearFileFilters">重置筛选</el-button>
          </template>
        </ListToolbar>
      </div>
    </header>
    <el-alert v-if="loadError || caseError" :title="[loadError, caseError].filter(Boolean).join('；')" type="error" :closable="false" class="files-load-error"><el-button text @click="loadCase(); loadFiles()">重试</el-button></el-alert>
    <el-alert v-if="caseChoiceError" :title="`案件检索失败：${caseChoiceError}`" type="error" :closable="false" class="files-load-error"><el-button text @click="searchCaseChoices()">重试</el-button></el-alert>

    <div class="files-workbench">
      <aside class="folder-panel">
        <div class="panel-heading">
          <div>
            <span class="panel-kicker">卷宗目录</span>
            <strong>{{ files.length }} 个文件</strong>
          </div>
        </div>

        <div class="directory-picker">
          <el-select v-model="selectedDir" aria-label="卷宗文件夹" :disabled="!caseId || showRemoved" filterable>
            <el-option label="所有文件夹" value="__all__" />
            <el-option v-for="dir in directories" :key="dir.relPath" :label="dir.name" :value="dir.relPath">
              <span class="dir-option">
                <span>{{ dir.name }}</span>
                <small v-if="dir.purpose">{{ dir.purpose }}</small>
              </span>
            </el-option>
          </el-select>
          <el-button :icon="FolderAdd" :disabled="!caseId || mutating || showRemoved" title="新建文件夹" aria-label="新建文件夹" @click="createDirectory" />
        </div>
        <!-- C5：当前目录的用途说明（内置目录有既定用途；自建模板可写 description） -->
        <p v-if="currentDirPurpose" class="dir-purpose">{{ currentDirPurpose }}</p>

        <nav class="folder-list" aria-label="文件分类">
          <button
            v-for="category in categories"
            :key="category.key"
            type="button"
            :class="['folder-item', { active: !showRemoved && activeCategory === category.key }]"
            @click="onCategoryChange(category.key)"
          >
            <el-icon><component :is="category.icon" /></el-icon>
            <span>{{ category.label }}</span>
            <small>{{ categoryCounts[category.key] || 0 }}</small>
          </button>
          <button type="button" :class="['folder-item', { active: showRemoved }]" @click="showRemovedFiles">
            <el-icon><RefreshLeft /></el-icon><span>已移除登记</span><small>{{ removedFiles.length }}</small>
          </button>
        </nav>
      </aside>

      <main class="file-index">
        <div class="index-heading">
          <div>
            <span class="panel-kicker">{{ currentCategory.label }}</span>
            <strong>{{ filteredFiles.length }} 项</strong>
          </div>
          <el-button text :icon="Refresh" :loading="filesLoading" title="刷新" @click="loadFiles" />
        </div>
        <div v-if="!showRemoved && filteredFiles.length" class="selection-actions">
          <el-checkbox :model-value="filteredFiles.every(file => selectedIds.includes(file.id))" :indeterminate="selectedIds.length > 0 && !filteredFiles.every(file => selectedIds.includes(file.id))" aria-label="选择全部文件" @change="checked => selectedIds = checked ? filteredFiles.map(file => file.id) : []" />
          <span>{{ selectedIds.length ? `已选择 ${selectedIds.length} 项` : `${filteredFiles.length} 项` }}</span>
          <el-button v-if="selectedIds.length" :icon="FolderOpened" size="small" :disabled="mutating" @click="openMove(selectedIds)">移动</el-button>
          <el-button v-if="selectedIds.length" :icon="Reading" size="small" type="primary" plain :loading="batchOcrBusy" @click="batchOcr">批量识别 {{ selectedIds.length }}</el-button>
        </div>

        <div v-if="filteredFiles.length" class="file-list" v-loading="filesLoading">
          <div
            v-for="file in filteredFiles"
            :key="file.id"
            role="button"
            tabindex="0"
            :class="['file-row', { selected: selectedFile?.id === file.id }]"
            @click="selectFile(file)"
            @dblclick="openFile(file)"
            @keydown.enter.self="selectFile(file)"
          >
            <el-checkbox v-if="!showRemoved" :model-value="selectedIds.includes(file.id)" :aria-label="`选择 ${file.fileName}`" @click.stop @change="checked => toggleSelection(file.id, checked)" />
            <span v-else class="removed-mark"><RefreshLeft /></span>
            <span :class="['file-mark', fileTone(file)]">{{ fileExtension(file).slice(0, 4) }}</span>
            <span class="file-copy">
              <strong>
                {{ file.fileName }}
                <span
                  v-if="!showRemoved && ocrBadge(file)"
                  :class="['ocr-badge', ocrBadge(file).cls]"
                  :title="ocrBadge(file).tip"
                >{{ ocrBadge(file).label }}</span>
                <span
                  v-if="!showRemoved && indexBadge(file)"
                  :class="['ocr-badge', 'ocr-badge--index', indexBadge(file).cls]"
                  :title="indexBadge(file).tip"
                >{{ indexBadge(file).label }}</span>
              </strong>
              <small>{{ categoryLabel(file.category) }} · {{ formatDate(file.createdAt) }}</small>
            </span>
            <span class="file-size">{{ formatSize(file.fileSize) }}</span>
          </div>
        </div>

        <!-- 加载中不能显示空态。原来 `v-if="filteredFiles.length" / v-else` 二分：
             首屏或点刷新时 filesLoading 为真而 filteredFiles 还是空的，
             于是先渲染"这个目录还是空的"——用户读到"本案卷没有文件"，
             下一步数据才到。更糟的是读取失败时，顶部的错误条和这句
             "还是空的"同屏出现，自相矛盾。 -->
        <div v-else-if="filesLoading || loading" class="file-empty">
          <div class="empty-icon"><el-icon><Document /></el-icon></div>
          <p class="file-empty-hint" role="status">正在读取卷宗…</p>
        </div>

        <div v-else-if="loadError || caseError" class="file-empty">
          <div class="empty-icon"><el-icon><Document /></el-icon></div>
          <p class="file-empty-hint">卷宗读取失败，暂时看不到文件列表</p>
        </div>

        <div v-else class="file-empty">
          <div class="empty-icon"><el-icon><Document /></el-icon></div>
          <EmptyState :type="fileSearch ? 'search' : 'custom'" compact
            :title="fileSearch ? '没有匹配的文件' : '这个目录还是空的'"
            :action-text="fileSearch ? '清除搜索' : ''" :hide-action="!fileSearch" @action="fileSearch = ''" />
        </div>
      </main>

      <aside ref="fileInspector" class="file-inspector">
        <template v-if="selectedFile">
          <div class="inspector-preview">
            <span :class="['preview-mark', fileTone(selectedFile)]">{{ fileExtension(selectedFile).slice(0, 4) }}</span>
            <strong>{{ selectedFile.fileName }}</strong>
            <span>{{ formatSize(selectedFile.fileSize) }}</span>
          </div>

          <div class="inspector-section">
            <span class="panel-kicker">文件信息</span>
            <dl>
              <div><dt>分类</dt><dd><el-select v-if="!showRemoved" :model-value="selectedFile.category" size="small" aria-label="文件分类" :disabled="mutating" @change="value => changeCategory(selectedFile, value)"><el-option v-for="item in categories.slice(1)" :key="item.key" :label="item.label" :value="item.key" /></el-select><span v-else>{{ categoryLabel(selectedFile.category) }}</span></dd></div>
              <div><dt>类型</dt><dd>{{ fileExtension(selectedFile) }}</dd></div>
              <div><dt>登记时间</dt><dd>{{ formatDate(selectedFile.createdAt) }}</dd></div>
              <div><dt>文档日期</dt><dd><el-date-picker v-model="metaForm.documentDate" size="small" type="date" value-format="YYYY-MM-DD" clearable placeholder="未设置" aria-label="文档日期" :disabled="metaSaving" @change="saveMeta" /></dd></div>
              <div><dt>备注</dt><dd><el-input v-model="metaForm.summary" size="small" type="textarea" :autosize="{ minRows: 1, maxRows: 4 }" placeholder="这份材料的关键内容或待办" aria-label="文件备注" :disabled="metaSaving" @input="metaDirty = true" @blur="saveMeta" /></dd></div>
              <div><dt>关键词</dt><dd><el-input v-model="metaForm.keywords" size="small" placeholder="逗号分隔，供检索" aria-label="文件关键词" :disabled="metaSaving" @input="metaDirty = true" @blur="saveMeta" /></dd></div>
            </dl>
          </div>

          <div class="inspector-section source-section">
            <span class="panel-kicker">来源路径</span>
            <p>{{ selectedFile.filePath }}</p>
          </div>

          <div v-if="!showRemoved && isOcrCandidateFile(selectedFile)" class="inspector-section">
            <span class="panel-kicker">文档识别</span>
            <div class="ocr-status-row">
              <span
                v-if="ocrBadge(selectedFile)"
                :class="['ocr-badge', ocrBadge(selectedFile).cls]"
                :title="ocrBadge(selectedFile).tip"
              >{{ ocrBadge(selectedFile).label }}</span>
              <span v-if="ocrStates[selectedFile.id]?.hasText" class="ocr-has-text">已提取文本</span>
            </div>
            <p v-if="!isTextDocument(selectedFile) && documentEngine && !documentEngine.available" class="ocr-engine-warning">
              引擎未就绪：{{ documentEngine.missing?.join('、') || documentEngine.error }}<el-button text size="small" class="ocr-engine-retry" :loading="engineBusy" @click="refreshEngine">重新检测</el-button>
            </p>
            <p v-if="documentEngine?.provider" class="ocr-provider-line">
              识别方式：
              <strong>{{ documentEngine.provider === 'myna' ? `远端 Myna（${documentEngine.providerEndpoint || '未配置地址'}）` : '内置引擎（本地）' }}</strong>
              <span v-if="documentEngine.provider === 'myna' && !documentEngine.available" class="ocr-provider-fallback"> · 远端不可用，请确认 Myna 服务已启动</span>
            </p>
            <p v-if="documentJobs[selectedFile.id]?.status === 'running'" class="ocr-processing-detail">
              {{ documentPhase(documentJobs[selectedFile.id].phase) }}
              <template v-if="documentJobs[selectedFile.id].totalPages"> · {{ documentJobs[selectedFile.id].currentPage }} / {{ documentJobs[selectedFile.id].totalPages }} 页</template>
              · 已用 {{ formatProcessingDuration(documentJobs[selectedFile.id].elapsedSeconds) }}
              <template v-if="documentJobs[selectedFile.id].remainingSeconds != null"> · 预计剩余 {{ formatProcessingDuration(documentJobs[selectedFile.id].remainingSeconds) }}</template>
            </p>
            <p v-if="documentJobs[selectedFile.id]?.errorMessage" class="ocr-engine-error">
              {{ documentJobs[selectedFile.id].errorMessage }}
            </p>
            <!-- O5：校订版本链 -->
            <div v-if="jobVersions.length > 1" class="version-chain">
              <span class="panel-kicker">识别版本（{{ jobVersions.length }}）</span>
              <ol class="version-list">
                <li v-for="job in jobVersions" :key="job.id" :class="{ active: job.pinned }">
                  <span class="version-engine">{{ job.engine === 'paddle-onnx-corrected' ? '校订版' : '原始 OCR' }}</span>
                  <span class="version-time">{{ formatDate(job.createdAt) }}</span>
                  <el-button v-if="!job.pinned" text size="small" :loading="versionBusy" @click="pinVersion(job)">回退到此版</el-button>
                  <el-tag v-else size="small" type="success">当前生效</el-tag>
                </li>
              </ol>
              <p class="version-note">回退只是切换读取哪个版本，不会删除任何版本；切换后全文检索索引会重建。</p>
            </div>
          </div>

          <!-- W4: 跨模块双链反链（谁引用了这份文件） -->
          <div class="inspector-section">
            <BacklinksPanel target-type="file" :target-id="selectedFile.id" />
          </div>

          <div class="inspector-actions">
            <el-button v-if="showRemoved" type="primary" :icon="RefreshLeft" :loading="mutating" @click="restoreFile(selectedFile)">恢复登记</el-button>
            <template v-else>
            <el-button type="primary" @click="openFile(selectedFile)">打开文件</el-button>
            <el-button :icon="EditPen" :disabled="mutating" @click="renameFile(selectedFile)">重命名</el-button>
            <el-button :icon="FolderOpened" :disabled="mutating" @click="openMove([selectedFile.id])">移动到文件夹</el-button>
            <el-button :icon="Reading" :loading="knowledgeBusy" @click="saveFileAsKnowledge(selectedFile)">存为知识</el-button>
            <el-button
              v-if="isOcrCandidateFile(selectedFile)"
              :loading="!!ocrBusy[selectedFile.id]"
              :disabled="['queued', 'running'].includes(documentJobs[selectedFile.id]?.status)"
              @click="ocrNow(selectedFile)"
            >{{ isTextDocument(selectedFile) ? '提取正文并索引' : '开始识别并生成可搜索 PDF' }}</el-button>
            <el-button
              v-if="['queued', 'running'].includes(documentJobs[selectedFile.id]?.status)"
              :icon="Close"
              @click="cancelDocument(selectedFile)"
            >取消处理</el-button>
            <el-button
              v-if="documentJobs[selectedFile.id]?.searchablePdfPath"
              type="success"
              plain
              @click="openSearchablePdf(selectedFile)"
            >打开可搜索 PDF</el-button>
            <el-button
              v-if="documentJobs[selectedFile.id]?.markdownPath"
              :icon="Document"
              @click="sourceViewer={fileId:selectedFile.id,jobId:documentJobs[selectedFile.id].id};sourceViewerOpen=true"
            >对照阅读</el-button>
            <el-button
              v-if="documentJobs[selectedFile.id]?.markdownPath"
              :icon="Document"
              @click="openMarkdownBackup(selectedFile)"
            >打开 Markdown 备份</el-button>
            <el-button
              v-if="['failed', 'cancelled', 'completed'].includes(documentJobs[selectedFile.id]?.status)"
              type="warning"
              plain
              @click="retryDocument(selectedFile)"
            >{{ documentJobs[selectedFile.id]?.status === 'completed' ? '重新识别（保留旧版）' : '重试' }}</el-button>
            <el-button
              v-if="ocrStates[selectedFile.id]?.hasText"
              text
              type="primary"
              @click="viewOcrText(selectedFile)"
            >查看文本</el-button>
            <el-button text :icon="FolderOpened" @click="revealFile(selectedFile)">在访达中显示</el-button>
            <el-button text type="danger" :disabled="mutating" @click="deleteFile(selectedFile)">移除登记</el-button>
            </template>
          </div>
        </template>

        <div v-else class="inspector-empty">
          <div class="empty-icon"><el-icon><Files /></el-icon></div>
          <strong>选择一个文件</strong>
        </div>
      </aside>
    </div>
    <el-dialog v-model="moveOpen" title="移动文件" width="min(480px, calc(100vw - 32px))" :close-on-click-modal="!mutating" :show-close="!mutating">
      <el-form label-position="top"><el-form-item :label="`目标文件夹 · ${moveIds.length} 个文件`"><el-select v-model="moveDir" filterable aria-label="移动目标文件夹" style="width:100%" :disabled="mutating"><el-option v-for="dir in directories" :key="dir.relPath" :value="dir.relPath" :label="dir.name" /></el-select></el-form-item></el-form>
      <template #footer><el-button :disabled="mutating" @click="moveOpen = false">取消</el-button><el-button type="primary" :loading="mutating" @click="moveFiles">移动</el-button></template>
    </el-dialog>
    
    <el-dialog v-model="ocrTextDialog" :title="`OCR 文本 · ${ocrTextTitle}`" width="min(640px, calc(100vw - 32px))">
      <pre class="ocr-text-view">{{ ocrTextContent }}</pre>
      <template #footer>
        <el-button @click="ocrTextDialog = false">关闭</el-button>
      </template>
    </el-dialog>

    <DocumentSourceViewer v-if="sourceViewer" v-model="sourceViewerOpen" :file-id="sourceViewer.fileId" :job-id="sourceViewer.jobId" />
    <ReasoningSearchPanel
      v-model="showReasoningPanel" 
      :caseId="caseId" 
      :files="files"
    />
  </div>
</template>

<style scoped>
.directory-picker{display:flex;gap:6px;padding:0 12px 12px;min-width:0}.directory-picker .el-select{min-width:0;flex:1}.directory-picker .el-button{margin:0;padding:8px}
.selection-actions{display:flex;gap:10px;align-items:center;padding:8px 14px;border-bottom:1px solid var(--c-border);font-size:12px;color:var(--c-text-secondary)}.selection-actions span{margin-right:auto}
.removed-mark svg{width:16px;color:var(--c-text-secondary)}.files-load-error{margin-bottom:12px}
/* Stitch v4.1.1: 目录、文件索引、详情三栏工作台 */
.case-files-view {
  width: min(1420px, 100%);
  min-height: calc(100vh - 82px);
  margin: 0 auto;
  padding: 28px 28px 32px;
  color: var(--c-text);
}

.workspace-header, .workspace-identity, .workspace-title-row, .workspace-actions,
.panel-heading, .index-heading { display: flex; align-items: center; }
.workspace-header { justify-content: space-between; gap: 24px; margin-bottom: 18px; }
.workspace-identity { gap: 12px; min-width: 0; }
.workspace-title-row { gap: 10px; min-width: 0; }
.workspace-title-row h1 {
  margin: 2px 0 0; overflow: hidden; color: var(--c-text); font-size: 20px;
  font-weight: 650; letter-spacing: 0; text-overflow: ellipsis; white-space: nowrap;
}
.workspace-eyebrow, .panel-kicker {
  display: block; color: var(--c-text-secondary); font-size: 10px; font-weight: 650;
  letter-spacing: 0; text-transform: uppercase;
}
.case-number {
  padding: 3px 7px; border: 1px solid var(--c-border); border-radius: 4px;
  color: var(--c-text-secondary); font-family: var(--font-mono); font-size: 10px;
}
.back-button {
  display: grid; width: 30px; height: 30px; padding: 0; border: 1px solid var(--c-border);
  border-radius: 50%; background: var(--c-surface); color: var(--c-text-regular); cursor: pointer; place-items: center;
}
.back-button:hover { border-color: var(--c-primary); color: var(--c-primary); }
.workspace-actions { flex-shrink: 0; gap: 8px; }
.deep-search-btn { font-weight: 600; }
.deep-search-btn .el-icon { margin-right: 4px; font-size: 16px; }

.files-workbench {
  display: grid; grid-template-columns: 224px minmax(360px, 1fr) 316px;
  min-height: min(720px, calc(100vh - 170px)); overflow: hidden;
  border: 1px solid var(--c-border); border-radius: 8px; background: var(--c-surface);
}
.folder-panel, .file-index, .file-inspector { min-width: 0; background: var(--c-surface); }
.folder-panel, .file-index { border-right: 1px solid var(--c-border); }
.folder-panel { display: flex; flex-direction: column; }
.panel-heading, .index-heading {
  min-height: 62px; justify-content: space-between; padding: 12px 16px;
  border-bottom: 1px solid var(--c-border);
}
.panel-heading strong, .index-heading strong { display: block; margin-top: 3px; font-size: 13px; font-weight: 600; }
.folder-list { padding: 8px; }
.folder-item {
  display: grid; grid-template-columns: 18px 1fr auto; width: 100%; min-height: 38px;
  align-items: center; gap: 8px; padding: 0 10px; border: 1px solid transparent;
  border-radius: 6px; background: transparent; color: var(--c-text-regular); cursor: pointer;
  font-size: 12.5px; text-align: left;
}
.folder-item:hover { background: var(--c-bg-hover); }
.folder-item.active {
  border-color: var(--c-primary-lighter); background: var(--c-primary-light);
  color: var(--c-primary); font-weight: 600;
}
.folder-item small { color: var(--c-text-secondary); font-family: var(--font-mono); }
.folder-note {
  display: flex; align-items: center; gap: 7px; margin: auto 14px 14px; padding-top: 12px;
  border-top: 1px solid var(--c-border-light); color: var(--c-text-secondary); font-size: 10.5px;
}
.status-dot { width: 6px; height: 6px; border-radius: 50%; background: var(--c-success); }

.file-index { display: flex; flex-direction: column; }
.file-list { padding: 6px 0; }
.file-row {
  display: grid; grid-template-columns: 20px 38px minmax(0, 1fr) auto; width: 100%; box-sizing: border-box;
  align-items: center; gap: 11px; padding: 10px 16px; border: 0;
  border-left: 2px solid transparent; background: transparent; color: inherit; cursor: pointer; text-align: left;
}
.file-row + .file-row { border-top: 1px solid var(--c-border-light); }
.file-row:hover { background: var(--c-bg-hover); }
.file-row.selected { border-left-color: var(--c-primary); background: var(--c-primary-light); }
.file-mark, .preview-mark {
  display: grid; border: 1px solid var(--c-border); border-radius: 6px; background: var(--c-bg-muted);
  color: var(--c-text-secondary); font-family: var(--font-mono); font-weight: 700; place-items: center;
}
.file-mark { width: 36px; height: 42px; font-size: 9px; }
.preview-mark { width: 64px; height: 78px; font-size: 12px; }
.file-mark.pdf, .preview-mark.pdf { border-color: var(--c-danger-lighter); background: var(--c-danger-light); color: var(--c-danger); }
.file-mark.document, .preview-mark.document { border-color: var(--c-primary-lighter); background: var(--c-primary-light); color: var(--c-primary); }
.file-mark.image, .preview-mark.image { border-color: var(--c-success-lighter); background: var(--c-success-light); color: var(--c-success); }
.file-mark.archive, .preview-mark.archive { border-color: var(--c-warning-lighter); background: var(--c-warning-light); color: var(--c-warning); }
.file-copy { min-width: 0; }
.file-copy strong, .file-copy small { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.file-copy strong { color: var(--c-text); font-size: 12.5px; font-weight: 600; }
.file-copy small { margin-top: 4px; color: var(--c-text-secondary); font-size: 10.5px; }
.file-size { color: var(--c-text-secondary); font-family: var(--font-mono); font-size: 10.5px; }

.file-empty, .inspector-empty {
  display: flex; flex: 1; min-height: 260px; align-items: center; justify-content: center;
  flex-direction: column; gap: 7px; padding: 32px; color: var(--c-text-secondary); text-align: center;
}
.file-empty strong, .inspector-empty strong { color: var(--c-text-regular); font-size: 13px; }
.file-empty span, .inspector-empty span { max-width: 260px; font-size: 11px; line-height: 1.6; }
.empty-icon { display: grid; width: 38px; height: 38px; border-radius: 8px; background: var(--c-bg-muted); place-items: center; }

.file-inspector { display: flex; flex-direction: column; }
.inspector-preview {
  display: flex; min-height: 230px; align-items: center; justify-content: center; flex-direction: column;
  gap: 9px; padding: 24px; border-bottom: 1px solid var(--c-border); background: var(--c-bg-muted); text-align: center;
}
.inspector-preview strong { max-width: 250px; font-size: 13px; word-break: break-word; }
.inspector-preview > span:last-child { color: var(--c-text-secondary); font-family: var(--font-mono); font-size: 10.5px; }
.inspector-section { padding: 15px 16px; border-bottom: 1px solid var(--c-border); }
.inspector-section dl { margin: 9px 0 0; }
.inspector-section dl > div { display: grid; grid-template-columns: 76px minmax(0, 1fr); gap: 8px; padding: 6px 0; }
.inspector-section dt { color: var(--c-text-secondary); font-size: 10.5px; }
.inspector-section dd { margin: 0; color: var(--c-text-regular); font-size: 11px; text-align: right; }
.source-section p {
  margin: 9px 0 0; color: var(--c-text-secondary); font-family: var(--font-mono);
  font-size: 10px; line-height: 1.55; overflow-wrap: anywhere;
}
.inspector-actions { display: flex; flex-direction: column; align-items: stretch; gap: 3px; padding: 16px; }
.inspector-actions :deep(.el-button + .el-button) { margin-left: 0; }

/* W5 · OCR 状态徽标与文本查看 */
.ocr-badge {
  display: inline-block; margin-left: 6px; padding: 1px 6px; border: 1px solid var(--c-border);
  border-radius: 4px; font-size: 9px; font-weight: 600; line-height: 1.5;
  color: var(--c-text-secondary); background: var(--c-bg-muted); vertical-align: 1px;
}
.ocr-badge--index { margin-left: 4px; border: 1px solid currentColor; background: transparent !important; font-weight: 400; }
.ocr-badge.pending { border-color: var(--c-border); color: var(--c-text-secondary); }
.ocr-badge.processing {
  border-color: var(--c-warning-lighter); background: var(--c-warning-light); color: var(--c-warning);
}
.ocr-badge.completed {
  border-color: var(--c-success-lighter); background: var(--c-success-light); color: var(--c-success);
}
.ocr-badge.failed {
  border-color: var(--c-danger-lighter); background: var(--c-danger-light); color: var(--c-danger);
}
.ocr-status-row { display: flex; align-items: center; gap: 8px; margin-top: 9px; }
.ocr-status-row .ocr-badge { margin-left: 0; }
.ocr-has-text { color: var(--c-text-secondary); font-size: 10.5px; }
.ocr-engine-warning, .ocr-engine-error { margin: 8px 0 0; font-size: 11px; line-height: 1.45; }
.ocr-engine-warning { color: var(--c-warning); }
.ocr-engine-retry { margin-left: 6px; font-size: 11px; vertical-align: baseline; }
.ocr-provider-line { margin: 4px 0 0; font-size: 12px; color: var(--c-text-secondary); }
.ocr-provider-line strong { color: var(--c-text-regular); font-weight: 600; }
.ocr-provider-fallback { color: var(--c-warning); }
.ocr-engine-error { color: var(--c-danger); }
.ocr-text-view {
  max-height: 420px; margin: 0; padding: 12px; overflow: auto; border: 1px solid var(--c-border);
  border-radius: 6px; background: var(--c-bg-muted); color: var(--c-text-regular);
  font-family: var(--font-mono); font-size: 11.5px; line-height: 1.7; white-space: pre-wrap;
  overflow-wrap: anywhere; user-select: text;
}

@media (max-width: 1100px){
  .files-workbench { grid-template-columns: 190px minmax(330px, 1fr); }
  .file-inspector { grid-column: 1 / -1; border-top: 1px solid var(--c-border); scroll-margin-top: 72px; }
  .inspector-preview { min-height: 110px; padding: 16px; }
}

.version-chain { margin-top: 10px; }
.version-list { list-style: none; margin: 6px 0 0; padding: 0; display: flex; flex-direction: column; gap: 4px; }
.version-list li { display: flex; align-items: center; gap: 8px; padding: 4px 8px; border-radius: 4px; font-size: 12px; background: var(--c-bg-subtle); }
.version-list li.active { background: var(--c-success-light); }
.version-engine { font-weight: 600; }
.version-time { color: var(--c-text-secondary); font-variant-numeric: tabular-nums; }
.version-note { margin: 6px 0 0; font-size: 11px; color: var(--c-text-secondary); line-height: 1.6; }
.dir-option { display: flex; flex-direction: column; align-items: flex-start; gap: 2px; }
.dir-option small { font-size: 11px; color: var(--c-text-secondary); line-height: 1.4; }
.dir-purpose { margin: 6px 0 0; font-size: 11px; color: var(--c-text-secondary); line-height: 1.6; }
.advanced-label { font-size: 11px; color: var(--c-text-secondary); }
</style>
