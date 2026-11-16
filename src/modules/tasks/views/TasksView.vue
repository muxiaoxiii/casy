<script setup>
import { useViewMemory } from '../../../composables/useViewMemory'
import ContextMenu from "../../../shared/components/ContextMenu.vue"
import { useContextActions } from "../../../shared/composables/useContextActions"
import { useListNavigation } from "../../../shared/composables/useListNavigation"
const { contextMenu: objectMenu, showContextMenu: showObjectMenu } = useContextActions()

import { ref, computed, nextTick, onMounted, onUnmounted, watch } from 'vue'
import { useRoute, useRouter, onBeforeRouteLeave } from 'vue-router'
import { observeChanges } from '../../../core/observeChanges'
import { casyContext } from '../../../core/plugin/context'
import { deleteTaskOptimistic, completeTaskOptimistic, restoreTaskOptimistic, snoozeTaskWithUndo, canUndo, undoLast } from '../../../core/taskActions'
import { ElMessage, ElMessageBox } from 'element-plus'
import { useFiltersStore } from '../../../stores/filters'
import { AlarmClock, ArrowRight, Box, Calendar, Check, CircleCheck, Clock, Close, Collection, Delete, Edit, Files, Folder, Grid, List, Location, Menu, More, Opportunity, Plus, RefreshLeft, RefreshRight, Search, Select, Rank, Star, Timer, TrendCharts, Warning } from '../../../shared/icons'
import { useTasksStore } from '../../../stores/tasks'
import PerspectiveManager from '../components/PerspectiveManager.vue'
import TaskQuickEditor from '../components/TaskQuickEditor.vue'
import TaskRow from '../components/TaskRow.vue'
import AreasDialog from '../components/AreasDialog.vue'
import StateFeedback from '../../../shared/components/StateFeedback.vue'
import EmptyState from '../../../shared/components/EmptyState.vue'
import ListToolbar from '../../../shared/components/ListToolbar.vue'
import ViewSchemePicker from '../../../shared/components/ViewSchemePicker.vue'
import SkeletonCard from '../../../shared/components/SkeletonCard.vue'
import { VueDraggable } from 'vue-draggable-plus'
import { formatDate } from '../utils/taskDisplay'
import { registerShortcut } from '../../../shared/keyboard'
import { parseWhen } from '../../../shared/nlp/parseWhen'
import { tauriCallSafe } from '../../../core/tauriBridge'
import { emptyEditForm, toEditForm, toSavePayload } from '../utils/taskForm'
import {
  applyTaskCardFilters,
  buildCaseGroupSections,
  buildChildrenMap,
  buildGtdStats,
  buildMatrixQuadrants,
  tasksForPerspective,
  topLevelPerspectiveTasks,
} from '../utils/taskFilter'

// ============================================================
// 1. 状态管理 (直连真实 SQLite 数据库)
// ============================================================
const tasks = ref([])
const cases = ref([])
const areas = ref([])
const loading = ref(false)
const loadError = ref('')
const caseLoadError = ref('')
const areaLoadError = ref('')
const savingTask = ref(false)
const busyTasks = new Set()
const undoAvailable = computed(canUndo)
const undoBusy = ref(false)

// 当前激活的标签页/透视
// 'all' | 'inbox' | 'today' | 'upcoming' | 'multiday' | 'next' | 'waiting' | 'matrix' | 'bycase' | 'completed' | (customId)
const activePerspective = ref('today')
const inspectedTaskId = ref('')
const quickEditors = ref([])
const showAllPerspectives = ref(false)

// 任务搜索与过滤
const searchQuery = ref('')
const selectedContextFilter = ref('all')
const selectedCaseFilter = ref('all')
useViewMemory('tasks', { searchQuery, activePerspective, selectedContextFilter, selectedCaseFilter, showAllPerspectives }, ["#main-content"])

// 抽屉与详情编辑
const showDrawer = ref(false)
const editingTask = ref(null)
const editForm = ref(emptyEditForm())
const originalEditForm = ref('')
let discardPrompt = null
async function canLeaveTaskEditor() {
  if (savingTask.value) return false
  if (!showDrawer.value || JSON.stringify(editForm.value) === originalEditForm.value) return true
  if (!discardPrompt) {
    discardPrompt = ElMessageBox.confirm('任务修改尚未保存。离开后将丢弃这些修改。', '保留任务修改？', {
      type: 'warning', confirmButtonText: '放弃修改', cancelButtonText: '继续编辑',
    }).then(() => true, () => false).finally(() => { discardPrompt = null })
  }
  return discardPrompt
}
async function closeTaskEditor(done) {
  if (await canLeaveTaskEditor()) {
    if (typeof done === 'function') done()
    else showDrawer.value = false
  }
}

// 弹窗状态
const showCreateDialog = ref(false)
const showAreasDialog = ref(false)
const showPerspectiveManager = ref(false)
const editingPerspective = ref(null)

// W2 推迟到…对话框
const showDeferDialog = ref(false)
const deferTargetTask = ref(null)
const planTargetTask = ref(null)
const planDate = ref('')
const showPlanDateDialog = ref(false)
const planSaving = ref(false)
const deferDate = ref('')
const deferSaving = ref(false)

// 快速捕获输入条
const captureInput = ref('')
const capturing = ref(false)
const captureInputRef = ref(null)

// 子任务管理
const expandedParents = ref(new Set())
const newChildText = ref({})

// Store
const tasksStore = useTasksStore()
const filtersStore = useFiltersStore()
const route = useRoute()
const router = useRouter()
const customPerspectives = computed(() => tasksStore.customPerspectives)
const savedFilters = computed(() => filtersStore.filters)

let unregisterKeys = []

// ============================================================
// 2. 丰富全景透视标签定义 (Rich Perspectives)
// ============================================================
const perspectives = [
  { key: 'all', label: '全部待办', icon: List, color: 'var(--c-primary)', desc: '全量待办任务工作台' },
  { key: 'inbox', label: '收件箱', icon: Box, color: '#9BA2AF', desc: '未分类待厘清任务' },
  { key: 'today', label: '今日专注', icon: Calendar, color: '#B4554F', desc: '今日必须推进的重点' },
  { key: 'upcoming', label: '计划排期', icon: Timer, color: '#3E5C9A', desc: '有明确截止或开始日期的任务' },
  { key: 'multiday', label: '跨天专项', icon: TrendCharts, color: '#6C6A9C', desc: '多日连续阶段性任务' },
  { key: 'next', label: '随时行动', icon: ArrowRight, color: '#4C8067', desc: '无依赖可立即执行' },
  { key: 'waiting', label: '等待追踪', icon: Clock, color: '#B0823A', desc: '等待对方回复或委派跟进' },
  { key: 'review', label: '待回顾', icon: RefreshRight, color: 'var(--c-info)', desc: '已到回顾日期的未完成任务' },
  { key: 'deferred', label: '已推迟', icon: AlarmClock, color: '#5B7A9E', desc: '推迟到未来日期的任务，到期自动回归' },
  { key: 'matrix', label: '四象限', icon: Grid, color: '#E6A23C', desc: '重要与紧急度决策看板' },
  { key: 'bycase', label: '按案件', icon: Folder, color: '#409EFF', desc: '按关联案件聚合分类' },
  { key: 'completed', label: '已完成', icon: CircleCheck, color: '#67C23A', desc: '历史归档与复盘' },
]

watch(() => route.query.tab, tab => {
  if (typeof tab === 'string' && perspectives.some(p => p.key === tab)) activePerspective.value = tab
}, { immediate: true })
const metricLabel = computed(() => ({ dueOrOverdue: '到期与逾期', dueToday: '今日到期', waitingOverdue: '等待超时' }[route.query.metric] || ''))
function clearMetric() {
  const { metric, ...query } = route.query
  router.replace({ query })
}

const primaryPerspectiveKeys = ['inbox', 'today', 'upcoming', 'next', 'waiting', 'completed']
const primaryPerspectives = computed(() => primaryPerspectiveKeys.map(key => perspectives.find(p => p.key === key)))
const secondaryPerspectives = computed(() => perspectives.filter(p => !primaryPerspectiveKeys.includes(p.key)))
const currentPerspective = computed(() => perspectives.find(p => p.key === activePerspective.value) || { label: customPerspectives.value.find(p => p.id === activePerspective.value)?.name || '任务', desc: '按你的方式组织工作' })
const capturePreview = computed(() => parseWhen(captureInput.value))
async function flushQuickEditor() { return (await quickEditors.value?.[0]?.saveIfDirty()) !== false }
onBeforeRouteLeave(async () => (await canLeaveTaskEditor()) && (await flushQuickEditor()))
async function inspectTask(task) { if (await flushQuickEditor()) inspectedTaskId.value = inspectedTaskId.value === task.id ? '' : task.id }
async function selectCase(id) { if (!(await flushQuickEditor())) return; selectedCaseFilter.value = id; await switchPerspective('all') }
function advancedTask(task) { inspectedTaskId.value = ''; openDrawer(tasks.value.find(t => t.id === task.id) || task) }

const priorityOptions = [
  { value: 'urgent_important', label: '重要且紧急', color: '#f56c6c' },
  { value: 'important', label: '重要不紧急', color: '#e6a23c' },
  { value: 'urgent', label: '紧急不重要', color: '#409eff' },
  { value: 'normal', label: '普通', color: '#909399' },
]

const contextOptions = [
  { value: 'office', label: '@办公室', icon: Location },
  { value: 'phone', label: '@电话沟通', icon: Clock },
  { value: 'court', label: '@法庭开庭', icon: Folder },
  { value: 'computer', label: '@电脑起草', icon: Edit },
  { value: 'outside', label: '@外出办理', icon: Location },
]

const snoozeOptions = [
  { value: 'tonight', label: '今晚' },
  { value: 'tomorrow', label: '明天' },
  { value: 'weekend', label: '周末' },
  { value: 'next_week', label: '下周' },
]

// ============================================================
// 3. 统计计数计算 (Real Counts)
// ============================================================
const clockNow = ref(new Date())
let dayTimer
const todayStr = computed(() => {
  const d = clockNow.value
  const y = d.getFullYear()
  const m = String(d.getMonth() + 1).padStart(2, '0')
  const day = String(d.getDate()).padStart(2, '0')
  return `${y}-${m}-${day}`
})

const gtdStats = computed(() => buildGtdStats(tasks.value, todayStr.value))

/** 页眉日期标签（跟随 clockNow，跨午夜自动翻页） */
const headerDateLabel = computed(() => clockNow.value.toLocaleDateString('zh-CN', { month: 'long', day: 'numeric', weekday: 'long' }))

