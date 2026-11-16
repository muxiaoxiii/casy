<script setup>
import { useViewMemory } from '../../../composables/useViewMemory'
import ContextMenu from "../../../shared/components/ContextMenu.vue"
import { useContextActions } from "../../../shared/composables/useContextActions"
import { useListNavigation } from "../../../shared/composables/useListNavigation"
const { contextMenu: objectMenu, showContextMenu: showObjectMenu } = useContextActions()

import { taskPlanLabel } from '../../../shared/utils/taskSchedule'
import { parseLocalDate, todayLocalISO } from '../../../shared/utils/date'
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import { useRouter, useRoute } from 'vue-router'
import { useCasesStore } from '../../../stores/cases'
import { useTasksStore } from '../../../stores/tasks'
import { casyContext } from '../../../core/plugin/context'
import { FILE_CATEGORIES, filterAndSortFiles, formatFileSize, getFileExt } from '../lib/fileUtils'
import { buildMemoRecord, normalizeMemoDate, parseMemosFromNotes } from '../lib/memoUtils'
import { ElMessage } from 'element-plus'
import { confirmAction, promptAction } from '../../../shared/composables/useConfirmAction'
import {
  Search,
  Filter,
  Plus,
  ArrowRight,
  FolderOpened,
  Folder,
  Document,
  Clock,
  Briefcase,
  Check,
  More,
  Delete,
  View,
  TopRight,
  Share,
  Files,
  Timer,
  Calendar,
  Rank,
  TrendCharts,
  User,
  Location,
  Edit,
  OfficeBuilding,
  ScaleToOriginal,
  DocumentCopy,
  CopyDocument,
  FolderAdd,
  ArrowRightBold,
  ArrowLeft,
  Notebook,
  List,
  FullScreen,
  Position,
  Warning,
  Tickets,
  CollectionTag,
  MagicStick,
  Opportunity,
  ChatDotRound,
  Bell,
  Reading,
  Close,
  Upload,
  AlarmClock,
} from '../../../shared/icons'
import CaseFilterBar from '../components/CaseFilterBar.vue'
import CaseViewSwitcher from '../components/CaseViewSwitcher.vue'
import CaseWizard from '../components/CaseWizard.vue'
import CaseAttributes from '../components/CaseAttributes.vue'
import ProcedureBoard from '../components/ProcedureBoard.vue'
import WhiteboardEntry from '../../whiteboard/components/WhiteboardEntry.vue'
import CaseImportDialog from '../components/CaseImportDialog.vue'
import StateFeedback from '../../../shared/components/StateFeedback.vue'
import EmptyState from '../../../shared/components/EmptyState.vue'
import SkeletonCard from '../../../shared/components/SkeletonCard.vue'
import {
  CIVIL_STATUS_LABELS,
  INVALIDATION_STATUS_LABELS,
  ADMIN_STATUS_LABELS,
} from '../../../types'
const router = useRouter()
const route = useRoute()
const casesStore = useCasesStore()
const tasksStore = useTasksStore()
const showCaseWizard = ref(false)
const showExcelImportDialog = ref(false)
const showEditOverviewDialog = ref(false)
const showCaseFilters = ref(false)
const selectedCaseId = ref('')
// 导出 CSV 进行中（审查 P1-18a：接通 CaseFilterBar 的导出按钮）
const exporting = ref(false)
// 完整工作区模式（隐藏左侧案件列表，展开丰富标签页与全量编辑）
const isFullWorkspace = ref(false)
// 当前激活的标签页
const selectedTab = ref('overview') // 'overview' | 'timeline' | 'record' | 'tracks' | 'files'
// 卷宗文件与目录树状态
const caseFiles = ref([])
const caseDirs = ref([])
const caseFilesError = ref('')
/** 卷宗目录树读取失败的原因。原来只有一条 toast，3 秒后树就静默只剩根节点。 */
const caseDirsError = ref('')
const filesLoading = ref(false)
const selectedDirRel = ref('') // '' 代表根目录（穿透全部），非空代表具体子文件夹（不穿透）
const activeCategory = ref('all')
const fileSortOrder = ref('added') // 'added' | 'recent' | 'name'
const fileSearchQuery = ref('')
// 时间轴状态与过滤器
const domainTimeline = ref([])
const timelineFilter = ref('all') // 'all' | 'task' | 'event' | 'deadline' | 'doc' | 'memo'
useViewMemory('cases', { selectedCaseId, selectedTab, selectedDirRel, activeCategory, fileSortOrder, fileSearchQuery, timelineFilter }, ["#main-content"])
const calendarEvents = ref([])
/** 本案日程（calendar_events / 庭审 / 期限投影）读取失败的原因。 */
const caseEventsError = ref('')
/** 案件域时间线（case_logs / hearings / tasks / procedure_events）读取失败的原因。
   修前和上面那个共用一个 ref，而下面 loadCaseEvents 里 `res.ok` 分支会无条件把
   共享的那个 ref 清空——于是"日程读成功、域时间线读失败"时错误被自己抹掉，
   时间轴照样渲染"暂无该分类时序记录"。两路数据分开报错。 */
const caseDomainError = ref('')
// 办案笔记/备忘列表
const caseMemos = ref([])
// ── 记录工作台输入表单 ──
const recordType = ref('memo') // 'memo' | 'task' | 'event'
const memoForm = ref({
  title: '',
  content: '',
  tags: ['办案记录'],
})
// priority 的合法取值只有 DB CHECK 认的那几个：
//   urgent_important / important / urgent / normal / NULL
//   （src-tauri/src/db/schema.rs:222）
// 原来是 'medium'——Rust 侧 UpdateTaskPatch::validate 的白名单里没有它
// （tasks.rs:1021-1035），而它又是下拉框的**默认选中项**，
// 于是"创建并排期待办"不碰优先级就必失败；选"重要 (High)"能过 Rust
// 却撞 SQLite CHECK。整个优先级下拉三个选项只有一个能用。
// 与 tasks 模块的统一词汇对齐：normal / important / urgent
// （src/modules/tasks/utils/taskForm.ts:48）。
const taskForm = ref({
  taskName: '',
  dueDate: '',
  priority: 'normal',
  estimatedMinutes: 30,
  context: '办案推进',
})
const eventForm = ref({
  title: '',
  eventDate: '',
  eventType: 'court',
  location: '',
  reminderDate: '',
  notes: '',
})
// ── 任务编辑抽屉 ──
const showTaskDrawer = ref(false)
const editingTask = ref(null)
const fileCategories = FILE_CATEGORIES
// 案件要素编辑表单
const trackOptions = [
  { value: 'patent_invalidation', label: '专利无效宣告程序' },
  { value: 'civil_tort', label: '民事诉讼程序 (侵权/合同)' },
  { value: 'admin_litigation', label: '行政诉讼程序' },
  { value: 'arbitration', label: '商事仲裁程序' },
  { value: 'other', label: '非诉业务 / 常年顾问 / 其他' },
]
// 标准诉讼程序推荐节点库
const STANDARD_PROCEEDING_NODES = {
  civil_tort: [
    { key: 'filing', label: '起诉与立案' },
    { key: 'service', label: '送达与管辖' },
    { key: 'evidence', label: '证据交换与举证' },
    { key: 'trial', label: '法庭庭审质证' },
    { key: 'judgment', label: '判决与上诉/执行' },
  ],
  patent_invalidation: [
    { key: 'petition', label: '无效宣告请求' },
    { key: 'acceptance', label: '国知局受理立案' },
    { key: 'response', label: '答辩与意见陈述' },
    { key: 'oral_hearing', label: '口头审理辩论' },
    { key: 'decision', label: '审查决定与司法救济' },
  ],
  admin_litigation: [
    { key: 'filing', label: '行政起诉立案' },
    { key: 'defense', label: '行政行为举证答辩' },
    { key: 'cross_exam', label: '法庭质证与辩论' },
    { key: 'verdict', label: '裁判送达与履行' },
  ],
  arbitration: [
    { key: 'request', label: '仲裁申请与立案' },
    { key: 'tribunal', label: '组庭与仲裁员选定' },
    { key: 'hearing', label: '开庭审理与辩论' },
    { key: 'award', label: '裁决生效与执行' },
  ],
}
const selectedCase = computed(() => {
  return casesStore.cases.find((item) => item.id === selectedCaseId.value)
    || null
})
// 第三人列表。原来是 `JSON.parse(...)` 直接当数组用，模板里 `party.name` /
// `party.role` 一路解引用——库里存了 `[null]` 或 `"abc"` 这类值时，
// 渲染函数里抛异常，整个案件工作区白屏（不只是这一块消失）。
// 现在：解析失败/不是数组/元素不是对象，一律归一成 []。
const selectedThirdParties = computed(() => {
  const raw = selectedCase.value?.thirdParties
  if (!raw) return []
  let parsed
  try { parsed = JSON.parse(raw) } catch { return [] }
  if (!Array.isArray(parsed)) return []
  return parsed.filter((p) => p !== null && typeof p === 'object')
})
// 当前案件关联的任务列表 (活跃 + 已完成)
const caseAllTasks = computed(() => {
  return selectedTasks.value
})
const selectedTasks = ref([])
/** 本案待办读取失败的原因。原来失败时静默把数组留空，
 *  摘要卡就显示"暂无待处理事项 · 状态良好"、进度环显示 -/0%——
 *  一张理直气壮的全员通过单，而实际只是没读到。 */
const caseTasksError = ref('')
let selectedTaskVersion = 0
watch([() => selectedCase.value?.id, () => tasksStore.tasks], async ([caseId]) => {
  const version = ++selectedTaskVersion
  selectedTasks.value = []
  caseTasksError.value = ''
  if (!caseId) return
  const result = await casyContext.tasks.list({caseId})
  if (version !== selectedTaskVersion) return
  if (result.ok) selectedTasks.value = result.data || []
  else caseTasksError.value = result.error || '本案待办读取失败'
}, {immediate:true,deep:true})

/** 手动重试本案待办读取（供上面的错误 alert 调用） */
async function refreshCaseTasks() {
  caseTasksError.value = ''
  const caseId = selectedCase.value?.id
  if (!caseId) return
  const result = await casyContext.tasks.list({ caseId })
  if (result.ok) selectedTasks.value = result.data || []
  else caseTasksError.value = result.error || '本案待办读取失败'
}
// 当前案件的最近待办列表 (最近 4 项)
const caseUpcomingTasks = computed(() => {
  return caseAllTasks.value.filter((t) => !t.completed).slice(0, 4)
})
// 通用并行程序数据计算
const proceedingsList = computed(() => {
  const item = selectedCase.value
  if (!item) return []
  const track = item.track || 'patent_invalidation'
  const isLitigation = ['civil_tort', 'patent_invalidation', 'admin_litigation', 'arbitration'].includes(track)
  if (isLitigation) {
    const nodes = STANDARD_PROCEEDING_NODES[track] || []
    return [
      {
        id: 'proc-main',
        name: trackLabel(track),
        isStandard: true,
        progress: null,
        statusLabel: item.caseStatus || '未填写',
        colorVar: 'var(--c-primary)',
        nodes: nodes.map((node) => ({
          ...node,
          state: 'upcoming',
        })),
      },
    ]
  }
  // 非诉/通用事项: 不强制推荐诉讼节点
  return [
    {
      id: 'proc-general',
      name: '业务推进计划 (通用流程)',
      isStandard: false,
      progress: null,
      statusLabel: item.caseStatus || '未填写',
      colorVar: 'var(--c-primary)',
      nodes: [],
    },
  ]
})
const overallProgress = computed(() => {
  const list = caseAllTasks.value
  if (!list.length) return 0
  return Math.round(list.filter(task => task.completed).length / list.length * 100)
})
/**
 * `get_calendar_events` 的 eventType → 时间轴分类。
 * 六种 eventType 见 src-tauri/src/commands/calendar.rs:100-165：
 * task / hearing / deadline_red / deadline_yellow / deadline_green / event。
 * 期限三档是同一个语义（都是 case_deadlines 的投影，只是剩余天数不同），
 * 在时间轴里归成一类，靠 urgency 保留原始档位供样式区分。
 */
const CALENDAR_EVENT_KIND = {
  deadline_red: 'deadline',
  deadline_yellow: 'deadline',
  deadline_green: 'deadline',
  hearing: 'event',
  task: 'task',
  event: 'event',
}
/**
 * 聚合全景时间轴流 (本案全部事件、任务、发文、绝限、收文、备忘笔记)
 */
const fullTimelineItems = computed(() => {
  const c = selectedCase.value
  if (!c) return []
  const items = []
  // 1. 办案备忘笔记
  caseMemos.value.forEach((m) => {
    items.push({
      id: `memo-${m.id}`,
      type: 'memo',
      title: m.title || '办案纪要与策略备忘',
      date: m.date || m.createdAt || '',
      time: m.time || '',
      content: m.content,
      tags: m.tags || ['办案笔记'],
      raw: m,
    })
  })
  // 2. 案件任务
  caseAllTasks.value.forEach((t) => {
    items.push({
      id: `task-${t.id}`,
      type: 'task',
      title: t.taskName,
      date: t.dueDate || t.deadline || '待排期',
      completed: Boolean(t.completed),
      priority: t.priority || 'normal',
      content: t.description || (t.estimatedMinutes ? `预计工时: ${t.estimatedMinutes}分钟` : '未填写预估时长'),
      raw: t,
    })
  })
  // 3. 客观法庭事件与日历排期
  domainTimeline.value.filter(ev=>ev.sourceTable!=='tasks').forEach((ev) => {
    items.push({id:`domain-${ev.id}`,type:'event',title:ev.title,date:ev.eventDate,content:ev.detail,sourceTable:ev.sourceTable})
  })
  // 修前：`filter(ev=>ev.type==='event')`。而 `get_calendar_events` 吐出来的
  // eventType 有六种——task / hearing / deadline_red / deadline_yellow /
  // deadline_green / event（src-tauri/src/commands/calendar.rs:100-165）。
  // 只留 'event' 等于把庭审、任务、和**全部期限预警**都丢了。
  // 后果一：`fullTimelineItems` 里 type:'deadline' 只可能来自遗留列
  //   reliefDeadline（下面那个"旧字段救济期限"），于是"期限记录"筛选丸
  //   几乎永远点出"暂无该分类时序记录"——而案件明明有 case_deadlines。
  // 后果二：hearing 类型的客观事件也进不了时间轴。
  // 这里按语义归位：期限三档 → deadline；庭审 → event；任务 → task。
  calendarEvents.value.forEach((ev) => {
    const kind = CALENDAR_EVENT_KIND[ev.type] || 'event'
    items.push({
      id: `event-${ev.id}`,
      type: kind,
      title: ev.title,
      date: ev.eventDate || ev.date,
      time: ev.startTime || '全天',
      content: ev.location ? `地点: ${ev.location}` : ev.notes || (kind === 'deadline' ? '程序期限' : '法庭审理与日程'),
      urgency: ev.type,
      raw: ev,
    })
  })
  // 4. 案件法定里程碑 (立案、开庭、绝限)
  if (c.filingDate) {
    items.push({
      id: 'stat-filing',
      type: 'event',
      title: '案件正式受理立案',
      date: c.filingDate,
      content: `案号: ${c.caseNo || '未填写'} · 受诉机构: ${c.court || '未填写'}`,
    })
  }
  if (c.reliefDeadline) {
    items.push({
      id: 'stat-relief',
      type: 'deadline',
      title: '旧字段救济期限 · 待核对',
      date: c.reliefDeadline,
      content: '原始字段保留供核对；具体责任方、起算与期限依据请查看程序事项',
    })
  }
  if (c.trialDate && !domainTimeline.value.some(e=>e.sourceTable==='hearings')) {
    items.push({
      id: 'stat-trial',
      type: 'event',
      title: '旧字段开庭 / 口审 · 待核对',
      date: c.trialDate,
      content: `合议组: ${c.judgePanel || '未填写'} · 书记员: ${c.clerk || '未填写'}`,
    })
  }
  // 5. 卷宗收发文
  caseFiles.value.forEach((f) => {
    const isSummons = f.category === 'summons' || f.category === 'received'
    const isSubmitted = f.category === 'submitted'
    items.push({
      id: `file-${f.id}`,
      type: 'doc',
      title: isSummons ? `【归卷·收文】${f.fileName}` : isSubmitted ? `【归卷·发文】${f.fileName}` : `【存卷】${f.fileName}`,
      date: f.createdAt ? f.createdAt.slice(0, 10) : '',
      content: `入库日期不代表实际收文或送达日。大小: ${formatFileSize(f.fileSize)} · 分类: ${f.category || '卷宗材料'}`,
      raw: f,
    })
  })
  // 按日期倒序排列
  items.sort((a, b) => (b.date || '').localeCompare(a.date || ''))
  return items
})
// 筛选后的时间轴列表
const filteredTimelineItems = computed(() => {
  if (timelineFilter.value === 'all') return fullTimelineItems.value
  return fullTimelineItems.value.filter((item) => item.type === timelineFilter.value)
})
/**
 * 卷宗文件列表穿透与非穿透逻辑
 */
