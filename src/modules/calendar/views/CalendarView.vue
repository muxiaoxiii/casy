<script setup>
import HolidayBadges from '../components/HolidayBadges.vue'
import TimelineStream from '../components/TimelineStream.vue'
import TaskGantt from '../components/TaskGantt.vue'
import PersonalDaysDialog from '../components/PersonalDaysDialog.vue'
import YearHeatmap from '../components/YearHeatmap.vue'
import CalendarComposer from '../components/CalendarComposer.vue'
import TimeGrid from '../components/TimeGrid.vue'
import ScheduleOverviewPanel from '../components/ScheduleOverviewPanel.vue'
import DeadlineEnginePanel from '../components/DeadlineEnginePanel.vue'
import EmptyState from '../../../shared/components/EmptyState.vue'
import EntityAssetLinks from '../../../shared/components/EntityAssetLinks.vue'
import DeadlineChip from '../../../shared/ui/DeadlineChip.vue'
import SkeletonCard from '../../../shared/components/SkeletonCard.vue'
import { timeString } from '../parseCalendarCapture'
import { surroundingMonths, monthWorkingDays, eventDuration, isPlanningWorkday, planningRestIntervals } from '../calendarDates'
import { enrichTasksWithCaseName } from '../enrichTasks'
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter, useRoute } from 'vue-router'
import { observeChanges } from '../../../core/observeChanges'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage, ElMessageBox } from 'element-plus'
import {
  AlarmClock,
  ArrowLeft,
  ArrowRight,
  Bell,
  Calendar as CalendarIcon,
  Check,
  Clock,
  Close,
  Delete,
  Edit,
  Location,
  Opportunity,
  Plus,
  Rank,
  Search,
  Timer,
  TrendCharts,
  Warning,
} from '../../../shared/icons'

const { t, locale } = useI18n()
const router = useRouter()
const route = useRoute()

// ============================================================
// 状态管理 (100% 连通真实 SQLite 数据库)
// ============================================================
function dateFromQuery(value) {
  if (typeof value !== 'string' || !/^\d{4}-\d{2}-\d{2}$/.test(value)) return new Date()
  const [year, month, day] = value.split('-').map(Number)
  const date = new Date(year, month - 1, day)
  return formatDate(date) === value ? date : new Date()
}
const currentDate = ref(dateFromQuery(route.query.date))
const events = ref([])
const tasks = ref([])
const allTasks = ref([])
const taskError = ref('')
const taskPlans = ref([])
const planError = ref('')
const plansLoading = ref(false)
let planRequest = 0
const forecastMode = ref(route.query.layout === 'gantt' ? 'gantt' : 'list')
const taskPlanMap = computed(() => new Map(taskPlans.value.map(plan => [plan.taskId, plan])))
function hasIndependentPlan(task) {
  return !!(task?.planDefined || taskPlanMap.value.has(task?.id))
}
function taskPlanDates(task) {
  if (taskPlanMap.value.has(task.id)) {
    const plan = taskPlanMap.value.get(task.id)
    return { start: plan.startDate ?? null, end: plan.endDate ?? null }
  }
  if (task.planDefined) return { start: task.plannedStartDate ?? null, end: task.plannedEndDate ?? null }
  return null
}
function taskSchedule(task) {
  if (hasIndependentPlan(task)) {
    const plan = taskPlanDates(task)
    return plan?.start && plan?.end && plan.start <= plan.end ? { start: plan.start, end: plan.end } : null
  }
  const start = task.startDate || task.dueDate, end = task.dueDate || task.startDate
  return start && end && start <= end ? { start, end } : null
}
function isMultiDayTask(task) { const range = taskSchedule(task); return !!range && range.start !== range.end }
function scheduleStart(task) { return taskSchedule(task)?.start || '' }
function scheduleEnd(task) { return taskSchedule(task)?.end || '' }
const yearTasks = computed(() => allTasks.value.map(task => {
  const plan = taskPlanDates(task)
  return { ...task, planDefined: hasIndependentPlan(task), plannedStartDate: plan?.start ?? null, plannedEndDate: plan?.end ?? null }
}))
const holidayError = ref('')
let holidayRequest = 0
const completedTaskIds = ref(new Set())
const cases = ref([])
const caseError = ref('')
const deadlineWarnings = ref([])
const deadlineError = ref('')
const holidayEntries = ref([])
const showPersonalDays = ref(false)
const loading = ref(false)
const eventError = ref('')
let eventRequest = 0

// 视图切换: 'day' | 'agenda' | 'week' | 'month' | 'year' | 'timeline' | 'forecast'
//
// 白名单原先漏了 'agenda'：议程按钮在界面里存在，但 `?view=agenda` 深链会被
// 静默判成非法值回落到月视图——用户在议程里刷新或分享链接就跳回月视图，
// 且没有任何提示。视图清单只准在这里定义一次，viewOptions 与 URL 校验都读它。
const CALENDAR_VIEWS = ['day', 'agenda', 'week', 'month', 'year', 'timeline', 'forecast']
const isCalendarView = value => typeof value === 'string' && CALENDAR_VIEWS.includes(value)
const activeView = ref(isCalendarView(route.query.view) ? route.query.view : 'month')

// Forecast 预测视图筛选: 'all' | 'risk_only' | 'free_only'
const forecastFilter = ref('all')

// 案件筛选（时间线视图）
const caseSearchQuery = ref('')
const selectedCaseIds = ref(new Set(['all']))

// 月视图点击当日日程弹窗
const showDayModal = ref(false)
const activeDaySummary = ref(null)

// 事项编辑详情弹窗
const showEditDialog = ref(false)
/** 编辑弹窗的保存/删除进行中：连点会发出重复写入，见 saveEditingItem 注释 */
const editingBusy = ref(false)
/** 正在切换完成状态的 task id 集合，见 toggleTask 注释 */
const togglingTaskIds = ref(new Set())
/** H7 期限预警面板 */
const showDeadlinePanel = ref(false)
const deadlinePanelLoading = ref(false)
const deadlinePanelError = ref('')
const deadlinePanelItems = ref([])
const deadlineLevelFilter = ref('')
/** Phase 3 ④ 日程总览 / ⑤ 引擎期限转正 */
const showScheduleOverview = ref(false)
const showDeadlineEngine = ref(false)

const LEVEL_ORDER = ['R1', 'R2', 'R3', 'R4', 'review']
/** 月矩阵每格最多画几条事项，超出用 "+N" 收口（见 monthGridDays）。 */
const MONTH_CELL_MAX_ITEMS = 2

const LEVEL_LABELS = { R1: '立即行动', R2: '临近', R3: '等待', R4: '完成', review: '待核对' }

async function loadDeadlinePanel() {
  deadlinePanelLoading.value = true
  deadlinePanelError.value = ''
  try {
    const result = await casyContext.calendar.deadlineWarningsWithLevels()
    if (result.ok && Array.isArray(result.data)) {
      deadlinePanelItems.value = result.data
    } else {
      deadlinePanelItems.value = []
      deadlinePanelError.value = result.error || '期限预警读取失败'
    }
  } catch (e) {
    // 没有 try/finally 时 IPC 桥一抛，loading 永久钉在 true——面板永远转圈
    deadlinePanelItems.value = []
    deadlinePanelError.value = e instanceof Error ? e.message : String(e)
  } finally {
    deadlinePanelLoading.value = false
  }
}

const deadlineGroups = computed(() => {
  const groups = {}
  for (const item of deadlinePanelItems.value) {
    const level = deadlineLevelFilter.value || item.level || 'R3'
    if (deadlineLevelFilter.value && item.level !== deadlineLevelFilter.value) continue
    ;(groups[level] ||= []).push(item)
  }
  return LEVEL_ORDER.filter((level) => groups[level]?.length).map((level) => ({ level, label: LEVEL_LABELS[level] || level, items: groups[level] }))
})
const deadlineLevelCounts = computed(() => {
  const counts = {}
  for (const item of deadlinePanelItems.value) counts[item.level || 'R3'] = (counts[item.level || 'R3'] || 0) + 1
  return counts
})
const editingItem = ref({
  id: '',
  type: 'task', // 'task' | 'event'
  title: '',
  startDate: '',
  dueDate: '',
  startTime: '',
  caseId: '',
  estimatedMinutes: 60,
  description: '',
  completed: 0,
})

// 右侧统一 Holding / Schedule Tank 状态
const tankFilter = ref('unscheduled') // 'unscheduled' | 'week' | 'multiday' | 'today'
const tankSearch = ref('')

// ============================================================
// 拖拽调度引擎 (Drag & Drop Engine - 真实持久化)
// ============================================================
const currentDraggedTask = ref(null)
const dragAction = ref('schedule') // 'schedule' | 'extend'
const dragOriginCellDate = ref(null)
const dragOverKey = ref(null)
const isOverTank = ref(false)

function onDragStart(e, task, action = 'schedule', cellDate = null) {
  currentDraggedTask.value = { ...task }
  dragAction.value = action
  dragOriginCellDate.value = cellDate ? formatDate(cellDate) : null

  if (e.dataTransfer) {
    e.dataTransfer.effectAllowed = 'move'
    e.dataTransfer.setData('application/json', JSON.stringify(task))
    e.dataTransfer.setData('text/plain', String(task.id))
  }
}

function onDragStartFromModal(e, item, cellDate) {
  onDragStart(e, item, 'schedule', cellDate)
  setTimeout(() => {
    showDayModal.value = false
  }, 50)
}

function onDragOver(e) {
  e.preventDefault()
  if (e.dataTransfer) {
    e.dataTransfer.dropEffect = 'move'
  }
}

/**
 * dragleave 的门闩。
 *
 * `dragleave` 是会冒泡的：指针从日格移到它自己内部的任何子元素（胶囊、缎带、
 * HolidayBadges）都会触发一次，于是"指针还压在落点上、高亮却消失了"。
 * 判据是 `relatedTarget`（指针要去向的那个元素）是否还在当前节点里面——
 * 在里面就什么都不做，真正离开才清。`relatedTarget` 为 null（离开窗口）时按离开处理。
 */
function leaveDropTarget(event, clear) {
  const next = event.relatedTarget
  const current = event.currentTarget
  if (next && current && next instanceof Node && current.contains(next)) return
  clear()
}

function onDragEnd() {
  currentDraggedTask.value = null
  dragAction.value = 'schedule'
  dragOriginCellDate.value = null
  dragOverKey.value = null
  isOverTank.value = false
}

// 日期格式化
function formatDate(date) {
  if (!date) return ''
  let d = date
  if (d && typeof d === 'object' && 'value' in d && d.value instanceof Date) {
    d = d.value
  } else if (!(d instanceof Date)) {
    d = new Date(d)
  }
  if (isNaN(d.getTime())) return ''
  const y = d.getFullYear()
  const m = String(d.getMonth() + 1).padStart(2, '0')
  const day = String(d.getDate()).padStart(2, '0')
  return `${y}-${m}-${day}`
}

function isToday(date) {
  if (!date) return false
  const d = date instanceof Date ? date : new Date(date)
  return d.toDateString() === new Date().toDateString()
}

function getDaySpan(startStr, dueStr) {
  if (!startStr || !dueStr) return 1
  const d1 = new Date(startStr)
  const d2 = new Date(dueStr)
  if (isNaN(d1.getTime()) || isNaN(d2.getTime())) return 1
  const diffTime = d2.getTime() - d1.getTime()
  return Math.max(1, Math.ceil(diffTime / (1000 * 60 * 60 * 24)) + 1)
}

/**
 * 带撤销的操作反馈：拖拽改期/移动后 8 秒内可一键还原（OA 的"不可逆操作前置告知"，
 * 但本地单机用撤销而不是把用户锁死）。
 */
const undoState = ref(null)
let undoTimer = 0
function offerUndo(message, undo) {
  undoState.value = { message, undo }
  window.clearTimeout(undoTimer)
  undoTimer = window.setTimeout(() => { undoState.value = null }, 8000)
}
async function runUndo() {
  const current = undoState.value
  if (!current?.undo) return
  try {
    await current.undo()
    ElMessage.success('已撤销')
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : String(error))
  } finally {
    undoState.value = null
    window.clearTimeout(undoTimer)
  }
}

// Month/agenda drag changes the intended start date. Explicit extend remains a duration edit.
async function onDropOnDay(e, targetDate) {
  e.preventDefault()
  let task = currentDraggedTask.value
  if (!task && e.dataTransfer) { try { task = JSON.parse(e.dataTransfer.getData('application/json')) } catch { return } }
  if(task?.type==='event') {
    const event=events.value.find(e=>e.id===task.id && e.type==='event')
    // 拖的是个日程但列表里找不到：说明它刚被别处删了/改类型了。静默 return 的话
    // 用户看到的是"拖过去了，什么都没发生"。
    if(!event){ onDragEnd(); return ElMessage.warning('这条日程已经不在当前列表里，请刷新后重试') }
    const previous={ eventDate: event.eventDate || event.date, startTime: event.startTime || null }
    const result=await casyContext.calendar.moveEvent(event.id,formatDate(targetDate),event.startTime || null)
    if(!result.ok)return ElMessage.error(result.error || '日程移动失败')
    await loadEvents();onDragEnd()
    offerUndo(`已移动日程「${event.title}」到 ${formatDate(targetDate)}`, async () => {
      const back=await casyContext.calendar.moveEvent(event.id,previous.eventDate,previous.startTime)
      if(!back.ok)throw new Error(back.error || '撤销失败')
      await loadEvents()
    })
    return
  }
  // 同上：拖了个列表里没有的任务，不能一声不响地放过
  if (!task?.id || !tasks.value.some(t => t.id === task.id)) { onDragEnd(); return ElMessage.warning('这条任务已经不在当前列表里，请刷新后重试') }
  if (hasIndependentPlan(task)) { onDragEnd(); activeView.value = 'forecast'; forecastMode.value = 'gantt'; return ElMessage.info('此任务已有独立计划，请在甘特图中调整并确认日期') }
  const date = formatDate(targetDate)
  const patch = dragAction.value === 'extend'
    ? { id: task.id, startDate: task.startDate || date, dueDate: date }
    : { id: task.id, startDate: date, startBucket: isToday(targetDate) ? 'today' : 'anytime' }
  const previous={ startDate: task.startDate || null, startBucket: task.startBucket || null }
  const result = await casyContext.tasks.update(patch)
  if (!result.ok) return ElMessage.error(result.error || '排期失败')
  await loadTasks()
  onDragEnd()
  offerUndo(dragAction.value === 'extend' ? `已更新「${task.taskName}」日期范围` : `已更新「${task.taskName}」开始日期`, async () => {
    const back=await casyContext.tasks.update({ id: task.id, ...previous })
    if(!back.ok)throw new Error(back.error || '撤销失败')
    await loadTasks()
  })
}

// 放置到 Holding Tank (取消排期)
async function onDropToHoldingTank(e) {
  e.preventDefault()
  let task = currentDraggedTask.value
  if (!task && e.dataTransfer) {
    try {
      task = JSON.parse(e.dataTransfer.getData('application/json'))
    } catch {}
  }
  // 拖日程进 Holding Tank：这里只收任务。原来静默 return，用户看着日程飞进池子然后消失。
  if (!task) return
  if (task.type==='event') { onDragEnd(); return ElMessage.info('Holding Tank 只放未排期的任务；日程请直接拖到某一天上移动') }
  if (hasIndependentPlan(task)) { onDragEnd(); activeView.value = 'forecast'; forecastMode.value = 'gantt'; return ElMessage.info('请在甘特图中取消此任务的独立计划') }

  const res = await casyContext.tasks.update({
    id: task.id,
    startDate: null,
    startTime: null,
    startBucket: 'inbox',
  })
  if (!res.ok) return ElMessage.error(res.error || '移入未排期池失败')

  const existing = tasks.value.find(t => t.id === task.id)
  if (existing) {
    existing.startDate = null
    existing.startTime = null
    existing.startBucket = 'inbox'
  }

  ElMessage.success(`已将「${task.taskName}」移入未排期池`)
  await loadTasks()
  onDragEnd()
}

function openDayModal(cell) {
  activeDaySummary.value = cell
  showDayModal.value = true
}

// 双击打开事项详情编辑
function openEditDetail(item, type = 'task') {
  if (type === 'event' && item.type !== 'event') {
    if (item.type === 'task') {
      router.push({ name: 'tasks', query: { edit: item.id } })
    } else if (item.caseId) {
      router.push({ name: 'case-detail', params: { id: item.caseId }, query: {tab: item.type === 'hearing' ? 'hearings' : 'tracks'} })
    }
    return
  }
  if (type === 'task') {
    editingItem.value = {
      id: item.id,
      type: 'task',
      title: item.taskName || item.title || '',
      startDate: item.startDate || '',
      dueDate: item.dueDate || item.deadline || '',
      startTime: item.startTime || '',
      caseId: item.caseId || '',
      estimatedMinutes: item.estimatedMinutes || 60,
      description: item.description || '',
      completed: item.completed || 0,
    }
  } else {
    editingItem.value = {
      id: item.id,
      type: 'event',
      title: item.title || '',
      startDate: item.date || item.eventDate || (activeDaySummary.value ? formatDate(activeDaySummary.value.date) : ''),
      dueDate: item.date || item.eventDate || (activeDaySummary.value ? formatDate(activeDaySummary.value.date) : ''),
      startTime: item.time || item.startTime || '',
      endTime: item.endTime || '',
      caseId: item.caseId || '',
      estimatedMinutes: 60,
      taskId: item.taskId || null,
      description: item.notes || '',
      completed: 0,
      allDay: Boolean(item.allDay),
      color: item.color || '',
    }
  }
  showEditDialog.value = true
}

/** 期限面板跳转到对应案件 */
function openDeadlineCase(item) {
  showDeadlinePanel.value = false
  if (item?.caseId) router.push({ name: 'case-detail', params: { id: item.caseId }, query: { tab: 'tracks' } })
}