// ============================================================
// 4. 当前透视任务流过滤 (Dynamic Filtering)
// ============================================================
const filteredTasks = computed(() => applyTaskCardFilters(
  tasksForPerspective(tasks.value, activePerspective.value, {
    todayStr: todayStr.value,
    // 自定义透视过滤的必须是本视图正在渲染的这份列表。
    // 之前没传，store 只能过滤它自己那份从来没被 TasksView 填过的 tasks，
    // 结果自定义透视恒显示"暂无任务"。
    getCustomTasks: (id) => tasksStore.getTasksByCustomPerspective(id, tasks.value),
  }),
  {
    searchQuery: searchQuery.value,
    contextFilter: selectedContextFilter.value,
    caseFilter: selectedCaseFilter.value,
    areaFilter: areaFilter.value,
    resolveCaseName: getCaseName,
    metric: route.query.metric,
    todayStr: todayStr.value,
  },
))

// Preserve independently actionable children when their parent is outside this perspective/filter.
// 这个文件是 <script setup>（没有 lang="ts"），TS 泛型标注不会被解析：
// `ref<HTMLElement | null>(null)` 会按 JS 求值成 `(ref < HTMLElement) | (null > null)` === 0，
// taskListEl 于是是数字 0 而不是 ref，Vue 每次挂载都警告
// "Template ref used on a non-ref value"。要用类型就先把文件改成 lang="ts"。
const taskListEl = ref(null)
/** T1b：任务多选批量（完成 / 改案件） */
const checkedTaskIds = ref([])
const batchTaskBusy = ref(false)
const allChecked = computed(() => gtdTasks.value.length > 0 && gtdTasks.value.every((task) => checkedTaskIds.value.includes(task.id)))

function toggleTaskCheck(task) {
  checkedTaskIds.value = checkedTaskIds.value.includes(task.id)
    ? checkedTaskIds.value.filter((id) => id !== task.id)
    : [...checkedTaskIds.value, task.id]
}
function toggleAllTasks() {
  checkedTaskIds.value = allChecked.value ? [] : gtdTasks.value.map((task) => task.id)
}

/** 批量完成（X3：逐项成败） */
async function batchCompleteTasks() {
  const ids = checkedTaskIds.value
  if (!ids.length || batchTaskBusy.value) return
  batchTaskBusy.value = true
  const succeeded = []
  const failed = []
  for (const id of ids) {
    const task = tasks.value.find((item) => item.id === id)
    if (!task) continue
    if (task.completed) { succeeded.push(task.taskName); continue }
    const ok = await completeTaskOptimistic(task)
    if (ok) succeeded.push(task.taskName)
    else failed.push({ name: task.taskName, error: '完成失败' })
  }
  batchTaskBusy.value = false
  checkedTaskIds.value = []
  await loadTasks()
  if (!failed.length) { ElMessage.success(`已完成 ${succeeded.length} 项任务`); return }
  ElMessageBox.alert(
    `成功 ${succeeded.length} 项，失败 ${failed.length} 项：\n${failed.map((item) => `· ${item.name}`).join('\n')}`,
    '批量完成结果',
    { confirmButtonText: '知道了', type: 'warning', customClass: 'batch-result-dialog' },
  )
}

/** 批量改案件 */
async function batchMoveTasksToCase() {
  const ids = checkedTaskIds.value
  if (!ids.length || batchTaskBusy.value) return
  if (!batchCaseId.value) { ElMessage.warning('请先选择目标案件'); return }
  batchTaskBusy.value = true
  const succeeded = []
  const failed = []
  for (const id of ids) {
    const task = tasks.value.find((item) => item.id === id)
    if (!task) continue
    const result = await casyContext.tasks.update({ id, caseId: batchCaseId.value })
    if (result.ok) succeeded.push(task.taskName)
    else failed.push({ name: task.taskName, error: result.error || '改案件失败' })
  }
  batchTaskBusy.value = false
  checkedTaskIds.value = []
  await loadTasks()
  if (!failed.length) { ElMessage.success(`已移动 ${succeeded.length} 项任务`); return }
  ElMessageBox.alert(
    `成功 ${succeeded.length} 项，失败 ${failed.length} 项：\n${failed.map((item) => `· ${item.name}：${item.error}`).join('\n')}`,
    '批量改案件结果',
    { confirmButtonText: '知道了', type: 'warning', customClass: 'batch-result-dialog' },
  )
}

// T1：列表排序（此前列表序即后端序，无法按期限/优先级重排）
const taskSort = ref('smart')
const batchCaseId = ref('')
/** X1：高级筛选——按领域过滤 */
const areaFilter = ref('')
const SORT_LABELS = { smart: '智能排序', due: '按截止日', priority: '按优先级', case: '按案件', created: '按创建时间' }
const PRIORITY_RANK = { urgent_important: 0, important: 1, urgent: 2, normal: 3 }
function sortTasks(list) {
  const sorted = list.slice()
  if (taskSort.value === 'due') {
    sorted.sort((a, b) => String(a.dueDate || '9999').localeCompare(String(b.dueDate || '9999')))
  } else if (taskSort.value === 'priority') {
    sorted.sort((a, b) => (PRIORITY_RANK[a.priority] ?? 9) - (PRIORITY_RANK[b.priority] ?? 9))
  } else if (taskSort.value === 'case') {
    sorted.sort((a, b) => String(getCaseName(a) || '').localeCompare(String(getCaseName(b) || '')))
  } else if (taskSort.value === 'created') {
    // 字段名是 createdDate（见 types/index.ts 的 Task）。原实现写 createdAt——
    // 那个字段不存在，于是每个任务的排序值都是 ''，这个排序选项等于没选，
    // 而下拉框里它一直亮着，用户以为列表真的按创建时间排过。
    sorted.sort((a, b) => String(b.createdDate || '').localeCompare(String(a.createdDate || '')))
  } else {
    // 智能：逾期 → 今日 → 优先级 → 截止日
    const rank = (t) => {
      if (t.dueDate && t.dueDate < todayStr.value) return 0
      if (t.dueDate === todayStr.value) return 1
      if (PRIORITY_RANK[t.priority] === 0) return 2
      return 3
    }
    sorted.sort((a, b) => rank(a) - rank(b)
      || (PRIORITY_RANK[a.priority] ?? 9) - (PRIORITY_RANK[b.priority] ?? 9)
      || String(a.dueDate || '9999').localeCompare(String(b.dueDate || '9999')))
  }
  return sorted
}

const gtdTasks = computed(() => {
  if(activePerspective.value==='bycase')return filteredTasks.value
  return sortTasks(topLevelPerspectiveTasks(filteredTasks.value))
})
// 列表键盘流（j/k/Enter/Esc）：GTD 清单视图（bunny 10 第 4 步）
const taskNav = useListNavigation(gtdTasks, {
  onOpen: (task) => inspectTask(task),
  container: taskListEl,
})


// 案件分组视图
const caseGroupSections = computed(() => buildCaseGroupSections(gtdTasks.value, getCaseName))

// 四象限看板数据
// 必须吃 filteredTasks 而不是 tasks：原实现直接喂全量列表，于是四象限视图里
// 搜索框、案件筛选、领域筛选、首页带过来的 ?metric= 全部失效——
// 在列表视图搜"证据"只剩 2 条，切到四象限还是全量，用户会以为筛选被重置了。
const matrixQuadrants = computed(() => buildMatrixQuadrants(filteredTasks.value))

// 子任务映射
const childrenMap = computed(() => buildChildrenMap(tasks.value))

// ============================================================
// 5. 数据加载与持久化
// ============================================================
onMounted(async () => {
  dayTimer = window.setInterval(() => { clockNow.value = new Date() }, 60000)
  // 自定义透视此前只写不读（stores/tasks.ts loadCustomPerspectives 零调用），重启即丢（审查 P1-18d）
  // localStorage 读失败（隐私模式/数据损坏）时必须说出来，不能静默显示成"没有自定义透视"。
  const perspectiveLoadError = tasksStore.loadCustomPerspectives()
  if (perspectiveLoadError) ElMessage.error(`自定义透视读取失败：${perspectiveLoadError}`)
  await loadData()
  filtersStore.loadFilters('tasks')

  openTaskFromRoute()
  applyCaptureIntent()

  unregisterKeys.push(
    registerShortcut('meta+t', () => captureInputRef.value?.focus(), { description: '聚焦快速捕获' }),
    registerShortcut('ctrl+t', () => captureInputRef.value?.focus(), { description: '聚焦快速捕获' }),
    // 撤销上一步删除/稍后等任务操作：接通 taskActions 的 Undo 栈
    registerShortcut('meta+z', () => undoTaskAction(), { description: '撤销上一步任务操作' }),
    registerShortcut('ctrl+z', () => undoTaskAction(), { description: '撤销上一步任务操作' })
  )
})

function openTaskFromRoute() {
  const editId = route.query.edit
  // 修前 `|| loadError.value` 是静默 return：列表读失败时（loadError 有值），
  // 用户从 ⌘K 点一个任务过来，落在任务页、看到一条列表读失败的红条，
  // 而任务抽屉始终不打开，也没有任何解释。说清楚是"列表没读成所以没法定位"，
  // 并把 edit 参数留在 URL 上——修好列表后用户刷新即可恢复意图。
  if (typeof editId !== 'string' || loading.value) return
  if (loadError.value) {
    ElMessage.warning('任务列表读取失败，暂时无法打开该任务；请先重试加载列表')
    return
  }
  const target = tasks.value.find(t => t.id === editId)
  if (target) openDrawer(target)
  else ElMessage.warning('未找到对应任务（可能已被删除）')
  const { edit, ...query } = route.query
  void router.replace({ query })
}
watch(() => route.query.edit, openTaskFromRoute)

/**
 * 从案件详情"新建任务"跳过来时的路由意图。
 *
 * `CaseDetailView.addNewTask()` 推的是 `/tasks?capture=task&caseId=<id>`，而这里修前
 * **一个参数都不读**——点完"新建任务"落到任务页，左侧案件筛选还是上一次留下的
 * （甚至停在"全部案件"），快速捕获框也没有焦点，用户得自己再找一遍这个案件。
 * 与 `?edit=` / `?select=` / `?event=` 同一套口径：**生产者必须用目标视图真的会读的参数。**
 *
 * 两个参数各有明确语义，且消费完就摘掉（`router.replace`），刷新不会重复生效：
 *  · `caseId` —— 把左侧案件筛选切到这个案件（找不到该案件时不动，并说一句）
 *  · `capture=task` —— 聚焦顶部快速捕获框，让用户直接开始打字
 */