const sortedCaseFiles = computed(() => filterAndSortFiles(caseFiles.value, {
  selectedDirRel: selectedDirRel.value,
  activeCategory: activeCategory.value,
  searchQuery: fileSearchQuery.value,
  sortOrder: fileSortOrder.value,
}))
function trackLabel(track) {
  return trackOptions.find((option) => option.value === track)?.label || '其他事项'
}
/** 期限紧急度 → 样式类 */
function urgencyClass(item) {
  return 'is-' + (item?.deadlineUrgency || 'green')
}

/** 案件索引卡的期限提示：把 nextDeadlineDate 换算成"几天后到期" */
function deadlineHint(item) {
  const date = item?.nextDeadlineDate
  if (!date) return ''
  // 时区（审查 P1-2 同类）：原实现是 `new Date(today.toDateString())`——
  // 依赖 V8 对 "Fri Nov 14 2026" 这种 locale 字符串的解析，行为未规格化，
  // 且与截止日侧的 `T00:00:00` 本地午夜不是同一套口径。
  // 改用仓库里为这件事专门写的 shared/utils/date：两侧都按本地日期。
  const due = parseLocalDate(String(date))
  if (!due) return String(date).slice(0, 10)
  const today = parseLocalDate(todayLocalISO())
  if (!today) return String(date).slice(0, 10)
  const days = Math.round((due.getTime() - today.getTime()) / 86400000)
  if (days < 0) return `期限已逾期 ${-days} 天`
  if (days === 0) return '期限今天到期'
  return `期限 ${days} 天后到期`
}

function statusBadgeClass(status) {
  if (!status) return 'badge-active'
  if (status.includes('庭') || status.includes('Trial')) return 'badge-risk'
  if (status.includes('审') || status.includes('Pre-trial')) return 'badge-discovery'
  if (status.includes('诉') || status.includes('Appeal')) return 'badge-warning'
  if (status.includes('完结') || status.includes('Closed')) return 'badge-muted'
  return 'badge-active'
}
function selectCase(item) {
  selectedCaseId.value = item.id
  router.replace({ query: { ...route.query, caseId: item.id } })
  selectedDirRel.value = ''
  loadCaseMemos(item)
  loadCaseFiles()
  loadCaseEvents()
}
// 列表键盘流（j/k/Enter/Esc）：案件索引侧栏（bunny 10 第 4 步）
// 同 TasksView：本文件是 <script setup>（无 lang="ts"），`ref<HTMLElement|null>(null)`
// 会被按 JS 求值成 0 而不是一个 ref，Vue 每次挂载都警告 non-ref value。
const caseListEl = ref(null)
const caseNav = useListNavigation(computed(() => casesStore.cases), {
  onOpen: (item) => selectCase(item),
  container: caseListEl,
})

function enterFullWorkspace() {
  isFullWorkspace.value = true
}
function exitFullWorkspace() {
  isFullWorkspace.value = false
}
// 加载案件备忘
function loadCaseMemos(item) {
  caseMemos.value = parseMemosFromNotes(item?.notes)
}
// 加载案件文件与目录
let filesRequest = 0
async function loadCaseFiles() {
  const request = ++filesRequest
  const id = selectedCaseId.value
  caseFiles.value = []; caseDirs.value = []
  caseFilesError.value = ''
  caseDirsError.value = ''
  if (!selectedCase.value) {
    caseFiles.value = []
    caseDirs.value = []
    return
  }
  filesLoading.value = true
  try {
    const [filesRes, dirsRes] = await Promise.all([
      casyContext.files.list(selectedCase.value.id),
      casyContext.files.listCaseDirs(selectedCase.value.id),
    ])
    // 过期响应：内容丢弃，但 loading 必须由 finally 收。
    // 原来是 `return` 直接跳出去，filesLoading 永远停在 true——
    // 连点案件 A 再点 B，A 的响应后到就把卷宗标签页死死按在 loading 遮罩下，
    // 没有内容也没有空态（空态是 `v-else-if="!filesLoading"` 的门）。
    if (request !== filesRequest || id !== selectedCaseId.value) return
    if (filesRes.ok && Array.isArray(filesRes.data)) {
      caseFiles.value = filesRes.data
    } else {
      caseFiles.value = []
      caseFilesError.value = filesRes.error || '案件文件读取失败'
    }
    // 修前这里只有一条 3 秒的 toast。 toast 消失之后，目录树安安静静只剩
    // 一个根节点——和"这个案件真的没有子文件夹"长得一模一样，
    // 而文件列表那边（caseFilesError）一直有内联 alert + 重试。
    // 同一屏两种待遇，而且目录这边还没有重试入口。
    if (dirsRes.ok && Array.isArray(dirsRes.data)) {
      caseDirs.value = dirsRes.data
    } else {
      caseDirs.value = []
      caseDirsError.value = dirsRes.error || '卷宗目录读取失败'
    }
  } finally {
    if (request === filesRequest) filesLoading.value = false
  }
}
// 加载案件日历事件
let eventsRequest = 0
async function loadCaseEvents() {
  const request = ++eventsRequest; const id = selectedCaseId.value
  calendarEvents.value = [];domainTimeline.value=[]
  caseEventsError.value = ''
  caseDomainError.value = ''
  if (!selectedCase.value) return
  const now = new Date()
  // 修前：只查当前这一个月——`get_calendar_events` 的 month_count 不传就是 1
  // （src-tauri/src/commands/calendar.rs:67 `month_count.unwrap_or(1)`）。
  // 而 `get_case_timeline` 只覆盖 case_logs/hearings/tasks/procedure_events，
  // **不含** calendar_events（src-tauri/src/commands/timeline.rs），
  // 于是这条调用是用户自建日程在时间轴里的唯一来源，却只有 1 个月窗口。
  // 症状：submitEvent 弹"客观事件已记入本案时间轴与日历"，然后只重查当前月
  // ——上个月/下个月的事件永远不出现，而这个 tab 叫"全景"。
  // Rust 侧上限 12 个月（`(1..=12).contains(&count)`），所以取
  // "当前月往前 6 个月起、共 12 个月"：前后各半年，覆盖开庭回溯与期限预告
  // 最常见的区间，又不越界。
  const windowStart = new Date(now.getFullYear(), now.getMonth() - 6, 1)
  const [res, domain] = await Promise.all([casyContext.calendar.events(windowStart.getFullYear(), windowStart.getMonth() + 1, 12),casyContext.cases.timeline(id)])
  if (request !== eventsRequest || id !== selectedCaseId.value) return
  // 修前：`if(domain.ok)` 没有 else ——案件域时间线读失败时静默留空数组，
  // 时间轴渲染"暂无该分类时序记录"，和一个真的没有历史的案件长得一模一样。
  if(domain.ok)domainTimeline.value=domain.data || []
  else caseDomainError.value = domain.error || '案件域时间线读取失败'
  if (res.ok && Array.isArray(res.data)) {
    calendarEvents.value = res.data.filter((ev) => ev.caseId === id)
  } else caseEventsError.value = res.error || '案件日程读取失败'
}
// 快速完成/取消待办
async function toggleCaseTask(task) {
  const newDone = !task.completed
  const res = await casyContext.tasks.update({ id: task.id, completed: newDone ? 1 : 0 })
  // 后端失败：报错并退出，不弹成功、不刷新列表
  if (!res.ok) return ElMessage.error(res.error || '操作失败')
  ElMessage.success(newDone ? '任务已完成' : '已恢复待办')
  await tasksStore.loadTasks()
}
// 打开任务编辑抽屉
function openTaskDrawer(task) {
  editingTask.value = {
    ...task,
    subtasks: task.subtasks || [],
  }
  showTaskDrawer.value = true
}
// 保存任务抽屉编辑
async function saveEditingTask() {
  if (!editingTask.value) return
  const res = await casyContext.tasks.update({
    id: editingTask.value.id,
    taskName: editingTask.value.taskName,
    dueDate: editingTask.value.dueDate,
    dueTime: editingTask.value.dueTime,
    priority: editingTask.value.priority,
    estimatedMinutes: Number(editingTask.value.estimatedMinutes) || 30,
    context: editingTask.value.context,
    description: editingTask.value.description,
  })
  if (res.ok) {
    ElMessage.success('待办详情已保存')
    showTaskDrawer.value = false
    await tasksStore.loadTasks()
  } else {
    ElMessage.error(res.error || '保存失败')
  }
}
// 删除任务
async function deleteTaskFromDrawer() {
  if (!editingTask.value) return
  // 原来 `let confirmed = false; try/catch{}`：空 catch 把确认框没能打开
  // 也当成用户取消，删除按钮静默无反应。
  if (!await confirmAction('确定删除此任务吗？', '删除确认', {
    type: 'warning', failureHint: '删除确认未能打开，请重试',
  })) return
  const res = await casyContext.tasks.remove(editingTask.value.id)
  if (!res.ok) return ElMessage.error(res.error || '删除任务失败')
  ElMessage.success('任务已删除')
  showTaskDrawer.value = false
  await tasksStore.loadTasks()
}
// 记录工作台三个提交按钮共用一个忙标记。
//
// 这三个都是原生 <button>（不是 el-button），吃不到 Element Plus 自带的
// `loading` 点击屏蔽，于是双击就连写两条：备忘存两份、待办建两个。
// CaseDetailView 的 saveHearing 和 CaseWizard.save 都有这个守卫，这里补上。
const recordSubmitting = ref(false)