/** 时长快选：从开始时间推算结束时间（无开始时间时按 09:00 起算） */
function applyDuration(minutes) {
  const item = editingItem.value
  if (!item) return
  const base = item.startTime || '09:00'
  const [h, m] = base.split(':').map(Number)
  const total = (h || 0) * 60 + (m || 0) + minutes
  // 原先 `Math.floor(total / 60) % 24`：跨过午夜时结束时间会绕回凌晨，
  // 22:00 选 4 小时得到 02:00，看上去比开始时间还早。日程是按"日期+时间"存的，
  // 跨午夜就该顺延到下一天：日期 +1，结束时间留当日余量。
  const daysOver = Math.floor(total / 1440)
  // **日程不能跨午夜。** `calendar_events` 只有一个 `event_date` 列，
  // 后端 `calendar_events.rs:88` 的 `ensure!(end > start)` 比的是字符串时间——
  // 于是 23:00 选"2小时"会产出 `startTime 23:00 / endTime 01:00 / eventDate 次日`，
  // 保存时报一句"结束时间必须晚于开始时间"。用户什么都没动过时间，看到这句完全无从下手。
  // 任务有独立的 startDate/dueDate 两列，跨午夜是能表达的，所以只拦日程。
  if (daysOver > 0 && item.type === 'event') {
    ElMessage.warning('日程不能跨过午夜：请把开始时间改早一点，或改用任务来安排跨天工作')
    return
  }
  const endH = String(Math.floor(total / 60) - daysOver * 24).padStart(2, '0')
  const endM = String(total % 60).padStart(2, '0')
  item.startTime = base
  item.endTime = `${endH}:${endM}`
  item.allDay = false
  if (daysOver > 0) {
    const dayKey = item.dueDate || item.startDate
    const next = dayKey ? new Date(`${dayKey}T00:00:00`) : null
    if (next && !Number.isNaN(next.getTime())) {
      next.setDate(next.getDate() + daysOver)
      const shifted = `${next.getFullYear()}-${String(next.getMonth() + 1).padStart(2, '0')}-${String(next.getDate()).padStart(2, '0')}`
      if (item.dueDate) item.dueDate = shifted
      else item.startDate = shifted
    }
  }
}

// 保存编辑 (真实写入数据库)
async function saveEditingItem() {
  const item = editingItem.value
  if (!item.title.trim()) {
    ElMessage.warning('请输入标题')
    return
  }
  // 保存中再点一次「保存」会发出两条 create/update：第一条成功后第二条要么
  // 报"记录不存在"，要么把同一个事项写两遍。用 busy 直接把按钮挡掉。
  if (editingBusy.value) return
  editingBusy.value = true
  try {
    await persistEditingItem(item)
  } finally {
    editingBusy.value = false
  }
}

async function persistEditingItem(item) {
  if (item.type === 'task') {
    const res = !item.id
      ? await casyContext.tasks.create({
          taskName: item.title,
          startDate: item.startDate || null,
          dueDate: item.dueDate || null,
          startTime: item.startTime || null,
          caseId: item.caseId || null,
          estimatedMinutes: item.estimatedMinutes || 60,
          description: item.description || null,
        })
      : await casyContext.tasks.update({
          id: item.id,
          taskName: item.title,
          startDate: item.startDate || null,
          dueDate: item.dueDate || null,
          startTime: item.startTime || null,
          caseId: item.caseId || null,
          estimatedMinutes: item.estimatedMinutes || 60,
          description: item.description || null,
        })
    if (!res.ok) return ElMessage.error(res.error || '保存任务失败')
    ElMessage.success('已保存任务修改')
    await loadTasks()
  } else {
    const res = item.id
      ? await casyContext.calendar.updateEvent(item.id, {
          title: item.title,
          eventDate: item.dueDate || item.startDate,
          startTime: item.allDay ? null : (item.startTime || null),
          endTime: item.allDay ? null : (item.endTime || null),
          allDay: Boolean(item.allDay),
          color: item.color || null,
          caseId: item.caseId || null,
          notes: item.description || null,
        })
      : await casyContext.calendar.createEvent({
          title: item.title,
          eventDate: item.dueDate || item.startDate,
          startTime: item.allDay ? null : (item.startTime || null),
          endTime: item.allDay ? null : (item.endTime || null),
          allDay: Boolean(item.allDay),
          color: item.color || null,
          caseId: item.caseId || null,
          notes: item.description || null,
        })
    if (!res.ok) return ElMessage.error(res.error || '保存日程失败')
    ElMessage.success('已保存日程修改')
    await loadEvents()
  }

  showEditDialog.value = false
}

// 删除事项 (真实删除数据库记录)
async function deleteEditingItem() {
  const item = editingItem.value
  // 与保存同理：连点删除会先弹一次确认框、再发两次 remove。
  if (editingBusy.value) return
  let confirmed = false
  try {
    await ElMessageBox.confirm(`确定删除「${item.title}」吗？`, '删除确认', {
      confirmButtonText: '确定删除',
      cancelButtonText: '取消',
      type: 'warning',
    })
    confirmed = true
  } catch { /* 用户取消：属预期 */ }
  if (!confirmed) return

  editingBusy.value = true
  try {
    if (item.type === 'task') {
      if (item.id) {
        const res = await casyContext.tasks.remove(item.id)
        if (!res.ok) return ElMessage.error(res.error || '删除任务失败')
      }
      tasks.value = tasks.value.filter(t => t.id !== item.id)
      ElMessage.success('已删除任务')
      await loadTasks()
    } else if (item.type === 'event' && item.id) {
      const res = await casyContext.calendar.removeEvent(item.id)
      if (!res.ok) return ElMessage.error(res.error || '删除日程失败')
      events.value = events.value.filter(e => e.id !== item.id)
      ElMessage.success('已删除日程')
      await loadEvents()
    }
    showEditDialog.value = false
  } finally {
    editingBusy.value = false
  }
}

// ============================================================
// 真实数据视图计算 (Zero Mock Data)
// ============================================================
const viewOptions = computed(() => CALENDAR_VIEWS.map(key => ({ key, label: key === 'agenda' ? '议程' : t(`calendar.${key}`) })))

const weekDaysEn = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun']
const weekDaysCn = ['一', '二', '三', '四', '五', '六', '日']

const currentMonthInfo = computed(() => {
  const y = currentDate.value.getFullYear()
  const m = currentDate.value.getMonth()
  const monthsEn = [
    'January', 'February', 'March', 'April', 'May', 'June',
    'July', 'August', 'September', 'October', 'November', 'December',
  ]
  return {
    year: y,
    month: m,
    monthNameEn: monthsEn[m],
    label: currentDate.value.toLocaleDateString(locale.value, { year: 'numeric', month: 'long' }),
    cnLabel: `${y}年${m + 1}月`,
  }
})

// 月度洞察统计 (真实聚合)
const monthInsights = computed(() => {
  const currentMonthStr = `${currentDate.value.getFullYear()}-${String(currentDate.value.getMonth() + 1).padStart(2, '0')}`
  const monthEvs = events.value.filter(e => e.date?.startsWith(currentMonthStr))
  const monthTs = tasks.value.filter(t => t.dueDate?.startsWith(currentMonthStr))

  const deadlinesCount = monthEvs.filter(e => e.type === 'court' || e.type === 'hearing' || e.type?.startsWith('deadline')).length
  const totalMinutes = monthTs.reduce((acc, t) => acc + (t.estimatedMinutes || 0), 0)
  const workloadHours = Math.round(totalMinutes / 60)
  const holidaysCount = holidayEntries.value.filter(e => e.date?.startsWith(currentMonthStr) && e.kind === 'holiday' && e.source !== 'personal').length

  return {
    deadlines: deadlinesCount,
    workload: `${workloadHours}h`,
    workdays: monthWorkingDays(currentDate.value, holidayEntries.value.filter(entry => entry.source !== 'personal')),
    holidays: holidaysCount,
  }
})

// 事件与任务匹配
function eventsForDay(date) {
  const ds = formatDate(date)
  const ids = new Set(tasksForDay(date).map(task => task.id))
  return events.value.filter(e => e.date === ds && !(e.type === 'task' && ids.has(e.id)))
}

function tasksForDay(date) {
  const ds = formatDate(date)
  return tasks.value.filter(t => {
    // 判据必须是"有没有可用的排期区间"，而不是"有没有计划行"。
    // save_task_plan(null, null) 取消计划时会留下一条起止皆为 NULL 的行：
    // hasIndependentPlan 为真而 taskSchedule 为 null，两个分支都不命中，
    // 任务的截止日期就从月/周/日/议程四个视图里一起消失（只剩甘特图未排期池还看得到）。
    if (!taskSchedule(t) && (t.dueDate === ds || t.startDate === ds)) return true
    const range = taskSchedule(t)
    if (range && ds >= range.start && ds <= range.end) return true
    return false
  })
}

function multiDayTasksForDay(date) {
  const ds = formatDate(date)
  return tasks.value.filter(t => {
    const range = taskSchedule(t)
    return range && range.start !== range.end && ds >= range.start && ds <= range.end
  })
}

function distinctEventsForModal(date) {
  return eventsForDay(date)
}

function hasHardEventOnDay(date) {
  const dayEvs = eventsForDay(date)
  return dayEvs.some(e => e.type === 'court' || e.type === 'hearing' || e.type?.startsWith('deadline'))
}

function hasWaitingOnDay(date) {
  const dayEvs = eventsForDay(date)
  return dayEvs.some(e => e.type === 'waiting' || e.type === 'appeal' || e.type === 'discovery')
}

function hasPlanEventOnDay(date) {
  const dayTasks = tasksForDay(date)
  const dayEvs = eventsForDay(date)
  return dayTasks.length > 0 || dayEvs.some(e => e.type === 'task' || e.type === 'event')
}

// 案件过滤列表 (真实案件数据库)
const filteredCases = computed(() => {
  const q = caseSearchQuery.value.trim().toLowerCase()
  return cases.value.filter(c => !q || c.caseName?.toLowerCase().includes(q) || c.caseNo?.toLowerCase().includes(q))
})

/**
 * 议程行的案件名。
 *
 * 原来这里调用 `getCaseName(task)`——这个函数在本文件里根本不存在，
 * 模板编译成 `_ctx.getCaseName(task)`，于是议程视图里每一个带 caseId 的
 * 任务行一渲染就抛 TypeError，整个议程视图直接白屏。
 * enrichTasksWithCaseName 已经把 caseName 补到任务上；案件列表还没到位时
 * 再退回查一次 cases，两处都空才显示案号，绝不再抛。
 */
function taskCaseName(task) {
  if (task.caseName) return task.caseName
  if (!task.caseId) return ''
  const found = cases.value.find(c => c.id === task.caseId)
  return found?.caseName || found?.caseNo || task.caseNo || '未命名案件'
}

// 时间线视图真实数据流 (按真实日期聚合真实事项)
const timelineStream = computed(() => {
  const map = new Map()

  // 1. 过滤案件
  const allowedCases = selectedCaseIds.value.has('all')
    ? null
    : selectedCaseIds.value

  // 2. 收集事件
  for (const ev of events.value) {
    if (ev.type === 'task' && tasks.value.some(t => t.id === ev.id && (taskSchedule(t)?.start || t.dueDate || t.startDate) === ev.date)) continue
    if (allowedCases && ev.caseId && !allowedCases.has(ev.caseId)) continue
    const dateStr = ev.date
    if (!dateStr) continue
    if (!map.has(dateStr)) map.set(dateStr, [])
    map.get(dateStr).push({
      id: `${ev.type}:${ev.id}`,
      source: ev,
      sourceKind: 'event',
      time: ev.time || '全天',
      title: ev.title,
      caseName: ev.caseName || '律所事项',
      type: ev.type === 'court' || ev.type === 'hearing' ? 'court' : 'primary',
      tag1: ev.type === 'task' ? '任务截止' : ['court', 'hearing'].includes(ev.type) ? '庭审' : '日程',
      tag2: ['court', 'hearing'].includes(ev.type) ? '固定安排' : '已排期',
      tag2Type: ['court', 'hearing'].includes(ev.type) ? 'risk' : 'neutral',
      duration: eventDuration(ev.time, ev.endTime),
    })
  }

  // 3. 收集任务
  for (const t of tasks.value) {
    if (allowedCases && t.caseId && !allowedCases.has(t.caseId)) continue
    const dateStr = taskSchedule(t)?.start || t.dueDate || t.startDate
    if (!dateStr) continue
    if (!map.has(dateStr)) map.set(dateStr, [])
    map.get(dateStr).push({
      id: `task:${t.id}`,
      source: t,
      sourceKind: 'task',
      time: t.startTime || (dateStr === t.dueDate ? t.dueTime : '') || '未排时',
      title: t.taskName,
      caseName: t.caseName || '常规待办',
      type: 'primary',
      tag1: '任务',
      tag2: '可调整',
      tag2Type: 'warning',
      duration: t.estimatedMinutes ? `${t.estimatedMinutes} 分钟` : '',
    })
  }

  // Include holiday-only days in the visible month, even when there are no tasks.
  for (const entry of holidayEntries.value) {
    if (entry.date.startsWith(formatDate(currentDate.value).slice(0, 7)) && !map.has(entry.date)) map.set(entry.date, [])
  }
  // 排序
  const sortedDates = Array.from(map.keys()).sort()
  return sortedDates.map(dateStr => {
    const d = dateFromQuery(dateStr)
    const items = map.get(dateStr)
    items.sort((a, b) => (a.time || '').localeCompare(b.time || ''))
    return {
      dateStr,
      dateLabel: `${d.getFullYear()}年${d.getMonth() + 1}月${d.getDate()}日`,
      weekday: `${isToday(d) ? '今天 · ' : ''}周${weekDaysCn[d.getDay() === 0 ? 6 : d.getDay() - 1]}`,
      holidays: holidaysOn(dateStr),
      items,
    }
  })
})

// 月视图 7x6 矩阵生成
/** H6 议程（Agenda）：从今天起 14 天，按天列出开庭/期限/任务/日程 */
/**
 * 议程视图的 14 天窗口。
 *
 * **锚点必须是 `currentDate`，不能是 `new Date()`。** 原实现每次都取今天，
 * 于是顶栏的 prev/next/今天按钮只改标题不改内容：点了"下一段"，标题跳到下个月，
 * 底下那 14 天还死死钉在今天——用户看到的是一个什么都不做的导航条。
 * （`prevPeriod`/`nextPeriod` 在 agenda 下原本走的是 `else` 分支即按月跳，
 * 现在改成按 14 天跳，与这个窗口的粒度一致。）
 */
const agendaDays = computed(() => {
  const days = []
  const today = new Date(currentDate.value)
  today.setHours(0, 0, 0, 0)
  for (let i = 0; i < 14; i += 1) {
    const date = new Date(today)
    date.setDate(today.getDate() + i)
    const ds = formatDate(date)
    const ids = new Set(tasksForDay(date).map((task) => task.id))
    const dayTasks = tasksForDay(date)
    const dayEvents = events.value.filter((event) => event.date === ds && !(event.type === 'task' && ids.has(event.id)))
    const deadlines = deadlineWarnings.value.filter((warning) => warning.dueDate === ds)
    days.push({
      date,
      dateStr: ds,
      label: i === 0 ? '今天' : i === 1 ? '明天' : i === 2 ? '后天' : `${date.getMonth() + 1}月${date.getDate()}日`,
      weekdayCn: `周${weekDaysCn[date.getDay() === 0 ? 6 : date.getDay() - 1]}`,
      tasks: dayTasks,
      events: dayEvents,
      deadlines,
      isToday: i === 0,
    })
  }
  return days
})

/**
 * 顶栏大标题。agenda 也要占一格：它原本落到 `currentMonthInfo.label`
 * （"2026 年 11 月"），而 agenda 的内容是 14 天窗口——标题与内容完全对不上。
 */
const agendaTitle = computed(() => {
  if (activeView.value === 'year') return `${currentDate.value.getFullYear()} 年`
  if (activeView.value === 'day') return formatDate(currentDate.value)
  if (activeView.value === 'forecast') {
    return forecastMode.value === 'gantt' ? '任务甘特排期' : '未来 14 天诉讼与排期预测'
  }
  if (activeView.value === 'agenda') {
    const first = agendaDays.value[0]
    const last = agendaDays.value[agendaDays.value.length - 1]
    if (!first || !last) return '议程'
    return `${first.dateStr} — ${last.dateStr}`
  }
  return currentMonthInfo.value.label
})

const monthGridDays = computed(() => {
  const { year, month } = currentMonthInfo.value
  const firstDay = new Date(year, month, 1)
  const lastDay = new Date(year, month + 1, 0)

  let startWeekday = firstDay.getDay() - 1
  if (startWeekday < 0) startWeekday = 6

  const days = []
  const prevLastDay = new Date(year, month, 0)
  for (let i = startWeekday - 1; i >= 0; i--) {
    days.push({
      date: new Date(year, month - 1, prevLastDay.getDate() - i),
      isCurrentMonth: false,
    })
  }

  for (let d = 1; d <= lastDay.getDate(); d++) {
    days.push({
      date: new Date(year, month, d),
      isCurrentMonth: true,
    })
  }

  const remaining = 35 - days.length > 0 ? 35 - days.length : (42 - days.length)
  for (let d = 1; d <= remaining; d++) {
    days.push({
      date: new Date(year, month + 1, d),
      isCurrentMonth: false,
    })
  }

  return days.map(cell=>{
    const dayTasks=tasksForDay(cell.date),ids=new Set(dayTasks.map(t=>t.id)),ds=formatDate(cell.date)
    const dayEvents=events.value.filter(e=>e.date===ds && !(e.type==='task' && ids.has(e.id)))
    // 单日任务胶囊每格只画前两个。**必须把藏起来的个数也算出来**：
    // 原来是 `.slice(0, 2)` 就完了，第 3 个以后静默消失，用户看着"这天只有 2 件事"，
    // 而日视图里其实有 6 件。事件那边连 slice 都没有，会直接画出格外。
    const singleDayTasks=dayTasks.filter(t=>!isMultiDayTask(t))
    return {...cell,tasks:dayTasks,events:dayEvents,
      singleDayTasks:singleDayTasks.slice(0,MONTH_CELL_MAX_ITEMS),
      hiddenTaskCount:Math.max(0,singleDayTasks.length-MONTH_CELL_MAX_ITEMS),
      // 事件条同样要收口：原来一条不截，格子里能塞多少画多少
      shownEvents:dayEvents.slice(0,MONTH_CELL_MAX_ITEMS),
      hiddenEventCount:Math.max(0,dayEvents.length-MONTH_CELL_MAX_ITEMS),
      multiDayTasks:dayTasks.filter(t=>isMultiDayTask(t) && scheduleStart(t)<=ds && scheduleEnd(t)>=ds),hasHard:dayEvents.some(e=>e.type==='court'||e.type==='hearing'||e.type?.startsWith('deadline')),hasWaiting:dayEvents.some(e=>['waiting','appeal','discovery'].includes(e.type)),hasPlan:dayTasks.length>0||dayEvents.some(e=>['task','event'].includes(e.type))}
  })
})