function applyCaptureIntent() {
  const wantedCaseId = route.query.caseId
  const captureKind = route.query.capture
  if (typeof wantedCaseId !== 'string' && captureKind !== 'task') return
  const { caseId, capture, ...query } = route.query
  void router.replace({ query })
  if (typeof wantedCaseId === 'string' && wantedCaseId) {
    if (cases.value.some((item) => item.id === wantedCaseId)) {
      // 走 selectCase 而不是直接改 ref：那条路还会把透视拨回"全部"并 flush 快速编辑器，
      // 与用户在左侧栏点这个案件完全一致（直接改 ref 会停在"已完成"之类的透视里）。
      void selectCase(wantedCaseId)
    } else {
      // 案件列表读失败（caseLoadError）时同样会走到这里——不能静默停在"全部案件"，
      // 那会让用户以为这个案件下真的没有任务。
      ElMessage.warning(
        caseLoadError.value
          ? `案件列表读取失败：${caseLoadError.value}`
          : '未找到对应案件（可能已被删除），已按全部案件显示',
      )
    }
  }
  if (capture === 'task') {
    nextTick(() => captureInputRef.value?.focus())
  }
}
watch(applyCaptureIntent)

onUnmounted(() => {
  if (dayTimer) window.clearInterval(dayTimer)
  unregisterKeys.forEach(fn => fn())
})

async function loadData() {
  loading.value = true
  try {
    await Promise.all([
      loadTasks(),
      loadCases(),
      loadAreas(),
    ])
  } finally {
    // 三个 loader 各自兜了底不会抛，但 Promise.all 之外的一切（含将来新增的 loader）
    // 若抛出，没有 finally 就会把 loading 永久钉在 true：界面停在骨架屏，
    // 而 el-alert 的"重试"按钮点的正是这个函数。
    loading.value = false
  }
}
onUnmounted(observeChanges(casyContext, ['task', 'case', 'inbox'], loadData))

let tasksRequest = 0
async function loadTasks() {
  const request = ++tasksRequest
  // 加载包含已完成在内的全量任务以支持已完成归档透视
  const result = await casyContext.tasks.list({})
  if (request !== tasksRequest) return
  loadError.value = result.ok && Array.isArray(result.data) ? '' : result.error || '任务列表加载失败'
  if (result.ok && Array.isArray(result.data)) {
    tasks.value = result.data
  }
}

async function loadCases() {
  const result = await casyContext.cases.list({})
  if (result.ok) {
    cases.value = Array.isArray(result.data)
      ? result.data
      : (Array.isArray(result.data?.items) ? result.data.items : [])
    caseLoadError.value = ''
  } else caseLoadError.value = result.error || '案件列表加载失败'
}

async function loadAreas() {
  const result = await casyContext.tasks.areas()
  if (result.ok && Array.isArray(result.data)) {
    areas.value = result.data
    areaLoadError.value = ''
  } else areaLoadError.value = result.error || '任务领域加载失败'
}

function getCaseName(caseId) {
  if (!caseId) return ''
  const c = cases.value.find(item => item.id === caseId)
  return c ? (c.caseName || c.caseNo) : ''
}

function getAreaName(areaId) {
  if (!areaId) return ''
  const a = areas.value.find(item => item.id === areaId)
  return a ? a.name : ''
}

// 切换透视
async function switchPerspective(key) {
  if (!(await flushQuickEditor())) return
  if (metricLabel.value) clearMetric()
  activePerspective.value = key
  inspectedTaskId.value = ''
  tasksStore.activePerspective = key
}

// 快速捕获任务
async function quickCapture(isTodayOnly = false) {
  const text = captureInput.value.trim()
  if (!text || capturing.value) return
  capturing.value = true

  const { taskName, date, time } = parseWhen(text)
  const data = {
    taskName: taskName || text,
    caseId: selectedCaseFilter.value === 'all' ? null : selectedCaseFilter.value,
    startDate: date || (isTodayOnly ? todayStr.value : null),
    dueDate: date || (isTodayOnly ? todayStr.value : null),
    dueTime: time || null,
    startBucket: isTodayOnly ? 'today' : (date ? 'anytime' : 'inbox'),
    taskType: 'action',
    priority: 'normal',
    completed: 0,
  }

  const result = await casyContext.tasks.create(data)
  capturing.value = false
  if (result.ok) {
    ElMessage.success(`已记录任务：「${data.taskName}」`)
    captureInput.value = ''
    await loadTasks()
  } else {
    ElMessage.error(result.error || '创建失败')
  }
}

function onCaptureKeydown(e) {
  if (e.isComposing) return
  if (e.metaKey || e.ctrlKey) {
    quickCapture(true)
  } else {
    quickCapture(false)
  }
}

// 完成/取消完成任务
async function toggleComplete(task) {
  if (busyTasks.has(task.id)) return
  busyTasks.add(task.id)
  try {
    const ok = task.completed ? await restoreTaskOptimistic(task) : await completeTaskOptimistic(task)
    if (ok) await loadTasks()
  } finally {
    busyTasks.delete(task.id)
  }
}

async function undoTaskAction() {
  if (undoBusy.value) return
  undoBusy.value = true
  try { if (await undoLast()) await loadTasks() }
  finally { undoBusy.value = false }
}

async function markReviewed(task) {
  if (busyTasks.has(task.id)) return
  busyTasks.add(task.id)
  try {
    const result = await casyContext.tasks.update({ id: task.id, lastReviewDate: todayStr.value, nextReviewDate: null })
    if (result.ok) await loadTasks()
    else ElMessage.error(result.error || '回顾保存失败')
  } finally { busyTasks.delete(task.id) }
}

// 更改任务象限优先级 (拖拽落位)
async function onDropToQuadrant(e, priorityKey) {
  e.preventDefault()
  let task = null
  if (e.dataTransfer) {
    const raw = e.dataTransfer.getData('application/json')
    if (raw) {
      try {
        task = JSON.parse(raw)
      } catch {
        // 解析失败必须说出来。原实现是裸 `catch {}` 后紧跟 `if (!task) return`，
        // 结果是拖进来的东西不是本视图放的任务（比如从案件卡片拖了段文本）时，
        // 用户松手后毫无反应，也不会知道为什么。
        ElMessage.error('无法识别拖入的内容，请从任务列表重新拖拽')
        return
      }
    }
  }
  if (!task || !task.id) return

  const result = await casyContext.tasks.update({ id: task.id, priority: priorityKey })
  if (!result.ok) {
    ElMessage.error(result.error || '移动任务失败')
    return
  }
  ElMessage.success(`已将「${task.taskName}」移动至对应象限`)
  await loadTasks()
}

function onDragStartTask(e, task) {
  if (e.dataTransfer) {
    e.dataTransfer.effectAllowed = 'move'
    e.dataTransfer.setData('application/json', JSON.stringify(task))
  }
}

function onDragOver(e) {
  e.preventDefault()
}

// 打开编辑抽屉
async function openDrawer(task) {
  if (!(await canLeaveTaskEditor())) return
  editingTask.value = task
  editForm.value = toEditForm(task)
  originalEditForm.value = JSON.stringify(editForm.value)
  showDrawer.value = true
}

async function openNewTask() {
  if (!(await canLeaveTaskEditor())) return
  editingTask.value = { id: null, taskName: '' }
  editForm.value = emptyEditForm('inbox')
  originalEditForm.value = JSON.stringify(editForm.value)
  showDrawer.value = true
}

// 保存任务编辑
async function saveTask() {
  if (savingTask.value) return
  if (!editForm.value.taskName.trim()) {
    ElMessage.warning('请输入任务名称')
    return
  }

  const data = toSavePayload(editingTask.value.id, editForm.value)

  savingTask.value = true
  try {
  const result = editingTask.value.id
    ? await casyContext.tasks.update(data)
    : await casyContext.tasks.create(data)
  if (result.ok) {
    ElMessage.success(editingTask.value.id ? '任务已更新' : '任务已创建')
    showDrawer.value = false
    await loadTasks()
  } else {
    ElMessage.error(result.error || '保存失败')
  }
  } catch (error) { ElMessage.error(String(error)); } finally { savingTask.value = false }
}

async function moveTaskToday(task) {
  if (task.planDefined) {
    ElMessage.info('此任务已有独立计划，请在甘特图中改期并确认')
    await router.push({path:'/calendar',query:{view:'forecast',layout:'gantt',date:task.plannedStartDate || todayStr.value}})
    return
  }
  const result = await casyContext.tasks.update({
    id: task.id,
    startBucket: 'today',
    startDate: todayStr.value,
  })
  if (result.ok) {
    ElMessage.success('已移至今日')
    await loadTasks()
  } else ElMessage.error(result.error || '操作失败')
}

async function markTaskWaiting(task) {
  const result = await casyContext.tasks.update({ id: task.id, taskType: 'waiting' })
  if (result.ok) {
    ElMessage.success('已标记为等待')
    await loadTasks()
  } else ElMessage.error(result.error || '操作失败')
}

/** T3：跳过下一次重复 */
async function skipRecurrence(task) {
  if (batchTaskBusy.value) return
  const result = await casyContext.tasks.skipRecurrenceNext(task.id)
  if (!result.ok) { ElMessage.error(result.error || '设置跳过失败'); return }
  ElMessage.success(`已跳过 ${result.data} 的那一次重复；完成本任务时不会再生成它`)
  await loadTasks()
}

/** T3：撤销跳过 */
async function unskipRecurrence(task, date) {
  const result = await casyContext.tasks.unskipRecurrence(task.id, date)
  if (!result.ok) { ElMessage.error(result.error || '恢复失败'); return }
  ElMessage.success(`已恢复 ${date} 的重复`)
  await loadTasks()
}

async function snoozeTask(task, option) {
  if (task.planDefined) {
    ElMessage.info('此任务已有独立计划，请在甘特图中改期并确认')
    await router.push({path:'/calendar',query:{view:'forecast',layout:'gantt',date:task.plannedStartDate || todayStr.value}})
    return
  }
  if (busyTasks.has(task.id)) return
  busyTasks.add(task.id)
  try {
    if (await snoozeTaskWithUndo(task, option, snoozeOptions.find(item => item.value === option)?.label || option)) await loadTasks()
  } finally { busyTasks.delete(task.id) }
}

function triageTask(task) {
  openDrawer(task)
}

// 删除任务（乐观 + Undo）：本地立即移除、失败回滚、Cmd/Ctrl+Z 可撤销
async function deleteTask(task) {
  let confirmed = false
  try {
    await ElMessageBox.confirm(`确定删除任务「${task.taskName}」吗？`, '删除确认', {
      confirmButtonText: '删除',
      cancelButtonText: '取消',
      type: 'warning',
    })
    confirmed = true
  } catch { /* 用户取消：属预期 */ }
  if (!confirmed) return

  const wasEditing = editingTask.value?.id === task.id
  // 记下原下标：删除失败/撤销删除时按原位插回。原实现的 restore 是 push 到末尾，
  // 于是一次失败的删除会把任务默默挪到列表底部，且不会触发 loadTasks，
  // 这个错位会一直留着，用户以为"排序自己变了"。
  const originalIndex = tasks.value.findIndex(t => t.id === task.id)
  const ok = await deleteTaskOptimistic(task, {
    // 乐观阶段：从当前列表移除；若是抽屉中正在编辑的任务，同时关闭抽屉
    remove: () => {
      const idx = tasks.value.findIndex(t => t.id === task.id)
      if (idx !== -1) tasks.value.splice(idx, 1)
      if (editingTask.value?.id === task.id) showDrawer.value = false
    },
    // 回滚（删除失败）或撤销（Undo）时：把任务还原进列表
    restore: () => {
      if (tasks.value.some(t => t.id === task.id)) return
      if (originalIndex >= 0 && originalIndex <= tasks.value.length) tasks.value.splice(originalIndex, 0, task)
      else tasks.value.push(task)
    },
  })

  if (!ok) {
    // 删除失败：若此前抽屉正在编辑该任务，重开抽屉供继续编辑
    if (wasEditing && editingTask.value?.id === task.id && !showDrawer.value) {
      openDrawer(task)
    }
    return
  }
  ElMessage.success('已删除任务（⌘/Ctrl+Z 可撤销）')
}