// ── 记录工作台核心操作 ──
// 1. 保存备忘
async function submitMemo() {
  if (recordSubmitting.value) return
  if (!memoForm.value.content.trim()) {
    ElMessage.warning('请输入备忘内容')
    return
  }
  const newMemo = buildMemoRecord({
    title: memoForm.value.title,
    content: memoForm.value.content,
    tags: memoForm.value.tags,
    caseName: selectedCase.value?.caseName,
  })
  // 先持久化（同步入库案件 notes 字段），成功后才更新本地状态：
  // 后端失败时不写入 caseMemos、不弹成功，直接报错，避免本地污染/虚假成功。
  recordSubmitting.value = true
  try {
    const nextMemos = [newMemo, ...caseMemos.value]
    const res = await casesStore.updateCase(selectedCase.value.id, {
      notes: JSON.stringify(nextMemos),
    })
    if (!res.ok) return ElMessage.error(res.error || '备忘保存失败，未写入本地')
    caseMemos.value = nextMemos
    ElMessage.success('办案备忘已记录并收录进本案时间轴')
    memoForm.value.title = ''
    memoForm.value.content = ''
    selectedTab.value = 'timeline'
  } finally { recordSubmitting.value = false }
}
// 2. 提交任务
async function submitTask() {
  if (recordSubmitting.value) return
  if (!taskForm.value.taskName.trim()) {
    ElMessage.warning('请输入任务名称')
    return
  }
  recordSubmitting.value = true
  try {
    const res = await casyContext.tasks.create({
      taskName: taskForm.value.taskName,
      caseId: selectedCase.value.id,
      dueDate: taskForm.value.dueDate || null,
      priority: taskForm.value.priority || 'normal',
      estimatedMinutes: Number(taskForm.value.estimatedMinutes) || 30,
      context: taskForm.value.context || '办案推进',
      taskType: 'action',
    })
    if (res.ok) {
      ElMessage.success('待办已创建，已同步至全局任务与日历')
      taskForm.value.taskName = ''
      taskForm.value.dueDate = ''
      await tasksStore.loadTasks()
      selectedTab.value = 'timeline'
    } else {
      ElMessage.error(res.error || '创建待办失败')
    }
  } finally { recordSubmitting.value = false }
}
// 3. 提交客观事件
async function submitEvent() {
  if (recordSubmitting.value) return
  if (!eventForm.value.title.trim()) {
    ElMessage.warning('请输入事件名称')
    return
  }
  if (!eventForm.value.eventDate) {
    ElMessage.warning('请选择事件日期')
    return
  }
  recordSubmitting.value = true
  try {
    const res = await casyContext.calendar.createEvent({
      caseId: selectedCase.value.id,
      title: eventForm.value.title,
      eventDate: eventForm.value.eventDate,
      eventType: eventForm.value.eventType,
      location: eventForm.value.location || '',
      reminderDate: eventForm.value.reminderDate || null,
      notes: eventForm.value.notes || '',
    })
    if (res.ok) {
      ElMessage.success('客观事件已记入本案时间轴与日历')
      eventForm.value.title = ''
      eventForm.value.eventDate = ''
      await loadCaseEvents()
      selectedTab.value = 'timeline'
    } else {
      ElMessage.error(res.error || '记录事件失败')
    }
  } finally { recordSubmitting.value = false }
}
// 4. 从备忘一键智能提炼并生成事件/待办
function extractFromMemo() {
  const text = memoForm.value.content
  if (!text) {
    ElMessage.warning('请先输入备忘记录文本')
    return
  }
  // 简易 NLP 抽取日期与关键词。
  //
  // 原来是本地重复实现的 `replace('年','-').replace('月','-').replace('日','')`：
  // `2026/9/15` 原样返回（斜杠形式 <input type="date"> 不认，被静默清成 ''），
  // `9月15日` 变成 `9-15`（没有年份，同样被清空）。
  // 于是"已自动提炼为「法庭开庭事件」"弹完，日期框是空的，且没有任何解释。
  // memoUtils.normalizeMemoDate 就是为这件事修的，这里直接复用。
  const dateMatch = text.match(/\d{4}[-/年]\d{1,2}[-/月]\d{1,2}/) || text.match(/\d{1,2}月\d{1,2}日/)
  const normalized = normalizeMemoDate(dateMatch?.[0])
  if (normalized) eventForm.value.eventDate = normalized
  else if (dateMatch) {
    ElMessage.warning(`没能从「${dateMatch[0]}」解析出合法日期，请手动填写`)
  }
  if (text.includes('开庭') || text.includes('口审')) {
    eventForm.value.title = '法庭开庭审理'
    eventForm.value.eventType = 'court'
    recordType.value = 'event'
    ElMessage.success('已自动提炼提取为「法庭开庭事件」，请确认并保存')
  } else if (text.includes('截止') || text.includes('到期') || text.includes('提交')) {
    taskForm.value.taskName = memoForm.value.title || text.slice(0, 30)
    recordType.value = 'task'
    ElMessage.success('已自动提炼提取为「行动待办」，请确认并保存')
  } else {
    ElMessage.info('未检测到明显开庭或绝限关键词，可手动切换上方选项')
  }
}
// 双击用默认方式打开文件
async function openFile(file) {
  if (!file?.filePath) {
    ElMessage.warning('文件路径不存在')
    return
  }
  const result = await casyContext.files.open(file.filePath)
  if (result.ok) {
    ElMessage.success(`已使用系统默认应用打开：${file.fileName}`)
  } else {
    ElMessage.error(result.error || '打开文件失败')
  }
}
// 在访达中显示文件
async function revealFile(file) {
  if (!file?.filePath) return
  const result = await casyContext.files.reveal(file.filePath)
  if (result.ok) ElMessage.success('已在访达/资源管理器中定位')
  else ElMessage.error(result.error || '定位文件失败')
}
// 复制文件路径
async function copyFilePath(file) {
  if (!file?.filePath) return
  try {
    await navigator.clipboard.writeText(file.filePath)
    ElMessage.success('文件路径已复制到剪贴板')
  } catch {
    ElMessage.info(file.filePath)
  }
}
function onFileContextMenu(event, file) {
  showObjectMenu(event, file.fileName, [
    { label: '系统默认方式打开', run: () => openFile(file) },
    { label: '在访达/资源管理器中显示', run: () => revealFile(file) },
    { label: '复制文件完整路径', run: () => copyFilePath(file) },
    { label: '从卷宗中移除', separator: true, danger: true, run: () => deleteFile(file) },
  ])
}
async function createSubdir() {
  if (!selectedCase.value) return
  // 原来 try/catch 里写"用户取消：属预期"，但空 catch 同时吃掉输入框
  // 没能打开的情况——按钮看着完全没反应。
  const input = await promptAction(
    '请输入新建文件夹名称',
    '新建卷宗子文件夹',
    { inputPlaceholder: '如：06_补充反诉证据', inputValue: '',
      failureHint: '文件夹名称输入框未能打开，请重试' }
  )
  const dirName = (input || '').trim()
  if (!dirName) return
  const res = await casyContext.files.createSubdir(selectedCase.value.id, null, dirName)
  if (res.ok) {
    ElMessage.success('子文件夹已创建')
    await loadCaseFiles()
    selectedDirRel.value = dirName
  } else {
    ElMessage.error(res.error || '创建失败')
  }
}
async function deleteFile(file) {
  // 原来 `let confirmed = false; try/catch{}`：catch 空着，注释却写着
  // "用户取消：属预期"——确认框没能打开时同样是静默返回。
  if (!await confirmAction(`确定从案件卷宗中移除「${file.fileName}」吗？`, '删除确认', {
    confirmButtonText: '移除',
    cancelButtonText: '取消',
    type: 'warning',
    failureHint: '移除确认未能打开，请重试',
  })) return
  const res = await casyContext.files.remove(file.id)
  if (!res.ok) return ElMessage.error(res.error || '移除文件登记失败')
  ElMessage.success('已移除文件登记')
  await loadCaseFiles()
}
// 唯一的案件二级菜单：进入完整卷宗管理工作台
function openSelectedFiles() {
  if (!selectedCase.value) return
  router.push({ name: 'files', params: { caseId: selectedCase.value.id } })
}
function openEditOverviewModal() {
  if (selectedCase.value) showEditOverviewDialog.value = true
}
// 案件域事件订阅（审查 P1-18c）：除 inbox:confirmed 外，case:created/updated/deleted/imported
// 也来自其他视图（导入对话框、案件详情、AI 工具），必须刷新列表；清理纪律同 DashboardView。
const caseEventOffs = []
for (const event of ['inbox:confirmed', 'case:created', 'case:updated', 'case:deleted', 'case:imported']) {
  caseEventOffs.push(casyContext.on(event, () => {
    casesStore.loadCases()
    tasksStore.loadTasks()
    if (selectedCaseId.value) {
      loadCaseFiles(); loadCaseEvents()
      // 备忘也要重取：notes 是 case 上的一列，别处（案件详情、AI 工具）
      // 改过之后这里只重拉列表和文件，"本案时间轴"里的备忘会一直停在旧内容，
      // 直到用户重新点一次案件。
      loadCaseMemos(selectedCase.value)
    }
  }))
}
onUnmounted(() => caseEventOffs.forEach(off => off()))
onMounted(async () => {
  if (trackOptions.some(option => option.value === route.query.track)) {
    casesStore.filter.track = route.query.track
    casesStore.page = 1
    showCaseFilters.value = true
  }
  await Promise.all([
    casesStore.loadCases(),
    tasksStore.loadTasks(),
  ])
  const wanted = typeof route.query.caseId === 'string' ? route.query.caseId : ''
  if (wanted && !casesStore.cases.some(c => c.id === wanted)) {
    await router.replace({ name: 'case-detail', params: { id: wanted } }); return
  }
  selectedCaseId.value = wanted || casesStore.cases.find(item => item.id === selectedCaseId.value)?.id || casesStore.cases[0]?.id || ''
  if (selectedCase.value) {
    loadCaseMemos(selectedCase.value)
    await loadCaseFiles()
    await loadCaseEvents()
  }
})
watch(
  () => casesStore.cases,
  (items) => {
    if (!items.length) {
      selectedCaseId.value = ''
      caseFiles.value = []
      return
    }
    if (route.query.caseId && route.query.caseId !== selectedCaseId.value) return
    if (!items.some((item) => item.id === selectedCaseId.value)) {
      selectCase(items[0])
    }
  }
)
watch(() => route.query.caseId, id => {
  if (typeof id !== 'string' || id === selectedCaseId.value) return
  const found = casesStore.cases.find(c => c.id === id)
  if (found) selectCase(found)
  else router.replace({name:'case-detail', params:{id}})
})
watch(selectedCaseId, () => {
  showEditOverviewDialog.value = false
})
function onSearch() {
  casesStore.page = 1
  casesStore.loadCases()
}
// 侧栏搜索防抖（审查 P1-18e）：与 CaseFilterBar 的 300ms 防抖一致，避免每敲一字全量重载
let sidebarSearchTimer = null
function onSidebarSearch(value) {
  casesStore.filter.search = value
  if (sidebarSearchTimer) clearTimeout(sidebarSearchTimer)
  sidebarSearchTimer = setTimeout(() => onSearch(), 300)
}
// 侧栏空态「清除筛选」：清空搜索与轨道筛选后重新加载
function clearSidebarCaseFilters() {
  casesStore.filter.search = ''
  casesStore.filter.track = ''
  casesStore.page = 1
  casesStore.loadCases()
}
// 导出 CSV（审查 P1-18a）：CaseFilterBar 的导出按钮此前无人监听，接通 CasesService.exportCases
async function exportCasesCsv() {
  if (exporting.value) return
  exporting.value = true
  try {
    const result = await casyContext.cases.exportCases('csv', { ...casesStore.filter })
    if (!result.ok) ElMessage.error(result.error || '导出失败')
    else ElMessage.success(`已导出到 ${result.data || '下载目录'}`)
  } finally {
    exporting.value = false
  }
}
// 分页（审查 P1-3）：页变更时写入 store.page 并重载，使超过 perPage 的案件可访问。
async function onPageChange(page) {
  casesStore.page = page
  await casesStore.loadCases()
}
// 处理向导提交
async function handleCreateCase(formData) {
  const result = await casesStore.createCase(formData)
  if (result.ok) {
    ElMessage.success('案件已创建')
    selectedCaseId.value = result.data.id
    loadCaseFiles()
  } else {
    ElMessage.error(result.error || '创建失败')
  }
  return result
}
</script>
<template>
  <div class="ui-col stitch-cases-view" style="gap:16px">
    <el-alert v-if="casesStore.listError && casesStore.cases.length" :title="casesStore.listError" type="error" :closable="false"><el-button text @click="casesStore.loadCases()">重试</el-button></el-alert>
    <!-- ═══ 顶部 Action Bar (完整工作区模式下切换返回按钮) ═══ -->
    <div class="ui-row ui-row--between cases-topbar" style="gap:16px">
      <div class="ui-row topbar-heading" style="gap:16px">
        <template v-if="isFullWorkspace">
          <button class="ui-row btn-back-cases-list" style="gap:6px" @click="exitFullWorkspace">
            <el-icon><ArrowLeft /></el-icon>
            <span>返回案件列表</span>
          </button>
          <div class="ui-col topbar-ws-title" style="gap:2px">
            <span class="eyebrow-kicker">Full Matter Workspace</span>
            <h1 class="page-main-title">{{ selectedCase?.caseName || '案件工作区' }}</h1>
          </div>
        </template>
        <template v-else>
          <h1 class="page-main-title">案件</h1>
        </template>
      </div>
      <div class="ui-row topbar-actions" style="gap:12px">
        <template v-if="!isFullWorkspace">
          <button
            class="ui-row btn-action-filter" style="gap:6px"
            :class="{ active: showCaseFilters }"
            @click="showCaseFilters = !showCaseFilters"
          >
            <el-icon :size="16"><Filter /></el-icon>
            <span>{{ showCaseFilters ? '收起筛选' : '筛选' }}</span>
          </button>
          <!-- 看板 / 关系网络两个路由此前在全仓库没有任何入口（见 CaseViewSwitcher 头注），
               这里补上；三个视图各放一个实例，横跳不会把自己困住。 -->
          <CaseViewSwitcher />
          <button class="ui-row btn-action-import" style="gap:6px" @click="showExcelImportDialog = true" title="从 Excel / 飞书多维表格批量导入案件">
            <el-icon :size="15"><Upload /></el-icon>
            <span>批量导入</span>
          </button>
          <button class="ui-row btn-action-primary" style="gap:6px" @click="showCaseWizard = true">
            <el-icon :size="16"><Plus /></el-icon>
            <span>新建案件</span>
          </button>
        </template>
        <template v-else>
          <button class="ui-row btn-edit-all-facts" style="gap:6px" @click="openEditOverviewModal">
            <el-icon><Edit /></el-icon>
            <span>编辑全案要素</span>
          </button>
        </template>
      </div>
    </div>
    <!-- 筛选面板（抽屉式） -->
    <transition name="vslide">
      <section v-if="showCaseFilters && !isFullWorkspace" class="filter-drawer-well">
        <CaseFilterBar
          :filter="casesStore.filter"
          :total="casesStore.total"
          :exporting="exporting"
          @update:filter="casesStore.setFilter"
          @search="onSearch"
          @create="showCaseWizard = true"
          @export="exportCasesCsv"
        />
      </section>
    </transition>
    <!-- ═══ 工作台主布局 (Master-Detail / Full Workspace) ═══ -->
    <div class="ui-grid cases-master-detail" :class="{ 'full-workspace-mode': isFullWorkspace }">
      <!-- ── 左侧 320px 案件列表 (进入完整工作区时隐藏) ── -->
      <aside v-if="!isFullWorkspace" class="ui-col cases-sidebar-index" style="gap:12px">
        <div class="search-input-box">
          <el-icon class="search-ico" :size="15"><Search /></el-icon>
          <input
            :value="casesStore.filter.search"
            class="input-clean"
            placeholder="搜索案件"
            aria-label="搜索案件"
            @input="(e) => onSidebarSearch(e.target.value)"
          />
        </div>
        <!-- 仅在无数据时展示加载/空态；翻页期间保留当前列表，避免整列闪烁 -->
        <div v-if="!casesStore.cases.length && casesStore.loading" class="ui-col" role="status" aria-live="polite" aria-label="正在加载案件数据" style="gap:8px;padding-top:20px">
          <SkeletonCard v-for="row in 4" :key="row" :rows="2" avatar title />
        </div>
        <StateFeedback
          v-else-if="!casesStore.cases.length && casesStore.listError"
          state="error"
          :error-text="casesStore.listError" @retry="casesStore.loadCases()"
          style="padding-top: 20px"
        />
        <EmptyState
          v-else-if="!casesStore.cases.length"
          :type="casesStore.filter.search || casesStore.filter.track ? 'search' : 'custom'"
          :title="casesStore.filter.search || casesStore.filter.track ? '没有找到结果' : '暂无匹配案件'"
          :description="casesStore.filter.search || casesStore.filter.track ? '尝试调整搜索关键词或筛选条件' : ''"
          :action-text="casesStore.filter.search || casesStore.filter.track ? '清除筛选' : ''"
          :hide-action="!(casesStore.filter.search || casesStore.filter.track)"
          @action="clearSidebarCaseFilters"
          style="padding-top: 20px"
        />
        <template v-else>
          <!-- 修前这里是 role="listbox" 而子元素是 <button>。ARIA 规定
               listbox 只允许 role="option" 的子节点，button 不在许可集里，
               读屏软件会把整列报错；而 useListNavigation 画出来的 nav-cursor
               高亮又没有对应的 aria-activedescendant，视力正常的键盘用户
               看得见光标、读屏用户完全不知道它在哪。
               改成 list + option 语义，并把光标同步到 aria-activedescendant。 -->
          <div
            ref="caseListEl"
            class="ui-col cases-scroll-list" style="gap:6px"
            role="listbox"
            tabindex="0"
            aria-label="案件列表"
            :aria-activedescendant="caseNav.cursorId.value ? `case-nav-${caseNav.cursorId.value}` : undefined"
            @keydown="caseNav.onKeydown"
          >
            <button
              v-for="item in casesStore.cases"
              :key="item.id"
              type="button"
              class="ui-col--tight case-index-card"
              :class="{ active: selectedCase?.id === item.id, 'nav-cursor': caseNav.cursorId.value === item.id }"
              :id="`case-nav-${item.id}`"
              role="option"
              :aria-selected="selectedCase?.id === item.id"
              :data-nav-id="item.id"
              @click="selectCase(item)" @contextmenu="showObjectMenu($event, item.caseName, [{ label: '查看案件概览', run: () => selectCase(item) }, { label: '进入完整工作区', run: () => { selectCase(item); enterFullWorkspace() } }])"
              @dblclick="enterFullWorkspace"
              title="单击查看概览 · 双击进入案件完整工作区"
            >
              <div class="ui-row ui-row--between card-meta-line">
                <span v-if="item.internalNo || item.caseNo" class="mono-case-code">{{ item.internalNo || item.caseNo }}</span>
                <span :class="['case-status-badge', statusBadgeClass(item.caseStatus)]">
                  {{ item.caseStatus || '未填写' }}
                </span>
              </div>
              <strong class="ui-truncate case-card-title">{{ item.caseName }}</strong>
              <span class="ui-truncate case-card-client" v-if="item.clientName">{{ item.clientName }}</span>
              <span v-if="deadlineHint(item)" :class="['case-card-hint', urgencyClass(item)]">
                <el-icon><AlarmClock /></el-icon>{{ deadlineHint(item) }}
              </span>
              <span v-else-if="item.nextHearingDate" class="case-card-hint is-hearing">
                <el-icon /><span class="mono-date">{{ String(item.nextHearingDate).slice(0, 10) }}</span> 开庭
              </span>
            </button>
          </div>
          <!-- 分页（审查 P1-3）：超过 perPage 的案件可通过翻页访问 -->
          <div v-if="casesStore.total > casesStore.perPage" class="case-pagination">
            <el-pagination
              layout="prev, pager, next"
              :current-page="casesStore.page"
              :page-size="casesStore.perPage"
              :total="casesStore.total"
              @current-change="onPageChange"
            />
          </div>
        </template>
      </aside>
      <!-- ── 右侧工作台区域 (在 Full Workspace 模式下全宽展开) ── -->
      <main v-if="selectedCase" class="ui-col cases-detail-area" style="gap:16px">
        <!-- 1. Case Summary Header 卡片 -->
        <div class="ui-row ui-row--between matter-summary-header-card" style="gap:24px">
          <div class="ui-row summary-left-group" style="gap:20px">
            <!-- 环形进度 -->
            <div class="summary-ring-wrapper">
              <svg class="summary-ring-svg" viewBox="0 0 36 36">
                <path
                  class="ring-bg"
                  d="M18 2.0845 a 15.9155 15.9155 0 0 1 0 31.831 a 15.9155 15.9155 0 0 1 0 -31.831"
                />
                <path
                  class="ring-progress"
                  :stroke-dasharray="`${overallProgress}, 100`"
                  d="M18 2.0845 a 15.9155 15.9155 0 0 1 0 31.831 a 15.9155 15.9155 0 0 1 0 -31.831"
                />
              </svg>
              <div class="ring-center-content">
                <span class="ring-stage-num">{{ caseAllTasks.length ? `${overallProgress}%` : '-' }}</span>
                <span class="ring-stage-label">任务完成</span>
              </div>
            </div>
            <!-- 案件名称与标识 -->
            <div class="ui-col--tight summary-matter-identity">
              <div class="ui-row identity-badge-row">
                <span v-if="selectedCase.internalNo" class="badge-matter-pill">MATTER {{ selectedCase.internalNo }}</span>
                <span class="badge-pat-code" v-if="selectedCase.caseNo">{{ selectedCase.caseNo }}</span>
              </div>
              <h2 class="ui-truncate matter-main-name">{{ selectedCase.caseName }}</h2>
              <p class="matter-meta-lead">
                <span v-if="selectedCase.clientName">客户：{{ selectedCase.clientName }} · </span>{{ trackLabel(selectedCase.track) }}
              </p>
            </div>
          </div>
          <!-- 右侧 Next Actions 待办列表卡片 -->
          <div class="ui-col summary-next-actions-card">
            <div class="ui-row ui-row--between action-card-top">
              <span class="label-next-act">近期待办</span>
              <span class="mono-due-act">{{ caseUpcomingTasks.length }} 项待处理</span>
            </div>
            <div class="ui-col upcoming-tasks-stream" style="gap:5px">
              <!-- 修前是 <div @click>：打开任务抽屉键盘走不到。
                   注意这行里已经有一颗真正的 <button>（左边的勾选框），
                   所以不能整行换成 button（button 不能嵌 button），
                   用 role/tabindex/keydown 补可达性。 -->
              <div
                v-for="task in caseUpcomingTasks"
                :key="task.id"
                class="ui-row upcoming-task-row" style="gap:6px"
                role="button"
                :tabindex="0"
                :aria-label="`查看任务 ${task.taskName}`"
                @click="openTaskDrawer(task)"
                @keydown.enter.prevent="openTaskDrawer(task)"
                @keydown.space.prevent="openTaskDrawer(task)"
              >
                <button
                  class="task-row-check"
                  :class="{ checked: task.completed }"
                  @click.stop="toggleCaseTask(task)"
                  title="标记完成"
                >
                  <el-icon v-if="task.completed" :size="11"><Check /></el-icon>
                </button>
                <span class="task-row-name" :class="{ struck: task.completed }">{{ task.taskName }}</span>
                <span v-if="task.planDefined" class="task-row-plan" :title="taskPlanLabel(task)">{{ taskPlanLabel(task) }}</span>
                <span v-if="task.dueDate" class="task-row-due">截止 {{ task.dueDate.slice(5) }}</span>
              </div>
              <!-- 读取失败和"真的没有待办"必须分开说。
                   原来失败时数组静默留空，这里就渲染"状态良好"——
                   用户以为这个案件没事，其实只是没读到。 -->
              <div v-if="caseTasksError" class="empty-upcoming-box">
                <el-alert :title="`本案待办读取失败：${caseTasksError}`" type="error" :closable="false">
                  <el-button text @click="refreshCaseTasks">重试</el-button>
                </el-alert>
              </div>
              <div v-else-if="!caseUpcomingTasks.length" class="empty-upcoming-box">
                <EmptyState type="custom" compact hide-action title="暂无待处理事项 · 状态良好" />
              </div>
            </div>
          </div>
        </div>
        <!-- 2. 详情 Tabs 栏 (最左侧放置进入/退出完整工作区纯文字链接，随后是各标签) -->
        <div class="ui-row ui-row--wrap matter-tools" style="gap:4px 8px" aria-label="案件工作区快捷操作">
            <el-button text @click="router.push(`/whiteboard/${selectedCase.id}`)">事实白板</el-button>
            <el-button text @click="router.push({name: 'case-detail', params: {id: selectedCase.id}, query: {tab: 'hearings'}})">历次开庭 / 口审</el-button>
            <!-- 进入/退出完整案件工作区纯文字链接 (无框、无分割线) -->
            <button type="button"
              v-if="!isFullWorkspace"
              class="link-jump-workspace-head"
              @click="enterFullWorkspace"
              title="隐藏左侧列表，全宽沉浸式处理案件所有信息"
            >
              <span>进入案件完整工作区</span>
              <el-icon :size="13"><FullScreen /></el-icon>
            </button>
            <button type="button"
              v-else
              class="link-jump-workspace-head"
              @click="exitFullWorkspace"
            >
              <span>返回列表模式</span>
              <el-icon :size="13"><ArrowLeft /></el-icon>
            </button>
        </div>
        <div class="ui-row ui-row--between matter-detail-tabs-bar">
          <div class="ui-row tabs-group-left" style="gap:6px">
            <button
              class="tab-btn"
              :class="{ active: selectedTab === 'overview' }"
              @click="selectedTab = 'overview'"
            >
              案件要素
            </button>
            <!-- 🌟 本案全景时间轴 Tab -->
            <button
              class="tab-btn"
              :class="{ active: selectedTab === 'timeline' }"
              @click="selectedTab = 'timeline'"
            >
              本案时间轴
            </button>
            <!-- 🌟 写记录与备忘输入口 Tab -->
            <button
              class="tab-btn"
              :class="{ active: selectedTab === 'record' }"
              @click="selectedTab = 'record'"
            >
              记录与备忘
            </button>
            <button
              class="tab-btn"
              :class="{ active: selectedTab === 'tracks' }"
              @click="selectedTab = 'tracks'"
            >
              程序期限与统筹
            </button>
            <button
              class="tab-btn"
              :class="{ active: selectedTab === 'files' }"
              @click="selectedTab = 'files'; loadCaseFiles()"
            >
              卷宗文件 · {{ caseFiles.length }}
            </button>
          </div>
        </div>
        <!-- 3. Tab 内容区 -->
        <!-- A. 案件要素全景 (Overview) -->
        <div v-if="selectedTab === 'overview'" class="ui-col tab-pane-card" style="gap:16px">
          <WhiteboardEntry :key="selectedCase.id" :case-id="selectedCase.id" />
          <div class="ui-row ui-row--top ui-row--between overview-pane-header">
            <div>
              <h3 class="pane-title">案件核心事实与要素全景</h3>
              <p class="pane-sub">涵盖程序审级、当事人身份、受诉法庭、标的权属及法定上诉救济期限事实。</p>
            </div>
            <button class="ui-row btn-edit-facts" style="gap:4px" @click="openEditOverviewModal">
              <el-icon><Edit /></el-icon>
              <span>编辑要素</span>
            </button>
          </div>
          <div class="ui-col facts-sections-container" style="gap:16px">
            <!-- 1. 审级与基本要素 -->
            <div class="ui-col fact-section-block" style="gap:10px">
              <div class="ui-row sec-headline" style="gap:6px">
                <el-icon class="sec-ico"><ScaleToOriginal /></el-icon>
                <span>基本程序与审级事实</span>
              </div>
              <div class="ui-grid facts-grid-three" style="gap:10px">
                <div class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">案由 (Cause of Action)</span>
                  <strong class="fact-val">{{ selectedCase.causeAction || '未填写' }}</strong>
                </div>
                <div class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">程序分类 (Category)</span>
                  <strong class="fact-val">{{ trackLabel(selectedCase.track) }}</strong>
                </div>
                <div class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">审级 / 阶段 (Level)</span>
                  <strong class="fact-val">{{ selectedCase.caseLevel || '未填写' }}</strong>
                </div>
                <div class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">适用程序 (Procedure)</span>
                  <strong class="fact-val">{{ selectedCase.procedureType || '未填写' }}</strong>
                </div>
                <div class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">案号 / 官方公文字号</span>
                  <strong class="fact-val mono">{{ selectedCase.caseNo || '未登记官方案号' }}</strong>
                </div>
                <div class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">我方代理律师 (Attorneys)</span>
                  <strong class="fact-val">{{ Array.isArray(selectedCase.attorneys) && selectedCase.attorneys.length ? selectedCase.attorneys.join('、') : '未填写' }}</strong>
                </div>
              </div>
            </div>
            <!-- 2. 当事人与代理关系 -->
            <div class="ui-col fact-section-block" style="gap:10px">
              <div class="ui-row sec-headline" style="gap:6px">
                <el-icon class="sec-ico"><User /></el-icon>
                <span>当事人与代理关系 (Parties)</span>
              </div>
              <div class="ui-grid facts-grid-two" style="gap:10px">
                <div class="fact-item-card highlight-client">
                  <span class="fact-lbl">我方客户 (委托人)</span>
                  <strong class="fact-val text-primary">{{ selectedCase.clientName || '未填写' }}</strong>
                  <small class="fact-sub-txt">诉讼地位: {{ selectedCase.ourRole || '未填写' }}</small>
                </div>
                <div class="fact-item-card highlight-opponent">
                  <span class="fact-lbl">对方当事人 (相对人)</span>
                  <strong class="fact-val">{{ selectedCase.opponentName || '未登记对方当事人' }}</strong>
                  <small class="fact-sub-txt">
                    地位: {{ selectedCase.opponentRole || '未填写' }}
                    <span v-if="selectedCase.opponentFirm"> · 代理律所: {{ selectedCase.opponentFirm }}</span>
                  </small>
                </div>
                <div v-for="(party,index) in selectedThirdParties" :key="index" class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">第三人 {{ index + 1 }}</span>
                  <strong class="fact-val">{{ party.name }}</strong>
                  <small class="fact-sub-txt">{{ [party.role,party.agent,party.firm,party.contact].filter(Boolean).join(' · ') }}</small>
                </div>
              </div>
            </div>
            <!-- 3. 受诉机构与合议庭 -->
            <div class="ui-col fact-section-block" style="gap:10px">
              <div class="ui-row sec-headline" style="gap:6px">
                <el-icon class="sec-ico"><OfficeBuilding /></el-icon>
                <span>受诉机构与审理合议庭 (Tribunal)</span>
              </div>
              <div class="ui-grid facts-grid-three" style="gap:10px">
                <div class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">受理机构 / 法院</span>
                  <strong class="fact-val">{{ selectedCase.court || '未填写' }}</strong>
                </div>
                <div class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">合议组 / 审判长</span>
                  <strong class="fact-val">{{ selectedCase.judgePanel || '未填写' }}</strong>
                </div>
                <div class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">法官助理 / 书记员联系</span>
                  <strong class="fact-val">{{ selectedCase.clerk || '未填写' }}</strong>
                </div>
              </div>
            </div>
            <!-- 4. 标的物与知识产权要素 -->
            <div class="ui-col fact-section-block" style="gap:10px" v-if="selectedCase.patentName || selectedCase.patentAppNo || selectedCase.track === 'patent_invalidation'">
              <div class="ui-row sec-headline" style="gap:6px">
                <el-icon class="sec-ico"><DocumentCopy /></el-icon>
                <span>标的权属与知识产权要素 (IP Specifics)</span>
              </div>
              <div class="ui-grid facts-grid-two" style="gap:10px">
                <div class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">涉案标的 / 专利名称</span>
                  <strong class="fact-val">{{ selectedCase.patentName || '未填写' }}</strong>
                </div>
                <div class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">专利号 / 申请号</span>
                  <strong class="fact-val mono">{{ selectedCase.patentAppNo || '未填写' }}</strong>
                </div>
              </div>
            </div>
            <!-- 5. 重要法定节点与期限 -->
            <div class="ui-col fact-section-block" style="gap:10px">
              <div class="ui-row sec-headline" style="gap:6px">
                <el-icon class="sec-ico"><Clock /></el-icon>
                <span>重要法定时间节点 (Statutory Milestones)</span>
              </div>
              <div class="ui-grid facts-grid-four" style="gap:10px">
                <div class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">立案 / 受理日期</span>
                  <strong class="fact-val mono">{{ selectedCase.filingDate || '未填写' }}</strong>
                </div>
                <div class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">举证 / 答辩期限</span>
                  <strong class="fact-val mono" :class="{ 'text-risk': selectedCase.reliefDeadline }">{{ selectedCase.reliefDeadline || '未填写' }}</strong>
                </div>
                <div class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">开庭 / 口审日期</span>
                  <strong class="fact-val mono">{{ selectedCase.trialDate || '未填写' }}</strong>
                </div>
                <div class="ui-col fact-item-card" style="gap:3px">
                  <span class="fact-lbl">裁判作出 / 结案日</span>
                  <strong class="fact-val mono">{{ selectedCase.verdictDate || '未填写' }}</strong>
                </div>
              </div>
            </div>
          </div>
        </div>
        <!-- B. 🌟 本案全景时间轴 (Timeline · 任务/事件/发文/绝限/收文/备忘笔记按时间全景串联) -->
        <div v-else-if="selectedTab === 'timeline'" class="tab-pane-card timeline-pane-card">
          <div class="ui-row ui-row--top ui-row--between ui-row--wrap timeline-toolbar-flex" style="gap:16px">
            <div>
              <h3 class="pane-title">本案全景时序脉络 (Timeline)</h3>
              <p class="pane-sub">按时间顺序全量沉淀本案的客观事件、行动待办、收发文存卷、法定绝限与办案笔记。</p>
            </div>
            <!-- 分类过滤器 -->
            <div class="ui-row ui-row--wrap timeline-filter-pills" style="gap:2px">
              <button class="t-filter-btn" :class="{ active: timelineFilter === 'all' }" @click="timelineFilter = 'all'">全部 ({{ fullTimelineItems.length }})</button>
              <button class="t-filter-btn" :class="{ active: timelineFilter === 'task' }" @click="timelineFilter = 'task'">待办任务</button>
              <button class="t-filter-btn" :class="{ active: timelineFilter === 'event' }" @click="timelineFilter = 'event'">诉讼事件</button>
              <button class="t-filter-btn" :class="{ active: timelineFilter === 'deadline' }" @click="timelineFilter = 'deadline'">期限记录</button>
              <button class="t-filter-btn" :class="{ active: timelineFilter === 'doc' }" @click="timelineFilter = 'doc'">收发文书</button>
              <button class="t-filter-btn" :class="{ active: timelineFilter === 'memo' }" @click="timelineFilter = 'memo'">备忘随笔</button>
            </div>
          </div>
          <!-- 纵向时间轴流 -->
          <div class="ui-col chronological-stream" style="gap:0">
            <div
              v-for="item in filteredTimelineItems"
              :key="item.id"
              class="ui-row timeline-event-card" style="gap:16px"
              :class="item.type"
            >
              <!-- 时间与标记列 -->
              <div class="timeline-left-col">
                <span class="time-stamp-date">{{ item.date }}</span>
                <span v-if="item.time" class="time-stamp-hour">{{ item.time }}</span>
                <div class="timeline-node-bullet">
                  <el-icon v-if="item.type === 'task'"><Check /></el-icon>
                  <el-icon v-else-if="item.type === 'event'"><OfficeBuilding /></el-icon>
                  <el-icon v-else-if="item.type === 'deadline'"><Warning /></el-icon>
                  <el-icon v-else-if="item.type === 'doc'"><DocumentCopy /></el-icon>
                  <el-icon v-else><ChatDotRound /></el-icon>
                </div>
                <div class="timeline-vertical-line" />
              </div>
              <!-- 事件内容卡片 -->
              <div class="ui-col timeline-card-body" style="gap:6px">
                <div class="ui-row t-card-header">
                  <span class="t-type-tag" :class="item.type">
                    {{ item.type === 'task' ? '行动待办' : item.type === 'event' ? '诉讼事件' : item.type === 'deadline' ? '期限记录' : item.type === 'doc' ? '收发文书' : '办案备忘' }}
                  </span>
                  <strong class="t-card-title">{{ item.title }}</strong>
                  <el-button v-if="item.sourceTable==='hearings'" text @click="router.push({name:'case-detail',params:{id:selectedCase.id},query:{tab:'hearings'}})">维护排期</el-button><el-button v-else-if="item.sourceTable==='procedure_events'" text @click="selectedTab='tracks'">核对原事件</el-button>
                  <!-- 任务专有打勾操作与编辑 -->
                  <div v-if="item.type === 'task'" class="ui-row t-task-ops" style="gap:6px">
                    <button class="btn-check-sm" :class="{ checked: item.completed }" @click.stop="toggleCaseTask(item.raw)">
                      {{ item.completed ? '已完成' : '打勾完成' }}
                    </button>
                    <button class="ui-row btn-edit-task-sm" style="gap:4px" @click.stop="openTaskDrawer(item.raw)">
                      <el-icon><Edit /></el-icon>
                      <span>详情</span>
                    </button>
                  </div>
                  <!-- 文书专有打开操作 -->
                  <div v-if="item.type === 'doc'" class="ui-row t-task-ops" style="gap:6px">
                    <button class="ui-row btn-open-doc-sm" style="gap:4px" @click.stop="openFile(item.raw)">打开文书</button>
                  </div>
                </div>
                <p v-if="item.content" class="t-card-desc">{{ item.content }}</p>
                <!-- 标签展示 -->
                <div v-if="item.tags && item.tags.length" class="ui-row t-card-tags" style="gap:6px">
                  <span v-for="tag in item.tags" :key="tag" class="t-tag-pill">{{ tag }}</span>
                </div>
              </div>
            </div>
            <!-- 修前这个错误条被关在 `v-if="!filteredTimelineItems.length"` 里：
                 日程读取失败、但本案还有备忘/任务/文书时，时间轴照样渲染，
                 用户永远不知道"客观事件"这一类根本没读上来——缺的那部分
                 正好是他最关心的开庭和期限。
                 现在错误条独立于筛选结果常驻。 -->
            <el-alert v-if="caseDomainError" :title="`办案动态时间线读取失败：${caseDomainError}`" type="error" :closable="false"><el-button text @click="loadCaseEvents">重试</el-button></el-alert>
            <el-alert v-if="caseEventsError" :title="`案件日程与期限读取失败：${caseEventsError}`" type="error" :closable="false"><el-button text @click="loadCaseEvents">重试</el-button></el-alert>
            <div v-if="!filteredTimelineItems.length" class="ui-col empty-timeline-box" style="gap:8px">
              <!-- 修前两条并列 v-if/v-else，caseEventsError 有值时
                   "读取失败"和"暂无该分类时序记录"会在同一个框里上下摞着，
                   自相矛盾。现在读失败时只讲失败。 -->
              <EmptyState v-if="timelineFilter !== 'all' && !caseEventsError && !caseDomainError" type="search" action-text="清除筛选" @action="timelineFilter = 'all'" />
              <EmptyState v-else-if="!caseEventsError && !caseDomainError" type="custom" compact hide-action title="暂无该分类时序记录" description="可点击上方「写记录与备忘」快速录入" />
            </div>
          </div>
        </div>
        <!-- C. 🌟 写记录与备忘输入口 (Record · 备忘/任务/事件三合一智能录入) -->
        <div v-else-if="selectedTab === 'record'" class="tab-pane-card record-workbench-card">
          <div class="ui-row ui-row--top ui-row--between ui-row--wrap record-pane-header" style="gap:16px">
            <div>
              <h3 class="pane-title">案件信息补充与日志记录</h3>
              <p class="pane-sub">一站式录入办案备忘纪要、派发待办任务或登记法庭客观事件，支持 NLP 智能识别。</p>
            </div>
            <!-- 录入类型切换 -->
            <div class="ui-row record-type-selector" style="gap:3px">
              <button class="ui-row rec-type-btn" style="gap:6px" :class="{ active: recordType === 'memo' }" @click="recordType = 'memo'">
                <el-icon><ChatDotRound /></el-icon>
                <span>记录备忘 / 纪要</span>
              </button>
              <button class="ui-row rec-type-btn" style="gap:6px" :class="{ active: recordType === 'task' }" @click="recordType = 'task'">
                <el-icon><Check /></el-icon>
                <span>指派 / 记录待办</span>
              </button>
              <button class="ui-row rec-type-btn" style="gap:6px" :class="{ active: recordType === 'event' }" @click="recordType = 'event'">
                <el-icon><OfficeBuilding /></el-icon>
                <span>登记客观法庭事件</span>
              </button>
            </div>
          </div>
          <!-- 1. 记录备忘表单 -->
          <div v-if="recordType === 'memo'" class="ui-col record-form-block" style="gap:16px">
            <div class="ui-col form-field-group" style="gap:6px">
              <label>备忘标题 (选填)</label>
              <input v-model="memoForm.title" placeholder="如：电话沟通纪要 / 争议焦点思路速记" class="rec-native-input" />
            </div>
            <div class="ui-col form-field-group" style="gap:6px">
              <label>备忘正文 (支持随手输入任何案情，可一键提取为待办或事件)</label>
              <textarea
                v-model="memoForm.content"
                placeholder="记录与法官、客户的谈话要点，或办案思路、突发证据线索...