// 周视图 7 天列数据
const weekColumns = computed(() => {
  const now = new Date(currentDate.value)
  const dayOfWeek = now.getDay() || 7
  const monday = new Date(now)
  monday.setDate(monday.getDate() - dayOfWeek + 1)

  const list = []
  for (let i = 0; i < 7; i++) {
    const d = new Date(monday)
    d.setDate(d.getDate() + i)
    list.push({
      date: d,
      dateStr: formatDate(d),
      dayNum: d.getDate(),
      weekDayEn: weekDaysEn[i],
      weekDayCn: weekDaysCn[i],
      isToday: isToday(d),
      hasHard: hasHardEventOnDay(d),
      events: eventsForDay(d),
      tasks: tasksForDay(d),
      multiDayTasks: multiDayTasksForDay(d),
    })
  }
  return list
})

// 预测视图 14 天数据
const forecast14Days = computed(() => {
  const base = new Date(currentDate.value)
  const list = []

  for (let i = 0; i < 14; i++) {
    const d = new Date(base)
    d.setDate(d.getDate() + i)
    const dateStr = formatDate(d)
    const dayEvs = eventsForDay(d)
    const dayTasks = tasksForDay(d)
    const dayMultis = multiDayTasksForDay(d)

    const totalMinutes = dayTasks.reduce((acc, t) => acc + (t.estimatedMinutes || 0), 0)
    const totalHours = Math.round((totalMinutes / 60) * 10) / 10

    const hasCourt = dayEvs.some(e => e.type === 'court' || e.type === 'hearing')
    const hasDeadline = dayEvs.some(e => e.type?.startsWith('deadline') || e.type === 'appeal') || deadlineWarnings.value.some(w => w.dueDate === dateStr)
    // 当日期限明细：供 DeadlineChip 展示真实剩余天数与分级（H8）
    const dayDeadlines = deadlineWarnings.value.filter(w => w.dueDate === dateStr).map(w => ({
      name: w.deadlineName || '期限',
      caseName: w.caseName || '',
      daysLeft: Number(w.daysLeft ?? 0),
      // **优先用后端给的 level。** 原实现只按 daysLeft 自己重算（≤3 R1 / ≤14 R2 / 其余 R3），
      // 把后端的权威分级整个丢掉。而后端 `deadline_warnings_with_levels` 的 level 是
      // R1/R2/R3/R4/review 五档——R4（已完成）和 review（待核对）在这个算式里
      // 永远算不出来，会被显示成 R3。只有在后端没给 level 时才退回按天数猜。
      level: w.level || (Number(w.daysLeft ?? 0) <= 3 ? 'R1' : Number(w.daysLeft ?? 0) <= 14 ? 'R2' : 'R3'),
      review: w.level === 'review',
    }))

    const available = isPlanningWorkday(d, holidaysOn(dateStr))
    let riskLevel = available ? 'free' : 'rest'
    let riskTag = available ? (planningRestIntervals(d, holidaysOn(dateStr)).length ? '部分时段休息 · 核对可用时间' : '排期充裕 · 专注窗口') : '休息安排 · 留意个人计划'

    if (hasCourt || hasDeadline) {
      riskLevel = 'risk'
      riskTag = hasCourt ? '法庭庭审日 (强时间锁定)' : '法定诉讼期限截止日'
    } else if (totalHours >= 4 || dayTasks.length >= 3) {
      riskLevel = 'busy'
      riskTag = `高密度工作日 (${totalHours}h)`
    }

    list.push({
      index: i + 1,
      date: d,
      dateStr,
      monthDayStr: `${d.getMonth() + 1}月${d.getDate()}日`,
      weekdayCn: weekDaysCn[d.getDay() === 0 ? 6 : d.getDay() - 1],
      isToday: isToday(d),
      dayLabel: i === 0 ? '今日' : i === 1 ? '明日' : i === 2 ? '后天' : `${i}天后`,
      events: dayEvs,
      tasks: dayTasks,
      multiDayTasks: dayMultis,
      totalHours,
      riskLevel,
      riskTag,
      deadlines: dayDeadlines,
    })
  }

  if (forecastFilter.value === 'risk_only') {
    return list.filter(d => d.riskLevel === 'risk')
  } else if (forecastFilter.value === 'free_only') {
    return list.filter(d => d.riskLevel === 'free')
  }

  return list
})

const forecastOverviewStats = computed(() => {
  const base = new Date(currentDate.value)
  let riskDays = 0
  let totalHours = 0
  let freeDays = 0

  for (let i = 0; i < 14; i++) {
    const d = new Date(base)
    d.setDate(d.getDate() + i)
    const dayEvs = eventsForDay(d)
    const dayTasks = tasksForDay(d)

    const hasCourt = dayEvs.some(e => e.type === 'court' || e.type === 'hearing' || e.type?.startsWith('deadline'))
    const mins = dayTasks.reduce((acc, t) => acc + (t.estimatedMinutes || 60), 0)
    totalHours += mins

    if (hasCourt) {
      riskDays++
    } else if (mins <= 120 && planningRestIntervals(d, holidaysOn(d)).length === 0) {
      freeDays++
    }
  }

  return {
    riskDays,
    workloadHours: Math.round(totalHours / 60),
    freeDays,
  }
})

// 右侧统一 Holding Tank 真实任务池
const tankTasks = computed(() => {
  const q = tankSearch.value.trim().toLowerCase()
  let list = []

  if (tankFilter.value === 'unscheduled') {
    // "未排期"的判据是"任何视图都落不下去"，即没有可用区间、也没有起止日期。
    // 原先用 hasIndependentPlan 分流：取消计划后该值为真而 taskSchedule 为 null，
    // 任务被算成未排期——可它的截止日期还在，月/周/日视图本该显示它。
    list = tasks.value.filter(t => !t.completed && !taskSchedule(t) && !t.dueDate && !t.startDate && !t.startTime && !events.value.some(e => e.taskId === t.id && e.date >= formatDate(currentDate.value)))
  } else if (tankFilter.value === 'week') {
    const now = new Date(currentDate.value)
    const dayOfWeek = now.getDay() || 7
    const monday = new Date(now)
    monday.setDate(monday.getDate() - dayOfWeek + 1)
    const sunday = new Date(monday)
    sunday.setDate(sunday.getDate() + 6)
    const monStr = formatDate(monday)
    const sunStr = formatDate(sunday)

    list = tasks.value.filter(t => t.dueDate && t.dueDate >= monStr && t.dueDate <= sunStr && !t.completed)
  } else if (tankFilter.value === 'multiday') {
    list = tasks.value.filter(t => isMultiDayTask(t) && !t.completed)
  } else if (tankFilter.value === 'today') {
    const ds = formatDate(currentDate.value)
    list = tasks.value.filter(t => (t.dueDate === ds || (taskSchedule(t) && scheduleStart(t) <= ds && scheduleEnd(t) >= ds)) && !t.completed)
  }

  if (q) {
    list = list.filter(t => t.taskName?.toLowerCase().includes(q) || t.caseName?.toLowerCase().includes(q))
  }

  return list
})

// ============================================================
// 数据加载 (真实 IPC 接口)
// ============================================================
onMounted(async () => {
  await loadData()
  // 深链最后处理：要先有事件数据才定位得到（收件箱"另存到日程"回执的"打开"）。
  await openEventFromRoute()
})
onUnmounted(observeChanges(casyContext, ['task', 'calendar', 'case', 'inbox', 'holiday', 'plan'], loadData))

/**
 * 深链：`/calendar?event=<日程 id>`。
 *
 * 存在的理由是收件箱多目标另存的回执里有一个"打开"按钮，四个目标都必须真的落到
 * 那一行数据上。曾经回执写的是 `?focus=`，而没有任何视图读取 focus——点完"打开"
 * 只是把 URL 换掉，页面停在原地，用户以为按钮坏了。
 *
 * 定位不到时不静默：可能事件已被删除，也可能用户把日历翻到了别的月份
 * （事件只加载当前视图前后的月份）。后者先回今天再找一次，仍然找不到才明说。
 */
let eventDeepLinkBusy = false
async function openEventFromRoute() {
  const id = route.query.event
  if (typeof id !== 'string' || !id) return
  let target = events.value.find((entry) => entry.id === id)
  if (!target && !eventDeepLinkBusy) {
    eventDeepLinkBusy = true
    try {
      currentDate.value = new Date()
      await loadData()
      target = events.value.find((entry) => entry.id === id)
    } finally {
      eventDeepLinkBusy = false
    }
  }
  clearEventQuery()
  if (!target) {
    ElMessage.info('未找到对应日程（可能已被删除）')
    return
  }
  const day = target.date || target.eventDate
  if (typeof day === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(day)) currentDate.value = dateFromQuery(day)
  openEditDetail(target, 'event')
}

/** 用完就把深链参数摘掉：刷新不应再次弹详情，返回也不该回到一个空参数上。 */
function clearEventQuery() {
  if (!('event' in route.query)) return
  const { event, ...query } = route.query
  void router.replace({ query })
}

watch(() => route.query.event, () => { void openEventFromRoute() })

async function loadData() {
  loading.value = true
  try {
    await Promise.all([
      loadEvents(),
      loadTasks(),
      loadCases(),
      loadDeadlineWarnings(),
      loadHolidays(),
      loadTaskPlans(),
    ])
  } catch (error) {
    // 六个 loader 内部各自 try/catch，能到这里说明有没被覆盖的路径。
    // 原先没有 try/finally：任何一个 rejection 都会让 loading 永远停在 true，
    // 整个页面只剩骨架屏，且没有任何错误说明原因。
    console.error('日历数据加载失败:', error)
    if (!eventError.value && !taskError.value && !caseError.value) {
      eventError.value = '日历数据加载失败，请重试'
    }
  } finally {
    loading.value = false
  }
}

async function loadTaskPlans() {
  const request = ++planRequest
  plansLoading.value = true
  try {
    const result = await casyContext.calendar.taskPlans()
    if (request !== planRequest) return
    if (result.ok && Array.isArray(result.data)) { taskPlans.value = result.data; planError.value = '' }
    else planError.value = result.error || '任务计划加载失败'
  } catch (error) { if (request === planRequest) planError.value = String(error) }
  finally { if (request === planRequest) plansLoading.value = false }
}
function onPlanSaved(plan) {
  taskPlans.value = [...taskPlans.value.filter(item => item.taskId !== plan.taskId), plan]
  ElMessage.success(plan.startDate ? '任务计划已保存，截止日期保持不变' : '已取消任务计划，截止日期保持不变')
}
function navigateGantt(date) { currentDate.value = dateFromQuery(date); void loadData() }
async function loadEvents() {
  const request = ++eventRequest
  eventError.value = ''
  const months = activeView.value === 'year' ? Array.from({ length: 12 }, (_, month) => ({ year: currentDate.value.getFullYear(), month: month + 1 })) : activeView.value === 'forecast' ? Array.from({ length: 4 }, (_, offset) => { const date = new Date(currentDate.value.getFullYear(), currentDate.value.getMonth() + offset, 1); return { year: date.getFullYear(), month: date.getMonth() + 1 } }) : surroundingMonths(currentDate.value)
  const [results, independent] = await Promise.all([
    casyContext.calendar.events(months[0].year, months[0].month, months.length).then(result => [result]),
    casyContext.calendar.listEvents(formatDate(new Date(months[0].year, months[0].month - 1, 1)), formatDate(new Date(months[months.length - 1].year, months[months.length - 1].month, 0))),
  ])
  if (request !== eventRequest) return
  const failed = results.find(result => !result.ok || !Array.isArray(result.data))
  if (!failed) {
    events.value = results.flatMap(result => result.data).map(e => ({
      ...e,
      ...(e.type === 'event' ? (independent.data || []).find(row => row.id === e.id) : {}),
      time: e.startTime || null,
      endTime: e.endTime || null,
      allDay: !!e.allDay,
    }))
  } else {
    eventError.value = failed.error || '日程加载失败'
  }
  if (!eventError.value && independent && !independent.ok) eventError.value = independent.error || '日程详情加载失败'
}

async function loadTasks() {
  const result = await casyContext.tasks.list({})
  taskError.value = result.ok && Array.isArray(result.data) ? '' : result.error || '任务加载失败'
  if (result.ok && Array.isArray(result.data)) {
    allTasks.value = enrichTasksWithCaseName(result.data, cases.value)
    completedTaskIds.value = new Set(result.data.filter(task => task.completed).map(task => task.id))
    tasks.value = allTasks.value.filter(task => !task.completed)
  }
}

async function loadCases() {
  const items = []
  caseError.value = ''
  for (let page = 1; ; page++) {
    const result = await casyContext.cases.list({ page, perPage: 200 })
    if (!result.ok || !Array.isArray(result.data?.items)) { caseError.value = result.error || '案件加载失败'; return }
    items.push(...result.data.items)
    if (!result.data.items.length || items.length >= result.data.total) break
  }
  cases.value = items
  // loadData 内 loadTasks 与 loadCases 并行：案件后到时用新映射重新富化已加载任务
  if (allTasks.value.length) {
    allTasks.value = enrichTasksWithCaseName(allTasks.value, items)
    tasks.value = allTasks.value.filter(task => !task.completed)
  }
}

async function loadDeadlineWarnings() {
  // 带分级与剩余天数的版本：DeadlineChip 需要真实 daysLeft（H8）
  const result = await casyContext.calendar.deadlineWarningsWithLevels()
  if (result.ok && Array.isArray(result.data)) {
    deadlineWarnings.value = result.data
    deadlineError.value = ''
  } else deadlineError.value = result.error || '截止提醒加载失败'
}

async function loadHolidays() {
  const request = ++holidayRequest
  const year = currentDate.value.getFullYear()
  // Include adjacent years for weeks/month grids and forecasts crossing New Year.
  const results = await Promise.all([year - 1, year, year + 1].map(value => casyContext.calendar.holidays(value)))
  if (request !== holidayRequest) return
  const failure = results.find(result => !result.ok || !Array.isArray(result.data?.entries))
  holidayError.value = failure ? failure.error || '节假日加载失败' : ''
  if (!failure) holidayEntries.value = results.flatMap(result => result.data.entries)
}

function prevPeriod() {
  const d = new Date(currentDate.value)
  if (activeView.value === 'year') {
    d.setMonth(0, 1)
    d.setFullYear(d.getFullYear() + -1)
  } else if (activeView.value === 'day') {
    d.setDate(d.getDate() - 1)
  } else if (activeView.value === 'week') {
    d.setDate(d.getDate() - 7)
  } else if (activeView.value === 'forecast' || activeView.value === 'agenda') {
    // agenda 的粒度就是这 14 天窗口本身，按 14 天跳，别跳一整月
    d.setDate(d.getDate() - 14)
  } else {
    d.setDate(1)
    d.setMonth(d.getMonth() - 1)
  }
  currentDate.value = d
  loadData()
}

function nextPeriod() {
  const d = new Date(currentDate.value)
  if (activeView.value === 'year') {
    d.setMonth(0, 1)
    d.setFullYear(d.getFullYear() + 1)
  } else if (activeView.value === 'day') {
    d.setDate(d.getDate() + 1)
  } else if (activeView.value === 'week') {
    d.setDate(d.getDate() + 7)
  } else if (activeView.value === 'forecast' || activeView.value === 'agenda') {
    d.setDate(d.getDate() + 14)
  } else {
    d.setDate(1)
    d.setMonth(d.getMonth() + 1)
  }
  currentDate.value = d
  loadData()
}

function goToday() {
  currentDate.value = new Date()
  loadData()
}

async function toggleTask(task) {
  // 连点勾选会连发两次 update，最终 completed 落回原值（两次都把同一个目标值写进去），
  // 界面看着"点了没反应"。用任务 id 做进行中集合挡掉重复点击。
  if (togglingTaskIds.value.has(task.id)) return
  togglingTaskIds.value.add(task.id)
  try {
    const newDone = !task.completed
    const res = await casyContext.tasks.update({ id: task.id, completed: newDone ? 1 : 0 })
    if (!res.ok) return ElMessage.error(res.error || '操作失败')
    await loadTasks()
  } finally {
    togglingTaskIds.value.delete(task.id)
  }
}

async function onCalendarCreated(date) {
  currentDate.value = dateFromQuery(date)
  await loadData()
}
watch(() => [route.query.date, route.query.view], ([date, view]) => {
  if (date) currentDate.value = dateFromQuery(date)
  if (isCalendarView(view)) activeView.value = view
  void loadData()
})
/**
 * `?layout=gantt` 也必须在导航中生效，不能只在挂载时读一次。
 *
 * 原实现是 `const forecastMode = ref(route.query.layout === 'gantt' ? 'gantt' : 'list')`，
 * 而上面那个 watch 的依赖里没有 layout。TasksView 的"在甘特图中安排"
 * （`openScheduleGantt`）推的正是 `/calendar?view=forecast&layout=gantt`：
 * 人已经在 /calendar 上时点它，`view` 变了、`layout` 没人看 → 永远落在负荷列表。
 */