// ============================================================
// W2 推迟到…（OmniFocus 式 Defer Date）
// ============================================================
function openDeferDialog(task) {
  deferTargetTask.value = task
  // 默认明天；已推迟任务回显当前推迟日
  if (task.deferUntil) {
    deferDate.value = task.deferUntil
  } else {
    const d = new Date()
    d.setDate(d.getDate() + 1)
    const p = (n) => String(n).padStart(2, '0')
    deferDate.value = `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`
  }
  showDeferDialog.value = true
}

/** 计划到指定日期（T2：与"稍后"预设同一机制，避免两套语义重叠） */
function openPlanDateDialog(task) {
  planTargetTask.value = task
  const d = new Date()
  d.setDate(d.getDate() + 1)
  const p = (n) => String(n).padStart(2, '0')
  planDate.value = `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`
  showPlanDateDialog.value = true
}

async function confirmPlanDate() {
  if (!planTargetTask.value || !planDate.value || planSaving.value) return
  planSaving.value = true
  const task = planTargetTask.value
  const result = await casyContext.tasks.snooze(task.id, 'custom', planDate.value)
  planSaving.value = false
  if (!result.ok) { ElMessage.error(result.error || '计划失败'); return }
  ElMessage.success(`已计划到 ${planDate.value}`)
  showPlanDateDialog.value = false
  planTargetTask.value = null
  await loadTasks()
}

/** T4：跳转到日历的横向甘特图（任务的独立计划在那里调整） */
/** X1：重置任务筛选 */
function clearTaskFilters() {
  selectedCaseFilter.value = 'all'
  areaFilter.value = ''
  searchQuery.value = ''
}

/** C7：任务视图状态（视图方案保存/恢复的最小集合） */
const taskViewState = computed(() => ({
  query: searchQuery.value,
  sort: taskSort.value,
  caseFilter: selectedCaseFilter.value,
  areaFilter: areaFilter.value,
  perspective: activePerspective.value,
}))
function applyTaskViewScheme(state) {
  const value = state || {}
  searchQuery.value = String(value.query ?? '')
  taskSort.value = String(value.sort ?? 'smart')
  selectedCaseFilter.value = String(value.caseFilter ?? 'all')
  areaFilter.value = String(value.areaFilter ?? '')
  if (typeof value.perspective === 'string' && value.perspective) switchPerspective(value.perspective)
}

function openScheduleGantt() {
  router.push({ path: '/calendar', query: { view: 'forecast', layout: 'gantt' } })
}

function disablePastDates(date) {
  const today = new Date()
  today.setHours(0, 0, 0, 0)
  return date.getTime() < today.getTime()
}

async function confirmDefer() {
  if (!deferTargetTask.value || !deferDate.value || deferSaving.value) return
  deferSaving.value = true
  const ok = await tauriCallSafe('defer_task', {
    taskId: deferTargetTask.value.id,
    until: deferDate.value,
  })
  deferSaving.value = false
  if (!ok.ok) ElMessage.error(ok.error || '推迟失败')
  if (ok.ok) {
    ElMessage.success(`已推迟至 ${formatDate(deferDate.value) || deferDate.value}，到期自动回归今日`)
    showDeferDialog.value = false
    deferTargetTask.value = null
    await loadTasks()
  }
}

async function undeferTask(task) {
  const ok = await tauriCallSafe('clear_task_defer', { taskId: task.id })
  if (!ok.ok) ElMessage.error(ok.error || '结束推迟失败')
  if (ok.ok) {
    ElMessage.success(`「${task.taskName}」已结束推迟`)
    await loadTasks()
  }
}

function toggleExpand(task) {
  if (expandedParents.value.has(task.id)) {
    expandedParents.value.delete(task.id)
  } else {
    expandedParents.value.add(task.id)
  }
}

async function addChild(parentTask) {
  const text = (newChildText.value[parentTask.id] || '').trim()
  if (!text) return

  const result = await casyContext.tasks.create({
    taskName: text,
    parentId: parentTask.id,
    caseId: parentTask.caseId || null,
    completed: 0,
    startBucket: parentTask.startBucket || 'anytime',
  })
  // 后端失败：报错并退出，不清空输入、不弹成功，避免虚假成功
  if (!result.ok) return ElMessage.error(result.error || '添加子任务失败')
  newChildText.value[parentTask.id] = ''
  expandedParents.value.add(parentTask.id)
  ElMessage.success('已添加子任务')
  await loadTasks()
}

/**
 * 子步骤输入框的回车。
 *
 * `@keyup.enter` 在 IME 合成期间也会因为"确认候选字"而触发——中文用户在这个框里
 * 选完字，Enter 一举建出一条半截拼音的子任务，而且输入框被清空，打的字全没了。
 * 与同文件 `onCaptureKeydown` 同一口径：`isComposing` 时原样放行。
 */
function onChildEnter(event, parentTask) {
  if (event.isComposing) return
  addChild(parentTask)
}

// 自定义透视操作
function openCreatePerspective() {
  editingPerspective.value = null
  showPerspectiveManager.value = true
}

function handlePerspectiveCommand(command, perspective) {
  if (command === 'edit') {
    editingPerspective.value = perspective
    showPerspectiveManager.value = true
  } else if (command === 'delete') {
    ElMessageBox.confirm('确定删除此透视？', '确认', { type: 'warning' }).then(() => {
      const persistError = tasksStore.deleteCustomPerspective(perspective.id)
      // 内存里删掉了，但 localStorage 写失败（隐私模式/配额满）时不能报成功：
      // 刷新后透视又回来了，而用户以为已经删掉。
      if (persistError) ElMessage.error(`透视未持久化删除：${persistError}`)
      else ElMessage.success('透视已删除')
      activePerspective.value = 'all'
    }).catch(() => {})
  }
}

function handlePerspectiveSave(data) {
  if (editingPerspective.value) {
    const persistError = tasksStore.updateCustomPerspective(editingPerspective.value.id, data)
    if (persistError) ElMessage.error(`透视未保存：${persistError}`)
    else ElMessage.success('透视已更新')
  } else {
    const { persistError } = tasksStore.saveCustomPerspective(data)
    if (persistError) ElMessage.error(`透视未保存：${persistError}`)
    else ElMessage.success('透视已创建')
  }
  showPerspectiveManager.value = false
  editingPerspective.value = null
}

function getCustomPerspectiveCount(perspectiveId) {
  // 同样要传本视图的列表，否则角标永远是 0（与 filteredTasks 同一根因）。
  return tasksStore.getTasksByCustomPerspective(perspectiveId, tasks.value).length
}
</script>