例如：“今天法官通知对方补充了2份对比文件，要求我们在9月15日前提交质证意见，暂定9月28日开庭。”"
                class="rec-native-textarea"
              ></textarea>
            </div>
            <div class="ui-row record-form-footer" style="gap:12px">
              <button class="ui-row btn-ai-extract" style="gap:6px" @click="extractFromMemo" title="自动分析文本中的开庭日期或截止期限">
                <el-icon><MagicStick /></el-icon>
                <span>智能提炼为事件 / 待办</span>
              </button>
              <button class="ui-row btn-submit-rec" style="gap:6px" :disabled="recordSubmitting" @click="submitMemo">
                <el-icon><DocumentCopy /></el-icon>
                <span>存入本案备忘库</span>
              </button>
            </div>
          </div>
          <!-- 2. 记录任务表单 -->
          <div v-else-if="recordType === 'task'" class="ui-col record-form-block" style="gap:16px">
            <div class="ui-col form-field-group" style="gap:6px">
              <label>待办任务名称</label>
              <input v-model="taskForm.taskName" placeholder="如：撰写专利无效宣告答辩意见第二部分" class="rec-native-input" />
            </div>
            <div class="ui-grid rec-grid-two" style="gap:16px">
              <div class="ui-col form-field-group" style="gap:6px">
                <label>截止日期 (Due Date)</label>
                <input v-model="taskForm.dueDate" type="date" class="rec-native-input" />
              </div>
              <div class="ui-col form-field-group" style="gap:6px">
                <label>预估工时 (分钟)</label>
                <input v-model="taskForm.estimatedMinutes" type="number" step="15" class="rec-native-input" />
              </div>
            </div>
            <div class="ui-grid rec-grid-two" style="gap:16px">
              <div class="ui-col form-field-group" style="gap:6px">
                <label>优先级</label>
                <el-select v-model="taskForm.priority" style="width: 100%">
                  <el-option label="普通" value="normal" />
                  <el-option label="重要" value="important" />
                  <el-option label="重要且紧急" value="urgent" />
                </el-select>
              </div>
              <div class="ui-col form-field-group" style="gap:6px">
                <label>场景标签 (Context)</label>
                <input v-model="taskForm.context" placeholder="如：@起草 / @开庭准备 / @取证" class="rec-native-input" />
              </div>
            </div>
            <div class="ui-row record-form-footer" style="gap:12px">
              <button class="ui-row btn-submit-rec" style="gap:6px" :disabled="recordSubmitting" @click="submitTask">
                <el-icon><Plus /></el-icon>
                <span>创建并排期待办</span>
              </button>
            </div>
          </div>
          <!-- 3. 登记客观事件表单 -->
          <div v-else-if="recordType === 'event'" class="ui-col record-form-block" style="gap:16px">
            <div class="ui-col form-field-group" style="gap:6px">
              <label>事件 / 节点名称</label>
              <input v-model="eventForm.title" placeholder="如：一审第二次开庭审理 / 国知局口头审理辩论" class="rec-native-input" />
            </div>
            <div class="ui-grid rec-grid-two" style="gap:16px">
              <div class="ui-col form-field-group" style="gap:6px">
                <label>事件发生 / 开庭日期</label>
                <input v-model="eventForm.eventDate" type="date" class="rec-native-input" />
              </div>
              <div class="ui-col form-field-group" style="gap:6px">
                <label>事件类型</label>
                <el-select v-model="eventForm.eventType" style="width: 100%">
                  <el-option label="法庭开庭 / 口审 (Court/Hearing)" value="court" />
                  <el-option label="法定绝限 / 举证期 (Deadline)" value="deadline" />
                  <el-option label="文书送达 / 收发 (Summons/Doc)" value="summons" />
                  <el-option label="客户会议 / 专家论证 (Meeting)" value="meeting" />
                  <el-option label="其他重要客观节点 (Custom)" value="custom" />
                </el-select>
              </div>
            </div>
            <div class="ui-grid rec-grid-two" style="gap:16px">
              <div class="ui-col form-field-group" style="gap:6px">
                <label>审判庭 / 开庭地点</label>
                <input v-model="eventForm.location" placeholder="如：北京知识产权法院第三法庭" class="rec-native-input" />
              </div>
              <div class="ui-col form-field-group" style="gap:6px">
                <label>提前提醒日期 (可选)</label>
                <input v-model="eventForm.reminderDate" type="date" class="rec-native-input" />
              </div>
            </div>
            <div class="ui-row record-form-footer" style="gap:12px">
              <button class="ui-row btn-submit-rec" style="gap:6px" :disabled="recordSubmitting" @click="submitEvent">
                <el-icon><OfficeBuilding /></el-icon>
                <span>记入本案时间轴与日历</span>
              </button>
            </div>
          </div>
        </div>
        <!-- D. 通用并行程序 (Parallel Proceedings) -->
        <div v-else-if="selectedTab === 'tracks'" class="ui-col tab-pane-card" style="gap:16px">
          <WhiteboardEntry :key="selectedCase.id" :case-id="selectedCase.id" />
          <ProcedureBoard :key="selectedCase.id" :case-id="selectedCase.id" @changed="loadCaseEvents" @open-case="router.push({name: 'case-detail', params: {id: $event}, query: {tab: 'tracks'}})" />
        </div>
        <!-- E. 卷宗文件 (Files Tab · 唯一的二级入口指向卷宗工作台) -->
        <div v-else-if="selectedTab === 'files'" class="tab-pane-card files-workbench-card">
          <div class="files-workbench-layout">
            <aside class="ui-col files-tree-sidebar" style="gap:12px">
              <div class="ui-row ui-row--between tree-sidebar-header">
                <span class="tree-title">卷宗目录树</span>
                <button class="btn-new-subdir" @click="createSubdir" title="新建子文件夹">
                  <el-icon><FolderAdd /></el-icon>
                </button>
              </div>
              <!-- 修前 <div @click>：返回卷宗根目录键盘走不到。 -->
              <el-alert v-if="caseDirsError" style="margin-bottom:4px" :title="`目录树读取失败：${caseDirsError}`" type="error" :closable="false"><el-button text @click="loadCaseFiles">重试</el-button></el-alert>
              <div
                class="ui-row dir-tree-node root-node"
                :class="{ active: selectedDirRel === '' }"
                role="button"
                :tabindex="0"
                aria-label="查看卷宗根目录"
                @click="selectedDirRel = ''"
                @keydown.enter.prevent="selectedDirRel = ''"
                @keydown.space.prevent="selectedDirRel = ''"
              >
                <el-icon class="dir-ico"><FolderOpened /></el-icon>
                <span class="dir-name-text">{{ selectedCase.caseName || '全部卷宗根目录' }}</span>
                <span class="dir-count-pill">{{ caseFiles.length }}</span>
              </div>
              <!-- 修前这个包裹层无条件渲染：没有子目录时也留着一个带
                   padding-left 和左侧竖线的空块，看起来像"这里应该有内容"。 -->
              <div v-if="caseDirs.length" class="ui-col dirs-sub-stack" style="gap:3px">
                <!-- 修前 <div @click>：切换卷宗子目录——这是进子文件夹的唯一路径
                     ——键盘完全走不到。 -->
                <div
                  v-for="d in caseDirs"
                  :key="d.relPath || d.name"
                  class="ui-row dir-tree-node sub-node"
                  :class="{ active: selectedDirRel === (d.relPath || d.name) }"
                  role="button"
                  :tabindex="0"
                  :aria-label="`查看目录 ${d.name}`"
                  @click="selectedDirRel = (d.relPath || d.name)"
                  @keydown.enter.prevent="selectedDirRel = (d.relPath || d.name)"
                  @keydown.space.prevent="selectedDirRel = (d.relPath || d.name)"
                >
                  <el-icon class="dir-ico"><Folder /></el-icon>
                  <span class="dir-name-text">{{ d.name }}</span>
                  <span class="dir-count-pill" v-if="d.fileCount !== undefined">{{ d.fileCount }}</span>
                </div>
              </div>
              <div class="ui-col category-filter-section" style="gap:8px">
                <span class="cat-filter-title">类型筛选</span>
                <div class="ui-row ui-row--wrap cat-pills-stack" style="gap:4px">
                  <button
                    v-for="cat in fileCategories"
                    :key="cat.key"
                    class="cat-filter-pill"
                    :class="{ active: activeCategory === cat.key }"
                    @click="activeCategory = cat.key"
                  >
                    {{ cat.label }}
                  </button>
                </div>
              </div>
            </aside>
            <section class="ui-col files-content-main" style="gap:14px">
              <div class="ui-row ui-row--between ui-row--wrap files-tab-toolbar" style="gap:16px">
                <div class="ui-row ui-row--wrap files-toolbar-left" style="gap:16px">
                  <div class="ui-row files-path-breadcrumb" style="gap:6px">
                    <!-- 修前 <span @click>：面包屑回根目录键盘走不到。 -->
                    <span class="crumb-link" role="button" tabindex="0" @click="selectedDirRel = ''" @keydown.enter.prevent="selectedDirRel = ''" @keydown.space.prevent="selectedDirRel = ''">案件卷宗</span>
                    <el-icon class="crumb-sep" :size="10"><ArrowRightBold /></el-icon>
                    <strong class="crumb-current">{{ selectedDirRel ? selectedDirRel : '全部穿透模式' }}</strong>
                    <span class="crumb-mode-tag">({{ selectedDirRel ? '仅当前目录' : '穿透全部子目录' }})</span>
                  </div>
                  <div class="ui-row file-sort-pills" style="gap:2px">
                    <button class="sort-pill" :class="{ active: fileSortOrder === 'added' }" @click="fileSortOrder = 'added'">加入时间</button>
                    <button class="sort-pill" :class="{ active: fileSortOrder === 'recent' }" @click="fileSortOrder = 'recent'">最近使用</button>
                    <button class="sort-pill" :class="{ active: fileSortOrder === 'name' }" @click="fileSortOrder = 'name'">文件名</button>
                  </div>
                </div>
                <div class="ui-row files-toolbar-right" style="gap:10px">
                  <div class="file-search-mini">
                    <el-icon :size="13"><Search /></el-icon>
                    <input v-model="fileSearchQuery" placeholder="搜索卷宗文件..." class="file-search-input" />
                  </div>
                  <button class="ui-row btn-jump-files-ws" style="gap:6px" @click="openSelectedFiles">
                    <el-icon><FolderOpened /></el-icon>
                    <span>进入卷宗管理工作台 →</span>
                  </button>
                </div>
              </div>
              <div class="ui-grid files-grid-container" style="gap:10px" v-loading="filesLoading">
                <!-- 修前这个 alert 是 .files-grid-container 的直接子元素，
                     而容器是 repeat(auto-fill, minmax(260px,1fr))——
                     没有 grid-column:1/-1，于是一条长错误串被塞进一个 260px
                     的格子里竖向折行，而旁边的 .empty-files-hint 却规规矩矩
                     横跨全宽。同一个容器里两种待遇。 -->
                <el-alert v-if="caseFilesError" style="grid-column: 1 / -1" :title="`案件文件读取失败：${caseFilesError}`" type="error" :closable="false"><el-button text @click="loadCaseFiles">重试</el-button></el-alert>
                <div
                  v-for="file in sortedCaseFiles"
                  :key="file.id"
                  class="ui-row ui-row--between case-file-item-card"
                  @dblclick="openFile(file)"
                  @contextmenu.prevent="onFileContextMenu($event, file)"
                  title="双击直接打开 · 右键呼出系统级操作菜单"
                >
                  <div class="ui-row file-card-main" style="gap:10px">
                    <div class="file-icon-box">
                      <span class="file-ext-tag">{{ getFileExt(file.fileName) }}</span>
                    </div>
                    <div class="ui-col file-info-col" style="gap:2px">
                      <strong class="ui-truncate file-name-txt">{{ file.fileName }}</strong>
                      <div class="file-meta-sub">
                        <span>{{ formatFileSize(file.fileSize) }}</span>
                        <span v-if="file.createdAt">· 加入: {{ file.createdAt.slice(0, 10) }}</span>
                      </div>
                    </div>
                  </div>
                  <div class="file-card-ops">
                    <el-dropdown trigger="click" @click.stop>
                      <button class="btn-file-more" title="操作菜单">
                        <el-icon :size="15"><More /></el-icon>
                      </button>
                      <template #dropdown>
                        <el-dropdown-menu>
                          <el-dropdown-item @click="openFile(file)">
                            <el-icon><View /></el-icon>
                            <span>系统默认应用打开</span>
                          </el-dropdown-item>
                          <el-dropdown-item @click="revealFile(file)">
                            <el-icon><FolderOpened /></el-icon>
                            <span>在访达/资源管理器中显示</span>
                          </el-dropdown-item>
                          <el-dropdown-item @click="copyFilePath(file)">
                            <el-icon><CopyDocument /></el-icon>
                            <span>复制文件路径</span>
                          </el-dropdown-item>
                          <el-dropdown-item divided @click="deleteFile(file)">
                            <el-icon><Delete /></el-icon>
                            <span class="text-risk">从卷宗移除</span>
                          </el-dropdown-item>
                        </el-dropdown-menu>
                      </template>
                    </el-dropdown>
                  </div>
                </div>
                <div v-if="!sortedCaseFiles.length && !filesLoading" class="ui-col empty-files-hint" style="gap:8px">
                  <EmptyState v-if="activeCategory !== 'all' || fileSearchQuery" type="search" action-text="清除筛选" @action="activeCategory = 'all'; fileSearchQuery = ''" />
                  <EmptyState v-else type="custom" compact hide-action title="当前目录/分类下暂无文件" description="可在卷宗管理工作台中导入本地文件" />
                </div>
              </div>
            </section>
          </div>
        </div>
      </main>
      <!-- 修前不管什么模式都叫"请在左侧选择一个案件"。可完整工作区模式下
           左侧 aside 是 v-if="!isFullWorkspace" ——**根本没有左侧**。
           触发路径：isFullWorkspace 为 true 时别的视图删掉了最后一个案件，
           case:deleted 把列表清空（:804-808），selectedCase 变 null。
           用户读到一句指向不存在之物的指令。 -->
      <div v-else class="ui-col empty-selection-view" style="gap:12px">
        <el-icon :size="48" color="var(--slate-gray-light)"><Briefcase /></el-icon>
        <template v-if="isFullWorkspace">
          <p>当前没有案件</p>
          <button class="ui-row btn-jump-files-ws" style="gap:6px" @click="exitFullWorkspace">
            <el-icon><ArrowLeft /></el-icon><span>返回案件列表</span>
          </button>
        </template>
        <p v-else>请在左侧选择一个案件</p>
      </div>
    </div>
    <!-- ═══ 任务详情编辑抽屉 (直连 SQLite 与任务系统) ═══ -->
    <el-drawer v-model="showTaskDrawer" title="待办详情编辑" size="420px">
      <div v-if="editingTask" class="ui-col task-drawer-content" style="gap:14px">
        <div class="ui-col form-field-group" style="gap:6px">
          <label>任务名称</label>
          <input v-model="editingTask.taskName" class="rec-native-input" />
        </div>
        <div class="ui-grid rec-grid-two" style="gap:16px">
          <div class="ui-col form-field-group" style="gap:6px">
            <label>截止日期</label>
            <input v-model="editingTask.dueDate" type="date" class="rec-native-input" />
          </div>
          <div class="ui-col form-field-group" style="gap:6px">
            <label>截止时刻</label>
            <input v-model="editingTask.dueTime" type="time" class="rec-native-input" />
          </div>
        </div>
        <div class="ui-grid rec-grid-two" style="gap:16px">
          <div class="ui-col form-field-group" style="gap:6px">
            <label>优先级</label>
            <el-select v-model="editingTask.priority" style="width: 100%">
              <el-option label="普通" value="normal" />
              <el-option label="重要" value="important" />
              <el-option label="重要且紧急" value="urgent" />
            </el-select>
          </div>
          <div class="ui-col form-field-group" style="gap:6px">
            <label>预估工时 (分钟)</label>
            <input v-model="editingTask.estimatedMinutes" type="number" step="15" class="rec-native-input" />
          </div>
        </div>
        <div class="ui-col form-field-group" style="gap:6px">
          <label>场景标签 (Context)</label>
          <input v-model="editingTask.context" placeholder="如：@起草 / @开庭准备" class="rec-native-input" />
        </div>
        <div class="ui-col form-field-group" style="gap:6px">
          <label>任务详细备忘与交接说明</label>
          <textarea v-model="editingTask.description" rows="4" class="rec-native-textarea"></textarea>
        </div>
        <div class="ui-row ui-row--between drawer-action-footer">
          <button class="btn-drawer-delete btn-danger" @click="deleteTaskFromDrawer">删除任务</button>
          <button class="btn-drawer-save" @click="saveEditingTask">保存修改</button>
        </div>
      </div>
    </el-drawer>
    <!-- ═══ 编辑案件要素弹窗 ═══ -->
    <el-dialog v-model="showEditOverviewDialog" title="编辑案件要素" width="min(820px, calc(100vw - 24px))" destroy-on-close :close-on-click-modal="false">
      <CaseAttributes v-if="selectedCase" :case-data="selectedCase" initially-editing @saved="showEditOverviewDialog = false; casesStore.loadCases()" />
    </el-dialog>
    <!-- ═══ 新建案件向导 (Sprint 2) ═══ -->
    <CaseWizard v-model="showCaseWizard" :submit="handleCreateCase" />
    <!-- ═══ Excel 案件批量导入向导 ═══ -->
    <CaseImportDialog v-model="showExcelImportDialog" @imported="casesStore.loadCases" />
  </div>
  <ContextMenu v-bind="objectMenu" @close="objectMenu.open = false" />