watch(() => route.query.layout, layout => {
  if (layout === 'gantt' || layout === 'list') forecastMode.value = layout
})
watch(activeView, () => { void loadEvents() })
const holidayByDate = computed(() => {
  const map = new Map()
  for (const entry of holidayEntries.value) map.set(entry.date, [...(map.get(entry.date) || []), entry])
  return map
})
function holidaysOn(date) { return holidayByDate.value.get(typeof date === 'string' ? date : formatDate(date)) || [] }
function openYearDate(date, view) {
  currentDate.value = dateFromQuery(date)
  activeView.value = view
  void loadData()
}
const jumpDate = computed({ get: () => formatDate(currentDate.value), set: value => { currentDate.value = dateFromQuery(value); void loadData() } })
function timedItems(date) {
  const dayEvents = eventsForDay(date).filter(e => e.time)
  return [
    ...dayEvents.map(e => ({ id: e.id, title: e.title, startTime: e.time, endTime: e.endTime, color: e.color, kind: 'event', completed: !!e.taskId && completedTaskIds.value.has(e.taskId) })),
    ...tasksForDay(date).filter(t => t.startTime && !dayEvents.some(e => e.taskId === t.id || (e.type === 'task' && e.id === t.id))).map(t => ({ id: t.id, title: t.taskName, startTime: t.startTime, endTime: null, kind: 'task' })),
  ]
}
const timedDays = computed(() => (activeView.value === 'week' ? weekColumns.value.map(c => c.date) : [currentDate.value]).map(date => ({ date: formatDate(date), items: timedItems(date), rest: planningRestIntervals(date, holidaysOn(date)).map(([start,end]) => ({start,end,label:`休息 ${String(Math.floor(start/60)).padStart(2,'0')}:${String(start%60).padStart(2,'0')}–${String(Math.floor(end/60)).padStart(2,'0')}:${String(end%60).padStart(2,'0')}`})) })))
function openTimedItem(item, date) {
  const source = item.kind === 'task' ? tasks.value.find(t => t.id === item.id) : eventsForDay(date).find(e => e.id === item.id)
  if (source) openEditDetail(source, item.kind)
}
const schedulingTasks = new Set()
async function scheduleTaskBlock(event, date, hour) {
  let task = currentDraggedTask.value
  if (!task && event.dataTransfer) {
    try { task = JSON.parse(event.dataTransfer.getData('application/json')) } catch { return }
  }
  if (task && task.type==='event') { onDragEnd(); return ElMessage.info('日程请直接拖到某一天上移动，或用编辑对话框改时间') }
  if (!task?.id || !tasks.value.some(t => t.id === task.id)) { onDragEnd(); return ElMessage.warning('这条任务已经不在当前列表里，请刷新后重试') }
  if (schedulingTasks.has(task.id)) return
  const duration = Math.max(15, Number(task.estimatedMinutes) || 60)
  if (hour * 60 + duration >= 1440) return ElMessage.warning('时间块跨越午夜，请选择更早的开始时间')
  schedulingTasks.add(task.id)
  try {
    const result = await casyContext.calendar.createEvent({ title: task.taskName, eventDate: date, startTime: timeString(hour * 60), endTime: timeString(hour * 60 + duration), allDay: false, taskId: task.id, caseId: task.caseId || null })
    if (!result.ok) return ElMessage.error(result.error || '排期失败')
    ElMessage.success('已为任务安排时间块')
    await loadEvents()
  } finally { schedulingTasks.delete(task.id); onDragEnd() }
}
</script>