<template>
  <div class="stitch-tasks-workspace">
    <aside class="task-navigation ui-col" aria-label="任务导航">
      <div class="task-nav-brand ui-row"><span class="task-nav-mark">✓</span><div><strong>行动</strong><small>给重要的事留出空间</small></div></div>
      <nav class="task-primary-nav ui-col" aria-label="常用清单">
        <button v-for="p in primaryPerspectives" :key="p.key" type="button" :class="{ selected: activePerspective === p.key }" :aria-pressed="activePerspective === p.key" @click="switchPerspective(p.key)">
          <el-icon :style="{ color: p.color }"><component :is="p.icon" /></el-icon><span class="ui-truncate">{{ p.label }}</span><small>{{ gtdStats[p.key] || '' }}</small>
        </button>
      </nav>
      <button class="task-nav-section ui-row ui-row--between" type="button" :aria-expanded="showAllPerspectives" @click="showAllPerspectives = !showAllPerspectives">更多视角 <span>{{ showAllPerspectives ? '−' : '+' }}</span></button>
      <nav v-if="showAllPerspectives || secondaryPerspectives.some(p => p.key === activePerspective)" class="task-primary-nav ui-col" aria-label="更多视角">
        <button v-for="p in secondaryPerspectives" :key="p.key" type="button" :class="{ selected: activePerspective === p.key }" @click="switchPerspective(p.key)"><el-icon><component :is="p.icon" /></el-icon><span class="ui-truncate">{{ p.label }}</span><small>{{ gtdStats[p.key] || '' }}</small></button>
      </nav>
      <div class="task-nav-section ui-row ui-row--between">案件 <button type="button" @click="showAreasDialog = true" title="管理领域">管理领域</button></div>
      <nav class="task-primary-nav task-case-nav ui-col" aria-label="按案件筛选">
        <el-alert v-if="caseLoadError" :title="`案件读取失败：${caseLoadError}`" type="error" :closable="false"><el-button text @click="loadCases">重试</el-button></el-alert>
        <button type="button" :class="{ selected: selectedCaseFilter === 'all' }" @click="selectCase('all')"><el-icon><Folder /></el-icon><span class="ui-truncate">全部案件</span></button>
        <button v-for="c in cases" :key="c.id" type="button" :class="{ selected: selectedCaseFilter === c.id }" @click="selectCase(c.id)"><span class="case-dot"/><span class="ui-truncate">{{ c.caseName || c.caseNo }}</span></button>
      </nav>
      <div v-if="customPerspectives.length" class="task-nav-section ui-row ui-row--between">我的清单</div>
      <nav class="task-primary-nav ui-col" aria-label="自定义清单">
        <div v-for="cp in customPerspectives" :key="cp.id" class="custom-nav-row"><button type="button" :class="{ selected: activePerspective === cp.id }" @click="switchPerspective(cp.id)"><el-icon><Files /></el-icon><span class="ui-truncate">{{ cp.name }}</span></button><el-dropdown trigger="click" @command="cmd => handlePerspectiveCommand(cmd, cp)"><button type="button" :aria-label="'管理' + cp.name">···</button><template #dropdown><el-dropdown-menu><el-dropdown-item command="edit">编辑</el-dropdown-item><el-dropdown-item command="delete" class="btn-danger">删除</el-dropdown-item></el-dropdown-menu></template></el-dropdown></div>
      </nav>
      <button type="button" class="task-new-list" @click="openCreatePerspective">＋ 新建自定义清单</button>
      <button type="button" class="task-nav-calendar ui-row" @click="router.push('/calendar')"><el-icon><Calendar /></el-icon> 在日历中安排时间 <span>↗</span></button>
    </aside>
    <main class="task-focus-pane">
      <el-alert v-if="loadError" :title="loadError" type="error" :closable="false"><el-button text @click="loadData">重试</el-button></el-alert>
      <el-alert v-if="areaLoadError" :title="`任务领域读取失败：${areaLoadError}`" type="error" :closable="false"><el-button text @click="loadAreas">重试</el-button></el-alert>
      <div class="task-mobile-filters"><select :value="activePerspective" aria-label="选择任务视角" @change="switchPerspective($event.target.value)"><option v-for="p in perspectives" :key="p.key" :value="p.key">{{ p.label }}</option><option v-for="p in customPerspectives" :key="p.id" :value="p.id">{{ p.name }}</option></select><select :value="selectedCaseFilter" aria-label="筛选关联案件" @change="selectCase($event.target.value)"><option value="all">全部案件</option><option v-for="c in cases" :key="c.id" :value="c.id">{{ c.caseName || c.caseNo }}</option></select></div>
    <!-- ═══ 1. 顶部 Header 栏 ═══ -->
    <div class="tasks-top-header ui-row ui-row--between ui-row--wrap">
      <div class="header-titles">
        <!-- 用 clockNow 而不是裸 new Date()：dayTimer 每分钟推它一把，
             跨过午夜后日期标签会跟着翻页；裸 new Date() 只在重渲染时才变。 -->
        <p class="task-page-eyebrow">{{ headerDateLabel }}</p><h1 class="tasks-heading">{{ currentPerspective.label }}</h1><p class="task-page-description">{{ currentPerspective.desc }}</p>
      </div>

      <div class="header-actions ui-row">
        <el-button :icon="RefreshLeft" :disabled="!undoAvailable || undoBusy" aria-label="撤销任务操作" title="撤销任务操作" @click="undoTaskAction" />
        <!-- X1：共享列表工具栏（搜索 + 排序 + 可展开筛选），模块特有操作走 actions 插槽 -->
        <ListToolbar
          :query="searchQuery"
          :sort="taskSort"
          :sort-options="SORT_LABELS"
          search-placeholder="搜索任务名称、案件、备注..."
          advanced-key="tasks"
          :total-label="`${gtdTasks.length} 项`"
          @update:query="searchQuery = $event"
          @update:sort="taskSort = $event"
        >
          <template #actions>
            <ViewSchemePicker module-key="tasks" :state="taskViewState" @apply="applyTaskViewScheme" />
            <button class="btn-action-ghost ui-row" @click="openScheduleGantt">
              <el-icon :size="14"><TrendCharts /></el-icon>
              <span>排期</span>
            </button>
            <button class="btn-action-ghost ui-row" @click="showAreasDialog = true">
              <el-icon :size="14"><Folder /></el-icon>
              <span>领域</span>
            </button>
            <button class="btn-action-primary ui-row" @click="openNewTask">
              <el-icon :size="14"><Plus /></el-icon>
              <span>新建任务</span>
            </button>
          </template>
          <template #advanced>
            <el-select v-model="selectedCaseFilter" size="small" clearable filterable placeholder="关联案件" style="width: 200px" aria-label="按关联案件筛选">
              <el-option label="全部案件" value="all" />
              <el-option v-for="c in cases" :key="c.id" :value="c.id" :label="c.caseName || c.caseNo" />
            </el-select>
            <el-select v-model="areaFilter" size="small" clearable placeholder="领域" style="width: 160px" aria-label="按领域筛选">
              <el-option v-for="area in areas" :key="area.id" :value="area.id" :label="area.name" />
            </el-select>
            <el-button size="small" text @click="clearTaskFilters">重置筛选</el-button>
          </template>
        </ListToolbar>
      </div>
    </div>

    <!-- ═══ 2. 丰富全景透视标签栏 (Full Dynamic Perspective Tabs) ═══ -->
    <el-tag v-if="metricLabel" class="metric-filter" closable @close="clearMetric">{{ metricLabel }}</el-tag>
    <!-- ═══ 3. 快速自然语言捕获栏 ═══ -->
    <div class="capture-bar-wrapper">
      <div class="capture-real-box ui-row">
        <el-icon class="cap-icon" :size="16"><Plus /></el-icon>
        <input
          ref="captureInputRef"
          v-model="captureInput"
          placeholder="记下下一步… 例如：明天下午3点 核对证据目录"
          aria-label="快速添加任务"
          :disabled="capturing"
          class="cap-input"
          @keydown.enter="onCaptureKeydown"
        />
        <div class="cap-right-btns"><kbd v-if="!captureInput">↵</kbd>
          <button v-if="captureInput.trim()" class="btn-cap-submit" @click="quickCapture(false)">
            添加待办
          </button>
        </div>
      </div>
    </div>

    <div v-if="captureInput.trim()" class="capture-interpretation ui-row ui-row--wrap"><span>{{ capturePreview.taskName }}</span><small>{{ capturePreview.date || '收件箱' }} {{ capturePreview.time || '' }}</small><small>⌘ / Ctrl + Enter 放入今天</small></div>

    <!-- ═══ 4. 主工作区分发渲染 (根据当前激活 Tab 渲染专属视图) ═══ -->

    <!-- A. 四象限决策看板 (Matrix View) -->
    <div v-if="activePerspective === 'matrix'" class="matrix-board-grid ui-grid">
      <!-- 首次加载骨架屏：任务尚未取回前占位 -->
      <div v-if="loading && !tasks.length" v-for="row in 4" :key="'sk-' + row" class="quadrant-card ui-col" role="status" aria-label="正在加载任务数据">
        <SkeletonCard :rows="3" />
      </div>
      <div
        v-for="(quad, qKey) in matrixQuadrants"
        :key="qKey"
        class="quadrant-card ui-col"
        @dragover="onDragOver"
        @drop="onDropToQuadrant($event, quad.key)"
      >
        <div class="quad-header ui-row ui-row--top ui-row--between" :style="{ borderTopColor: quad.color }">
          <div>
            <h3 class="quad-title" :style="{ color: quad.color }">{{ quad.title }}</h3>
            <p class="quad-sub">{{ quad.desc }}</p>
          </div>
          <span class="quad-count-pill">{{ quad.tasks.length }}</span>
        </div>

        <div class="quad-tasks-list ui-col">
          <div
            v-for="task in quad.tasks"
            :key="task.id"
            class="quad-task-item ui-row" @contextmenu="showObjectMenu($event, task.taskName, [{ label: '编辑任务', run: () => openDrawer(task) }, { label: task.completed ? '重新打开' : '完成任务', run: () => toggleComplete(task) }, { label: '删除任务', danger: true, separator: true, run: () => deleteTask(task) }])"
            draggable="true"
            @dragstart="onDragStartTask($event, task)"
            @click="openDrawer(task)"
          >
            <button class="quad-check-btn" :class="{ checked: task.completed }" @click.stop="toggleComplete(task)">
              <el-icon v-if="task.completed" :size="11"><Check /></el-icon>
            </button>
            <div class="quad-task-info">
              <strong class="quad-task-name ui-truncate">{{ task.taskName }}</strong>
              <div class="quad-task-meta ui-row">
                <span v-if="task.caseId" class="q-case">{{ getCaseName(task.caseId) }}</span>
                <span v-if="task.dueDate" class="q-due">{{ task.dueDate }}</span>
              </div>
            </div>
          </div>

          <div v-if="!quad.tasks.length" class="quad-empty">
            <EmptyState type="custom" compact hide-action title="暂无此类任务 · 可拖拽任务落入此象限" />
          </div>
        </div>
      </div>
    </div>

    <!-- B. 按案件分组视图 (By Matter View) -->
    <div v-else-if="activePerspective === 'bycase'" class="case-groups-stream ui-col">
      <div v-for="cg in caseGroupSections" :key="cg.caseId" class="case-group-card ui-col">
        <div class="cg-header ui-row ui-row--between">
          <div class="cg-title-row ui-row">
            <el-icon class="cg-icon"><Folder /></el-icon>
            <h3 class="cg-title">{{ cg.caseName }}</h3>
          </div>
          <span class="cg-count-tag">{{ cg.tasks.length }} 项待办</span>
        </div>

        <div class="cg-tasks-list ui-col">
          <!-- bycase 是刻意的平铺视图：子任务已经作为独立行列在各自案件分组里。
               `childrenMap` 吃的是全量 tasks，所以父任务行上照样会画出展开箭头，
               而这一分支根本不渲染 `.subtasks-container`——点了没有任何反应
               （而且子任务本来就看得见，箭头是在骗人）。 -->
          <template v-for="task in cg.tasks" :key="task.id"><TaskRow
            :task="task"
            @contextmenu="showObjectMenu($event, task.taskName, [{ label: '编辑任务', run: () => openDrawer(task) }, { label: task.completed ? '重新打开' : '完成任务', run: () => toggleComplete(task) }, { label: '删除任务', danger: true, separator: true, run: () => deleteTask(task) }])"
            :perspective="activePerspective"
            :snooze-options="snoozeOptions"
            :resolve-case-name="getCaseName"
            :resolve-area-name="getAreaName"
            :has-children="false"
            :expanded="false"
            @toggle="toggleComplete"
            @open="inspectTask"
            @delete="deleteTask"
            @triage="triageTask"
            @move-today="moveTaskToday"
            @mark-waiting="markTaskWaiting"
            @snooze="snoozeTask"
            @toggle-expand="toggleExpand"
            @defer="openDeferDialog"
            @snooze-custom="openPlanDateDialog"
            @skip-recurrence="skipRecurrence"
            @unskip-recurrence="unskipRecurrence"
            @undefer="undeferTask"
            @reviewed="markReviewed"
            @follow-up="openDrawer"
          />
          <TaskQuickEditor ref="quickEditors" v-if="inspectedTaskId === task.id" :key="'edit-' + task.id" :task="task" :cases="cases" @close="inspectedTaskId = ''" @saved="loadTasks" @advanced="advancedTask(task)" />
          </template>
        </div>
      </div>
      <StateFeedback
        v-if="!loadError && (loading || !caseGroupSections.length)"
        :state="loading ? 'loading' : 'empty'"
        empty-text="暂无案件相关待办"
      />
    </div>

    <!-- C. 常规待办 / GTD / 跨天 / 已完成列表视图 -->
    <div v-else class="tasks-main-list-card ui-col">
      <div class="list-section-header ui-row ui-row--between">
        <div class="lsh-left">
          <h2 class="lsh-title">
            {{ perspectives.find(p => p.key === activePerspective)?.label || '任务列表' }}
          </h2>
          <span class="lsh-sub">{{ perspectives.find(p => p.key === activePerspective)?.desc || '' }}</span>
        </div>
        <div class="lsh-batch ui-row" v-if="gtdTasks.length">
          <el-checkbox :model-value="allChecked" :indeterminate="checkedTaskIds.length > 0 && !allChecked" size="small" aria-label="全选本页任务" @change="toggleAllTasks" />
          <span class="lsh-badge">{{ gtdTasks.length }} 项</span>
          <template v-if="checkedTaskIds.length">
            <el-button size="small" type="primary" plain :loading="batchTaskBusy" @click="batchCompleteTasks">完成 {{ checkedTaskIds.length }}</el-button>
            <el-select v-model="batchCaseId" size="small" clearable filterable placeholder="移到案件" style="width: 160px" aria-label="批量移动到案件">
              <el-option v-for="c in cases" :key="c.id" :value="c.id" :label="c.caseNo ? `${c.caseName} · ${c.caseNo}` : c.caseName" />
            </el-select>
            <el-button size="small" :loading="batchTaskBusy" :disabled="!batchCaseId" @click="batchMoveTasksToCase">移动</el-button>
            <el-button size="small" text @click="checkedTaskIds = []">取消选择</el-button>
          </template>
        </div>
      </div>

      <div ref="taskListEl" class="task-rows-stack ui-col" tabindex="0" @keydown="taskNav.onKeydown">
        <template v-for="task in gtdTasks" :key="task.id">
          <div class="task-row-with-check ui-row">
            <el-checkbox :model-value="checkedTaskIds.includes(task.id)" size="small" :aria-label="'选择 ' + task.taskName" @click.stop @change="toggleTaskCheck(task)" />
            <TaskRow
            :task="task"
            :data-nav-id="task.id"
            :class="{ 'nav-cursor': taskNav.cursorId.value === task.id }"
            @contextmenu="showObjectMenu($event, task.taskName, [{ label: '编辑任务', run: () => openDrawer(task) }, { label: task.completed ? '重新打开' : '完成任务', run: () => toggleComplete(task) }, { label: '删除任务', danger: true, separator: true, run: () => deleteTask(task) }])"
            :perspective="activePerspective"
            :snooze-options="snoozeOptions"
            :resolve-case-name="getCaseName"
            :resolve-area-name="getAreaName"
            :has-children="childrenMap.has(task.id)"
            :expanded="expandedParents.has(task.id)"
            @toggle="toggleComplete"
            @open="inspectTask"
            @delete="deleteTask"
            @triage="triageTask"
            @move-today="moveTaskToday"
            @mark-waiting="markTaskWaiting"
            @snooze="snoozeTask"
            @toggle-expand="toggleExpand"
            @defer="openDeferDialog"
            @snooze-custom="openPlanDateDialog"
            @skip-recurrence="skipRecurrence"
            @unskip-recurrence="unskipRecurrence"
            @undefer="undeferTask"
            @reviewed="markReviewed"
            @follow-up="openDrawer"
          />
          </div>
          <TaskQuickEditor ref="quickEditors" v-if="inspectedTaskId === task.id" :key="'edit-' + task.id" :task="task" :cases="cases" @close="inspectedTaskId = ''" @saved="loadTasks" @advanced="advancedTask(task)" />

          <!-- 展开子任务 -->
          <div v-if="expandedParents.has(task.id)" class="subtasks-container ui-col">
            <div
              v-for="child in (childrenMap.get(task.id) || [])"
              :key="'sub-' + child.id"
              class="subtask-row ui-row"
            >
              <button class="sub-check-btn" :class="{ checked: child.completed }" @click.stop="toggleComplete(child)">
                <el-icon v-if="child.completed" :size="10"><Check /></el-icon>
              </button>
              <span class="sub-name" :class="{ struck: child.completed }">{{ child.taskName }}</span>
              <el-icon class="sub-del-icon" @click="deleteTask(child)"><Delete /></el-icon>
            </div>

            <div class="subtask-add-row">
              <input
                v-model="newChildText[task.id]"
                placeholder="+ 添加子步骤/待办，按 Enter 提交"
                class="subtask-input"
                @keyup.enter="onChildEnter($event, task)"
              />
            </div>
          </div>
        </template>

        <StateFeedback
          v-if="!loadError && (loading || !gtdTasks.length)"
          :state="loading ? 'loading' : 'empty'"
          :empty-text="activePerspective === 'completed' ? '暂无已完成归档记录' : activePerspective === 'deferred' ? '暂无推迟中的任务，可在任务菜单选择「推迟到…」' : '当前视角下暂无任务，输入上方输入框快速记录'"
        />
      </div>
    </div>

    </main>

    <!-- ═══ 5. 任务编辑详情抽屉 (Task Detail Drawer) ═══ -->
    <el-drawer
      v-model="showDrawer"
      :before-close="closeTaskEditor"
      :title="editingTask?.id ? '任务详细信息' : '新建任务（可直接关联案件）'"
      size="min(480px, 100vw)"
      :close-on-click-modal="!savingTask"
      :close-on-press-escape="!savingTask"
      :show-close="!savingTask"
      destroy-on-close
    >
      <fieldset v-if="editingTask" class="drawer-body ui-col" :disabled="savingTask">
        <div class="form-item ui-col">
          <label for="task-edit-name">任务名称</label>
          <input id="task-edit-name" v-model="editForm.taskName" class="form-input" placeholder="输入任务名称..." />
        </div>

        <div class="form-row">
          <div class="form-item ui-col">
            <label for="task-edit-type">任务类型</label>
            <select id="task-edit-type" v-model="editForm.taskType" class="form-select">
              <option value="action">行动</option><option value="waiting">等待</option><option value="deadline">期限</option>
            </select>
          </div>
          <div class="form-item ui-col">
            <label for="task-edit-bucket">开始安排</label>
            <select id="task-edit-bucket" v-model="editForm.startBucket" class="form-select">
              <option value="inbox">待整理</option><option value="today">今天</option><option value="anytime">随时</option><option value="someday">将来也许</option>
            </select>
          </div>
        </div>

        <div class="form-row">
          <div class="form-item ui-col">
            <label>开始日期 (Do When)</label>
            <input v-model="editForm.startDate" type="date" class="form-input" :disabled="editingTask?.planDefined" />
            <p v-if="editingTask?.planDefined">计划：{{ editingTask.plannedStartDate || '未安排' }}{{ editingTask.plannedEndDate ? ' — ' + editingTask.plannedEndDate : '' }}。<button type="button" @click="router.push({path:'/calendar',query:{view:'forecast',layout:'gantt',date:editingTask.plannedStartDate || todayStr}})">去甘特图调整</button></p>
          </div>
          <div class="form-item ui-col">
            <label>截止日期 (Deadline)</label>
            <input v-model="editForm.dueDate" type="date" class="form-input" />
          </div>
        </div>

        <div class="form-row">
          <div class="form-item ui-col">
            <label>四象限优先级</label>
            <select v-model="editForm.priority" class="form-select">
              <option v-for="po in priorityOptions" :key="po.value" :value="po.value">
                {{ po.label }}
              </option>
            </select>
          </div>
          <div class="form-item ui-col">
            <label>预估工时 (分钟)</label>
            <input v-model.number="editForm.estimatedMinutes" type="number" min="0" step="15" class="form-input" />
          </div>
        </div>

        <div class="form-row">
          <div class="form-item ui-col"><label>截止时间</label><input v-model="editForm.dueTime" type="time" class="form-input" aria-label="截止时间" /></div>
          <div class="form-item ui-col"><label>重复</label><select v-model="editForm.recurrenceRule" class="form-select" aria-label="重复">
            <option value="">不重复</option><option value="daily">每天</option><option value="weekdays">每个工作日</option>
            <option v-for="(day,index) in ['周一','周二','周三','周四','周五','周六','周日']" :key="day" :value="`weekly:${index + 1}`">每{{ day }}</option>
            <option v-for="day in 31" :key="day" :value="`monthly:${day}`">每月 {{ day }} 日</option>
          </select></div>
        </div>
        <div class="form-row">
          <div class="form-item ui-col"><label>等待对象</label><input v-model="editForm.waitingFor" class="form-input" aria-label="等待对象" /></div>
          <div class="form-item ui-col"><label>跟进日期</label><input v-model="editForm.followUpDate" type="date" class="form-input" aria-label="跟进日期" /></div>
        </div>
        <div class="form-item ui-col"><label>下次回顾</label><input v-model="editForm.nextReviewDate" type="date" class="form-input" aria-label="下次回顾" /></div>

        <div class="form-item ui-col">
          <label>关联案件 (Matter)</label>
          <select v-model="editForm.caseId" class="form-select">
            <option value="">（无关联案件）</option>
            <option v-for="c in cases" :key="c.id" :value="c.id">
              {{ c.caseName || c.caseNo }}
            </option>
          </select>
        </div>

        <div class="form-item ui-col">
          <label>推迟到 (Defer Until)</label>
          <div class="defer-field-row ui-row">
            <input v-model="editForm.deferUntil" type="date" class="form-input" />
            <button
              v-if="editForm.deferUntil"
              type="button"
              class="btn-defer-clear"
              @click="editForm.deferUntil = ''"
            >
              清除
            </button>
          </div>
        </div>

        <div class="form-item ui-col">
          <label>上下文场景 (Context)</label>
          <div class="context-pill-group ui-row ui-row--wrap">
            <button
              v-for="ctx in contextOptions"
              :key="ctx.value"
              class="ctx-pill-btn"
              :class="{ active: editForm.context === ctx.value }"
              @click="editForm.context = (editForm.context === ctx.value ? '' : ctx.value)"
            >
              {{ ctx.label }}
            </button>
          </div>
        </div>

        <div class="form-item ui-col">
          <label>备注与案情要点</label>
          <textarea v-model="editForm.description" rows="4" class="form-textarea" placeholder="记录事项细节、会见要点或草案说明..." />
        </div>
      </fieldset>

      <template #footer>
        <div class="drawer-footer ui-row ui-row--between">
          <button v-if="editingTask?.id" class="btn-danger-del ui-row" :disabled="savingTask" @click="deleteTask(editingTask)">
            <el-icon><Delete /></el-icon>
            <span>删除</span>
          </button>
          <div class="drawer-right-btns ui-row">
            <button class="btn-cancel" :disabled="savingTask" @click="closeTaskEditor">取消</button>
            <button class="btn-primary" :disabled="savingTask" @click="saveTask">{{ savingTask ? '保存中...' : editingTask?.id ? '保存修改' : '创建任务' }}</button>
          </div>
        </div>
      </template>
    </el-drawer>

    <!-- T2 计划到指定日期（与"稍后"预设同一机制） -->
    <el-dialog
      v-model="showPlanDateDialog"
      title="计划到指定日期"
      width="360px"
      destroy-on-close
    >
      <div class="defer-dialog-body ui-col">
        <p class="defer-dialog-desc">
          将「{{ planTargetTask?.taskName }}」计划到所选日期，与"稍后：今晚/明天/周末/下周"使用同一机制。
        </p>
        <el-date-picker
          v-model="planDate"
          type="date"
          value-format="YYYY-MM-DD"
          placeholder="选择计划日期"
          :disabled-date="disablePastDates"
          style="width: 100%"
        />
      </div>
      <template #footer>
        <div class="drawer-right-btns ui-row">
          <button class="btn-cancel" @click="showPlanDateDialog = false">取消</button>
          <button class="btn-primary" :disabled="!planDate || planSaving" @click="confirmPlanDate">
            {{ planSaving ? '计划中…' : '确定计划' }}
          </button>
        </div>
      </template>
    </el-dialog>

    <!-- W2 推迟到…对话框 -->
    <el-dialog
      v-model="showDeferDialog"
      title="推迟到…"
      width="360px"
      destroy-on-close
    >
      <div class="defer-dialog-body ui-col">
        <p class="defer-dialog-desc">
          「{{ deferTargetTask?.taskName }}」在到期前将从「今日专注」隐藏，到期当天自动回归。
        </p>
        <el-date-picker
          v-model="deferDate"
          type="date"
          value-format="YYYY-MM-DD"
          placeholder="选择回归日期"
          :disabled-date="disablePastDates"
          style="width: 100%"
        />
      </div>
      <template #footer>
        <div class="drawer-right-btns ui-row">
          <button class="btn-cancel" @click="showDeferDialog = false">取消</button>
          <button class="btn-primary" :disabled="!deferDate || deferSaving" @click="confirmDefer">
            {{ deferSaving ? '推迟中…' : '确定推迟' }}
          </button>
        </div>
      </template>
    </el-dialog>

    <!-- 弹窗组件 -->
    <!-- ⚠️ 必须接 @changed：领域增改删后立刻刷新侧栏筛选与 TaskRow 的领域名。
         （observeChanges 的 task:changed 也会兜住，但要等 80ms 防抖，且那是
         全量 loadData；这里是只刷 areas 的直路，对话框自己声明的契约也更诚实。） -->
    <AreasDialog v-model="showAreasDialog" @changed="loadAreas" />
    <PerspectiveManager
      v-model="showPerspectiveManager"
      :perspective="editingPerspective"
      @save="handlePerspectiveSave"
    />
  </div>
  <ContextMenu v-bind="objectMenu" @close="objectMenu.open = false" />