</template>
<style scoped>
/* ═══════════════════════════════════════════════════════════
   Stitch Cases & Matters Workspace Layout
   ═══════════════════════════════════════════════════════════ */
.stitch-cases-view {
  max-width: 1440px;
  margin: 0 auto;
  padding: 16px 24px 32px;
  color: var(--c-text);
  font-family: var(--font-family);
  min-height: calc(100vh - 80px);
}
/* ── 顶部 Action Bar ─────────────────────────────────────── */
.btn-back-cases-list {
  padding: 7px 12px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-card);
  color: var(--c-text);
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  box-shadow: var(--shadow-sm);
  transition: color, background, border-color var(--motion-fast) var(--ease-out);
}
.btn-back-cases-list:hover {
  background: var(--c-bg-hover);
  border-color: var(--c-primary);
  color: var(--c-primary);
}
.eyebrow-kicker {
  font-family: var(--font-mono);
  font-size: 10.5px;
  font-weight: 700;
  text-transform: uppercase;
  color: var(--slate-gray-light);
  letter-spacing: 0.8px;
}
.page-main-title {
  font-size: 24px;
  font-weight: 700;
  color: var(--c-text-heading);
  letter-spacing: -0.3px;
  margin: 0;
}
.btn-action-filter {
  padding: 8px 14px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-card);
  color: var(--c-text);
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  box-shadow: var(--shadow-sm);
  transition: color, background, border-color, transform var(--motion-fast) var(--ease-out);
}
.btn-action-filter:hover {
  background: var(--c-bg-hover);
  border-color: var(--c-border-strong);
}
.btn-action-filter.active {
  background: var(--c-primary-light);
  border-color: var(--c-primary);
  color: var(--c-primary);
}
.btn-action-import {
  padding: 8px 14px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-card);
  color: var(--c-text-main);
  font-size: 13px;
  font-weight: 500;
  cursor: pointer;
  box-shadow: var(--shadow-xs);
  transition: color, background, border-color, transform var(--motion-fast) var(--ease-out);
}
.btn-action-import:hover {
  background: var(--c-bg-hover);
  border-color: var(--c-border-strong);
  color: var(--c-primary);
}
.btn-action-primary {
  padding: 8px 16px;
  border-radius: var(--c-radius-lg);
  border: none;
  background: var(--c-primary);
  color: var(--c-primary-contrast);
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  box-shadow: var(--shadow-sm);
  transition: filter var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out), box-shadow var(--motion-fast) var(--ease-out);
}
.btn-action-primary:hover {
  filter: brightness(1.08);
}
/* 修前全文件没有任何一处 :active——四个主按钮（这颗、.btn-submit-rec、
   .btn-drawer-save、.btn-jump-files-ws）都只有 :hover。窄屏/触屏上根本没有
   hover，按下去屏幕上零反馈，用户不确定自己点没点到。 */