<template>
  <div class="stitch-calendar-workspace ui-col">
    <div v-if="eventError" class="calendar-data-error ui-row ui-text--danger" role="alert">{{ eventError }} <el-button text @click="loadEvents">重试</el-button></div>
    <div v-if="holidayError || taskError || planError" class="calendar-data-error ui-row ui-text--danger" role="alert">{{ holidayError || taskError || planError }} <el-button text @click="loadData">重试</el-button></div>
    <div v-if="caseError" class="calendar-data-error ui-row ui-text--danger" role="alert">案件加载失败，案件筛选与关联信息可能不完整：{{ caseError }} <el-button text @click="loadCases">重试</el-button></div>
    <div v-if="deadlineError" class="calendar-data-error ui-row ui-text--danger" role="alert">截止提醒加载失败，期限数据可能不完整：{{ deadlineError }} <el-button text @click="loadDeadlineWarnings">重试</el-button></div>
    <!-- ═══ 1. 顶部 Header 栏 ═══ -->
    <div class="calendar-top-header ui-row ui-row--between ui-row--wrap">
      <div class="header-titles">
        <div class="month-title-row ui-row">
          <h1 class="month-display-title">
            {{ agendaTitle }}
          </h1>
          <div v-if="!(activeView === 'forecast' && forecastMode === 'gantt')" class="month-nav-btns ui-row">
            <button class="nav-arrow-btn" @click="prevPeriod" :title="t('calendar.previous')" :aria-label="t('calendar.previous')">
              <el-icon :size="16"><ArrowLeft /></el-icon>
            </button>
            <button class="nav-today-pill" @click="goToday">{{ t('calendar.today') }}</button>
            <button class="nav-arrow-btn" @click="nextPeriod" :title="t('calendar.next')" :aria-label="t('calendar.next')">
              <el-icon :size="16"><ArrowRight /></el-icon>
            </button>
          </div>
        </div>
      </div>

      <div class="header-right-actions ui-row">
        <el-button size="small" :type="deadlineLevelCounts.R1 ? 'danger' : 'default'" @click="showDeadlinePanel = true; void loadDeadlinePanel()">
          <el-icon><AlarmClock /></el-icon>
          期限预警<span v-if="deadlineLevelCounts.R1"> · {{ deadlineLevelCounts.R1 }}</span>
        </el-button>
        <el-button size="small" @click="showScheduleOverview = true">日程总览</el-button>
        <el-button size="small" @click="showDeadlineEngine = true">引擎期限转正</el-button>
        <!-- 快速输入条 -->
        <CalendarComposer :date="formatDate(currentDate)" :cases="cases" @created="onCalendarCreated" />

        <!-- 视图切换胶囊 -->
        <div class="view-switch-pill ui-row">
          <button
            v-for="vo in viewOptions"
            :key="vo.key"
            class="switch-btn"
            :class="{ active: activeView === vo.key }"
            :data-view="vo.key"
            @click="activeView = vo.key"
          >
            {{ vo.label }}
          </button>
        </div>
      </div>
    </div>

    <div class="calendar-holiday-legend ui-row ui-row--wrap"><span>实色：法定休 / 班</span><span>虚线：个人自休 / 自班（可与法定安排并存）</span><el-button @click="showPersonalDays = true">添加休息日</el-button></div>
    <PersonalDaysDialog v-model="showPersonalDays" :date="formatDate(currentDate)" @saved="loadHolidays" />
    <ScheduleOverviewPanel v-model="showScheduleOverview" :cases="cases" :date="formatDate(currentDate)" />
    <DeadlineEnginePanel v-model="showDeadlineEngine" @materialized="loadData" />

    <div v-if="activeView === 'forecast'" class="forecast-mode-switch" aria-label="排期展示方式">
      <button type="button" :aria-pressed="forecastMode === 'list'" @click="forecastMode = 'list'">负荷列表</button>
      <button type="button" :aria-pressed="forecastMode === 'gantt'" @click="forecastMode = 'gantt'">横向甘特图</button>
    </div>

    <!-- ═══ 2. 时间线视图 (Global Timeline · 真实数据库流) ═══ -->
    <!-- H6 议程视图：按天罗列，开庭/期限/任务/日程四类同屏 -->
    <div v-else-if="activeView === 'agenda'" class="agenda-layout ui-col">
      <p class="agenda-hint">从今天起 14 天。开庭与法定期限为强时间锁定，任务与日程可拖拽调整。</p>
      <section v-for="day in agendaDays" :key="day.dateStr" class="agenda-day" :class="{ today: day.isToday }">
        <header class="agenda-day-head ui-row ui-row--between">
          <div class="ui-row" style="gap: 8px">
            <strong>{{ day.label }}</strong>
            <span class="agenda-date">{{ day.dateStr }} · {{ day.weekdayCn }}</span>
          </div>
          <span class="agenda-count">{{ day.tasks.length + day.events.length + day.deadlines.length }} 项</span>
        </header>
        <p v-if="!day.tasks.length && !day.events.length && !day.deadlines.length" class="agenda-empty">无安排</p>
        <ul v-else class="agenda-items">
          <li v-for="deadline in day.deadlines" :key="`dl-${deadline.deadlineId}`" class="agenda-item is-deadline">
            <span class="agenda-item-time">{{ deadline.level || '期限' }}</span>
            <span class="agenda-item-title">{{ deadline.deadlineName }}</span>
            <span class="agenda-item-case">{{ deadline.caseName }}</span>
            <span class="agenda-item-meta">{{ Number(deadline.daysLeft) < 0 ? `已逾期 ${-Number(deadline.daysLeft)} 天` : Number(deadline.daysLeft) === 0 ? '今日届满' : `${deadline.daysLeft} 天` }}</span>
          </li>
          <li v-for="event in day.events" :key="`ev-${event.id}`" class="agenda-item" :class="event.type === 'hearing' || event.type === 'court' ? 'is-court' : ''" @dblclick="openEditDetail(event, 'event')">
            <span class="agenda-item-time">{{ event.time || '全天' }}</span>
            <span class="agenda-item-title">{{ event.title }}</span>
            <span v-if="event.location" class="agenda-item-case">{{ event.location }}</span>
          </li>
          <li v-for="task in day.tasks" :key="`tk-${task.id}`" class="agenda-item is-task" @dblclick="openEditDetail(task, 'task')">
            <span class="agenda-item-time">{{ task.dueTime || task.startTime || '待排' }}</span>
            <span class="agenda-item-title" :class="{ struck: task.completed }">{{ task.taskName }}</span>
            <span v-if="task.caseId" class="agenda-item-case">{{ taskCaseName(task) }}</span>
          </li>
        </ul>
      </section>
    </div>

    <div v-if="activeView === 'timeline'" class="timeline-global-layout">
      <aside class="timeline-case-filter-aside">
        <h2 class="filter-headline-title">按案件筛选</h2>
        <div class="case-search-wrapper">
          <el-icon class="case-search-icon" :size="16"><Search /></el-icon>
          <input v-model="caseSearchQuery" placeholder="搜索案件…" class="case-search-input" />
        </div>
        <div class="case-checkbox-list ui-col">
          <label class="case-checkbox-item all-cases ui-row">
            <input type="checkbox" :checked="selectedCaseIds.has('all')" class="case-native-checkbox" @change="selectedCaseIds.clear(); if ($event.target.checked) selectedCaseIds.add('all')" />
            <span class="case-checkbox-name font-bold">全部案件</span>
          </label>
          <label
            v-for="c in filteredCases"
            :key="c.id"
            class="case-checkbox-item ui-row"
          >
            <input type="checkbox" :checked="selectedCaseIds.has(c.id)" class="case-native-checkbox" @change="selectedCaseIds.delete('all'); selectedCaseIds.has(c.id) ? selectedCaseIds.delete(c.id) : selectedCaseIds.add(c.id)" />
            <span class="case-checkbox-name">{{ c.caseName || c.caseNo }}</span>
          </label>
        </div>
      </aside>

      <main class="timeline-main-stream">
        <div class="timeline-stream-top">
          <div>
            <h1 class="stream-main-heading">{{ t('calendar.globalTimeline') }}</h1>
            <p class="stream-sub-caption">看清案件安排，留出推进工作的时间。</p>
          </div>
        </div>
        <div v-if="loading && !timelineStream.length" class="ui-col" role="status" aria-live="polite" aria-label="正在加载日程数据" style="gap:12px">
          <SkeletonCard v-for="row in 3" :key="row" :rows="2" />
        </div>
        <TimelineStream v-else :groups="timelineStream" @open="item => openEditDetail(item.source, item.sourceKind)" />
      </main>
    </div>

    <!-- ═══ 3. 主工作区：月视图 / 周视图 / 日视图 / 预测视图 统一联动 Holding Tank ═══ -->
    <!-- 首次加载骨架屏：数据未就绪前占位，已有数据时保留当前内容 -->
    <!-- **agenda / timeline 必须排除**：它们在上面第 2 段已经有自己的整页布局，
         而这一串 v-if 的 v-else 会把它们也兜进来——于是那两个视图在渲染完自己的
         布局之后，又把整套双栏工作区渲染一遍：左侧 `.calendar-main-stage` 是空的
         （它只认 month/week/day/forecast），右侧 Holding Tank 按 height:100% 全高展开，
         整页变成约两倍视口高、下半一片空白。 -->
    <div v-if="activeView === 'agenda' || activeView === 'timeline'" class="calendar-view-dedicated" aria-hidden="true" />
    <div v-else-if="loading && !allTasks.length && !events.length" class="calendar-first-load ui-col" role="status" aria-live="polite" aria-label="正在加载日程数据">
      <SkeletonCard v-for="row in 4" :key="row" :rows="3" />
    </div>
    <YearHeatmap v-else-if="activeView === 'year'" :year="currentDate.getFullYear()" :tasks="yearTasks" :holidays="holidayEntries" :loading="loading" @month="openYearDate($event, 'month')" @day="openYearDate($event, 'day')" @task="openEditDetail($event, 'task')" />
    <!-- `:error` 只收**会阻碍编辑**的两类（任务列表 + 计划）。原来是六个错误一起收，
         而 TaskGantt 的 canEdit = !loading && !error —— 于是一个"截止提醒加载失败"
         就让整张甘特图变只读，用户拖不动任何任务条。其余四个错误本来就在页面顶部
         的 `.calendar-data-error` 横幅里逐条说明并带重试，这里不再重复阻塞。 -->
    <TaskGantt v-else-if="activeView === 'forecast' && forecastMode === 'gantt'" :date="formatDate(currentDate)" :tasks="allTasks" :plans="taskPlans" :cases="cases" :holidays="holidayEntries" :events="events" :loading="loading || plansLoading" :error="planError || taskError" @saved="onPlanSaved" @refresh="loadData" @navigate="navigateGantt" @open="openEditDetail($event, 'task')" @event="openEditDetail($event, 'event')" />
    <div v-else class="calendar-unified-workspace-grid ui-grid">
      <!-- ── A. 左侧主视图区域 ── -->
      <div class="calendar-main-stage">
        <!-- 视图切换走 vfade。**不给这串 v-if 加包装 div**：Transition 本身不渲染
             DOM，加了包装层就会多出一级 flex/grid 上下文，3500 行的布局经不起这个。
             `mode="out-in"` 让旧的先淡出再进新的，避免两个月视图叠在一起。 -->
        <Transition name="vfade" mode="out-in">
        <!-- 1. 月视图 (Month View) -->
        <div key="month" v-if="activeView === 'month'" class="month-full-card">
          <!-- 上方一排月度洞察小卡片 -->
          <div class="month-top-stats-strip ui-grid">
            <div class="m-stat-pill ui-row ui-row--between">
              <span class="m-stat-lbl">{{ t('calendar.deadlines') }}</span>
              <strong class="m-stat-val text-risk">{{ monthInsights.deadlines }}</strong>
            </div>
            <div class="m-stat-pill ui-row ui-row--between">
              <span class="m-stat-lbl">{{ t('calendar.workload') }}</span>
              <strong class="m-stat-val text-primary">{{ monthInsights.workload }}</strong>
            </div>
            <div class="m-stat-pill ui-row ui-row--between">
              <span class="m-stat-lbl">{{ t('calendar.workdays') }}</span>
              <strong class="m-stat-val">{{ monthInsights.workdays }}</strong>
            </div>
            <div class="m-stat-pill ui-row ui-row--between">
              <span class="m-stat-lbl">{{ t('calendar.holidays') }}</span>
              <strong class="m-stat-val text-warning">{{ monthInsights.holidays }}</strong>
            </div>
          </div>

          <!-- 星期头 -->
          <div class="month-days-of-week-row ui-grid">
            <div v-for="d in (locale === 'en-US' ? weekDaysEn : weekDaysCn.map(day => '周' + day))" :key="d" class="dow-cell">{{ d }}</div>
          </div>

          <!-- 紧凑日历矩阵 -->
          <div class="month-dates-matrix-grid ui-grid">
            <div
              v-for="(cell, cIdx) in monthGridDays"
              :key="cIdx"
              class="month-matrix-day-cell"
              :class="{
                'is-outside': !cell.isCurrentMonth,
                'is-risk-day': cell.hasHard && cell.isCurrentMonth,
                'is-drag-target': dragOverKey === formatDate(cell.date),
              }"
              role="button"
              :tabindex="cell.isCurrentMonth ? 0 : -1"
              :aria-label="`${formatDate(cell.date)}，${cell.tasks.length + cell.events.length} 项安排`"
              @dragover="onDragOver"
              @dragenter="dragOverKey = formatDate(cell.date)"
              @dragleave="leaveDropTarget($event, () => { dragOverKey = null })"
              @drop="onDropOnDay($event, cell.date)"
              @click="openDayModal(cell)"
              @keydown.enter.prevent="openDayModal(cell)"
              @keydown.space.prevent="openDayModal(cell)"
            >
              <div class="cell-header-flex">
                <div class="cell-dots-indicator-group ui-row">
                  <span v-if="cell.hasHard" class="dot-indicator dot-risk" title="Hard Deadline" />
                  <span v-if="cell.hasWaiting" class="dot-indicator dot-warning" title="Waiting on Client" />
                  <span v-if="cell.hasPlan" class="dot-indicator dot-primary" title="Flexible Task" />
                </div>
                <HolidayBadges :entries="holidaysOn(cell.date)" compact />
                <span class="cell-number-badge" :class="{ 'today-pill': isToday(cell.date) }">
                  {{ cell.date.getDate() }}
                </span>
              </div>

              <!-- 当日事项流 -->
              <div class="cell-items-preview ui-col">
                <div v-for="event in cell.shownEvents.filter(e=>e.type==='event')" :key="'event-'+event.id" class="cell-task-capsule" draggable="true" @dragstart.stop="onDragStart($event,event)" @dragend="onDragEnd" @click.stop="openEditDetail(event,'event')"><span class="capsule-title ui-truncate">{{ event.startTime || '全天' }} · {{ event.title }}</span></div>
                <!-- 跨天条带 -->
                <div
                  v-for="mt in cell.multiDayTasks"
                  :key="'mt-' + mt.id"
                  class="cell-multiday-ribbon"
                  :class="{
                    'is-start': formatDate(cell.date) === scheduleStart(mt),
                    'is-end': formatDate(cell.date) === scheduleEnd(mt),
                    'is-middle': formatDate(cell.date) > scheduleStart(mt) && formatDate(cell.date) < scheduleEnd(mt),
                  }"
                  draggable="true"
                  @dragstart.stop="onDragStart($event, mt, 'schedule', cell.date)"
                  @dragend="onDragEnd"
                  @click.stop="openDayModal(cell)"
                  @dblclick.stop="openEditDetail(mt, 'task')"
                  :title="`${mt.taskName} (${scheduleStart(mt)} ~ ${scheduleEnd(mt)}) · 双击编辑`"
                >
                  <span v-if="formatDate(cell.date) === scheduleStart(mt)" class="ribbon-text ui-truncate">
                    ▶ {{ mt.taskName }}
                  </span>
                  <span v-else-if="formatDate(cell.date) === scheduleEnd(mt)" class="ribbon-text ui-truncate">
                    🏁 结束
                  </span>
                  <span v-else class="ribbon-cont-line" />

                  <!-- 右边缘拉伸把手 -->
                  <div
                    class="ribbon-extend-handle"
                    title="按住向后拖动到其他日期可延长跨天"
                    draggable="true"
                    @dragstart.stop="onDragStart($event, mt, 'extend', cell.date)"
                    @dragend="onDragEnd"
                  />
                </div>

                <!-- 单日任务胶囊 -->
                <div
                  v-for="t in cell.singleDayTasks"
                  :key="t.id"
                  class="cell-task-capsule"
                  draggable="true"
                  @dragstart.stop="onDragStart($event, t, 'schedule', cell.date)"
                  @dragend="onDragEnd"
                  @click.stop="openDayModal(cell)"
                  @dblclick.stop="openEditDetail(t, 'task')"
                  title="单击查看当日，双击编辑任务"
                >
                  <span class="capsule-dot" />
                  <span class="capsule-title ui-truncate">{{ t.taskName }}</span>

                  <!-- 右边缘拉伸把手 -->
                  <div
                    class="capsule-extend-handle"
                    title="按住向后拖到其他日期可延长跨天"
                    draggable="true"
                    @dragstart.stop="onDragStart($event, t, 'extend', cell.date)"
                    @dragend="onDragEnd"
                  />
                </div>
                <!-- 收口提示：被截掉的任务/事件个数。点它进当日详情。
                     没有这个 chip 时，用户以为这天真的只有两件事。 -->
                <button
                  v-if="cell.hiddenTaskCount || cell.hiddenEventCount"
                  type="button"
                  class="cell-more-chip"
                  @click.stop="openDayModal(cell)"
                >
                  +{{ cell.hiddenTaskCount + cell.hiddenEventCount }}
                </button>
              </div>
            </div>
          </div>
        </div>

        <!-- 2. 周视图 (Week View) -->
        <div key="week" v-else-if="activeView === 'week'" class="week-full-card">
          <div class="week-cols-header-row">
            <div class="week-gutter-head" />
            <div
              v-for="col in weekColumns"
              :key="col.dateStr"
              class="week-col-header-cell ui-col"
              :class="{ 'is-today-col': col.isToday }"
            >
              <span class="week-col-name">周{{ col.weekDayCn }}</span>
              <span class="week-col-date-pill" :class="{ active: col.isToday }">{{ col.dayNum }}</span>
              <HolidayBadges :entries="holidaysOn(col.date)" compact />
            </div>
          </div>

          <div class="week-allday-ribbon-bar">
            <div class="allday-label-col">全天/跨天</div>
            <div class="allday-grid-cols">
              <div
                v-for="col in weekColumns"
                :key="'ad-' + col.dateStr"
                class="allday-col-drop-slot ui-col"
                @dragover="onDragOver"
                @drop="onDropOnDay($event, col.date)"
              >
                <button v-for="ev in eventsForDay(col.date).filter(e => !e.time)" :key="ev.type + ev.id" type="button" :title="`${ev.title} · ${ev.caseName || ''}`" class="calendar-event-item" @click="openEditDetail(ev, 'event')">
                  <strong>{{ ev.title }}</strong><span>{{ ev.caseName }}</span>
                </button>
                <div
                  v-for="mt in col.multiDayTasks"
                  :key="'w-mt-' + mt.id"
                  class="allday-multiday-pill ui-truncate"
                  @dblclick="openEditDetail(mt, 'task')"
                >
                  {{ mt.taskName }}
                </div>
              </div>
            </div>
          </div>

          <TimeGrid :days="timedDays" @open="openTimedItem" @drop-task="scheduleTaskBlock" />
        </div>

        <!-- 3. 日视图 (Day View) -->
        <div key="day" v-else-if="activeView === 'day'" class="day-full-card">
          <div class="day-schedule-header ui-row ui-row--top ui-row--between">
            <div>
              <h2 class="day-schedule-heading">{{ formatDate(currentDate) }}</h2><HolidayBadges :entries="holidaysOn(currentDate)" />
              <span class="day-schedule-sub">
                {{ isToday(currentDate) ? '今日时间表' : '单日日程' }} · {{ tasksForDay(currentDate).length + eventsForDay(currentDate).length }} 项安排
              </span>
            </div>
            <span class="day-view-mode-tag">时间安排</span>
          </div>

          <div v-if="multiDayTasksForDay(currentDate).length" class="day-multiday-active-banner ui-col">
            <div class="dma-title-row ui-row">
              <el-icon :size="15"><Timer /></el-icon>
              <strong>跨天进行中任务</strong>
            </div>
            <div class="dma-cards-list ui-col ui-col--tight">
              <div
                v-for="mt in multiDayTasksForDay(currentDate)"
                :key="'dma-' + mt.id"
                class="dma-item-card"
                @dblclick="openEditDetail(mt, 'task')"
              >
                <span class="dma-badge">共 {{ getDaySpan(scheduleStart(mt), scheduleEnd(mt)) }} 天</span>
                <strong class="dma-name">{{ mt.taskName }}</strong>
                <span class="dma-span">({{ scheduleStart(mt) }} ~ {{ scheduleEnd(mt) }})</span>
                <button class="dma-check-btn" :class="{ checked: mt.completed }" @click.stop="toggleTask(mt)">
                  <el-icon v-if="mt.completed" :size="12"><Check /></el-icon>
                </button>
              </div>
            </div>
          </div>

          <div v-if="eventsForDay(currentDate).some(e => !e.time) || tasksForDay(currentDate).some(t => !t.startTime)" class="day-unscheduled">
            <h3>全天 / 未指定时间</h3>
            <button v-for="ev in eventsForDay(currentDate).filter(e => !e.time)" :key="ev.type + ev.id" type="button" :title="`${ev.title} · ${ev.caseName || ''}`" class="calendar-event-item" @click="openEditDetail(ev, 'event')">
              <strong>{{ ev.title }}</strong><span>{{ ev.caseName }}</span>
            </button>
            <button v-for="task in tasksForDay(currentDate).filter(t => !t.startTime && !eventsForDay(currentDate).some(e => e.type === 'task' && e.id === t.id))" :key="task.id" type="button" class="calendar-event-item" @click="openEditDetail(task, 'task')">
              <strong>{{ task.taskName }}</strong><span>{{ task.caseName }}</span>
            </button>
          </div>
          <!-- 日视图空态：原来这一天什么都没有时，页面只剩一个标题和一片空白时间轴，
               用户分不清"这天真的空"和"数据没加载出来"。 -->
          <p v-if="!loading && !tasksForDay(currentDate).length && !eventsForDay(currentDate).length" class="day-empty-hint" role="status">
            这天还没有安排。把 Holding Tank 里的任务拖到某一天，或用顶部的快捷输入条建一条日程。
          </p>
          <TimeGrid :days="timedDays" @open="openTimedItem" @drop-task="scheduleTaskBlock" />
        </div>

        <!-- 4. 预测视图 (Forecast: 完整 14 天诉讼与负荷预测工作台) -->
        <div key="forecast" v-else-if="activeView === 'forecast'" class="forecast-full-card ui-col">
          <!-- 顶部 14 天宏观指标面板 -->
          <div class="forecast-overview-header ui-row ui-row--between ui-row--wrap">
            <div>
              <h2 class="forecast-heading">未来 14 天诉讼与负荷全景预测</h2>
              <p class="forecast-sub">
                覆盖 {{ formatDate(currentDate) }} 起 14 天全量庭审日程、上诉/举证期限、预估工时与深度起草窗口。
              </p>
            </div>

            <!-- 3 宫格统计 -->
            <div class="forecast-stats-strip ui-row">
              <div class="f-stat-card ui-col">
                <span class="f-stat-label">诉讼/开庭日</span>
                <strong class="f-stat-number text-risk">{{ forecastOverviewStats.riskDays }} 天</strong>
              </div>
              <div class="f-stat-card ui-col">
                <span class="f-stat-label">预估总工时</span>
                <strong class="f-stat-number text-primary">{{ forecastOverviewStats.workloadHours }}h</strong>
              </div>
              <div class="f-stat-card ui-col">
                <span class="f-stat-label">黄金专注窗口</span>
                <strong class="f-stat-number text-success">{{ forecastOverviewStats.freeDays }} 天</strong>
              </div>
            </div>
          </div>

          <!-- 快速筛选 Tab -->
          <div class="forecast-filter-bar ui-row ui-row--between">
            <div class="f-filter-tabs ui-row">
              <button class="f-filter-tab" :class="{ active: forecastFilter === 'all' }" @click="forecastFilter = 'all'">全部 14 天</button>
              <button class="f-filter-tab" :class="{ active: forecastFilter === 'risk_only' }" @click="forecastFilter = 'risk_only'">仅看开庭与期限日</button>
              <button class="f-filter-tab" :class="{ active: forecastFilter === 'free_only' }" @click="forecastFilter = 'free_only'">仅看专注空闲窗口</button>
            </div>
            <span class="f-total-hint">已展示 {{ forecast14Days.length }} 天预测</span>
          </div>

          <!-- 完整 14 天预测数据流 (支持拖拽落位改期) -->
          <div class="forecast-days-stream">
            <div
              v-for="day in forecast14Days"
              :key="day.dateStr"
              class="forecast-day-row"
              :class="{
                'is-risk-day': day.riskLevel === 'risk',
                'is-busy-day': day.riskLevel === 'busy',
                'is-today': day.isToday,
                'is-drag-target': dragOverKey === day.dateStr,
              }"
              @dragover="onDragOver"
              @dragenter="dragOverKey = day.dateStr"
              @dragleave="leaveDropTarget($event, () => { dragOverKey = null })"
              @drop="onDropOnDay($event, day.date)"
            >
              <!-- 日期与定位 -->
              <div class="f-date-col ui-col">
                <span class="f-day-badge" :class="day.riskLevel">{{ day.dayLabel }}</span>
                <strong class="f-day-date">{{ day.monthDayStr }}</strong>
                <small class="f-day-weekday">周{{ day.weekdayCn }}</small><HolidayBadges :entries="holidaysOn(day.dateStr)" />
              </div>

              <!-- 中间：当日事项概览与预警标签 -->
              <div class="f-events-col ui-col">
                <div class="f-risk-tag-row ui-row">
                  <DeadlineChip
                    v-for="dl in day.deadlines"
                    :key="dl.name + dl.caseName"
                    :level="dl.level"
                    :review="dl.review"
                    :days-left="dl.daysLeft"
                    :text="dl.name"
                  />
                  <DeadlineChip
                    v-if="!day.deadlines.length && (day.riskLevel === 'risk' || day.riskLevel === 'busy')"
                    :level="day.riskLevel === 'risk' ? 'R1' : 'R2'"
                    :text="day.riskLevel === 'risk' ? '风险日' : '高密度'"
                  />
                  <span class="f-risk-pill" :class="day.riskLevel">{{ day.riskTag }}</span>
                  <span v-if="day.totalHours > 0" class="f-hours-pill">工时: {{ day.totalHours }}h</span>
                </div>

                <!-- 事项列表 -->
                <div class="f-items-stack">
                  <!-- 开庭事件 -->
                  <div
                    v-for="ev in day.events"
                    :key="ev.id"
                    class="f-event-chip court"
                    @dblclick="openEditDetail(ev, 'event')"
                  >
                    <el-icon :size="12"><Location /></el-icon>
                    <strong>{{ ev.time || '全天' }}</strong>
                    <span>{{ ev.title }}</span>
                  </div>

                  <!-- 跨天任务 -->
                  <div
                    v-for="mt in day.multiDayTasks"
                    :key="'fmt-' + mt.id"
                    class="f-event-chip multiday"
                    @dblclick="openEditDetail(mt, 'task')"
                  >
                    <el-icon :size="12"><Timer /></el-icon>
                    <span>{{ mt.taskName }}</span>
                    <small>({{ scheduleStart(mt).slice(5) }}~{{ scheduleEnd(mt).slice(5) }})</small>
                  </div>

                  <!-- 单日待办 -->
                  <div
                    v-for="t in day.tasks.filter(t => !isMultiDayTask(t))"
                    :key="'ft-' + t.id"
                    class="f-event-chip task"
                    @dblclick="openEditDetail(t, 'task')"
                  >
                    <span class="f-task-dot" />
                    <span :class="{ struck: t.completed }">{{ t.taskName }}</span>
                  </div>

                  <!-- 无排期 -->
                  <div v-if="!day.events.length && !day.tasks.length && !day.multiDayTasks.length" class="f-empty-slot">
                    <EmptyState type="custom" compact hide-action :title="holidaysOn(day.dateStr).some(entry => entry.kind === 'holiday') ? '当日有休息安排，请结合个人计划排期' : '暂无已排期事项 · 支持将右侧任务拖入落位'" />
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>
        </Transition>
      </div>

      <!-- ── B. 右侧统一 Holding Tank 真实任务池 ── -->
      <aside
        class="calendar-unified-holding-tank ui-col"
        :class="{ 'is-drag-target': isOverTank }"
        @dragover="onDragOver"
        @dragenter="isOverTank = true"
        @dragleave="leaveDropTarget($event, () => { isOverTank = false })"
        @drop="onDropToHoldingTank($event)"
      >
        <div class="agenda-mini">
          <label>跳转日期 <input v-model="jumpDate" type="date" /></label>
          <HolidayBadges :entries="holidaysOn(currentDate)" /><div class="agenda-mini-title ui-row ui-row--between"><strong>{{ formatDate(currentDate) }}</strong><button type="button" @click="activeView = 'day'">展开当日 ↗</button></div>
          <p v-if="!eventsForDay(currentDate).length"><EmptyState type="custom" compact hide-action title="当天暂无日程" /></p>
          <button v-for="event in eventsForDay(currentDate)" :key="event.type + event.id" class="agenda-mini-item" type="button" @click="openEditDetail(event, 'event')"><time>{{ event.time || '全天' }}</time><span class="ui-truncate">{{ event.title }}</span></button>
        </div>
        <div class="tank-header-card">
          <div class="tank-title-row ui-row ui-row--top ui-row--between">
            <div>
              <h3 class="tank-title">{{ t('calendar.taskPool') }}</h3>
              <p class="tank-sub-desc">
                {{ isOverTank ? '松开鼠标移回未排期池' : '拖入时段，为任务留出专注时间' }}
              </p>
            </div>
            <span class="tank-badge">{{ tankTasks.length }} 项</span>
          </div>

          <div class="tank-filter-pills ui-row">
            <button class="tank-tab-btn" :class="{ active: tankFilter === 'unscheduled' }" @click="tankFilter = 'unscheduled'">未安排</button>
            <button class="tank-tab-btn" :class="{ active: tankFilter === 'week' }" @click="tankFilter = 'week'">本周</button>
            <button class="tank-tab-btn" :class="{ active: tankFilter === 'multiday' }" @click="tankFilter = 'multiday'">跨天</button>
            <button class="tank-tab-btn" :class="{ active: tankFilter === 'today' }" @click="tankFilter = 'today'">今日</button>
          </div>

          <div class="tank-search-box">
            <el-icon class="tank-search-icon" :size="14"><Search /></el-icon>
            <input v-model="tankSearch" placeholder="搜索待办任务..." class="tank-search-real" />
          </div>
        </div>

        <div class="holding-tasks-scroll-list ui-col">
          <div
            v-for="task in tankTasks"
            :key="task.id"
            class="tank-task-card"
            draggable="true"
            @dragstart="onDragStart($event, task, 'schedule')"
            @dragend="onDragEnd"
            @dblclick="openEditDetail(task, 'task')"
          >
            <div class="tank-task-main ui-col">
              <div class="tank-task-header ui-row">
                <el-icon class="tank-drag-handle" :size="16"><Rank /></el-icon>
                <strong class="tank-task-name ui-truncate" :class="{ struck: task.completed }">{{ task.taskName }}</strong>
              </div>
              <div class="tank-task-meta ui-row">
                <span v-if="task.caseName" class="meta-case-tag">{{ task.caseName }}</span>
                <span v-if="isMultiDayTask(task)" class="meta-multiday-badge">
                  跨 {{ getDaySpan(scheduleStart(task), scheduleEnd(task)) }} 天 ({{ scheduleStart(task).slice(5) }} ~ {{ scheduleEnd(task).slice(5) }})
                </span>
                <span v-else-if="task.dueDate" class="meta-due-date">截止: {{ task.dueDate }}</span>
              </div>
            </div>

            <div class="tank-task-right ui-row">
              <span class="tank-est-pill">{{ task.estimatedMinutes || 60 }}m</span>
              <button
                class="tank-check-box"
                :class="{ checked: task.completed }"
                @click.stop="toggleTask(task)"
                title="标记完成"
              >
                <el-icon v-if="task.completed" :size="12"><Check /></el-icon>
              </button>
            </div>
          </div>

          <div v-if="!tankTasks.length" class="tank-empty-box">
            <EmptyState v-if="tankFilter !== 'unscheduled' || tankSearch.trim()" type="search" compact action-text="清除筛选" @action="tankFilter = 'unscheduled'; tankSearch = ''" />
            <EmptyState v-else type="custom" compact hide-action title="暂无此类待办事项" />
          </div>
        </div>
      </aside>
    </div>

    <!-- ═══ 4. 单日日程明细弹窗 ═══ -->
    <el-dialog
      v-model="showDayModal"
      :title="activeDaySummary ? `${formatDate(activeDaySummary.date)} 日程明细` : '日程明细'"
      width="540px"
      destroy-on-close
    >
      <div v-if="activeDaySummary" class="day-modal-content ui-col">
        <!-- 1. 跨天进行中任务 -->
        <div v-if="multiDayTasksForDay(activeDaySummary.date).length" class="modal-sec-box">
          <div class="sec-title-flex ui-row ui-row--between">
            <span class="sec-label-caps">跨天进行中专项 (Multi-day Sprints)</span>
            <small class="sec-hint-txt">支持拖拽 / 双击编辑</small>
          </div>
          <div class="modal-tasks-list ui-col">
            <div
              v-for="mt in multiDayTasksForDay(activeDaySummary.date)"
              :key="'m-mt-' + mt.id"
              class="modal-multiday-item"
              draggable="true"
              @dragstart="onDragStartFromModal($event, mt, activeDaySummary.date)"
              @dragend="onDragEnd"
              @dblclick="openEditDetail(mt, 'task')"
              title="按住拖拽可直接改期，双击编辑详情"
            >
              <div class="m-left ui-row">
                <el-icon class="m-drag-icon"><Rank /></el-icon>
                <span class="m-badge">共 {{ getDaySpan(scheduleStart(mt), scheduleEnd(mt)) }} 天</span>
                <strong>{{ mt.taskName }}</strong>
                <small>({{ scheduleStart(mt) }} ~ {{ scheduleEnd(mt) }})</small>
              </div>
              <button class="m-check-btn" :class="{ checked: mt.completed }" @click.stop="toggleTask(mt)">
                <el-icon v-if="mt.completed" :size="12"><Check /></el-icon>
              </button>
            </div>
          </div>
        </div>

        <!-- 2. 客观排期与开庭事项 -->
        <div v-if="distinctEventsForModal(activeDaySummary.date).length" class="modal-sec-box">
          <div class="sec-title-flex ui-row ui-row--between">
            <span class="sec-label-caps">法庭开庭与客观排期 (Court & Fixed Events)</span>
            <small class="sec-hint-txt">双击编辑</small>
          </div>
          <div class="modal-tasks-list ui-col">
            <div
              v-for="ev in distinctEventsForModal(activeDaySummary.date)"
              :key="ev.id"
              class="modal-event-item"
              :class="ev.type === 'court' || ev.type === 'hearing' ? 'is-court' : 'is-normal'"
              @dblclick="openEditDetail(ev, 'event')"
              title="双击编辑排期详情"
            >
              <div class="m-ev-left ui-row">
                <span class="m-ev-time">{{ ev.time || '全天' }}</span>
                <strong>{{ ev.title }}</strong>
                <span v-if="ev.location" class="m-ev-loc">· {{ ev.location }}</span>
              </div>
            </div>
          </div>
        </div>

        <!-- 3. 当日待办清单 -->
        <div class="modal-sec-box">
          <div class="sec-title-flex ui-row ui-row--between">
            <span class="sec-label-caps">当日待办清单 (Action Items · 可打勾完成)</span>
            <small class="sec-hint-txt">支持拖出改期 / 双击编辑</small>
          </div>
          <div class="modal-tasks-list ui-col">
            <div
              v-for="t in tasksForDay(activeDaySummary.date).filter(t => !isMultiDayTask(t))"
              :key="'m-t-' + t.id"
              class="modal-task-item"
              draggable="true"
              @dragstart="onDragStartFromModal($event, t, activeDaySummary.date)"
              @dragend="onDragEnd"
              @dblclick="openEditDetail(t, 'task')"
              title="按住拖拽可直接改期到其他天，双击编辑详情"
            >
              <div class="m-t-left ui-row">
                <el-icon class="m-drag-icon"><Rank /></el-icon>
                <span v-if="t.startTime" class="m-t-time">{{ t.startTime }}</span>
                <strong :class="{ struck: t.completed }">{{ t.taskName }}</strong>
                <span v-if="t.caseName" class="m-t-case">{{ t.caseName }}</span>
              </div>
              <button class="m-check-btn" :class="{ checked: t.completed }" @click.stop="toggleTask(t)" title="完成任务">
                <el-icon v-if="t.completed" :size="12"><Check /></el-icon>
              </button>
            </div>
            <div v-if="!tasksForDay(activeDaySummary.date).filter(t => !isMultiDayTask(t)).length" class="modal-empty-hint"><EmptyState type="custom" compact hide-action title="暂无当日待办事项" /></div>
          </div>
        </div>
      </div>

      <template #footer>
        <div class="dialog-footer">
          <button class="btn-primary-action" @click="showDayModal = false">确定</button>
        </div>
      </template>
    </el-dialog>

    <!-- ═══ 5. 事项/任务详情编辑弹窗 (真实增删改) ═══ -->
    <!-- 用全局 vfade 预设，不要再本地复制一份 .fade-*（原来那两行和 theme.css:700
         的 vfade 是同一套东西，改一处忘一处） -->
    <transition name="vfade">
      <div v-if="undoState" class="undo-bar" role="status">
        <span>{{ undoState.message }}</span>
        <el-button text type="primary" size="small" @click="runUndo">撤销</el-button>
      </div>
    </transition>

    <el-drawer v-model="showDeadlinePanel" title="期限预警" size="420px" :with-header="true">
      <div class="deadline-panel ui-col">
        <div v-if="deadlinePanelError" class="panel-error">
          <el-alert :title="deadlinePanelError" type="error" :closable="false" />
          <el-button size="small" @click="loadDeadlinePanel">重试</el-button>
        </div>
        <div v-else-if="deadlinePanelLoading" class="panel-loading">加载中…</div>
        <template v-else>
          <div class="level-filter ui-row ui-row--wrap">
            <button v-for="level in LEVEL_ORDER" :key="level" type="button" class="level-chip" :class="{ active: deadlineLevelFilter === level, [`is-${level.toLowerCase()}`]: true }" @click="deadlineLevelFilter = deadlineLevelFilter === level ? '' : level">
              {{ LEVEL_LABELS[level] }}<span>{{ deadlineLevelCounts[level] || 0 }}</span>
            </button>
          </div>
          <p v-if="!deadlinePanelItems.length" class="panel-empty">当前没有进行中的期限预警。</p>
          <section v-for="group in deadlineGroups" :key="group.level" class="deadline-group">
            <header class="group-head"><span class="group-level" :class="`is-${group.level.toLowerCase()}`">{{ group.level }} · {{ group.label }}</span><span>{{ group.items.length }} 项</span></header>
            <button v-for="item in group.items" :key="item.deadlineId" type="button" class="deadline-row" @click="openDeadlineCase(item)">
              <span class="deadline-name">{{ item.deadlineName }}</span>
              <span class="deadline-case">{{ item.caseName }}</span>
              <span class="deadline-meta">
                <span class="deadline-due">{{ String(item.dueDate).slice(0, 10) }}</span>
                <span class="deadline-days" :class="Number(item.daysLeft) < 0 ? 'overdue' : Number(item.daysLeft) <= 3 ? 'urgent' : ''">
                  {{ Number(item.daysLeft) < 0 ? `已逾期 ${-Number(item.daysLeft)} 天` : Number(item.daysLeft) === 0 ? '今日届满' : `${item.daysLeft} 天` }}
                </span>
              </span>
              <span v-if="item.message" class="deadline-message">{{ item.message }}</span>
            </button>
          </section>
        </template>
      </div>
    </el-drawer>

    <el-dialog
      v-model="showEditDialog"
      :title="editingItem.type === 'task' ? '编辑任务详情' : '编辑日程排期'"
      width="500px"
      destroy-on-close
    >
      <el-button v-if="editingItem.type === 'event' && editingItem.taskId" text @click="router.push({ path: '/tasks', query: { edit: editingItem.taskId } })">打开关联任务 ↗</el-button>
      <p v-if="editingItem.type === 'task' && hasIndependentPlan(tasks.find(t => t.id === editingItem.id) || {})" class="calendar-plan-note">此任务的独立计划在甘特图中调整；下方编辑任务属性和截止日期。<el-button text @click="showEditDialog = false; activeView = 'forecast'; forecastMode = 'gantt'">打开甘特图</el-button></p>
      <div class="edit-modal-body ui-col">
        <div class="edit-form-item ui-col">
          <label>标题 / 名称</label>
          <input v-model="editingItem.title" class="edit-input" placeholder="输入名称..." />
        </div>

        <div class="edit-form-row ui-row">
          <div class="edit-form-item ui-col">
            <label>开始日期</label>
            <input v-model="editingItem.startDate" type="date" class="edit-input" :disabled="editingItem.type === 'task' && hasIndependentPlan(tasks.find(t => t.id === editingItem.id) || {})" />
          </div>
          <div class="edit-form-item ui-col">
            <label>截止日期</label>
            <input v-model="editingItem.dueDate" type="date" class="edit-input" />
          </div>
        </div>

        <div class="edit-form-row ui-row">
          <div class="edit-form-item ui-col">
            <label>开始时间</label>
            <input v-model="editingItem.startTime" type="time" class="edit-input" />
          </div>
          <div v-if="editingItem.type === 'task'" class="edit-form-item">
            <label>预计工时 (分钟)</label>
            <input v-model.number="editingItem.estimatedMinutes" type="number" min="0" step="15" class="edit-input" />
          </div>
          <div v-else class="edit-form-item">
            <label>结束时间</label>
            <input v-model="editingItem.endTime" type="time" class="edit-input" />
          </div>
        </div>

        <div v-if="editingItem.type === 'event'" class="edit-form-row ui-row">
          <div class="edit-form-item ui-row" style="align-items: center; gap: 8px">
            <input :id="'all-day-' + (editingItem.id || 'new')" v-model="editingItem.allDay" type="checkbox" />
            <label :for="'all-day-' + (editingItem.id || 'new')">全天</label>
          </div>
          <div class="edit-form-item ui-row" style="align-items: center; gap: 8px">
            <label>颜色</label>
            <input v-model="editingItem.color" type="color" class="edit-color" />
          </div>
          <div class="edit-form-item ui-row" style="align-items: center; gap: 6px">
            <label>时长</label>
            <button v-for="minutes in [30, 60, 120]" :key="minutes" type="button" class="btn-chip" @click="applyDuration(minutes)">{{ minutes >= 60 ? minutes / 60 + '小时' : minutes + '分钟' }}</button>
          </div>
        </div>

        <div class="edit-form-item ui-col">
          <label>关联案件</label>
          <select v-model="editingItem.caseId" class="edit-select">
            <option value="">（无关联案件）</option>
            <option v-for="c in cases" :key="c.id" :value="c.id">
              {{ c.caseName || c.caseNo }}
            </option>
          </select>
        </div>

        <div class="edit-form-item ui-col">
          <label>备注 / 说明</label>
          <textarea v-model="editingItem.description" rows="3" class="edit-textarea" placeholder="填写事项补充说明或庭室地点..." />
        </div>
        <!--
          真实附件。规格 §5.3："只保存 inboxSourceId 或文字不算完成"——用户要在
          日程详情里点开那张图，所以这里渲染 entity_asset_links 上的资产，
          而不是塞一行"见收件箱 1234"的文字。
        -->
        <EntityAssetLinks
          v-if="editingItem.id"
          :entity-type="editingItem.type === 'task' ? 'task' : 'event'"
          :entity-id="editingItem.id"
        />
      </div>

      <template #footer>
        <div class="edit-dialog-footer ui-row ui-row--between">
          <button v-if="editingItem.id" class="btn-delete" :disabled="editingBusy" @click="deleteEditingItem">
            <el-icon :size="14"><Delete /></el-icon>
            <span>{{ editingBusy ? '处理中…' : '删除' }}</span>
          </button>
          <div class="right-btns ui-row">
            <button class="btn-cancel" :disabled="editingBusy" @click="showEditDialog = false">取消</button>
            <button class="btn-primary-action" :disabled="editingBusy" @click="saveEditingItem">{{ editingBusy ? '保存中…' : '保存修改' }}</button>
          </div>
        </div>
      </template>
    </el-dialog>
  </div>