</template>

<style scoped>
.metric-filter { align-self: flex-start; }
/* ═══════════════════════════════════════════════════════════
   Stitch Unified Task Management Styles
   ═══════════════════════════════════════════════════════════ */
.stitch-tasks-workspace {
  max-width: 1440px;
  margin: 0 auto;
  padding: 20px 24px 40px;
  display: flex;
  flex-direction: column;
  gap: 16px;
  color: var(--c-text);
  font-family: var(--font-family);
  min-height: calc(100vh - 80px);
}

/* ── 1. 顶部 Header ───────────────────────────────────────── */

.tasks-heading {
  font-size: 22px;
  font-weight: 700;
  color: var(--c-text-heading);
  margin: 0;
}

.tasks-sub-hint {
  font-size: 12px;
  color: var(--slate-gray-light);
  margin-top: 2px;
  display: block;
}


.sort-select { border: 0; outline: 0; background: transparent; color: var(--c-text-regular); font-size: 12px; }

.search-icon {
  position: absolute;
  left: 10px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--slate-gray-light);
}

.clear-icon {
  position: absolute;
  right: 10px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--slate-gray-light);
  cursor: pointer;
}

.search-real-input {
  width: 100%;
  height: 34px;
  padding: 0 28px 0 30px;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  font-size: 12px;
  outline: none;
  color: var(--c-text);
  box-shadow: var(--shadow-sm);
}