.btn-action-primary:active { transform: translateY(1px); box-shadow: none; }
.btn-edit-all-facts {
  padding: 8px 16px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-card);
  color: var(--c-primary);
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  box-shadow: var(--shadow-sm);
  transition: color, background, border-color, transform var(--motion-fast) var(--ease-out);
}
.btn-edit-all-facts:hover {
  background: var(--c-primary-light);
  border-color: var(--c-primary);
}
/* ── 筛选面板 ─────────────────────────────────────────────── */
.filter-drawer-well {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  padding: 16px;
  box-shadow: var(--shadow-sm);
}
/* ═══════════════════════════════════════════════════════════
   主从分栏 (Master-Detail) 与 完整工作区模式
   ═══════════════════════════════════════════════════════════ */
.cases-master-detail {
  grid-template-columns: 290px minmax(0, 1fr);
  gap: 20px;
  align-items: stretch;
  flex: 1;
  transition: grid-template-columns var(--motion-base) var(--ease-out);
}
.cases-master-detail.full-workspace-mode {
  grid-template-columns: 1fr;
}
/* ── 左侧 320px 案件列表 ─────────────────────────────────── */
.cases-sidebar-index {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-2xl);
  padding: 16px;
  height: calc(100dvh - 166px);
  box-shadow: var(--shadow-sm);
}
.search-input-box {
  position: relative;
  display: flex;
  align-items: center;
}
.search-ico {
  position: absolute;
  left: 10px;
  color: var(--slate-gray-light);
  pointer-events: none;
}
.input-clean {
  width: 100%;
  padding: 7px 10px 7px 32px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-subtle);
  color: var(--c-text);
  font-size: 12.5px;
  outline: none;
  transition: border-color var(--motion-fast);
}
.input-clean:focus {
  border-color: var(--c-primary);
  background: var(--c-bg-card);
}
.cases-scroll-list {
  overflow-y: auto;
  flex: 1;
  padding-right: 2px;
}
.case-pagination {
  display: flex;
  justify-content: center;
  padding: 8px 0 4px;
}
.case-index-card {
  text-align: left;
  border: 1px solid transparent;
  background: transparent;
  padding: var(--density-row-pad-y) var(--density-row-pad-x);
  border-radius: var(--c-radius-lg);
  cursor: pointer;
  transition: background, border-color, box-shadow, transform var(--motion-fast) var(--ease-out);
  width: 100%;
}
.case-index-card:hover {
  background: var(--c-bg-hover);
}
.case-index-card.active {
  background: var(--c-primary-light);
  border-color: color-mix(in srgb, var(--c-primary) 30%, transparent);
}
.mono-case-code {
  font-family: var(--font-mono);
  font-size: 10px;
  font-weight: 700;
  color: var(--slate-gray-light);
}
.case-status-badge {
  font-size: 10px;
  font-weight: 600;
  padding: 1px 6px;
  border-radius: 4px;
}
.badge-active { background: var(--c-bg-subtle); color: var(--c-text-regular); }
.badge-risk { background: var(--bg-risk-weak); color: var(--status-risk); font-weight: 700; }
.badge-discovery { background: color-mix(in srgb, var(--status-discovery) 15%, transparent); color: var(--status-discovery); font-weight: 700; }
.badge-warning { background: var(--bg-warning-weak); color: var(--status-warning); font-weight: 700; }
.badge-muted { background: var(--c-bg-subtle); color: var(--slate-gray-light); }
.case-card-title {
  font-size: 13px;
  font-weight: 700;
  color: var(--c-text-heading);
}
.case-card-client {
  font-size: 11px;
  color: var(--slate-gray-light);
}
.case-card-hint {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  align-self: flex-start;
  padding: 1px 6px;
  border-radius: 4px;
  font-size: 11px;
  line-height: 1.6;
}
.case-card-hint .el-icon { font-size: 12px; }
.case-card-hint.is-red { color: var(--c-danger); background: var(--c-danger-light); }
.case-card-hint.is-yellow { color: var(--c-warning); background: var(--c-warning-light); }
.case-card-hint.is-green { color: var(--c-text-secondary); background: var(--c-bg-subtle); }
.case-card-hint.is-hearing { color: var(--c-primary); background: var(--c-primary-light); }
.case-card-hint .mono-date { font-variant-numeric: tabular-nums; }
.empty-case-hint {
  padding: 30px 0;
  text-align: center;
  color: var(--slate-gray-light);
  font-size: 12px;
}
/* ── 右侧上下文工作台 ─────────────────────────────────────── */
.cases-detail-area {
  overflow-y: auto;
}
/* 1. Summary Header 卡片 */
.matter-summary-header-card {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-2xl);
  padding: 22px 24px;
  box-shadow: var(--shadow-sm);
}
.summary-left-group {
  flex: 1;
  min-width: 0;
}
.summary-ring-wrapper {
  position: relative;
  width: 76px;
  height: 76px;
  flex-shrink: 0;
}
.summary-ring-svg {
  width: 100%;
  height: 100%;
  transform: rotate(-90deg);
}
.ring-bg {
  fill: none;
  stroke: var(--c-bg-subtle);
  stroke-width: 3.5;
}
.ring-progress {
  fill: none;
  stroke: var(--c-primary);
  stroke-width: 3.5;
  stroke-linecap: round;
  transition: stroke-dasharray 0.8s var(--ease-out);
}
.ring-center-content {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
}
.ring-stage-num {
  font-family: var(--font-mono);
  font-size: 14px;
  font-weight: 700;
  color: var(--c-text-heading);
  line-height: 1;
}
.ring-stage-label {
  font-size: 9.5px;
  color: var(--slate-gray-light);
  margin-top: 2px;
}
.summary-matter-identity {
  min-width: 0;
}
.badge-matter-pill {
  padding: 2px 7px;
  background: var(--c-primary-light);
  color: var(--c-primary);
  font-family: var(--font-mono);
  font-size: 10.5px;
  font-weight: 700;
  border-radius: 4px;
}
.badge-pat-code {
  padding: 2px 7px;
  border: 1px solid var(--c-border);
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--slate-gray-light);
  border-radius: 4px;
}
.matter-main-name {
  font-size: 22px;
  font-weight: 700;
  color: var(--c-text-heading);
  letter-spacing: -0.3px;
  margin: 2px 0 0;
}
.matter-meta-lead {
  font-size: 12px;
  color: var(--slate-gray-light);
  margin: 0;
  word-break: keep-all;
  overflow-wrap: break-word;
}
/* 右侧 Next Actions 待办列表卡片 */
.summary-next-actions-card {
  width: 320px;
  background: var(--c-bg-subtle);
  border: 1px solid color-mix(in srgb, var(--status-risk) 30%, var(--c-border));
  border-left: 4.5px solid var(--status-risk);
  border-radius: var(--c-radius-xl);
  padding: 14px 16px;
  box-shadow: var(--shadow-sm);
}
.action-card-top {
  border-bottom: 1px solid var(--c-border);
  padding-bottom: 6px;
}
.label-next-act {
  font-size: 11px;
  font-weight: 700;
  color: var(--status-risk);
  text-transform: uppercase;
}
.mono-due-act {
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--slate-gray-light);
}
.upcoming-tasks-stream {
  max-height: 96px;
  overflow-y: auto;
}
.upcoming-task-row {
  padding: 3px 6px;
  border-radius: 4px;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  cursor: pointer;
  transition: background, border-color var(--motion-fast) var(--ease-out);
}
.upcoming-task-row:hover {
  background: var(--c-bg-hover);
  border-color: var(--c-primary);
}
.task-row-check {
  width: 14px;
  height: 14px;
  border-radius: 3px;
  border: 1.5px solid var(--c-border-strong);
  background: transparent;
  cursor: pointer;
  display: grid;
  place-items: center;
  /* 修前 color:#fff：这颗勾在未选中态压在 --c-bg-card 上（无所谓），
     选中态压在 --c-primary 上。三个暗色主题的主色各不相同
     （#6487D4 / #2AA6D6 / #244481），白字不一定够 4.5:1。
     用 --c-primary-contrast（每个主题块里按主色配对写好的）。 */
  color: var(--c-primary-contrast);
  flex-shrink: 0;
}
.task-row-check.checked {
  background: var(--c-primary);
  border-color: var(--c-primary);
}
.task-row-name {
  font-size: 11.5px;
  color: var(--c-text-heading);
  flex: 1;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.task-row-name.struck {
  text-decoration: line-through;
  color: var(--slate-gray-light);
}
.task-row-plan { font-size:11px; color:var(--c-text-secondary); max-width:140px; min-width:0; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
.task-row-due {
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--status-risk);
  flex-shrink: 0;
}
.empty-upcoming-box {
  font-size: 11px;
  color: var(--slate-gray-light);
  text-align: center;
  padding: 10px 0;
}
/* 2. Tabs 栏 */
.matter-detail-tabs-bar {
  border-bottom: 1px solid var(--c-border);
  padding-bottom: 2px;
}
.tabs-group-left {
  min-width: 0;
  overflow-x: auto;
  padding-bottom: 4px;
}
.tab-btn {
  flex-shrink: 0;
  white-space: nowrap;
  border: none;
  background: transparent;
  padding: 8px 12px;
  font-size: 13px;
  font-weight: 600;
  color: var(--slate-gray-light);
  cursor: pointer;
  position: relative;
  transition: color var(--motion-fast);
}
.tab-btn:hover { color: var(--c-text); }
.tab-btn.active {
  color: var(--c-primary);
  font-weight: 700;
}
.tab-btn.active::after {
  content: '';
  position: absolute;
  bottom: -3px;
  left: 12px;
  right: 12px;
  height: 2.5px;
  background: var(--c-primary);
  border-radius: 2px;
}
/* 纯文字轻量链接 (放置在最左侧，无框无分割线) */
.link-jump-workspace-head {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 8px 10px;
  border: none;
  background: transparent;
  color: var(--c-primary);
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  text-decoration: none;
  transition: color, background, border-color var(--motion-fast) var(--ease-out);
}
.link-jump-workspace-head:hover {
  color: var(--c-primary);
  text-decoration: underline;
  gap: 6px;
}
/* 3. Tab 内容卡片 */
.tab-pane-card {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-2xl);
  padding: 20px 24px;
  box-shadow: var(--shadow-sm);
}
.overview-pane-header {
  padding-bottom: 12px;
  border-bottom: 1px solid var(--c-border);
}
.btn-edit-facts {
  padding: 5px 12px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-subtle);
  color: var(--c-text);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
  transition: color, background, border-color, transform var(--motion-fast) var(--ease-out);
}
.btn-edit-facts:hover {
  background: var(--c-primary-light);
  border-color: var(--c-primary);
  color: var(--c-primary);
}
.pane-title {
  font-size: 16px;
  font-weight: 700;
  color: var(--c-text-heading);
  margin: 0;
}
.pane-sub {
  font-size: 12px;
  color: var(--slate-gray-light);
  margin: 4px 0 0;
}
/* A. 案件要素全景 (Overview) */
.fact-section-block {
  background: var(--c-bg-page);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  padding: 14px 16px;
}
.sec-headline {
  font-size: 12.5px;
  font-weight: 700;
  color: var(--c-text-heading);
}
.sec-ico { color: var(--c-primary); }
.facts-grid-two {
  grid-template-columns: repeat(2, 1fr);
  gap: 10px;
}
.facts-grid-three {
  grid-template-columns: repeat(3, 1fr);
  gap: 10px;
}
.facts-grid-four {
  grid-template-columns: repeat(4, 1fr);
  gap: 10px;
}
.fact-item-card {
  padding: 10px 12px;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
}
.fact-item-card.highlight-client {
  border-left: 3.5px solid var(--c-primary);
}
.fact-item-card.highlight-opponent {
  border-left: 3.5px solid var(--status-risk);
}
.fact-lbl {
  font-size: 11px;
  color: var(--slate-gray-light);
}
.fact-val {
  font-size: 13px;
  font-weight: 600;
  color: var(--c-text-heading);
  /* 修前没有 overflow-wrap：CJK 自己能折行，但一个长的 Latin 词
     （英文案由、URL、分不开的编号）会把 1fr 栅格轨道撑开，
     整个 .cases-detail-area 出现横向滚动。
     同一个文件里 .matter-meta-lead 早就写了 overflow-wrap: break-word，
     漏的正是案由/标的/对方当事人这三个最可能长的字段。 */
  overflow-wrap: anywhere;
  min-width: 0;
}
.fact-val.mono { font-family: var(--font-mono); font-size: 12px; }
.fact-val.text-primary { color: var(--c-primary); }
.fact-val.text-risk { color: var(--status-risk); }
.fact-sub-txt {
  font-size: 11px;
  color: var(--slate-gray-light);
  margin-top: 2px;
}
/* B. 🌟 本案全景时间轴 (Timeline) 样式 */
.timeline-pane-card {
  padding: 20px 24px;
}
.timeline-toolbar-flex {
  padding-bottom: 14px;
  border-bottom: 1px solid var(--c-border);
  flex-wrap: wrap;
}
.timeline-filter-pills {
  background: var(--c-bg-subtle);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  padding: 3px;
  flex-wrap: wrap;
}
.t-filter-btn {
  padding: 4px 10px;
  border-radius: 4px;
  border: none;
  background: transparent;
  color: var(--c-text-secondary);
  font-size: 11.5px;
  font-weight: 600;
  cursor: pointer;
  transition: color, background, box-shadow var(--motion-fast) var(--ease-out);
}
.t-filter-btn.active {
  background: var(--c-bg-card);
  color: var(--c-primary);
  font-weight: 700;
  box-shadow: var(--shadow-sm);
}
.chronological-stream {
  padding: 10px 0;
}
.timeline-event-card {
  position: relative;
}
.timeline-left-col {
  width: 90px;
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  position: relative;
  flex-shrink: 0;
  padding-top: 2px;
}
.time-stamp-date {
  font-family: var(--font-mono);
  font-size: 11.5px;
  font-weight: 700;
  color: var(--c-text-heading);
}
.time-stamp-hour {
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--slate-gray-light);
}
.timeline-node-bullet {
  position: absolute;
  right: -23px;
  top: 2px;
  width: 22px;
  height: 22px;
  border-radius: 50%;
  background: var(--c-bg-card);
  border: 2px solid var(--c-border);
  display: grid;
  place-items: center;
  font-size: 11px;
  color: var(--slate-gray-light);
  z-index: 2;
}
.timeline-event-card.task .timeline-node-bullet { border-color: var(--c-primary); color: var(--c-primary); }
/* 修前是 Tailwind 蓝三件套 #3b82f6 / #eff6ff：#eff6ff 接近纯白，
   暗色三主题下每一行"诉讼事件"的节点圆点都是一块刺眼的亮蓝，
   而 .doc / .deadline / .memo 几条兄弟规则早就用 --status-discovery /
   --bg-discovery-weak 那套 token 了——只有 event 这条漏改。 */