</template>

<style scoped>
.forecast-mode-switch { display:flex; gap:4px; align-self:flex-start; padding:3px; border:1px solid var(--c-border); border-radius:8px; background:var(--c-bg-subtle); }
.forecast-mode-switch button { padding:7px 12px; font:inherit; font-size:12px; color:var(--c-text); background:transparent; border:0; border-radius:5px; cursor:pointer; }
.forecast-mode-switch button[aria-pressed=true] { background:var(--c-primary); color:var(--c-primary-contrast); }
.calendar-holiday-legend { gap: 14px; color: var(--c-text-secondary); font-size: 12px; }
.forecast-filter-bar { gap: 0; }
.sec-title-flex { gap: 0; }

.calendar-data-error { padding: 12px; color: var(--c-danger); }
.calendar-event-item { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 12px; width: 100%; min-width: 0; padding: 10px 12px; border: 0; border-left: 3px solid var(--c-danger); border-radius: 4px; background: var(--c-bg-hover); color: var(--c-text); text-align: left; font: inherit; cursor: pointer; margin-block: 4px; }
.calendar-event-item strong, .calendar-event-item span { overflow-wrap: anywhere; min-width: 0; }
.calendar-event-item span { font-size: 12px; color: var(--c-text-secondary); }
.calendar-event-item:hover { background: var(--c-bg-page); }
.day-unscheduled { padding: 16px; border-bottom: 1px solid var(--c-border); }
.day-unscheduled h3 { font-size: 13px; margin: 0 0 8px; }
/* ═══════════════════════════════════════════════════════════
   Stitch Unified Calendar Layout (v4.0_9 & v4.1_3)
   ═══════════════════════════════════════════════════════════ */
.stitch-calendar-workspace {
  container-type: inline-size;
  max-width: 1440px;
  margin: 0 auto;
  padding: 16px 24px 32px;
  gap: 16px;
  color: var(--c-text);
  font-family: var(--font-family);
  min-height: calc(100vh - 80px);
}

/* ── 顶部 Header ─────────────────────────────────────────── */
.calendar-top-header { gap: 20px; }

.month-title-row { gap: 16px; }

.month-display-title {
  font-size: 22px;
  font-weight: 700;
  color: var(--c-text-heading);
  letter-spacing: -0.3px;
  margin: 0;
}

.month-nav-btns {
  gap: 2px;
  background: var(--c-bg-subtle);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  padding: 2px 4px;
}

/* 导航三兄弟（‹ 今天 ›）：修前 hover 有背景、但没有任何 transition，也没有 :active。
   这是整个模块点得最频的一组控件，反馈却是瞬闪的。 */
.nav-arrow-btn {
  width: 26px;
  height: 26px;
  display: grid;
  place-items: center;
  border: none;
  background: transparent;
  color: var(--c-text-regular);
  cursor: pointer;
  border-radius: 4px;
  transition: background var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out);
}

.nav-arrow-btn:hover { background: var(--c-bg-hover); color: var(--c-text); }
.nav-arrow-btn:active { transform: scale(0.9); }

.nav-today-pill {
  border: none;
  background: transparent;
  padding: 3px 8px;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--c-text-heading);
  cursor: pointer;
  border-radius: 4px;
  transition: background var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out);
}

.nav-today-pill:hover { background: var(--c-bg-hover); }
.nav-today-pill:active { transform: scale(0.94); }

.header-right-actions { gap: 12px; }

.natural-input-box {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  padding: 0 12px;
  height: 34px;
  width: 280px;
  box-shadow: var(--shadow-sm);
}

.natural-input-box:focus-within {
  border-color: var(--c-primary);
}

.input-icon { color: var(--slate-gray-light); }

.natural-real-input {
  flex: 1;
  border: none;
  background: transparent;
  outline: none;
  font-size: 12px;
  color: var(--c-text);
}

.view-switch-pill {
  background: var(--c-bg-subtle);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  padding: 2px;
  gap: 2px;
}

/* 视图切换胶囊：这是"切换"动作，激活态从一颗胶囊滑到另一颗，必须有过渡 */
.switch-btn {
  padding: 4px 12px;
  border: none;
  background: transparent;
  color: var(--c-text-secondary);
  font-size: 11.5px;
  font-weight: 500;
  cursor: pointer;
  border-radius: 5px;
  transition: background var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out), box-shadow var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out);
}
.switch-btn:active { transform: scale(0.96); }

.switch-btn.active {
  background: var(--c-bg-card);
  color: var(--c-text);
  box-shadow: var(--shadow-sm);
  font-weight: 600;
}

/* ═══════════════════════════════════════════════════════════
   主工作区双栏统一布局 (Left: 主日历/周/日视图, Right: Holding Tank)
   ═══════════════════════════════════════════════════════════ */
.calendar-unified-workspace-grid {
  grid-template-columns: minmax(0, 1fr) 320px;
  gap: 20px;
  align-items: stretch;
  flex: 1;
}

.calendar-view-dedicated { display: none; }
.calendar-main-stage { min-width: 0; }

/* ── 1. Month View (上方一排统计药丸 + 紧凑月历网格) ── */
.month-full-card {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  box-shadow: var(--shadow-sm);
  overflow: hidden;
  display: flex;
  flex-direction: column;
  height: 100%;
}

.month-top-stats-strip {
  grid-template-columns: repeat(4, 1fr);
  gap: 10px;
  padding: 10px 14px;
  background: var(--c-bg-subtle);
  border-bottom: 1px solid var(--c-border);
}

.m-stat-pill {
  gap: 0;
  background: var(--c-bg-card);
  padding: 6px 12px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
}

.m-stat-lbl {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 700;
  color: var(--slate-gray-light);
  text-transform: uppercase;
}

.m-stat-val {
  font-size: 14px;
  font-weight: 700;
  color: var(--c-text-heading);
}

.m-stat-val.text-risk { color: var(--status-risk); }
.m-stat-val.text-primary { color: var(--c-primary); }
.m-stat-val.text-warning { color: var(--status-warning); }

.month-days-of-week-row {
  grid-template-columns: repeat(7, minmax(0, 1fr));
  gap: 0;
  background: var(--c-bg-page);
  border-bottom: 1px solid var(--c-border);
}

.dow-cell {
  padding: 6px 10px;
  font-family: var(--font-mono);
  font-size: 10.5px;
  font-weight: 700;
  color: var(--slate-gray-light);
  text-transform: uppercase;
  letter-spacing: 0.8px;
  text-align: right;
}

.month-dates-matrix-grid {
  grid-template-columns: repeat(7, minmax(0, 1fr));
  /* 6 行 × 78px ≈ 470px，加上洞察条/星期头/legend 就是 700px 以上。原来只有
     minmax(78px, 1fr) 而没有上限，`flex:1` 会把整片矩阵拉到内容需要的高度，
     42 格里任何一格事件一多，整页就跟着往下长。forecast 和 holding tank 都有
     max-height，这里补上同一条。 */
  grid-auto-rows: minmax(78px, min(150px, 1fr));
  background: var(--c-border);
  gap: 1px;
  flex: 1;
  min-height: 0;
  overflow: hidden;
}