.search-real-input:focus { border-color: var(--c-primary); }

.btn-action-ghost {
  gap: 6px;
  height: 34px;
  padding: 0 12px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-card);
  color: var(--c-text-regular);
  font-size: 12px;
  cursor: pointer;
}

.btn-action-ghost:hover { background: var(--c-bg-hover); color: var(--c-text); }

.btn-action-primary {
  gap: 6px;
  height: 34px;
  padding: 0 16px;
  border-radius: var(--c-radius-lg);
  border: none;
  background: var(--c-primary);
  color: var(--c-primary-contrast);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
  box-shadow: var(--shadow-sm);
}

/* ── 2. 丰富全景透视标签栏 ───────────────────────────────── */
.perspective-tabs-scroll-bar {
  display: flex;
  gap: 8px;
  padding: 8px;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  box-shadow: var(--shadow-sm);
  overflow-x: auto;
}

.perspective-tab-pill {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 12px;
  border-radius: var(--c-radius-lg);
  border: 1px solid transparent;
  background: transparent;
  color: var(--c-text-secondary);
  font-size: 12.5px;
  font-weight: 500;
  cursor: pointer;
  white-space: nowrap;
  /* 不写 `all`：这颗 pill 上只有颜色在变，`all` 会把 width/padding 也插值，
     拖动和窄窗重排时出现糊边。 */
  transition: color var(--motion-fast) var(--ease-out), background var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out);
}

.perspective-tab-pill:hover {
  background: var(--c-bg-hover);
  color: var(--c-text);
}

.perspective-tab-pill.active {
  background: var(--c-primary-light);
  color: var(--c-primary);
  font-weight: 700;
  border-color: color-mix(in srgb, var(--c-primary) 30%, transparent);
}

.tab-badge {
  background: var(--c-bg-subtle);
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 700;
  padding: 1px 6px;
  border-radius: 6px;
  color: var(--c-text-regular);
}
.perspective-tab-pill.active .tab-badge { background: var(--c-primary); color: var(--c-primary-contrast); }

.perspective-tab-pill.create-btn {
  border: 1px dashed var(--c-border);
  color: var(--slate-gray-light);
}

.perspective-tab-pill.create-btn:hover {
  border-color: var(--c-primary);
  color: var(--c-primary);
}

.more-icon {
  margin-left: 2px;
  font-size: 12px;
  opacity: 0.6;
}

.more-icon:hover { opacity: 1; }

/* ── 3. 自然语言捕获栏 ───────────────────────────────────── */
.capture-bar-wrapper {
  margin-bottom: 4px;
}

.capture-real-box {
  gap: 10px;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  padding: 0 16px;
  height: 42px;
  box-shadow: var(--shadow-sm);
}

.capture-real-box:focus-within {
  border-color: var(--c-primary);
  box-shadow: 0 0 0 2px color-mix(in srgb, var(--c-primary) 20%, transparent);
}

.cap-icon { color: var(--slate-gray-light); }

.cap-input {
  flex: 1;
  border: none;
  background: transparent;
  outline: none;
  font-size: 13px;
  color: var(--c-text);
}

.btn-cap-submit {
  padding: 4px 12px;
  border-radius: var(--c-radius);
  border: none;
  background: var(--c-primary);
  color: var(--c-primary-contrast);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}

/* ── 4. A. 四象限看板 ────────────────────────────────────── */
.matrix-board-grid {
  grid-template-columns: repeat(2, 1fr);
  gap: 16px;
}

.quadrant-card {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  box-shadow: var(--shadow-sm);
  padding: 16px;
  gap: 12px;
  min-height: 280px;
}

.quad-header {
  gap: 0;
  border-top: 3.5px solid transparent;
  padding-top: 8px;
}

.quad-title {
  font-size: 15px;
  font-weight: 700;
  margin: 0;
}

.quad-sub {
  font-size: 11px;
  color: var(--slate-gray-light);
  margin: 2px 0 0;
}

.quad-count-pill {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 700;
  background: var(--c-bg-subtle);
  padding: 2px 8px;
  border-radius: 10px;
}

.quad-tasks-list {
  gap: 8px;
  flex: 1;
}

.quad-task-item {
  gap: 10px;
  padding: 8px 12px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-page);
  cursor: grab;
  /* 这个卡片是 draggable 的：`all` 会在拖拽时把 width/padding 一起插值。 */
  transition: background var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out), box-shadow var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out);
}

.quad-task-item:hover {
  background: var(--c-bg-hover);
  border-color: var(--c-primary);
  transform: translateY(-1px);
}

.quad-check-btn {
  width: 16px;
  height: 16px;
  border-radius: 4px;
  border: 1.5px solid var(--c-border-strong);
  background: transparent;
  cursor: pointer;
  display: grid;
  place-items: center;
  /* 对勾画在 .checked 的 --c-primary 填充上。写死 #fff 在三个暗色主题下是
     2.2:1（docket-dark primary #8aafff）——勾选了却看不太清。 */
  color: var(--c-primary-contrast);
  flex-shrink: 0;
}

.quad-check-btn.checked {
  background: var(--c-primary);
  border-color: var(--c-primary);
}

.quad-task-info {
  flex: 1;
  min-width: 0;
}

.quad-task-name {
  font-size: 12.5px;
  color: var(--c-text-heading);
}

.quad-task-meta {
  gap: 6px;
  font-size: 10.5px;
  margin-top: 2px;
}

.q-case { color: var(--c-primary); }
.q-due { color: var(--slate-gray-light); font-family: var(--font-mono); }

.quad-empty {
  padding: 30px 0;
  text-align: center;
  font-size: 11.5px;
  color: var(--slate-gray-light);
}

/* ── 4. B. 按案件分组 ────────────────────────────────────── */
.case-groups-stream { gap: 16px; }

.case-group-card {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  box-shadow: var(--shadow-sm);
  padding: 16px;
  gap: 12px;
}

.cg-header {
  gap: 0;
  padding-bottom: 8px;
  border-bottom: 1px solid var(--c-border);
}

.cg-icon { color: var(--c-primary); }

.cg-title {
  font-size: 15px;
  font-weight: 700;
  margin: 0;
}

.cg-count-tag {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--slate-gray-light);
}

.cg-tasks-list { gap: 6px; }

/* ── 4. C. 常规列表卡片 ──────────────────────────────────── */
.tasks-main-list-card {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  box-shadow: var(--shadow-sm);
  padding: 20px;
  gap: 14px;
}

.list-section-header {
  gap: 0;
  padding-bottom: 12px;
  border-bottom: 1px solid var(--c-border);
}

.lsh-title {
  font-size: 17px;
  font-weight: 700;
  margin: 0;
}

.lsh-sub {
  font-size: 11.5px;
  color: var(--slate-gray-light);
  margin-top: 2px;
  display: block;
}

.lsh-badge {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 700;
  background: var(--c-primary-light);
  color: var(--c-primary);
  padding: 2px 8px;
  border-radius: 10px;
}

.subtasks-container {
  margin-left: 28px;
  padding-left: 12px;
  border-left: 2px solid var(--c-border);
  gap: 6px;
  margin-top: -2px;
  margin-bottom: 6px;
}