.timeline-event-card.event .timeline-node-bullet { border-color: var(--status-discovery); background: var(--bg-discovery-weak); color: var(--status-discovery); }
.timeline-event-card.deadline .timeline-node-bullet { border-color: var(--status-risk); background: var(--bg-risk-weak); color: var(--status-risk); }
.timeline-event-card.doc .timeline-node-bullet { border-color: var(--status-discovery); color: var(--status-discovery); }
.timeline-event-card.memo .timeline-node-bullet { border-color: var(--status-warning); background: var(--bg-warning-weak); color: var(--status-warning); }
.timeline-vertical-line {
  position: absolute;
  right: -13px;
  top: 24px;
  bottom: -16px;
  width: 2px;
  background: var(--c-border);
}
.timeline-card-body {
  flex: 1;
  background: var(--c-bg-page);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  padding: 12px 16px;
  margin-bottom: 16px;
  margin-left: 20px;
  transition: background, border-color, box-shadow var(--motion-fast) var(--ease-out);
}
.timeline-card-body:hover {
  background: var(--c-bg-hover);
  border-color: var(--c-border-strong);
}
.t-type-tag {
  font-size: 10px;
  font-weight: 700;
  padding: 2px 6px;
  border-radius: 4px;
  text-transform: uppercase;
}
.t-type-tag.task { background: var(--c-primary-light); color: var(--c-primary); }
.t-type-tag.event { background: color-mix(in srgb, var(--status-discovery) 15%, transparent); color: var(--status-discovery); }
.t-type-tag.deadline { background: var(--bg-risk-weak); color: var(--status-risk); }
.t-type-tag.doc { background: color-mix(in srgb, var(--status-discovery) 15%, transparent); color: var(--status-discovery); }
.t-type-tag.memo { background: var(--bg-warning-weak); color: var(--status-warning); }
.t-card-title {
  font-size: 13.5px;
  font-weight: 600;
  color: var(--c-text-heading);
  flex: 1;
  /* 修前 flex:1 但 min-width 用默认的 auto：任务名/备忘标题里含一个分不开的
     Latin 长词（URL、编号）时，会把 .t-card-header 撑破，整张时间轴卡片溢出。
     ui-utils.css 里的 .ui-truncate 干的就是这件事，这里手写一遍是为了
     同时保留 flex:1。 */
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.t-card-desc {
  font-size: 12px;
  color: var(--c-text-secondary);
  margin: 0;
  line-height: 1.45;
  white-space: pre-wrap;
}
.t-card-tags {
  margin-top: 4px;
}
.t-tag-pill {
  font-size: 10.5px;
  padding: 1px 6px;
  border-radius: 4px;
  background: var(--c-bg-subtle);
  color: var(--slate-gray-light);
}
.btn-check-sm {
  padding: 3px 8px;
  font-size: 11px;
  border-radius: 4px;
  border: 1px solid var(--c-border);
  background: var(--c-bg-card);
  color: var(--c-text);
  cursor: pointer;
}
.btn-check-sm.checked {
  background: var(--c-primary-light);
  color: var(--c-primary);
  border-color: var(--c-primary);
}
.btn-edit-task-sm, .btn-open-doc-sm {
  padding: 3px 8px;
  font-size: 11px;
  border-radius: 4px;
  border: 1px solid var(--c-border);
  background: var(--c-bg-card);
  color: var(--c-text);
  cursor: pointer;
}
.empty-timeline-box {
  padding: 40px 0;
  text-align: center;
  color: var(--slate-gray-light);
  align-items: center;
  font-size: 13px;
}
/* C. 🌟 写记录与备忘 (Record) 样式 */
.record-workbench-card {
  padding: 24px;
}
.record-pane-header {
  padding-bottom: 16px;
  border-bottom: 1px solid var(--c-border);
  flex-wrap: wrap;
}
.record-type-selector {
  background: var(--c-bg-subtle);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  padding: 3px;
}
.rec-type-btn {
  padding: 6px 14px;
  border-radius: 6px;
  border: none;
  background: transparent;
  color: var(--c-text-secondary);
  font-size: 12.5px;
  font-weight: 600;
  cursor: pointer;
  transition: color, background, border-color var(--motion-fast) var(--ease-out);
}
.rec-type-btn.active {
  background: var(--c-bg-card);
  color: var(--c-primary);
  font-weight: 700;
  box-shadow: var(--shadow-sm);
}
.record-form-block {
  margin-top: 10px;
}
.form-field-group label {
  font-size: 12px;
  font-weight: 600;
  color: var(--c-text-heading);
}
.rec-native-input {
  width: 100%;
  padding: 8px 12px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-page);
  color: var(--c-text);
  font-size: 13px;
  outline: none;
}
.rec-native-input:focus {
  border-color: var(--c-primary);
  background: var(--c-bg-card);
}
.rec-native-textarea {
  width: 100%;
  min-height: 160px;
  padding: 12px 14px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-page);
  color: var(--c-text);
  font-family: var(--font-family);
  font-size: 13px;
  line-height: 1.6;
  outline: none;
  resize: vertical;
}
.rec-native-textarea:focus {
  border-color: var(--c-primary);
  background: var(--c-bg-card);
}
.rec-grid-two {
  grid-template-columns: 1fr 1fr;
  gap: 16px;
}
.record-form-footer {
  justify-content: flex-end;
  padding-top: 10px;
  border-top: 1px solid var(--c-border);
}
.btn-ai-extract {
  padding: 8px 14px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-primary);
  background: var(--c-primary-light);
  color: var(--c-primary);
  font-size: 12.5px;
  font-weight: 600;
  cursor: pointer;
  transition: color, background, border-color, transform var(--motion-fast) var(--ease-out);
}
.btn-ai-extract:hover {
  background: var(--c-primary);
  color: var(--c-primary-contrast);
}
.btn-submit-rec {
  padding: 8px 20px;
  border-radius: var(--c-radius-lg);
  border: none;
  background: var(--c-primary);
  color: var(--c-primary-contrast);
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  box-shadow: var(--shadow-sm);
  transition: filter var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out), box-shadow var(--motion-fast) var(--ease-out);
}
.btn-submit-rec:hover {
  filter: brightness(1.08);
}
.btn-submit-rec:active { transform: translateY(1px); box-shadow: none; }
/* 提交中的禁用态：原生 button 的 :disabled 不自带视觉反馈，
   不给个样子用户会以为按钮坏了然后继续点。 */