.month-matrix-day-cell {
  background: var(--c-bg-card);
  padding: 5px 6px;
  display: flex;
  flex-direction: column;
  cursor: pointer;
  /* 不写 `all`：这一格里有 4 类 draggable 子元素，`all` 会在拖动时把
     padding/gap 一起插值。 */
  transition: background var(--motion-fast) var(--ease-out), box-shadow var(--motion-fast) var(--ease-out);
  position: relative;
}

.month-matrix-day-cell:hover { background: var(--c-bg-hover); }

.month-matrix-day-cell.is-outside {
  background: var(--c-bg-page);
  opacity: 0.4;
}

.month-matrix-day-cell.is-drag-target {
  background: var(--c-primary-light) !important;
  box-shadow: inset 0 0 0 2px var(--c-primary);
}

.cell-header-flex {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  width: 100%;
  pointer-events: none;
}

.cell-dots-indicator-group { gap: 3px; margin-top: 2px; }

.dot-indicator {
  width: 5px;
  height: 5px;
  border-radius: 50%;
}

.dot-risk { background: var(--status-risk); }
.dot-warning { background: var(--status-warning); }
.dot-primary { background: var(--c-primary); }

.cell-number-badge {
  font-family: var(--font-mono);
  font-size: 11.5px;
  color: var(--c-text);
}

.cell-number-badge.today-pill {
  background: var(--c-primary);
  color: var(--c-primary-contrast);
  border-radius: 50%;
  width: 18px;
  height: 18px;
  display: grid;
  place-items: center;
  font-weight: 700;
  box-shadow: var(--shadow-sm);
  margin: -1px -1px 0 0;
  font-size: 10.5px;
}

.cell-items-preview { gap: 2.5px; margin-top: 3px; min-width: 0; }

/* 被截掉的条目数。点它进当日详情——没有这个 chip 时用户会以为这天真的只有两件事。 */
.cell-more-chip {
  align-self: flex-start;
  margin-top: 1px;
  padding: 0 4px;
  border: 0;
  border-radius: 3px;
  background: var(--c-bg-subtle);
  color: var(--c-text-secondary);
  font: inherit;
  font-size: 9.5px;
  line-height: 14px;
  cursor: pointer;
  transition: color var(--motion-fast) var(--ease-out), background var(--motion-fast) var(--ease-out);
}
.cell-more-chip:hover { color: var(--c-primary); background: var(--c-primary-light); }
.cell-more-chip:active { transform: scale(0.96); }

/* 跨天连续条带 + 右端把手 */
.cell-multiday-ribbon {
  display: flex;
  align-items: center;
  height: 16px;
  padding: 0 4px;
  background: var(--c-primary-light);
  border-top: 1.5px solid var(--c-primary);
  border-bottom: 1.5px solid var(--c-primary);
  font-size: 9px;
  font-weight: 600;
  color: var(--c-primary);
  cursor: grab;
  position: relative;
  overflow: hidden;
  white-space: nowrap;
}

.cell-multiday-ribbon.is-start {
  border-left: 3px solid var(--c-primary);
  border-top-left-radius: 3px;
  border-bottom-left-radius: 3px;
}

.cell-multiday-ribbon.is-end {
  border-right: 3px solid var(--c-primary);
  border-top-right-radius: 3px;
  border-bottom-right-radius: 3px;
}

.ribbon-cont-line {
  display: block;
  width: 100%;
  height: 2px;
  background: color-mix(in srgb, var(--c-primary) 40%, transparent);
}

.ribbon-extend-handle,
.capsule-extend-handle {
  position: absolute;
  right: 0;
  top: 0;
  bottom: 0;
  width: 6px;
  cursor: e-resize;
  background: transparent;
}

.ribbon-extend-handle:hover,
.capsule-extend-handle:hover {
  background: var(--c-primary);
}

.cell-task-capsule {
  display: flex;
  align-items: center;
  gap: 4px;
  padding: 1.5px 4px;
  border-radius: 3px;
  background: var(--c-bg-subtle);
  font-size: 9.5px;
  cursor: grab;
  position: relative;
  overflow: hidden;
}

.cell-task-capsule:hover { background: var(--c-primary-light); }

.capsule-dot {
  width: 3.5px;
  height: 3.5px;
  border-radius: 50%;
  background: var(--c-primary);
  flex-shrink: 0;
}

.capsule-title { color: var(--c-text); }

/* ── 2. Week View ─────────────────────────────────────────── */
.week-full-card {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  box-shadow: var(--shadow-sm);
  overflow: hidden;
  display: flex;
  flex-direction: column;
}

.week-cols-header-row {
  display: grid;
  grid-template-columns: 48px repeat(7, minmax(0, 1fr));
  background: var(--c-bg-subtle);
  border-bottom: 1px solid var(--c-border);
}

.week-gutter-head {
  border-right: 1px solid var(--c-border);
}

.week-col-header-cell {
  padding: 8px 0;
  gap: 2px;
  border-right: 1px solid var(--c-border-light);
}

.week-col-header-cell .holiday-badges { min-height: 18px; justify-content: center; }
.allday-grid-cols { max-height: 180px; overflow-y: auto; }
.allday-col-drop-slot .calendar-event-item { display: block; padding: 6px; }
.allday-col-drop-slot .calendar-event-item strong,
.allday-col-drop-slot .calendar-event-item span { display: block; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.week-col-header-cell.is-today-col {
  background: var(--c-primary-light);
}

.week-col-name {
  font-family: var(--font-mono);
  font-size: 10.5px;
  font-weight: 700;
  color: var(--slate-gray-light);
}

.week-col-date-pill {
  font-family: var(--font-mono);
  font-size: 12px;
  font-weight: 700;
  padding: 1px 6px;
  border-radius: 4px;
  color: var(--c-text);
}

.week-col-date-pill.active {
  background: var(--c-primary);
  color: var(--c-primary-contrast);
}

.week-allday-ribbon-bar {
  display: grid;
  grid-template-columns: 48px minmax(0, 1fr);
  border-bottom: 1px solid var(--c-border);
  background: var(--c-bg-page);
  min-height: 32px;
}

.allday-label-col {
  font-size: 9.5px;
  font-weight: 700;
  color: var(--slate-gray-light);
  display: grid;
  place-items: center;
  border-right: 1px solid var(--c-border);
}

.allday-grid-cols {
  display: grid;
  grid-template-columns: repeat(7, minmax(0, 1fr));
}

.allday-col-drop-slot {
  min-width: 0;
  padding: 3px 4px;
  border-right: 1px solid var(--c-border-light);
  gap: 2px;
}

.allday-court-pill {
  font-size: 9.5px;
  font-weight: 700;
  padding: 1px 4px;
  border-radius: 3px;
  background: var(--status-risk);
  color: var(--c-primary-contrast);
}

.allday-multiday-pill {
  font-size: 9.5px;
  font-weight: 600;
  padding: 1px 4px;
  border-radius: 3px;
  background: var(--c-primary-light);
  color: var(--c-primary);
  cursor: pointer;
}

.week-timegrid-main-body {
  display: flex;
  flex-direction: column;
  max-height: 580px;
  overflow-y: auto;
}

.week-hour-grid-row {
  display: grid;
  grid-template-columns: 48px minmax(0, 1fr);
  min-height: 44px;
  border-bottom: 1px solid var(--c-border-light);
}

.week-time-gutter {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--slate-gray-light);
  text-align: right;
  padding-right: 8px;
  border-right: 1px solid var(--c-border);
  transform: translateY(-6px);
}

.week-hour-7cols {
  display: grid;
  grid-template-columns: repeat(7, minmax(0, 1fr));
}

.week-slot-day-cell {
  border-right: 1px solid var(--c-border-light);
  padding: 2px 4px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  transition: background var(--motion-fast) var(--ease-out);
}

.week-slot-day-cell:hover {
  background: var(--c-bg-hover);
}

.week-slot-day-cell.is-today-slot {
  background: color-mix(in srgb, var(--c-primary) 3%, transparent);
}

.week-cell-task-block {
  padding: 2px 5px;
  background: var(--c-bg-subtle);
  border-left: 2.5px solid var(--c-primary);
  border-radius: 3px;
  font-size: 11px;
  cursor: pointer;
}

.w-task-title { color: var(--c-text); }

/* ── 3. Day View ─────────────────────────────────────────── */
/* 日视图空态 */
.day-empty-hint { margin: 14px 0 0; padding: 12px 14px; border: 1px dashed var(--c-border); border-radius: var(--c-radius); background: var(--c-bg-subtle); color: var(--c-text-secondary); font-size: 12px; line-height: 1.7; }

.day-full-card {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  padding: 20px;
  box-shadow: var(--shadow-sm);
  display: flex;
  flex-direction: column;
}

.day-schedule-header {
  gap: 0;
  padding-bottom: 12px;
  border-bottom: 1px solid var(--c-border);
  margin-bottom: 12px;
}

.day-schedule-heading {
  font-size: 18px;
  font-weight: 700;
  color: var(--c-text-heading);
  margin: 0;
}

.day-schedule-sub {
  font-size: 11.5px;
  color: var(--slate-gray-light);
  margin-top: 2px;
  display: block;
}

.day-view-mode-tag {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 700;
  color: var(--c-primary);
  background: var(--c-primary-light);
  padding: 2px 6px;
  border-radius: 4px;
}

.day-multiday-active-banner {
  background: var(--c-primary-light);
  border: 1px solid color-mix(in srgb, var(--c-primary) 30%, transparent);
  border-radius: var(--c-radius-lg);
  padding: 10px 14px;
  margin-bottom: 16px;
  gap: 6px;
}

.dma-title-row {
  gap: 6px;
  font-size: 11.5px;
  color: var(--c-primary);
}

.dma-cards-list { gap: 4px; }

.dma-item-card {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  min-width: 0;
  align-items: center;
  justify-content: space-between;
  background: var(--c-bg-card);
  padding: 6px 10px;
  border-radius: var(--c-radius);
  border: 1px solid var(--c-border);
  font-size: 12px;
  cursor: pointer;
}

.dma-name { min-width: 0; flex: 1 1 180px; overflow-wrap: anywhere; }
.dma-badge {
  font-family: var(--font-mono);
  font-size: 9px;
  font-weight: 700;
  padding: 1px 4px;
  background: var(--c-primary-light);
  color: var(--c-primary);
  border-radius: 3px;
  margin-right: 6px;
}

.dma-span {
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--slate-gray-light);
  margin-left: 6px;
}

.dma-check-btn,
.slot-check-btn {
  flex-shrink: 0;
  width: 16px;
  height: 16px;
  border-radius: 4px;
  border: 1.5px solid var(--c-border-strong);
  background: transparent;
  cursor: pointer;
  display: grid;
  place-items: center;
  color: var(--c-primary-contrast);
}

.dma-check-btn.checked,
.slot-check-btn.checked {
  background: var(--c-primary);
  border-color: var(--c-primary);
}

.day-hours-drop-stream { gap: 8px; }

.day-hour-drop-row {
  display: grid;
  grid-template-columns: 50px 1fr;
  gap: 12px;
  align-items: flex-start;
  border-radius: var(--c-radius);
  padding: 2px;
}

.day-hour-drop-row.is-drag-over {
  background: var(--c-primary-light);
}

.hour-time-label {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 600;
  color: var(--slate-gray-light);
  padding-top: 8px;
  text-align: right;
}

.hour-slot-drop-area {
  min-height: 44px;
  border-radius: var(--c-radius);
  border: 1px dashed var(--c-border);
  background: var(--c-bg-page);
  padding: 6px 10px;
  gap: 4px;
  justify-content: center;
}

.day-slot-item-card {
  padding: 6px 10px;
  border-radius: var(--c-radius);
  display: flex;
  align-items: center;
  justify-content: space-between;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-left: 3px solid var(--c-primary);
  cursor: pointer;
}

.slot-badge-caps {
  font-family: var(--font-mono);
  font-size: 8.5px;
  font-weight: 700;
  color: var(--c-primary);
  margin-right: 6px;
}

.slot-item-title {
  font-size: 12.5px;
  color: var(--c-text-heading);
  flex: 1;
}

.slot-item-title.struck {
  text-decoration: line-through;
  color: var(--slate-gray-light);
}

.hour-empty-slot-placeholder {
  font-size: 11px;
  color: var(--slate-gray-light);
  opacity: 0.7;
}

/* ── 4. Forecast View ─────────────────────────────────────── */
.forecast-full-card {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  padding: 20px;
  gap: 16px;
}

.forecast-overview-header {
  gap: 16px;
  padding-bottom: 16px;
  border-bottom: 1px solid var(--c-border);
}

.forecast-heading {
  font-size: 20px;
  font-weight: 700;
  color: var(--c-text-heading);
  margin: 0;
}

.forecast-sub {
  font-size: 12px;
  color: var(--slate-gray-light);
  margin: 4px 0 0;
}

.forecast-stats-strip { gap: 12px; }

.f-stat-card {
  padding: 8px 14px;
  background: var(--c-bg-page);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  gap: 2px;
}

.f-stat-label {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 700;
  color: var(--slate-gray-light);
  text-transform: uppercase;
}

.f-stat-number {
  font-size: 16px;
  font-weight: 700;
}

.f-stat-number.text-risk { color: var(--status-risk); }
.f-stat-number.text-primary { color: var(--c-primary); }
.f-stat-number.text-success { color: var(--status-success); }

.f-filter-tabs {
  background: var(--c-bg-subtle);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  padding: 2px;
  gap: 2px;
}

.f-filter-tab {
  padding: 4px 12px;
  border: none;
  background: transparent;
  font-size: 11px;
  font-weight: 600;
  color: var(--c-text-secondary);
  border-radius: 5px;
  cursor: pointer;
  transition: background var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out), box-shadow var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out);
}
.f-filter-tab:active { transform: scale(0.96); }

.f-filter-tab.active {
  background: var(--c-bg-card);
  color: var(--c-text);
  box-shadow: var(--shadow-sm);
}

.f-total-hint {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--slate-gray-light);
}

.forecast-days-stream {
  display: flex;
  flex-direction: column;
  gap: 10px;
  max-height: calc(100vh - 270px);
  overflow-y: auto;
  padding-right: 4px;
}

.forecast-day-row {
  display: grid;
  grid-template-columns: 110px 1fr;
  gap: 16px;
  padding: 12px 16px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-page);
  /* 不写 `all`：这些元素大多可拖拽或带子元素，`all` 会把 padding/gap/width 一起插值。 */
  transition: background var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out), box-shadow var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out);
}

.forecast-day-row:hover {
  background: var(--c-bg-hover);
  border-color: var(--c-border-strong);
}

.forecast-day-row.is-risk-day {
  background: var(--bg-risk-weak);
  border-left: 4px solid var(--status-risk);
}

.forecast-day-row.is-busy-day {
  border-left: 4px solid var(--status-warning);
}

.forecast-day-row.is-today {
  box-shadow: inset 0 0 0 1px var(--c-primary);
}

.forecast-day-row.is-drag-target {
  background: var(--c-primary-light) !important;
  border: 2px dashed var(--c-primary);
}

.f-date-col {
  gap: 2px;
  border-right: 1px solid var(--c-border);
  padding-right: 12px;
}

.f-day-badge {
  font-family: var(--font-mono);
  font-size: 9.5px;
  font-weight: 700;
  padding: 1px 6px;
  border-radius: 3px;
  display: inline-block;
  width: fit-content;
}

.f-day-badge.risk {
  background: var(--status-risk);
  color: var(--c-primary-contrast);
}

.f-day-badge.busy {
  background: var(--status-warning);
  color: var(--c-primary-contrast);
}

.f-day-badge.free {
  background: var(--c-bg-subtle);
  color: var(--c-text-regular);
}

.f-day-date {
  font-size: 14px;
  font-weight: 700;
  color: var(--c-text-heading);
  margin-top: 2px;
}

.f-day-weekday {
  font-size: 11px;
  color: var(--slate-gray-light);
}

.f-events-col {
  min-width: 0;
  overflow-wrap: anywhere;
  gap: 6px;
}

.f-risk-pill {
  font-size: 11px;
  font-weight: 600;
  color: var(--c-text-heading);
}

.f-risk-pill.risk { color: var(--status-risk); }
.f-risk-pill.busy { color: var(--status-warning); }

.f-hours-pill {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--slate-gray-light);
  background: var(--c-bg-card);
  padding: 1px 6px;
  border-radius: 3px;
  border: 1px solid var(--c-border);
}

.f-items-stack {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.f-event-chip {
  display: flex;
  flex-wrap: wrap;
  max-width: 100%;
  min-width: 0;
  align-items: center;
  gap: 6px;
  padding: 3px 8px;
  border-radius: 4px;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  font-size: 11px;
  cursor: pointer;
  /* 不写 `all`：这些元素大多可拖拽或带子元素，`all` 会把 padding/gap/width 一起插值。 */
  transition: background var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out), box-shadow var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out);
}

.f-event-chip > span:not(.f-task-dot) { min-width: 0; overflow-wrap: anywhere; }
.f-event-chip small, .f-event-chip strong, .f-event-chip .el-icon { flex-shrink: 0; }
.f-event-chip small { white-space: nowrap; }
.f-risk-tag-row, .forecast-stats-strip, .f-filter-tabs { flex-wrap: wrap; }
.f-event-chip:hover {
  transform: translateY(-1px);
  box-shadow: var(--shadow-sm);
}

.f-event-chip.court {
  background: var(--bg-risk-weak);
  border-color: var(--status-risk);
  color: var(--status-risk);
  font-weight: 600;
}

.f-event-chip.multiday {
  background: var(--c-primary-light);
  border-color: var(--c-primary);
  color: var(--c-primary);
  font-weight: 600;
}

.f-event-chip.task {
  color: var(--c-text);
}

.f-task-dot {
  width: 4px;
  height: 4px;
  border-radius: 50%;
  background: var(--c-primary);
}

.f-empty-slot {
  font-size: 11.5px;
  color: var(--slate-gray-light);
  opacity: 0.7;
  padding: 4px 0;
}