.subtask-row {
  gap: 8px;
  padding: 4px 8px;
  background: var(--c-bg-page);
  border-radius: var(--c-radius);
  font-size: 12px;
}

.sub-check-btn {
  width: 14px;
  height: 14px;
  border-radius: 3px;
  border: 1.5px solid var(--c-border-strong);
  background: transparent;
  cursor: pointer;
  display: grid;
  place-items: center;
  color: var(--c-primary-contrast);
}

.sub-check-btn.checked {
  background: var(--c-primary);
  border-color: var(--c-primary);
}

.sub-name { flex: 1; }
.sub-name.struck { text-decoration: line-through; color: var(--slate-gray-light); }

.sub-del-icon {
  font-size: 12px;
  color: var(--slate-gray-light);
  cursor: pointer;
}

.sub-del-icon:hover { color: var(--status-risk); }

.subtask-input {
  width: 100%;
  background: transparent;
  border: 1px dashed var(--c-border);
  border-radius: var(--c-radius);
  padding: 4px 8px;
  font-size: 11.5px;
  outline: none;
}

.empty-placeholder {
  padding: 48px 0;
  text-align: center;
  color: var(--slate-gray-light);
  align-items: center;
  gap: 10px;
}

/* ── 5. 抽屉样式 ─────────────────────────────────────────── */
.drawer-body {
  border: 0;
  margin: 0;
  gap: 16px;
}

.form-item {
  gap: 6px;
  flex: 1;
}

.form-item label {
  font-size: 12px;
  font-weight: 600;
  color: var(--c-text-heading);
}

.form-row {
  display: flex;
  gap: 12px;
}

.form-input,
.form-select,
.form-textarea {
  width: 100%;
  padding: 8px 10px;
  border-radius: var(--c-radius);
  border: 1px solid var(--c-border);
  background: var(--c-bg-page);
  color: var(--c-text);
  font-size: 12.5px;
  outline: none;
}

.form-input:focus,
.form-select:focus,
.form-textarea:focus {
  border-color: var(--c-primary);
}

.context-pill-group { gap: 6px; }

.ctx-pill-btn {
  padding: 4px 10px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-page);
  color: var(--c-text-secondary);
  font-size: 11.5px;
  cursor: pointer;
}

.ctx-pill-btn.active {
  background: var(--c-primary-light);
  border-color: var(--c-primary);
  color: var(--c-primary);
  font-weight: 600;
}

.drawer-footer { gap: 0; width: 100%; }

.btn-danger-del {
  gap: 4px;
  padding: 6px 12px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--status-risk);
  background: var(--bg-risk-weak);
  color: var(--status-risk);
  font-size: 12px;
  cursor: pointer;
}

.drawer-right-btns { gap: 8px; }

.btn-cancel {
  padding: 6px 14px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-subtle);
  color: var(--c-text);
  font-size: 12px;
  cursor: pointer;
}

.btn-primary {
  padding: 6px 16px;
  border-radius: var(--c-radius-lg);
  border: none;
  background: var(--c-primary);
  color: var(--c-primary-contrast);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}

.btn-primary:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

/* ── W2 推迟到… ─────────────────────────────────────────── */

.btn-defer-clear {
  flex-shrink: 0;
  padding: 6px 10px;
  border-radius: var(--c-radius);
  border: 1px solid var(--c-border);
  background: var(--c-bg-subtle);
  color: var(--c-text-secondary);
  font-size: 11.5px;
  cursor: pointer;
  transition: color var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out);
}

.btn-defer-clear:hover {
  color: var(--status-risk);
  border-color: var(--status-risk);
}

.defer-hint {
  font-size: 11px;
  color: var(--slate-gray-light);
}

.defer-dialog-body { gap: 12px; }

.defer-dialog-desc {
  margin: 0;
  font-size: 12px;
  line-height: 1.6;
  color: var(--c-text-secondary);
}


@container (max-width: 700px) {
  .header-actions { flex-wrap: wrap; width: 100%; gap: 8px; }
  .header-actions :deep(.toolbar-search) { flex: 1; min-width: 140px; }
  .filter-toolbar-row { flex-wrap: wrap; }
}
.task-row-with-check { align-items: flex-start; gap: 8px; }
.task-row-with-check > .el-checkbox { margin-top: 12px; flex-shrink: 0; }
.lsh-batch { gap: 8px; flex-wrap: wrap; }
:deep(.batch-result-dialog) { white-space: pre-wrap; font-size: 12px; line-height: 1.7; }
</style>

<style scoped>
.stitch-tasks-workspace { display: grid; grid-template-columns: 214px minmax(0, 1fr); padding: 0; gap: 0; height: 100%; min-height: 0; background: var(--c-bg-card); border: 1px solid var(--c-border); border-radius: 12px; overflow: hidden; }
.task-navigation { gap: 3px; padding: 26px 14px 18px; background: var(--c-bg); border-right: 1px solid var(--c-border); overflow-y: auto; }
.task-nav-brand { gap: 12px; padding: 2px 12px 26px; }
.task-nav-mark { display: grid; place-items: center; width: 30px; height: 30px; color: var(--c-primary); background: var(--c-primary-light); border-radius: 9px; font-size: 20px; }
.task-nav-brand strong { display: block; font-size: 18px; letter-spacing: .08em; }
.task-nav-brand small { display: block; font-size: 10px; color: var(--c-text-secondary); margin-top: 5px; }
.task-navigation button { font: inherit; color: var(--c-text); background: transparent; border: 0; cursor: pointer; border-radius: 6px; }
.task-primary-nav { gap: 3px; }
/* `display:flex` 不能省：这条规则自己写了 `gap:10px` 和 `> span { flex:1 }`，
   而 button 默认是 inline-block，gap 与子元素 flex 全部不生效——图标和文字
   紧紧地贴在一起，`<small>` 计数也被挤到同一行末尾没有间距。 */
.task-primary-nav button { display: flex; align-items: center; width: 100%; gap: 10px; text-align: left; padding: 10px 12px; font-size: 13px; }
.task-primary-nav button > span { flex: 1; }
.task-primary-nav button > small { color: var(--c-text-secondary); font-size: 11px; font-variant-numeric: tabular-nums; }
.task-primary-nav button:hover { background: var(--c-bg-hover); }
.task-primary-nav button.selected { background: var(--c-primary-light); color: var(--c-primary); font-weight: 600; }
.task-navigation .task-nav-section { gap: 0; padding: 22px 12px 8px; color: var(--c-text-secondary); font-size: 11px; text-align: left; }
.task-nav-section button { font-size: 10px; color: var(--c-text-secondary); }
.task-primary-nav .case-dot { flex: 0 0 6px; height: 6px; border-radius: 50%; background: var(--c-primary); margin: 0 4px; opacity: .6; }
.task-case-nav { max-height: 260px; overflow: auto; }
.custom-nav-row { display: flex; align-items: center; }
.custom-nav-row > button { flex: 1; }
.task-navigation .task-new-list { font-size: 12px; text-align: left; padding: 14px 12px; color: var(--c-text-secondary); }
.task-navigation .task-nav-calendar { margin-top: auto; gap: 8px; padding: 18px 6px 0; font-size: 11px; color: var(--c-text-secondary); border-radius: 0; border-top: 1px solid var(--c-border); }
.task-focus-pane { padding: 40px clamp(24px, 4vw, 64px) 32px; overflow-y: auto; min-width: 0; }
.tasks-top-header { display: flex; align-items: flex-start; gap: 20px; margin-bottom: 32px; flex-wrap: wrap; }
.task-page-eyebrow { margin: 0 0 12px; font-size: 11px; color: var(--c-text-secondary); letter-spacing: .08em; }
.tasks-heading { font-size: 30px; font-weight: 650; letter-spacing: -.04em; line-height: 1.2; }
.task-page-description { font-size: 12px; color: var(--c-text-secondary); margin: 12px 0 0; }
.header-actions { gap: 8px; margin-left: auto; flex-wrap: wrap; }
.header-actions > .btn-action-ghost { display: none; }
.capture-bar-wrapper { padding: 0 0 18px; margin: 0; }
.capture-real-box { background: var(--c-bg); border: 1px solid var(--c-border); box-shadow: none; border-radius: 8px; min-height: 48px; }
.cap-input { font-size: 13px; }
.cap-right-btns kbd { color: var(--c-text-secondary); font-size: 15px; }
.capture-interpretation { gap: 12px; padding: 0 4px 20px; color: var(--c-primary); font-size: 12px; }
.capture-interpretation small { color: var(--c-text-secondary); font-size: 11px; }
.tasks-main-list-card { background: transparent; border: 0; box-shadow: none; border-radius: 0; margin-top: 8px; }
.list-section-header { padding: 12px 0; border-bottom: 1px solid var(--c-border); }
.lsh-title { font-size: 12px; font-weight: 600; }
.lsh-sub { display: none; }
.lsh-badge { background: transparent; font-size: 11px; }
.task-rows-stack { padding: 8px 0; gap: 0; }
.task-focus-pane :deep(.task-card) { border: 0; border-bottom: 1px solid var(--c-border); border-radius: 0; box-shadow: none; padding: 15px 4px; background: transparent; }
.task-focus-pane :deep(.task-card:hover) { background: var(--c-bg-hover); transform: none; }
.task-focus-pane :deep(.task-name-text) { font-size: 14px; font-weight: 450; }
.task-focus-pane :deep(.task-check) { width: 18px; height: 18px; border-radius: 6px; border-width: 1.5px; }
.task-focus-pane :deep(.task-meta) { font-size: 11px; margin-top: 5px; }
.task-navigation button:focus-visible { outline: 2px solid var(--c-primary); outline-offset: 2px; }
@media (max-width: 1100px){ .stitch-tasks-workspace { grid-template-columns: 184px minmax(0, 1fr); } .task-focus-pane { padding: 28px 24px; } .header-actions { margin-left: 0; } }

</style>

<style scoped>
/* 窄窗：两个下拉框接管侧边栏。原来这条规则没有任何 @media 包裹，
   下拉框在任何宽度下都不渲染——等于白写了一整套 mobile filters
   （SettingsView 的 settings-mobile-nav 同一个坑，已经修过一轮）。
   口径与 SettingsView 一致：1100px 以下隐藏侧栏、显示下拉。 */
.task-mobile-filters { display: none; gap: 10px; flex-wrap: wrap; padding: 0 0 14px; }
.task-mobile-filters select { flex: 1; min-width: 0; font: inherit; font-size: 12px; color: var(--c-text); background: var(--c-bg-card); border: 1px solid var(--c-border); border-radius: var(--c-radius); padding: 7px 8px; }
.task-mobile-filters select:focus-visible { outline: 2px solid var(--c-primary); outline-offset: 1px; }

@media (max-width: 1100px) {
  .stitch-tasks-workspace { grid-template-columns: minmax(0, 1fr); }
  .task-navigation { display: none; }
  .task-mobile-filters { display: flex; }
}

</style>