.btn-submit-rec:disabled {
  opacity: 0.55;
  cursor: not-allowed;
  filter: none;
}
/* D. 通用并行程序 */
.proceedings-list-stack {
  display: flex;
  flex-direction: column;
  gap: 16px;
}
.proceeding-track-box {
  background: var(--c-bg-page);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  padding: 16px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}
.proc-header-line {
  display: flex;
  align-items: center;
  justify-content: space-between;
}
.proc-name-badge {
  display: flex;
  align-items: center;
  gap: 8px;
}
.proc-title {
  font-size: 14px;
  color: var(--c-text-heading);
}
.proc-status-tag {
  font-size: 11px;
  padding: 2px 7px;
  border-radius: 4px;
  background: var(--c-primary-light);
  color: var(--c-primary);
  font-weight: 600;
}
.proc-pct-num {
  font-family: var(--font-mono);
  font-size: 12px;
  font-weight: 700;
  color: var(--c-primary);
}
.proc-bar-bg {
  width: 100%;
  height: 6px;
  background: var(--c-bg-subtle);
  border-radius: var(--c-radius-full);
  overflow: hidden;
}
.proc-bar-fill {
  height: 100%;
  border-radius: var(--c-radius-full);
  transition: width 0.8s var(--ease-out);
}
.standard-nodes-flow {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-top: 8px;
  position: relative;
  padding: 0 8px;
}
.proc-step-node {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 6px;
  position: relative;
  flex: 1;
  z-index: 1;
}
.step-bullet-circle {
  width: 22px;
  height: 22px;
  border-radius: 50%;
  background: var(--c-bg-card);
  border: 2px solid var(--c-border);
  display: grid;
  place-items: center;
  font-size: 10px;
  font-weight: 700;
  color: var(--slate-gray-light);
}
.proc-step-node.completed .step-bullet-circle {
  background: var(--c-primary);
  border-color: var(--c-primary);
  color: var(--c-primary-contrast);
}
.proc-step-node.current .step-bullet-circle {
  border-color: var(--c-primary);
  color: var(--c-primary);
  box-shadow: 0 0 0 3px color-mix(in srgb, var(--c-primary) 20%, transparent);
}
.step-node-label {
  font-size: 11px;
  font-weight: 600;
  color: var(--slate-gray-light);
  text-align: center;
}
.proc-step-node.completed .step-node-label { color: var(--c-text-heading); }
.proc-step-node.current .step-node-label { color: var(--c-primary); font-weight: 700; }
.step-node-connector {
  position: absolute;
  top: 11px;
  left: 50%;
  right: -50%;
  height: 2px;
  background: var(--c-border);
  z-index: -1;
}
.proc-step-node.completed .step-node-connector {
  background: var(--c-primary);
}
/* E. 卷宗工作台 (左目录树 + 右文件列表) */
.files-workbench-card {
  padding: 0;
  overflow: hidden;
}
.files-workbench-layout {
  display: grid;
  grid-template-columns: 240px 1fr;
  min-height: 480px;
}
.files-tree-sidebar {
  background: var(--c-bg-subtle);
  border-right: 1px solid var(--c-border);
  padding: 16px;
}
.tree-sidebar-header {
  padding-bottom: 4px;
}
.tree-title {
  font-size: 12px;
  font-weight: 700;
  color: var(--slate-gray-light);
  text-transform: uppercase;
  letter-spacing: 0.5px;
}
.btn-new-subdir {
  border: none;
  background: transparent;
  color: var(--slate-gray-light);
  cursor: pointer;
  padding: 2px 4px;
  border-radius: 4px;
}
.btn-new-subdir:hover {
  background: var(--c-bg-card);
  color: var(--c-primary);
}
.dir-tree-node {
  padding: 8px 10px;
  border-radius: var(--c-radius-md);
  cursor: pointer;
  transition: background, color var(--motion-fast) var(--ease-out);
  color: var(--c-text);
  font-size: 12.5px;
}
.dir-tree-node:hover {
  background: var(--c-bg-hover);
}
.dir-tree-node.active {
  background: var(--c-primary-light);
  color: var(--c-primary);
  font-weight: 600;
}
.dir-tree-node.root-node {
  font-weight: 600;
  border: 1px solid var(--c-border);
  background: var(--c-bg-card);
}
.dir-tree-node.root-node.active {
  background: var(--c-primary-light);
  border-color: var(--c-primary);
}
.dir-ico { font-size: 15px; flex-shrink: 0; }
.dir-name-text { flex: 1; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.dir-count-pill { font-family: var(--font-mono); font-size: 10px; background: var(--c-bg-page); padding: 1px 6px; border-radius: 10px; color: var(--slate-gray-light); }
.dirs-sub-stack {
  padding-left: 8px;
  border-left: 2px solid var(--c-border);
  margin-left: 6px;
}
.category-filter-section {
  margin-top: auto;
  padding-top: 12px;
  border-top: 1px solid var(--c-border);
}
.cat-filter-title {
  font-size: 11px;
  font-weight: 600;
  color: var(--slate-gray-light);
}
.cat-filter-pill {
  border: 1px solid var(--c-border);
  background: var(--c-bg-card);
  padding: 3px 7px;
  border-radius: 4px;
  font-size: 10.5px;
  color: var(--c-text-secondary);
  cursor: pointer;
  transition: color, background, border-color var(--motion-fast) var(--ease-out);
}
.cat-filter-pill:hover {
  color: var(--c-text);
  border-color: var(--c-border-strong);
}
.cat-filter-pill.active {
  background: var(--c-primary);
  border-color: var(--c-primary);
  color: var(--c-primary-contrast);
  font-weight: 600;
}
.files-content-main {
  padding: 16px 20px;
  overflow-y: auto;
}
.files-tab-toolbar {
  flex-wrap: wrap;
  padding-bottom: 12px;
  border-bottom: 1px solid var(--c-border);
}
.files-toolbar-left {
  flex-wrap: wrap;
}
.files-path-breadcrumb {
  font-size: 12.5px;
}
.crumb-link { color: var(--c-primary); cursor: pointer; }
.crumb-link:hover { text-decoration: underline; }
.crumb-sep { color: var(--slate-gray-light); }
.crumb-current { color: var(--c-text-heading); }
.crumb-mode-tag { font-size: 11px; color: var(--slate-gray-light); }
.file-sort-pills {
  background: var(--c-bg-subtle);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  padding: 2px;
}
.sort-pill {
  padding: 4px 10px;
  border-radius: 4px;
  border: none;
  background: transparent;
  color: var(--c-text-secondary);
  font-size: 11.5px;
  font-weight: 600;
  cursor: pointer;
}
.sort-pill.active {
  background: var(--c-bg-card);
  color: var(--c-text);
  box-shadow: var(--shadow-sm);
}
.file-search-mini {
  position: relative;
  display: flex;
  align-items: center;
}
.file-search-mini .el-icon {
  position: absolute;
  left: 8px;
  color: var(--slate-gray-light);
}
.file-search-input {
  padding: 4px 8px 4px 26px;
  background: var(--c-bg-page);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius);
  font-size: 12px;
  outline: none;
  color: var(--c-text);
}
.btn-jump-files-ws {
  padding: 6px 12px;
  border-radius: var(--c-radius-lg);
  border: none;
  background: var(--c-primary);
  color: var(--c-primary-contrast);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
  box-shadow: var(--shadow-sm);
  transition: filter var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out);
}
.btn-jump-files-ws:active { transform: translateY(1px); }
.files-grid-container {
  grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
  gap: 10px;
  min-height: 240px;
}
.case-file-item-card {
  padding: 10px 12px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-page);
  cursor: pointer;
  transition: background, border-color, box-shadow, transform var(--motion-fast) var(--ease-out);
}
.case-file-item-card:hover {
  background: var(--c-bg-hover);
  border-color: var(--c-primary);
  transform: translateY(-1px);
  box-shadow: var(--shadow-sm);
}
.file-card-main {
  flex: 1;
  min-width: 0;
}
.file-icon-box {
  width: 36px;
  height: 36px;
  border-radius: var(--c-radius);
  background: var(--c-primary-light);
  color: var(--c-primary);
  display: grid;
  place-items: center;
  flex-shrink: 0;
}
.file-ext-tag {
  font-family: var(--font-mono);
  font-size: 9.5px;
  font-weight: 700;
}
.file-info-col {
  min-width: 0;
}
.file-name-txt {
  font-size: 12px;
  color: var(--c-text-heading);
}
.file-meta-sub {
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--slate-gray-light);
}
.btn-file-more {
  border: none;
  background: transparent;
  color: var(--slate-gray-light);
  cursor: pointer;
  padding: 4px;
  border-radius: 4px;
}
.btn-file-more:hover {
  background: var(--c-bg-subtle);
  color: var(--c-text);
}
.empty-files-hint {
  grid-column: 1 / -1;
  padding: 40px 0;
  text-align: center;
  color: var(--slate-gray-light);
  align-items: center;
  font-size: 12.5px;
}
/* 抽屉样式 */
.task-drawer-content {
  padding: 10px 0;
}
.drawer-action-footer {
  margin-top: 20px;
  padding-top: 14px;
  border-top: 1px solid var(--c-border);
}
.btn-drawer-delete {
  padding: 7px 14px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--status-risk);
  background: var(--bg-risk-weak);
  color: var(--status-risk);
  font-size: 12.5px;
  font-weight: 600;
  cursor: pointer;
}
.btn-drawer-save {
  padding: 7px 20px;
  border-radius: var(--c-radius-lg);
  border: none;
  background: var(--c-primary);
  color: var(--c-primary-contrast);
  font-size: 12.5px;
  font-weight: 600;
  cursor: pointer;
  transition: filter var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out);
}
.btn-drawer-save:active { transform: translateY(1px); }
.empty-selection-view {
  align-items: center;
  justify-content: center;
  height: 400px;
  color: var(--slate-gray-light);
}
/* 模态框 */
.edit-facts-dialog-body {
  display: flex;
  flex-direction: column;
  gap: 12px;
}
.form-field-item {
  display: flex;
  flex-direction: column;
  gap: 5px;
  flex: 1;
}
.form-field-item label {
  font-size: 11.5px;
  font-weight: 600;
  color: var(--c-text-heading);
}
.dialog-native-input {
  width: 100%;
  padding: 7px 10px;
  border-radius: var(--c-radius);
  border: 1px solid var(--c-border);
  background: var(--c-bg-page);
  color: var(--c-text);
  font-size: 12.5px;
  outline: none;
}
.dialog-native-input:focus { border-color: var(--c-primary); }
.modal-header-copy h2 { font-size: 18px; font-weight: 700; margin: 0; }
.modal-header-copy p { font-size: 12px; color: var(--slate-gray-light); margin: 4px 0 0; }
.form-row-two { display: grid; grid-template-columns: 1fr 1fr; gap: 14px; }
.modal-footer-actions { display: flex; justify-content: flex-end; gap: 10px; }
.btn-cancel { padding: 6px 14px; border-radius: var(--c-radius-lg); border: 1px solid var(--c-border); background: var(--c-bg-subtle); cursor: pointer; }
.btn-submit-primary { padding: 6px 16px; border-radius: var(--c-radius-lg); border: none; background: var(--c-primary); color: var(--c-primary-contrast); font-weight: 600; cursor: pointer; }
/* 中等宽度下，摘要头部改为纵向堆叠，避免身份列被挤压成逐字竖排 */
@media (max-width: 1360px) {
  .matter-summary-header-card { flex-direction: column; align-items: flex-start; }
  .summary-next-actions-card { width: 100%; }
}
@media (max-width: 1100px){
  .cases-master-detail { grid-template-columns: 1fr; }
  .matter-summary-header-card { flex-direction: column; align-items: flex-start; }
  .summary-next-actions-card { width: 100%; }
  .files-workbench-layout { grid-template-columns: 1fr; }
  .facts-grid-three, .facts-grid-four { grid-template-columns: 1fr; }
  .rec-grid-two { grid-template-columns: 1fr; }
}
.matter-tools { flex-wrap: wrap; }
.matter-tools .el-button { margin-left: 0; }
.matter-tools .link-jump-workspace-head { margin-left: auto; }
.overview-pane-header { gap: 16px; flex-wrap: wrap; }
@container (max-width: 800px) {
  .cases-topbar { flex-wrap: wrap; }
  .topbar-actions { flex-wrap: wrap; gap: 8px; }
  .cases-master-detail { grid-template-columns: minmax(0, 1fr); }
  .cases-sidebar-index { height: auto; max-height: 350px; }
  .tab-pane-card { padding: 18px 16px; }
  .matter-tools .link-jump-workspace-head { margin-left: 0; }
}
</style>