/* ── B. 右侧统一 Holding Tank 任务池 ─────────────────────── */
.calendar-unified-holding-tank {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  padding: 16px;
  box-shadow: var(--shadow-sm);
  gap: 12px;
  height: 100%;
}

.calendar-unified-holding-tank.is-drag-target {
  border: 2px dashed var(--c-primary);
  background: var(--c-primary-light);
}

.tank-title-row { gap: 0; margin-bottom: 10px; }

.tank-title {
  font-size: 15px;
  font-weight: 700;
  color: var(--c-text-heading);
  margin: 0;
}

.tank-sub-desc {
  font-size: 11px;
  color: var(--slate-gray-light);
  margin: 2px 0 0;
}

.tank-badge {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 700;
  color: var(--c-primary);
  background: var(--c-primary-light);
  padding: 2px 6px;
  border-radius: 4px;
}

.tank-filter-pills {
  background: var(--c-bg-subtle);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius);
  padding: 2px;
  gap: 2px;
  margin-bottom: 8px;
}

.tank-tab-btn {
  flex: 1;
  padding: 4px 0;
  border: none;
  background: transparent;
  font-size: 10.5px;
  font-weight: 600;
  color: var(--c-text-secondary);
  border-radius: 4px;
  cursor: pointer;
}

.tank-tab-btn.active {
  background: var(--c-bg-card);
  color: var(--c-text);
  box-shadow: var(--shadow-sm);
}

.tank-search-box { position: relative; }

.tank-search-icon {
  position: absolute;
  left: 8px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--slate-gray-light);
}

.tank-search-real {
  width: 100%;
  background: var(--c-bg-page);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius);
  padding: 5px 8px 5px 26px;
  font-size: 11.5px;
  outline: none;
  color: var(--c-text);
}

.holding-tasks-scroll-list {
  gap: 8px;
  overflow-y: auto;
  flex: 1;
  max-height: calc(100vh - 240px);
}

.tank-task-card {
  padding: 10px 12px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-page);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  cursor: grab;
  /* 不写 `all`：这些元素大多可拖拽或带子元素，`all` 会把 padding/gap/width 一起插值。 */
  transition: background var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out), box-shadow var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out);
}

.tank-task-card:hover {
  background: var(--c-bg-hover);
  border-color: var(--c-primary);
  box-shadow: var(--shadow-sm);
}

.tank-task-main {
  gap: 3px;
  flex: 1;
}

.tank-task-header { gap: 5px; }

.tank-drag-handle { color: var(--slate-gray-light); flex-shrink: 0; }

.tank-task-name {
  font-size: 12px;
  color: var(--c-text-heading);
}

.tank-task-name.struck {
  text-decoration: line-through;
  color: var(--slate-gray-light);
}

.tank-task-meta { gap: 6px; padding-left: 20px; }

.meta-case-tag { font-size: 10.5px; color: var(--c-primary); }

.meta-multiday-badge {
  font-family: var(--font-mono);
  font-size: 9px;
  font-weight: 700;
  color: var(--status-discovery);
  background: var(--c-bg-subtle);
  padding: 1px 4px;
  border-radius: 2px;
}

.meta-due-date {
  font-family: var(--font-mono);
  font-size: 9.5px;
  color: var(--slate-gray-light);
}

.tank-task-right { gap: 6px; flex-shrink: 0; }

.tank-est-pill {
  font-family: var(--font-mono);
  font-size: 9.5px;
  padding: 1px 5px;
  border-radius: 3px;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  color: var(--slate-gray-light);
}

.tank-check-box {
  width: 16px;
  height: 16px;
  border-radius: 4px;
  border: 1.5px solid var(--c-border-strong);
  background: transparent;
  cursor: pointer;
  display: grid;
  place-items: center;
  color: var(--c-primary-contrast);
}

.tank-check-box.checked {
  background: var(--c-primary);
  border-color: var(--c-primary);
}

.tank-empty-box {
  padding: 24px 0;
  text-align: center;
  font-size: 12px;
  color: var(--slate-gray-light);
}

/* ═══════════════════════════════════════════════════════════
   Timeline Read-only View Styles
   ═══════════════════════════════════════════════════════════ */
.timeline-global-layout {
  display: flex;
  width: 100%;
  min-height: calc(100vh - 160px);
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  overflow: hidden;
}

.timeline-case-filter-aside {
  flex: 0 0 220px;
  min-width: 0;
  border-right: 1px solid var(--c-border);
  padding: 20px;
}

.filter-headline-title { font-size: 14px; font-weight: 700; margin: 0 0 16px; }

.case-search-wrapper { position: relative; margin-bottom: 16px; }

.case-search-icon { position: absolute; left: 8px; top: 50%; transform: translateY(-50%); color: var(--slate-gray-light); }

.case-search-input {
  width: 100%;
  background: var(--c-bg-page);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius);
  padding: 6px 10px 6px 28px;
  font-size: 12px;
  color: var(--c-text);
  outline: none;
}

.case-checkbox-list { gap: 8px; }

.case-checkbox-item { cursor: pointer; }

.case-native-checkbox { accent-color: var(--c-primary); }

.case-checkbox-name { font-size: 12.5px; min-width: 0; overflow-wrap: anywhere; }

.timeline-main-stream { flex: 1; min-width: 0; background: var(--c-bg-page); }

.timeline-stream-top {
  padding: 20px 28px;
  border-bottom: 1px solid var(--c-border);
  background: var(--c-bg-card);
}

.stream-main-heading { font-size: 20px; font-weight: 700; margin: 0; }

.stream-sub-caption { font-size: 12px; color: var(--slate-gray-light); margin: 2px 0 0; }

/* ═══════════════════════════════════════════════════════════
   4. 单日日程明细弹窗样式 (Day Modal)
   ═══════════════════════════════════════════════════════════ */
.day-modal-content { gap: 16px; }

.modal-sec-box {
  background: var(--c-bg-page);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  padding: 14px;
  gap: 8px;
}

.sec-label-caps {
  font-family: var(--font-mono);
  font-size: 10.5px;
  font-weight: 700;
  color: var(--slate-gray-light);
  text-transform: uppercase;
}

.sec-hint-txt {
  font-size: 11px;
  color: var(--slate-gray-light);
}

.modal-tasks-list { gap: 6px; }

.modal-multiday-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 8px 12px;
  background: var(--c-primary-light);
  border-left: 3.5px solid var(--c-primary);
  border-radius: var(--c-radius);
  font-size: 12.5px;
  cursor: grab;
  /* 不写 `all`：这些元素大多可拖拽或带子元素，`all` 会把 padding/gap/width 一起插值。 */
  transition: background var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out), box-shadow var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out);
}

.modal-multiday-item:hover {
  box-shadow: var(--shadow-sm);
  filter: brightness(0.98);
}

.m-left { gap: 6px; }

.m-drag-icon {
  color: var(--slate-gray-light);
  flex-shrink: 0;
}

.m-badge {
  font-family: var(--font-mono);
  font-size: 9.5px;
  font-weight: 700;
  color: var(--c-primary);
  background: var(--c-bg-card);
  padding: 1px 4px;
  border-radius: 2px;
}

.modal-event-item {
  padding: 8px 12px;
  border-radius: var(--c-radius);
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  font-size: 12.5px;
  cursor: pointer;
}

.modal-event-item.is-court {
  background: var(--bg-risk-weak);
  border-left: 3.5px solid var(--status-risk);
}

.modal-event-item.is-normal {
  border-left: 3.5px solid var(--c-primary);
}

.m-ev-time {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--slate-gray-light);
}

.m-ev-loc {
  font-size: 11.5px;
  color: var(--slate-gray-light);
}

.modal-task-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 8px 12px;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-left: 3.5px solid var(--c-primary);
  border-radius: var(--c-radius);
  font-size: 12.5px;
  cursor: grab;
  /* 不写 `all`：这些元素大多可拖拽或带子元素，`all` 会把 padding/gap/width 一起插值。 */
  transition: background var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out), box-shadow var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out);
}

.modal-task-item:hover {
  box-shadow: var(--shadow-sm);
  background: var(--c-bg-hover);
}

.m-t-time {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--slate-gray-light);
}

.m-t-case {
  font-size: 11px;
  color: var(--c-primary);
}

.m-check-btn {
  width: 16px;
  height: 16px;
  border-radius: 4px;
  border: 1.5px solid var(--c-border-strong);
  background: transparent;
  cursor: pointer;
  display: grid;
  place-items: center;
  color: var(--c-primary-contrast);
}

.m-check-btn.checked {
  background: var(--c-primary);
  border-color: var(--c-primary);
}

.modal-empty-hint {
  font-size: 11.5px;
  color: var(--slate-gray-light);
  padding: 4px 0;
}

.dialog-footer {
  display: flex;
  justify-content: flex-end;
}

.btn-primary-action {
  padding: 6px 16px;
  border-radius: var(--c-radius-lg);
  border: none;
  background: var(--c-primary);
  color: var(--c-primary-contrast);
  font-weight: 600;
  cursor: pointer;
}

/* ═══════════════════════════════════════════════════════════
   5. 编辑详情弹窗样式
   ═══════════════════════════════════════════════════════════ */
.edit-modal-body { gap: 14px; }

.edit-form-item {
  gap: 6px;
  flex: 1;
}
.edit-color { width: 40px; height: 24px; padding: 0; border: 1px solid var(--c-border); border-radius: 4px; background: transparent; cursor: pointer; }
.btn-chip { padding: 2px 8px; font-size: 12px; border: 1px solid var(--c-border); border-radius: 4px; background: var(--c-bg-card); color: var(--c-text-regular); cursor: pointer; transition: border-color var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out), background var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out); }
.btn-chip:hover { border-color: var(--c-primary); color: var(--c-primary); }
.btn-chip:active { transform: scale(0.96); }
.undo-bar { position: fixed; left: 50%; bottom: 24px; transform: translateX(-50%); z-index: 3000; display: flex; align-items: center; gap: 12px; padding: 8px 16px; border-radius: 6px; background: var(--c-bg-card); border: 1px solid var(--c-border-strong); box-shadow: 0 4px 16px rgba(0,0,0,.12); font-size: 13px; color: var(--c-text); }
.deadline-panel { gap: 12px; }
.level-filter { gap: 6px; }
.level-chip { display: inline-flex; align-items: center; gap: 4px; padding: 3px 8px; font-size: 12px; border: 1px solid var(--c-border); border-radius: 12px; background: var(--c-bg-card); color: var(--c-text-regular); cursor: pointer; }
.level-chip.active { border-color: var(--c-primary); color: var(--c-primary); }
.level-chip.is-r1 { color: var(--c-danger); }
.level-chip.is-r2 { color: var(--c-warning); }
.level-chip.is-review { color: var(--c-primary); }
.deadline-group { border: 1px solid var(--c-border-light); border-radius: 6px; overflow: hidden; }
.group-head { display: flex; align-items: center; justify-content: space-between; padding: 6px 10px; font-size: 12px; background: var(--c-bg-subtle); color: var(--c-text-secondary); }
.group-level { font-weight: 700; }
.group-level.is-r1 { color: var(--c-danger); }
.group-level.is-r2 { color: var(--c-warning); }
.deadline-row { display: flex; flex-direction: column; gap: 2px; width: 100%; padding: 8px 10px; border: 0; border-top: 1px solid var(--c-border-light); background: transparent; text-align: left; cursor: pointer; }
.deadline-row:hover { background: var(--c-bg-subtle); }
.deadline-name { font-size: 13px; color: var(--c-text); font-weight: 600; }
.deadline-case { font-size: 12px; color: var(--c-text-secondary); }
.deadline-meta { display: flex; align-items: center; gap: 8px; font-size: 12px; }
.deadline-due { font-variant-numeric: tabular-nums; color: var(--c-text-regular); }
.deadline-days.overdue { color: var(--c-danger); font-weight: 600; }
.deadline-days.urgent { color: var(--c-warning); font-weight: 600; }
.deadline-message { font-size: 11px; color: var(--c-text-secondary); }
.panel-loading, .panel-empty { padding: 24px 0; text-align: center; font-size: 12px; color: var(--c-text-secondary); }
.panel-error { display: flex; flex-direction: column; gap: 8px; }


.edit-form-item label {
  font-size: 12px;
  font-weight: 600;
  color: var(--c-text-heading);
}

.edit-form-row { gap: 14px; }

.edit-input,
.edit-select,
.edit-textarea {
  width: 100%;
  padding: 8px 10px;
  border-radius: var(--c-radius);
  border: 1px solid var(--c-border);
  background: var(--c-bg-page);
  color: var(--c-text);
  font-size: 12.5px;
  outline: none;
}

.edit-input:focus,
.edit-select:focus,
.edit-textarea:focus {
  border-color: var(--c-primary);
}

.edit-dialog-footer { gap: 0; width: 100%; }

.btn-delete {
  gap: 4px;
  padding: 6px 12px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--status-risk);
  background: var(--bg-risk-weak);
  color: var(--status-risk);
  font-size: 12px;
  cursor: pointer;
}

.btn-delete:hover {
  background: var(--status-risk);
  color: var(--c-primary-contrast);
}

.right-btns { gap: 10px; }

.btn-cancel {
  padding: 6px 14px;
  border-radius: var(--c-radius-lg);
  border: 1px solid var(--c-border);
  background: var(--c-bg-subtle);
  color: var(--c-text);
  font-size: 12px;
  cursor: pointer;
}

@media (max-width: 1100px){
  .calendar-unified-workspace-grid { grid-template-columns: 1fr; }
  .calendar-unified-holding-tank { width: 100%; }
}
@container (max-width: 1000px) {
  .calendar-unified-workspace-grid { grid-template-columns: minmax(0, 1fr); }
}
@container (max-width: 760px) {
  .calendar-unified-workspace-grid { grid-template-columns: minmax(0, 1fr); }
  .timeline-global-layout { flex-direction: column; }
  .timeline-case-filter-aside { flex-basis: auto; width: auto; border-right: 0; border-bottom: 1px solid var(--c-border); }
  .case-checkbox-list { max-height: 140px; overflow: auto; }
  .cell-header-flex { flex-wrap: wrap; gap: 3px; }
  .forecast-day-row { grid-template-columns: 90px minmax(0, 1fr); gap: 10px; }
  .forecast-overview-header, .forecast-filter-bar, .day-schedule-header { flex-wrap: wrap; gap: 12px; }
  .header-right-actions { width: 100%; min-width: 0; flex-wrap: wrap; gap: 12px; }
  .natural-input-box { width: 100%; min-width: 0; }
  .view-switch-pill { width: 100%; justify-content: space-between; }
  .switch-btn { white-space: nowrap; flex: 1; padding: 8px; }
  .month-title-row { flex-wrap: wrap; gap: 12px; }
  .month-top-stats-strip { gap: 6px; padding: 10px; }
  .m-stat-pill { flex-direction: column; gap: 4px; min-width: 0; padding: 8px 4px; }
  .m-stat-lbl { white-space: nowrap; font-size: 11px; }
  .month-matrix-day-cell { min-height: 76px; }
}
.agenda-layout { gap: 12px; }
.agenda-hint { margin: 0; font-size: 12px; color: var(--c-text-secondary); }
.agenda-day { border: 1px solid var(--c-border-light); border-radius: 8px; overflow: hidden; }
.agenda-day.today { border-color: var(--c-primary); }
.agenda-day-head { padding: 8px 12px; background: var(--c-bg-subtle); }
.agenda-day.today .agenda-day-head { background: var(--c-primary-light); }
.agenda-date { font-size: 12px; color: var(--c-text-secondary); }
.agenda-count { font-size: 12px; color: var(--c-text-secondary); }
.agenda-empty { margin: 0; padding: 12px; font-size: 12px; color: var(--c-text-secondary); }
.agenda-items { list-style: none; margin: 0; padding: 0; }
.agenda-item { display: flex; align-items: center; gap: 10px; padding: 8px 12px; border-top: 1px solid var(--c-border-light); font-size: 13px; cursor: default; }
.agenda-item-time { flex-shrink: 0; width: 56px; font-size: 12px; color: var(--c-text-secondary); font-variant-numeric: tabular-nums; }
.agenda-item-title { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.agenda-item-title.struck { text-decoration: line-through; color: var(--c-text-secondary); }
.agenda-item-case { font-size: 12px; color: var(--c-text-secondary); }
.agenda-item-meta { font-size: 12px; font-weight: 600; }
.agenda-item.is-deadline { background: var(--c-warning-light); }
.agenda-item.is-deadline .agenda-item-meta { color: var(--c-warning); }
.agenda-item.is-court { background: var(--c-danger-light); }
.agenda-item.is-task:hover { background: var(--c-bg-subtle); cursor: pointer; }
</style>

<style scoped>
.stitch-calendar-workspace { padding: 28px 24px; gap: 24px; }
.calendar-top-header { padding-bottom: 4px; }
.month-display-title { font-size: 28px; letter-spacing: -.035em; font-weight: 600; }
.calendar-unified-holding-tank { background: var(--c-bg-card); box-shadow: none; border-radius: 10px; }
.agenda-mini { padding: 18px; border-bottom: 1px solid var(--c-border); }
.agenda-mini label { gap: 10px; color: var(--c-text-secondary); font-size: 11px; }
.agenda-mini input { min-width: 0; flex: 1; font: inherit; color: var(--c-text); padding: 6px; background: var(--c-bg); border: 1px solid var(--c-border); border-radius: 5px; }
.agenda-mini-title { gap: 0; margin: 18px 0 12px; font-size: 13px; }
.agenda-mini button { background: transparent; border: 0; color: var(--c-text); font: inherit; cursor: pointer; border-radius: 5px; }
.agenda-mini-title button { font-size: 11px; color: var(--c-primary); }
.agenda-mini .agenda-mini-item { width: 100%; padding: 9px 2px; gap: 12px; text-align: left; font-size: 12px; }
.agenda-mini-item time { flex: 0 0 38px; color: var(--c-text-secondary); font-size: 10px; }
.agenda-mini-item span { min-width: 0; }
.agenda-mini .agenda-mini-item:hover { background: var(--c-bg-hover); }
.agenda-mini p { font-size: 12px; color: var(--c-text-secondary); }
.agenda-mini button:focus-visible { outline: 2px solid var(--c-primary); }
.tank-sub-desc { line-height: 1.7; }

</style>
