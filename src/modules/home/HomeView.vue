<script setup>
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import {
  Calendar,
  Compass,
  DataAnalysis,
  ArrowRight,
  Waiting,
  AlarmClock,
  Finished,
  Reading,
  Refresh,
  Promotion,
  Opportunity as Sparkles,
} from '../../shared/icons'
import { ElMessage } from 'element-plus'
import { observeChanges } from '../../core/observeChanges'
import { useLocalDay } from '../../shared/useLocalDay'
import { casyContext } from '../../core/plugin/context'
import { useCasesStore } from '../../stores/cases'
import { useTasksStore } from '../../stores/tasks'
import { useCalendarStore } from '../../stores/calendar'
import { useProfileStore } from '../../stores/profile'
import { useSettingsStore } from '../../stores/settings'
import BriefingModal from '../../shared/components/BriefingModal.vue'
import UiDataState from '../../shared/ui/UiDataState.vue'
import DegradedBanner from '../../shared/components/DegradedBanner.vue'
// 审查 P0-3：rec.text 的 <strong> 由模板生成，但任务名/案件名来自用户或同步数据，渲染前必须消毒
import { sanitizeInlineHtml } from '../../shared/markdown/mdBridge'
import { daysUntil } from '../../shared/utils/date'

const { t, locale } = useI18n()
const router = useRouter()
const casesStore = useCasesStore()
const tasksStore = useTasksStore()
const calendarStore = useCalendarStore()
const profileStore = useProfileStore()
const settingsStore = useSettingsStore()

// ============================================================
// 日期与问候语
// ============================================================
// `today` 必须是响应式的：原来是一次性 `const today = localDateKey()`，
// 桌面应用常常一开一整天，过了午夜之后首页所有"今日"筛选还在用昨天的日期，
// 而 store 的透视（tasksForPerspective 每次求值都调 todayLocalISO()）已经翻篇，
// 于是同一个任务在首页显示为"今日待办"、在任务页显示为"已逾期"。
// useLocalDay 每 30s + focus/visibilitychange 刷新，并在 scope dispose 时摘监听器。
// 注意声明顺序：它必须在下面所有读它的 computed 之前（同 TaskRow.vue:95 的注释）。
const today = useLocalDay()

/** 同一根时钟驱动问候语和 H1 日期，避免"晨间规划"在 20:00 还挂着 */
const clockTick = ref(Date.now())
let clockTimer
onMounted(() => {
  clockTimer = setInterval(() => { clockTick.value = Date.now() }, 30000)
})
onUnmounted(() => { if (clockTimer) clearInterval(clockTimer) })

const currentHour = computed(() => new Date(clockTick.value).getHours())
const isMorning = computed(() => currentHour.value < 14) // Before 14:00 is Morning Planning, after is Evening Summary

const fullDateDisplay = computed(() =>
  // 不能写死 'zh-CN'：语言是用户设置项（App.vue 从 settingsStore.language 切 locale），
  // 写死会让整个页面最显眼的那行日期在英文界面里仍然是中文长日期。
  new Date(clockTick.value).toLocaleDateString(locale.value, { year: 'numeric', month: 'long', day: 'numeric', weekday: 'long' })
)

const isWeekStart = computed(() => {
  const d = new Date(clockTick.value)
  const todayDay = d.getDay() === 0 ? 7 : d.getDay()

  // 判断本周剩余几天是否还有工作日
  let hasWorkdayLeftThisWeek = false
  for (let i = todayDay; i <= 7; i++) {
    const checkDate = new Date(d)
    checkDate.setDate(d.getDate() + (i - todayDay))
    if (calendarStore.isWorkday(localDateKey(checkDate))) {
      hasWorkdayLeftThisWeek = true
      break
    }
  }

  // 如果本周已经没有工作日了，或者是周一到周三，视为新的一周的开始（计划期）
  if (!hasWorkdayLeftThisWeek) return true
  return todayDay >= 1 && todayDay <= 3
})

const weeklyDateRange = computed(() => {
  const d = new Date(clockTick.value)
  const todayDay = d.getDay() === 0 ? 7 : d.getDay()

  // 节假日顺延机制：寻找最近的有效工作周
  let hasWorkdayLeftThisWeek = false
  for (let i = todayDay; i <= 7; i++) {
    const checkDate = new Date(d)
    checkDate.setDate(d.getDate() + (i - todayDay))
    if (calendarStore.isWorkday(localDateKey(checkDate))) {
      hasWorkdayLeftThisWeek = true
      break
    }
  }

  // 确定基准日期
  const baseDate = new Date(d)
  if (!hasWorkdayLeftThisWeek) {
    // 顺延到下周一
    baseDate.setDate(d.getDate() + (8 - todayDay))
  }

  const day = baseDate.getDay()
  const diffToMonday = day === 0 ? -6 : 1 - day

  const start = new Date(baseDate)
  start.setDate(baseDate.getDate() + diffToMonday)

  const end = new Date(start)
  end.setDate(start.getDate() + 6)

  return `${localDateKey(start).replace(/-/g, '.')} - ${localDateKey(end).replace(/-/g, '.')}`
})

function localDateKey(date = new Date()) {
  const year = date.getFullYear()
  const month = String(date.getMonth() + 1).padStart(2, '0')
  const day = String(date.getDate()).padStart(2, '0')
  return `${year}-${month}-${day}`
}

/** 首屏是否还在加载：八路 IPC 在飞之前，三个区块不能先渲染"今日暂无日程" */
const booting = ref(true)

onMounted(async () => {
  // Promise.all 必须兜住：任何一路 reject 都会让 onMounted 变成未处理的 rejection，
  // 而 booting 永远停在 true（整个页面卡在骨架态）。
  // 不 fail-fast 取消其余请求——它们已经发出去了，各自记各自的错误即可。
  try {
    await Promise.all([
      profileStore.load(),
      settingsStore.load(),
      casesStore.loadDashboard(),
      tasksStore.loadTasks(),
      casesStore.loadCases(),
      calendarStore.loadEvents(new Date().getFullYear(), new Date().getMonth() + 1),
      loadWeekly(),
      loadBrief(),
      loadDeadlineWarnings(),
      loadCasesTotal(),
    ])
  } catch (error) {
    // 走到这里说明某个 store 的 action 自己抛了（而不是返回 {ok:false}）。
    // 具体原因由那个 store 的 *Error 字段呈现，这里只保证不留下永久的骨架屏。
    console.error('首页初始化加载失败:', error)
  } finally {
    booting.value = false
  }
})

// ============================================================
// 早报与周报弹窗控制
// ============================================================
const showDailyModal = ref(false)
const showWeeklyModal = ref(false)
const brief = ref(null)
const briefError = ref('')
const briefLoading = ref(false)
/**
 * 早报正文是否已过期。
 *
 * 后端 get_today_brief（ai/reports.rs:950-961）只读当天已落库的那一行 smart_summaries，
 * 没有就现算一次；**数据变了它不会重算**。而同一个模态框上的 :metrics
 * （承诺负荷 / 已完成 / 等待 / 总案件）是实时的 computed。
 * 修前 observeChanges 里写的是 `brief.value?.periodStart === today.value
 * ? Promise.resolve() : loadBrief()` —— 当天第一次读成功之后，早报就再也不刷新了，
 * 而指标照旧每 80ms 变。于是勾掉两个待办再打开早报：
 * "今日焦点"里还列着它们，同一块屏幕上的"已完成"已经 +2。
 * 一份能导出 PNG 的报告里两个数字互相矛盾。
 *
 * 自动重新生成不是选项：那是一次 LLM 调用，每勾一个复选框就打一次太贵也太意外。
 * 所以这里只把"过期"这件事说出来，让用户决定要不要点「重新生成」。 */
const briefStale = ref(false)
const weeklyBrief = ref(null)
const weeklyBriefError = ref('')
const weeklyBriefLoading = ref(false)

function extractBriefContent(data) {
  return data?.content || data?.markdown || ''
}

const briefContent = computed(() => extractBriefContent(brief.value))
const weeklyBriefContent = computed(() => extractBriefContent(weeklyBrief.value))

/** 期限预警（H9）：R1/R2 计数供今日页入口，明细在日历预测视图 */
const deadlineWarnings = ref([])
const deadlineWarningError = ref('')
async function loadDeadlineWarnings() {
  // 修前这里没有 try/catch（本文件唯一漏掉的那个 loader）。两个调用点都把它丢掉：
  // refreshHome 的 Promise.all（自身也未兜）和横幅上的 @retry。
  // 一旦 casyContext.calendar 解析成 undefined（插件 Proxy 的 get 落到
  // Reflect.get -> undefined，不抛错），读 .deadlineWarningsWithLevels 就是一次
  // 同步 TypeError -> rejected promise 没人接 -> 横幅上的重试看着完全死了。
  try {
    const result = await casyContext.calendar.deadlineWarningsWithLevels()
    if (result.ok && Array.isArray(result.data)) {
      deadlineWarnings.value = result.data
      deadlineWarningError.value = ''
    } else deadlineWarningError.value = result.error || '期限预警读取失败'
  } catch (error) {
    deadlineWarningError.value = String(error) || '期限预警读取失败'
  }
}

/**
 * 期限预警的紧急计数。
 *
 * `compute_reminder_level`（commands/reminder.rs:1580）的方向是
 * R4 = 已逾期 → R3 = 今天到期 → R2 = 明天到期 → R1 = 其余，
 * 即**数字越小越不急**。原来只数 R1||R2，于是一个今天到期、
 * 一个已逾期 6 天的法定期限，这块牌子显示的是 0、还不上红色高亮。
 * 这块砖的全部意义就是风险告警，四种级别都该计数；R3/R4 额外上高亮。
 */
const urgentDeadlineCount = computed(() => deadlineWarnings.value.filter(w => w.level === 'R1' || w.level === 'R2' || w.level === 'R3' || w.level === 'R4').length)
const criticalDeadlineCount = computed(() => deadlineWarnings.value.filter(w => w.level === 'R3' || w.level === 'R4').length)

async function loadBrief() {
  if (briefLoading.value) return
  briefLoading.value = true
  try {
    const result = await casyContext.calendar.todayBrief()
    if (result.ok && result.data && extractBriefContent(result.data)) {
      brief.value = result.data
      briefError.value = ''
      briefStale.value = false
    } else {
      // 失败必须清掉旧正文：留着上一篇早报 + 一条"生成失败"横幅，
      // 用户看到一份像模像样的报告和一条错误，无法判断哪份是当前的。
      brief.value = null
      briefError.value = result.error || '今日早报读取失败'
    }
  } catch (error) {
    // 修前只有 finally：loading 归位了，但 rejection 直接逃到模板上的
    // @retry / @regenerate 裸处理器里 —— 用户点「重试」，没有转圈、
    // 没有状态变化、没有任何提示，只会得出「重试是坏的」这个结论。
    briefError.value = String(error) || '今日早报读取失败'
  } finally {
    briefLoading.value = false
  }
}

async function regenerateBrief() {
  if (briefLoading.value) return
  briefLoading.value = true
  try {
    const result = await casyContext.calendar.generateDailyBrief()
    if (result.ok && result.data && extractBriefContent(result.data)) {
      brief.value = result.data
      briefError.value = ''
      briefStale.value = false
      ElMessage.success('早报已重新生成')
    } else {
      brief.value = null
      briefError.value = result.error || '今日早报生成失败'
    }
  } catch (error) {
    // 修前只有 finally：loading 归位了，但 rejection 直接逃到模板上的
    // @retry / @regenerate 裸处理器里 —— 用户点「重试」，没有转圈、
    // 没有状态变化、没有任何提示，只会得出「重试是坏的」这个结论。
    briefError.value = String(error) || '今日早报读取失败'
  } finally {
    briefLoading.value = false
  }
}

/**
 * 周报正文。
 *
 * 后端 `get_latest_weekly_summary` / `generate_weekly_summary_cmd`
 * （ai/reports.rs:964、commands/mod.rs:920）一直都在，但前端从未接：
 * 首页"本周规划"按钮打开的模态框没有 :content，"重新生成"按钮 emits 的
 * `regenerate` 事件没有任何监听器——一个点了绝对没反应的按钮。
 */
async function loadWeekly() {
  if (weeklyBriefLoading.value) return
  weeklyBriefLoading.value = true
  try {
    const result = await casyContext.calendar.weeklySummary()
    if (result.ok && result.data && extractBriefContent(result.data)) {
      weeklyBrief.value = result.data
      weeklyBriefError.value = ''
    } else {
      weeklyBrief.value = null
      weeklyBriefError.value = result.error || '本周复盘读取失败'
    }
  } catch (error) {
    // 修前只有 finally：loading 归位了，但 rejection 直接逃到模板上的
    // @retry / @regenerate 裸处理器里 —— 用户点「重试」，没有转圈、
    // 没有状态变化、没有任何提示，只会得出「重试是坏的」这个结论。
    weeklyBriefError.value = String(error) || '本周复盘读取失败'
  } finally {
    weeklyBriefLoading.value = false
  }
}

async function regenerateWeeklyBrief() {
  if (weeklyBriefLoading.value) return
  weeklyBriefLoading.value = true
  try {
    const result = await casyContext.calendar.generateWeeklySummary()
    if (result.ok && result.data && extractBriefContent(result.data)) {
      weeklyBrief.value = result.data
      weeklyBriefError.value = ''
      ElMessage.success('周报已重新生成')
    } else {
      weeklyBrief.value = null
      weeklyBriefError.value = result.error || '本周复盘生成失败'
    }
  } catch (error) {
    // 修前只有 finally：loading 归位了，但 rejection 直接逃到模板上的
    // @retry / @regenerate 裸处理器里 —— 用户点「重试」，没有转圈、
    // 没有状态变化、没有任何提示，只会得出「重试是坏的」这个结论。
    weeklyBriefError.value = String(error) || '本周复盘读取失败'
  } finally {
    weeklyBriefLoading.value = false
  }
}

// ============================================================
// 下一步行动 (Focused Next Action)
// ============================================================
const priorityOrder = {
  urgent_important: 0,
  urgent: 1,
  important: 2,
  high: 3,
  normal: 4,
  low: 5,
}

const nextActionTasks = computed(() => {
  return [...tasksStore.nextActions]
    .sort((a, b) => {
      const pa = priorityOrder[a.priority] ?? 4
      const pb = priorityOrder[b.priority] ?? 4
      if (pa !== pb) return pa - pb
      if (a.dueDate && !b.dueDate) return -1
      if (!a.dueDate && b.dueDate) return 1
      if (a.dueDate && b.dueDate) return a.dueDate.localeCompare(b.dueDate)
      return 0
    })
})

const primaryNextAction = computed(() => {
  return nextActionTasks.value[0] || null
})

/**
 * 传给 BriefingModal 的"首要焦点"。
 *
 * 原来直接返回 task 本身，于是 `caseCode` 恒为 undefined（Task 没有这个字段，
 * 见 types/bindings.ts:1127），模态框右上角的案号芯片永远不渲染，
 * matter reference 一直打印占位符"未指定案件 / NO-CODE"——哪怕这个任务
 * 明明属于一个真实案件。这里用已加载案件把案号补上。
 */
const displayNextAction = computed(() => {
  const task = primaryNextAction.value
  if (!task) return { taskName: '暂无可立即执行的任务', description: '', caseName: '', caseCode: '' }
  const matter = caseNameMap.value.get(task.caseId)
  return {
    ...task,
    caseName: resolveCaseName(task),
    caseCode: matter?.caseNo || matter?.internalNo || '',
  }
})

/** 本文件所有路由跳转的唯一出口。参数值都核对过落在目标视图的白名单里
 *  （tasks 的 perspectives 含 all/waiting、?edit= 与 ?metric= 都有读者，
 *   calendar 的 CALENDAR_VIEWS 含 day/agenda/forecast）。
 *  router.push 返回的 Promise 仍要接：全局守卫一旦 reject，裸调就是一次
 *  unhandled rejection —— 用户点了卡片没反应，控制台也没有任何线索。 */
function go(target) {
  router.push(target).catch((error) => {
    console.warn('[Casy] 首页跳转失败:', error)
    ElMessage.warning('目标页面暂时无法打开，请从左侧导航进入')
  })
}

function openNextActionMatter(task) {
  if (!task) return
  if (task.id) {
    go({ name: 'tasks', query: { edit: task.id } })
  } else {
    go({ name: 'tasks' })
  }
}

// ============================================================
// 1. 硬日程排期 (Hard Schedule - 法庭庭审 / 绝限日程)
// ============================================================
/**
 * 日程的紧急度标签。
 *
 * `get_calendar_events` 的投影（commands/calendar.rs:61-190）只发这些字段：
 * id / date / title / eventType / caseId / caseName / startTime / endTime / allDay。
 * eventType 的取值只有 hearing / task / deadline_red / deadline_yellow /
 * deadline_green / event，其中 deadline_red 是后端按 days_left<=3 算出来的
 * （commands/calendar.rs:154）。所以"红"的唯一可信来源就是 eventType。
 */
const HARD_TRACK_LABELS = {
  hearing: '庭审',
  deadline_red: '紧急期限',
  deadline_yellow: '期限',
  deadline_green: '期限',
  task: '任务',
  event: '日程',
}

const hardScheduleItems = computed(() => {
  const events = calendarStore.events || []
  const targetEvents = events.filter(e => e.date === today.value)

  return targetEvents.map(e => {
    const eventType = e.eventType || 'event'
    return {
      id: e.id,
      date: e.date,
      time: e.allDay ? '全天' : e.startTime || '时间待定',
      title: e.title || '未命名日程',
      track: HARD_TRACK_LABELS[eventType] || '日程',
      caseName: e.caseName || '',
      // 原来读 e.priority / e.location / e.judge / e.startDate / e.time / e.name /
      // e.track——这些字段后端一个都不发，于是 risk 恒为 false（每行都画成
      // amber 的"安全"点）、法院/法官那一行永远不渲染、time-sub 永远是常量字符串。
      risk: eventType === 'deadline_red',
    }
  })
})

// ============================================================
// 2. 今日承诺事项 (Today's Commitments)
// ============================================================
// 案件 id → 案件名/案号 映射：任务只存 caseId，需要从已加载案件里解析真实案件名，
// 避免在卡片上直接暴露原始 UUID。
const caseNameMap = computed(() => {
  const map = new Map()
  for (const c of casesStore.cases || []) {
    if (c.id && c.caseName) map.set(c.id, c)
  }
  return map
})

function resolveCaseName(task) {
  if (!task?.caseId) return ''
  // 降级链（审查 P1-4）：caseNameMap → '重点在办案件'。
  // 任务关联的案件可能不在已加载的首页 50 条内，此时 caseNameMap 未命中就返回空串
  // 会让卡片案件名整行消失（配合 v-if="c.caseName"），必须保留兜底。
  // （中间原本还有一格 task.caseName，但 TaskDto 没有 caseName 字段，
  //  那一格永远走不到，删掉以免误导后来人。）
  return caseNameMap.value.get(task.caseId)?.caseName || '重点在办案件'
}

/** 任务的到期日：dueDate 与 deadline 是同一语义的两个名字，只读一个会漏 */
function taskDueDate(task) {
  return task?.dueDate || task?.deadline || null
}

/**
 * 今日承诺。
 *
 * 原来是自己写 `t.startBucket === 'today' || t.dueDate === today`，和 store 的
 * `todayTasks`（tasksForPerspective 'today'，modules/tasks/utils/taskFilter.ts:73）
 * 已经漂移：漏掉 plannedStartDate 已到的任务、漏掉 deadline 列、
 * 并且把任务页"今日专注"刻意藏起来的推迟任务（deferUntil > today）又显示出来。
 * 首页因此和任务页的"今日"tab 各说各话。直接用 store 的 getter，规则只有一份。
 */
const todayCommitments = computed(() => {
  return tasksStore.todayTasks.map(t => {
    const due = taskDueDate(t)
    return {
      id: t.id,
      title: t.taskName,
      caseName: resolveCaseName(t),
      // Task 没有 category 字段（审查 N10）：案件/个人只按是否关联案件划分
      category: t.caseId ? '案件' : '个人',
      overdue: !!due && due < today.value,
      estimated: t.estimatedMinutes != null,
      task: t,
    }
  })
})

/** 承诺事项的勾选态。todayCommitments 的元素来自 task，completed === 1 即已完成。
 *  显式绑定而不是让浏览器自己翻 DOM，失败时勾会自动回到未完成。 */
function isCommitmentDone(item) {
  return item?.task?.completed === 1 || item?.task?.completed === true
}

async function toggleCommitment(item, event) {
  if (pendingCompletions.value.has(item.id)) return
  pendingCompletions.value.add(item.id)
  try {
    const result = await tasksStore.toggleTask(item.id)
    if (!result.ok) {
      ElMessage.error(result.error || '更新任务失败')
      // 浏览器在 click 时已经把 DOM 的 checked 翻过来了，而失败后
      // 任务状态没变 —— :checked 的两个 vnode 都是 false，Vue 的 patcher
      // 在 prev === next 时**不会重写 DOM prop**。不在这里显式复位的话：
      //   1. 勾永远留在一个还没完成的任务旁，而错误 toast 三秒后就消失；
      //   2. 这一行的 :key 是 c.id，todayCommitments 之后按 todayIndex 重排时
      //      Vue 会搬动同一个 DOM 节点 —— 那个假勾跟着跑到**另一个任务**头上。
      // 这就是为什么光加 :checked 绑定还不够。
      if (event?.target) event.target.checked = isCommitmentDone(item)
    }
  }
  finally { pendingCompletions.value.delete(item.id) }
}
const pendingCompletions = ref(new Set())

// ============================================================
// 3. 等待跟进监视器 (Waitlist Items)
// ============================================================
const waitlistItems = computed(() => {
  const waitingTasks = tasksStore.waitingTasks || []
  return [...waitingTasks].sort((a, b) => (a.followUpDate || '9999').localeCompare(b.followUpDate || '9999')).slice(0, 4).map(t => ({
    id: t.id,
    title: t.taskName,
    elapsedText: followUpLabel(t.followUpDate),
    overdue: t.followUpDate && t.followUpDate < today.value,
    submittedText: t.waitingFor || '等待反馈',
    expectedText: t.followUpDate ? `跟进日 ${shortDate(t.followUpDate)}` : '未设置跟进日',
  }))
})

/** 等待跟进的总数（徽章用它，不是 slice 后的 4） */
const waitlistTotal = computed(() => tasksStore.waitingTasks.length || 0)

function followUpLabel(date) {
  const days = daysUntil(date)
  if (days == null) return '待跟进'
  if (days < 0) return `超期 ${Math.abs(days)} 天`
  return days === 0 ? '今日跟进' : `${days} 天后跟进`
}

/** YYYY-MM-DD → M月D日；解析不出来就原样返回，不要印一个 Invalid Date */
function shortDate(iso) {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(iso || ''))
  if (!match) return String(iso || '')
  return `${Number(match[2])}月${Number(match[3])}日`
}

// ============================================================
// 4. 精力负荷与容量 (Energy & Capacity)
// ============================================================
// 与今日承诺同一份列表（store 的 today 透视），否则"预估负荷"和上面列出来的
// 不是同一批任务。
const totalEstimatedMinutes = computed(() =>
  todayCommitments.value.reduce((sum, c) => sum + Math.max(0, c.task.estimatedMinutes || 0), 0)
)

const committedHours = computed(() => (totalEstimatedMinutes.value / 60).toFixed(1))

// 原来是 `!c.task.estimatedMinutes`，把"预估 0 分钟"也算成未填写，
// 于是刻意填了 0 的任务会让这条提示一直虚报。
const unestimatedCount = computed(() => todayCommitments.value.filter(c => c.task.estimatedMinutes == null).length)
const totalCapacityHours = computed(() => Math.max(0, profileStore.work_hours.end_hour - profileStore.work_hours.start_hour))
const capacityPercent = computed(() => {
  if (!totalCapacityHours.value) return 0
  return Math.max(0, Math.round(Number(committedHours.value) / totalCapacityHours.value * 100))
})

const freeSpaceHours = computed(() => {
  const free = Math.max(0, totalCapacityHours.value - Number(committedHours.value)).toFixed(1)
  return `${free}h`
})

// ============================================================
// 5. 红线与统计指标
// ============================================================
const redlineItems = computed(() => {
    return todayCommitments.value
      .filter(c => c.overdue || taskDueDate(c.task) === today.value)
      .map(c => ({
        id: c.id,
        title: c.title,
        caseTitle: c.caseName || '重点案件',
        timeText: c.overdue ? '已逾期' : '今日到期',
      }))
})

const waitingCount = computed(() => waitlistTotal.value)
const expiringCount = computed(() => redlineItems.value.length || 0)
const hardCount = computed(() => hardScheduleItems.value.length || 0)

const completedTasksCount = computed(() => tasksStore.tasks.filter(t => t.completed === 1).length)
// 原来是 casesStore.cases.length，那是第 1 页（perPage 50）的长度。
// 案件数超过 50 的所，早报/周报和导出的 PNG 里"总案件"永远显示 04，
// 而同一张卡片上的等待数、完成数都是精确值——错的那个反而最显眼。
//
// 第二版改成 casesStore.total，修掉了 04，却引入一个更难看的问题：
// casesStore.total 是后端 count_sql 的结果，而那条 SQL 是**按 this.filter 现拼的**
// （src/stores/cases.ts:137-164），CaseListView 又会就地改这个 filter
// （:836 ?track=、:885 search、:983 setFilter），且从不重置。
// 于是「看板点轨道柱 → 案件列表（已筛选）→ 回首页」这条路一走，
// 早报/周报的总案件显示的是**筛选后的条数**；caseNameMap 也只剩筛选出来的那一页，
// resolveCaseName() 把大多数任务卡片降级成"重点在办案件"。
// 一份能导出 PNG 的报告印着错的所内案件总数。
//
// 现在首页自己拉一次不带任何筛选的 case_stats（后端就是一条
// `SELECT COUNT(*) FROM cases`，commands/cases.rs:292），与共享 store 的 filter
// 彻底脱钩。失败时回落到 store 的值并让横幅说话，不假装是 0。
const casesTotal = ref(null)
const casesTotalError = ref('')
async function loadCasesTotal() {
  try {
    const result = await casyContext.cases.stats()
    if (result.ok && result.data && typeof result.data.total === 'number') {
      casesTotal.value = result.data.total
      casesTotalError.value = ''
    } else casesTotalError.value = result.error || '案件总数读取失败'
  } catch (error) {
    casesTotalError.value = String(error) || '案件总数读取失败'
  }
}
const totalCases = computed(() => (
  casesTotal.value != null ? casesTotal.value : (casesStore.total || casesStore.cases?.length || 0)
))

// 动态智能建议（基于真实任务、绝限与日历数据聚合）
const dynamicRecommendations = computed(() => {
  const recs = []
  const urgentTasks = todayCommitments.value.filter(c => c.overdue || c.task.priority === 'urgent_important')
  if (urgentTasks.length > 0) {
    const c = urgentTasks[0]
    const t = c.task
    recs.push({
      id: `rec-urgent-${t.id}`,
      text: `检测到任务<strong>「${t.taskName}」</strong>（${c.caseName || '重点专案'}）需要处理，建议优先安排推进。`,
      actionLabel: '前往办理',
      targetTask: t,
    })
  }

  const waitingOverdue = tasksStore.waitingTasks.filter(t => t.followUpDate && t.followUpDate <= today.value)
  if (waitingOverdue.length > 0) {
    const w = waitingOverdue[0]
    recs.push({
      id: `rec-wait-${w.id}`,
      text: `外部等待事项<strong>「${w.taskName}」</strong>已到跟进时间，建议核实对方反馈。`,
      actionLabel: '跟进处理',
      targetTask: w,
    })
  }

  if (hardScheduleItems.value.length > 0) {
    const h = hardScheduleItems.value[0]
    recs.push({
      id: `rec-hearing-${h.id}`,
      text: `排期提醒：<strong>「${h.title}」</strong>（${h.time}${h.caseName ? ` · ${h.caseName}` : ''}），建议核对出庭卷宗。`,
      actionLabel: '查看日历',
      targetTask: null,
    })
  }

  if (recs.length === 0) {
    recs.push({
      id: 'rec-clear',
      text: '当前暂无紧急到期任务，各项诉讼事项平稳进行中。可整理卷宗或沉淀知识至专属智库。',
      actionLabel: '前往智库',
      targetTask: null,
    })
  }

  return recs.slice(0, 2)
})

// 审查 P2-1：模板 v-html 里直接调用 sanitizeInlineHtml(rec.text) 会在每次重渲染都重跑 DOMPurify。
// 这里预计算 safeText，仅在推荐列表变化时消毒一次（与 KnowledgeSidebar 的 safeSnippet 同范式）。
const safeRecommendations = computed(() =>
  dynamicRecommendations.value.map(rec => ({ ...rec, safeText: sanitizeInlineHtml(rec.text) }))
)

// AI 自我进化反馈记录
/**
 * 采纳/忽略一条智能建议。
 *
 * 原来是先跳转再记录：record_decision 失败时用户已经被带到新页面，
 * 那条错误 toast 落在完全不相干的视图上，而且建议其实没被记下来。
 * 改成先落库再跳转——一次本地 SQLite 写入，代价可以忽略，
 * 换来"失败就停在原地并且说清楚"。
 */
async function handleRecAction(rec, decision) {
  let decisionRes
  try {
    decisionRes = await casyContext.ai.recordDecision({
      entityType: 'recommendation',
      entityId: rec.id,
      decisionType: 'recommend_today',
      decision: decision,
    })
  } catch (e) {
    // recordDecision 正常走 tauriCallSafe 不抛；抛的是 casyContext.ai 解析失败
    // （插件 Proxy 返回 undefined → TypeError）。修前整段没有任何 try：
    // 异常直接变成 unhandled rejection，"采纳/忽略"两个按钮点了毫无反应，
    // 也没有 toast——而它们是首页智能建议唯一的出口。
    return ElMessage.error(e instanceof Error && e.message ? e.message : '记录决策失败')
  }
  // 后端记录失败时不再虚假提示已采纳/已忽略，也不跳转
  if (!decisionRes.ok) return ElMessage.error(decisionRes.error || '记录决策失败')

  if (decision === 'accept') {
    if (rec.targetTask) {
      openNextActionMatter(rec.targetTask)
    } else if (rec.id.includes('hearing')) {
      go({ path: '/calendar', query: { date: today.value } })
    } else {
      go('/knowledge')
    }
  }
  ElMessage.success(decision === 'accept' ? '已采纳建议' : '已忽略该建议')
}
// 首页不展示任何收件箱数据，因此不再拉 inbox store：
// 之前每次进首页（以及每次 inbox 变更事件）都会白发一次 list_inbox_items，
// 结果没有任何地方读，失败也被 store 吞掉——纯粹的 IPC + SQLite 浪费。
// 收件箱的入口在 /inbox，那里自己会加载。

/** 整页手动刷新。原来只有任务失败时那一处 alert 里有"重试"，
 *  注释里写的"上面的刷新入口"其实不存在（Refresh 图标 import 了却从没用过）——
 *  用户在任何加载失败之外都没有办法主动重拉首页。 */
const refreshing = ref(false)
async function refreshHome() {
  if (refreshing.value) return
  refreshing.value = true
  try {
    await Promise.all([
      tasksStore.loadTasks(),
      casesStore.loadDashboard(),
      casesStore.loadCases(),
      calendarStore.loadEvents(new Date().getFullYear(), new Date().getMonth() + 1),
      loadDeadlineWarnings(),
      loadBrief(),
      // 修前漏了 loadCasesTotal：刷新按钮永远不动"总案件"，
      // 而这一格正是被 CaseListView 筛选污染的那一个。
      loadCasesTotal(),
    ])
    // 修前只查三项（tasks / calendar / brief）。期限预警失败、案件列表失败、
    // 周报失败、案件总数失败时，这一句仍然弹绿色的"首页已刷新"，
    // 而同一块屏幕上还挂着一条 DegradedBanner —— toast 和横幅自相矛盾。
    // 现在把首页真正渲染的每一路都算进去，有一个没成就不说成功。
    const failed = [
      tasksStore.listError && '任务',
      calendarStore.eventsError && '日历',
      briefError && '今日早报',
      deadlineWarningError && '期限预警',
      casesTotalError && '案件总数',
      casesStore.listError && '案件列表',
      weeklyBriefError && '本周复盘',
    ].filter(Boolean)
    if (failed.length === 0) ElMessage.success('首页已刷新')
    else ElMessage.warning(`首页已刷新，但${failed.join('、')}未能更新`)
  } finally {
    refreshing.value = false
  }
}

onUnmounted(observeChanges(casyContext, ['task', 'case', 'calendar'], async () => {
  await Promise.all([
    tasksStore.loadTasks(),
    casesStore.loadDashboard(),
    casesStore.loadCases(),
    calendarStore.loadEvents(new Date().getFullYear(), new Date().getMonth() + 1),
    // 期限预警必须一起刷新：它原先只在 onMounted 跑一次，于是勾掉一个待办之后
    // 页面上其他砖块 80ms 内就变了，这块风险计数还停在挂载时的快照——
    // 同一块屏幕上两个数字互相矛盾。
    loadDeadlineWarnings(),
    loadCasesTotal(),
  ])
  // 早报的**正文**仍按日期失效（不每勾一次就重新生成一份 LLM 报告），
  // 但数据变过就要把 briefStale 点亮：模态框上的指标是实时的，
  // 不标记的话用户会看到同一份报告里两个互相矛盾的数字。
  if (brief.value?.periodStart !== today.value) await loadBrief()
  else if (brief.value) briefStale.value = true
}))
</script>

<template>
  <div class="today-page-container ui-col">
    <!-- ═══ 顶部日期、状态指标与报表入口 ═══ -->
    <header class="today-hero-header ui-row ui-row--top ui-row--between ui-row--wrap">
      <div class="header-left ui-col">
        <p class="today-date">今日工作台</p>
        <h1 class="header-date-title">{{ fullDateDisplay }}</h1>
      </div>

      <div class="header-actions-group ui-row">
        <!-- 手动刷新：加载失败之外，用户也该有办法主动重拉首页 -->
        <button
          class="btn-report-trigger sub ui-row"
          title="重新加载首页数据"
          :disabled="refreshing"
          @click="refreshHome"
        >
          <el-icon :size="16" :class="{ 'is-spinning': refreshing }"><Refresh /></el-icon>
          <span>{{ refreshing ? '刷新中' : '刷新' }}</span>
        </button>

        <!-- 今日早报按钮 -->
        <button
          class="btn-report-trigger ui-row"
          title="打开今日秩序早报/晚报"
          @click="showDailyModal = true"
        >
          <el-icon :size="16"><Reading /></el-icon>
          <span>{{ isMorning ? t('home.greeting_morning') : t('home.greeting_evening') }}</span>
        </button>

        <!-- 周报/周复盘按钮 -->
        <button
          class="btn-report-trigger ui-row"
          title="打开每周复盘与综合分析"
          @click="showWeeklyModal = true"
        >
          <el-icon :size="16"><DataAnalysis /></el-icon>
          <span>{{ isWeekStart ? t('home.greeting_week_start') : t('home.greeting_week_end') }}</span>
        </button>

        <!-- 查看日历 -->
        <button
          class="btn-report-trigger sub ui-row"
          title="前往排期日历"
          @click="go('/calendar')"
        >
          <el-icon :size="16"><Calendar /></el-icon>
          <span>{{ t('home.calendar_shortcut') }}</span>
        </button>
      </div>
    </header>

    <DegradedBanner
      v-if="briefError"
      title="今日早报读取失败"
      :reason="briefError"
      feature="home-daily-brief"
      :dismissible="false"
      :retryable="true"
      alternative="早报弹窗打开后可能为空，可重试或改用「查看日历 / 到期与逾期」概览"
      @retry="loadBrief"
    />

    <!-- 期限预警读失败必须说出来：这个计数为 0 的含义是"今天没有紧急法定期限"，
         而读失败时它同样是 0、同样不上高亮——用户读到的是"我没风险"，
         事实是"没查成"。这是全页面最不能静默的一块砖。 -->
    <DegradedBanner
      v-if="deadlineWarningError"
      title="期限预警读取失败"
      :reason="deadlineWarningError"
      feature="home-deadline-warnings"
      :dismissible="false"
      :retryable="true"
      alternative="上面的计数可能是 0，请前往「日历 · 预测」视图核对真实期限"
      @retry="loadDeadlineWarnings"
    />

    <!-- 案件总数读失败必须说出来。修前 casesStore.listError / statsError
         在首页**一处都没读**：list_cases 一失败，casesStore.total 停在 0，
         早报里印着"总案件 0"——而这个 0 的含义是"没查成"，不是"没有案件"。
         早报/周报都能导出 PNG，一个假的 0 会跟着报告一起发出去。 -->
    <DegradedBanner
      v-if="casesTotalError"
      title="案件总数读取失败"
      :reason="casesTotalError"
      feature="home-cases-total"
      :dismissible="false"
      :retryable="true"
      alternative="报告中的「总案件」可能不准确，请以案件列表页为准"
      @retry="loadCasesTotal"
    />

    <DegradedBanner
      v-if="weeklyBriefError"
      title="本周复盘读取失败"
      :reason="weeklyBriefError"
      feature="home-weekly-brief"
      :dismissible="false"
      :retryable="true"
      alternative="周报弹窗打开后可能为空，可重试"
      @retry="loadWeekly"
    />

    <nav class="today-summary ui-grid" aria-label="今日事项概览">
      <button class="summary-item ui-row" @click="go('/calendar')">
        <span class="summary-icon"><el-icon><Calendar /></el-icon></span>
        <span class="summary-copy"><span class="summary-label">今日日程</span><span class="summary-hint">查看时间安排</span></span>
        <strong class="summary-value">{{ booting ? '—' : hardCount }}</strong>
        <el-icon class="summary-arrow"><ArrowRight /></el-icon>
      </button>
      <button class="summary-item ui-row" :class="{ 'has-urgent': expiringCount > 0 }" @click="go({ name: 'tasks', query: { tab: 'all', metric: 'dueOrOverdue' } })">
        <span class="summary-icon"><el-icon><Finished /></el-icon></span>
        <span class="summary-copy"><span class="summary-label">到期与逾期</span><span class="summary-hint">优先处理截止事项</span></span>
        <strong class="summary-value">{{ booting ? '—' : expiringCount }}</strong>
        <el-icon class="summary-arrow"><ArrowRight /></el-icon>
      </button>
      <button class="summary-item ui-row" @click="go({ name: 'tasks', query: { tab: 'waiting' } })">
        <span class="summary-icon"><el-icon><Waiting /></el-icon></span>
        <span class="summary-copy"><span class="summary-label">等待跟进</span><span class="summary-hint">核实回复与进展</span></span>
        <strong class="summary-value">{{ booting ? '—' : waitingCount }}</strong>
        <el-icon class="summary-arrow"><ArrowRight /></el-icon>
      </button>
      <button
        class="summary-item ui-row"
        :class="{ 'has-urgent': criticalDeadlineCount > 0 }"
        @click="go({ path: '/calendar', query: { view: 'forecast' } })"
      >
        <span class="summary-icon"><el-icon><AlarmClock /></el-icon></span>
        <span class="summary-copy"><span class="summary-label">期限预警</span><span class="summary-hint">{{ criticalDeadlineCount ? '有期限今天到期或已逾期' : 'R1–R4 法定期限' }}</span></span>
        <strong class="summary-value">{{ booting ? '—' : urgentDeadlineCount }}</strong>
        <el-icon class="summary-arrow"><ArrowRight /></el-icon>
      </button>
    </nav>

    <!-- ═══ 主内容区：双栏 8 + 4 架构 (Stitch v4.5) ═══ -->
    <div class="today-grid-layout ui-grid">
      <!-- ── 左侧 8 栏：核心办案执行流 ── -->
      <div class="main-column-left ui-col">
        <!-- 1. Hard Schedule (法庭开庭与硬日程) -->
        <section class="section-block ui-col">
          <div class="section-title-row ui-row ui-row--between">
            <div class="title-with-icon ui-row">
              <el-icon class="icon-primary"><Compass /></el-icon>
              <h2 class="sec-heading">{{ t('home.hard_schedule') }}</h2>
            </div>
            <span class="count-badge">{{ t('home.hard_schedule_count', { count: hardScheduleItems.length }) }}</span>
          </div>

          <UiDataState
            :loading="booting || calendarStore.loading"
            :error="calendarStore.eventsError"
            :count="hardScheduleItems.length"
            empty-title="今日暂无日程"
            empty-description="这里只列今天的庭审、任务和法定期限；更远的排期去日历看"
            action-text="查看日历"
            @retry="refreshHome"
            @create="go('/calendar')"
          >
            <div class="hard-schedule-card-list ui-col">
              <div
                v-for="item in hardScheduleItems"
                :key="item.id"
                class="hard-schedule-row group ui-row"
              >
                <div class="time-col ui-col">
                  <span class="time-text">{{ item.time }}</span>
                  <span class="time-sub" :class="{ 'text-risk': item.risk }">
                    {{ item.risk ? '紧急期限' : item.caseName || '今日排期' }}
                  </span>
                </div>

                <div class="info-col ui-col">
                  <div class="title-line ui-row">
                    <span v-if="item.risk" class="dot-indicator risk"></span>
                    <span v-else class="dot-indicator safe"></span>
                    <strong class="matter-title">{{ item.title }}</strong>
                  </div>
                  <div class="meta-line ui-row">
                    <span class="track-tag">{{ item.track }}</span>
                    <span v-if="item.caseName" class="judge-text">{{ item.caseName }}</span>
                  </div>
                </div>

                <div class="action-col">
                  <button
                    class="btn-icon-jump"
                    title="查看详情"
                    :aria-label="`在日历中查看 ${item.title}`"
                    @click="go({ path: '/calendar', query: { date: item.date } })"
                  >
                    <el-icon><ArrowRight /></el-icon>
                  </button>
                </div>
              </div>
            </div>
          </UiDataState>
        </section>

        <!-- 2. Today's Commitments (今日承诺 / 待办事项) -->
        <section class="section-block ui-col">
          <div class="section-title-row ui-row ui-row--between">
            <div class="title-with-icon ui-row">
              <el-icon class="icon-primary"><Finished /></el-icon>
              <h2 class="sec-heading">{{ t('home.today_commitments') }}</h2>
            </div>
            <span class="count-badge">{{ t('home.commitments_unresolved', { count: todayCommitments.length }) }}</span>
          </div>

          <!-- 任务列表加载失败必须说出来。store 的 loadTasks 原来把 result.ok=false
               整个吞掉，于是这里的所有区块（今日承诺 / 等待跟进 / 紧急到期）
               会和"真的没有任务"渲染成同一副样子——后端一抖，用户读到的
               是"我今天没事做"，而不是"任务没加载出来"。
               不自动重试：observeChanges 会在下一次 task 事件时再拉，
               而用户也可以直接用上面的刷新入口。 -->
          <UiDataState
            :loading="booting || tasksStore.loading"
            :error="tasksStore.listError"
            :count="todayCommitments.length"
            empty-title="今日承诺事项已清空"
            empty-description="今天没有到期的任务；把别的事情排进来，或去任务列表看看全部安排"
            action-text="查看全部任务"
            @retry="refreshHome"
            @create="go({ name: 'tasks', query: { tab: 'all' } })"
          >
            <div class="commitments-list ui-col">
              <div
                v-for="c in todayCommitments"
                :key="c.id"
                class="commitment-item ui-row"
                :class="{ 'is-overdue': c.overdue }"
              >
                <!-- :checked 必须显式绑到任务真实状态上。
                     修前这个 input 没有任何 checked 绑定：浏览器点一下就自己翻了
                     DOM 的 checked 属性，而 Vue 的 patcher 在两个 vnode 里都找不到
                     checked 时**根本不会去碰它**。于是 toggleTask 失败时，
                     ElMessage.error 三秒后消失，勾却永远留在一个还没完成的任务旁。
                     更糟的是这一行的 :key 是 c.id，todayCommitments 之后按
                     todayIndex 重排时 Vue 会搬动同一个 DOM 节点——
                     那个假勾就跟着跑到**另一个任务**头上。 -->
                <input
                  type="checkbox"
                  class="custom-chk"
                  :checked="isCommitmentDone(c)"
                  :aria-label="`完成任务：${c.title}`"
                  :disabled="pendingCompletions.has(c.id)"
                  @click.stop="toggleCommitment(c, $event)"
                />
                <div class="commitment-info ui-col">
                  <div class="commitment-title-row ui-row">
                    <button type="button" class="c-title task-open" @click="openNextActionMatter(c.task)">{{ c.title }}</button>
                    <span v-if="c.overdue" class="badge-overdue">已逾期</span>
                  </div>
                  <span v-if="c.caseName" class="c-case">{{ c.caseName }}</span>
                </div>
                <span class="c-category-chip" :class="c.category.toLowerCase()">
                  {{ c.category }}
                </span>
              </div>
            </div>
          </UiDataState>
        </section>

        <!-- 3. Waitlist (等待跟进 / 外部回执) -->
        <section class="section-block ui-col">
          <div class="section-title-row ui-row ui-row--between">
            <div class="title-with-icon ui-row">
              <el-icon class="icon-discovery"><Waiting /></el-icon>
              <h2 class="sec-heading">{{ t('home.waitlist') }}</h2>
            </div>
            <span class="count-badge">{{ t('home.waitlist_count', { count: waitlistTotal }) }}</span>
          </div>

          <UiDataState
            :loading="booting || tasksStore.loading"
            :error="tasksStore.listError"
            :count="waitlistItems.length"
            empty-title="暂无等待跟进事项"
            empty-description="在任务列表里把事项标记为「等待」，对方反馈到期后会自动回到这里"
            action-text="前往任务列表"
            @retry="refreshHome"
            @create="go({ name: 'tasks', query: { tab: 'waiting' } })"
          >
            <div class="waitlist-grid ui-grid">
              <button type="button"
                v-for="w in waitlistItems"
                :key="w.id"
                class="waitlist-card ui-col"
                @click="go({ name: 'tasks', query: { edit: w.id } })"
              >
                <div class="wl-left-accent"></div>
                <div class="wl-content ui-col">
                  <div class="wl-head ui-row ui-row--top ui-row--between">
                    <strong class="wl-title">{{ w.title }}</strong>
                    <span class="wl-elapsed" :class="{ 'text-risk': w.overdue }">{{ w.elapsedText }}</span>
                  </div>
                  <div class="wl-foot ui-row ui-row--between">
                    <span>{{ w.submittedText }}</span>
                    <span>{{ w.expectedText }}</span>
                  </div>
                </div>
              </button>
            </div>
            <p v-if="waitlistTotal > waitlistItems.length" class="section-more">
              还有 {{ waitlistTotal - waitlistItems.length }} 项在等待，去任务列表看全部
            </p>
          </UiDataState>
        </section>
      </div>

      <!-- ── 右侧 4 栏：重点聚焦、智能建议与精力容量 ── -->
      <div class="side-column-right ui-col">
        <!-- 任务列表读失败时，右栏三块砖必须一起说"没读到"。
             修前它们各自渲染空态：「暂无可立即执行的任务」、
             「当前暂无紧急到期任务，各项诉讼事项平稳进行中」、
             「0.0 / 9h · 0% 负荷 · 9.0h 弹性余量」。
             用户读到的是一个**清闲、零风险的一天**，而事实是任务根本没读出来。
             智能建议那句尤其糟：它主动断言"各项诉讼事项平稳进行中"。
             左侧主区本来就有 tasksStore.listError 的 UiDataState，右栏却自说自话。 -->
        <DegradedBanner
          v-if="tasksStore.listError"
          title="任务数据读取失败"
          :reason="tasksStore.listError"
          feature="home-right-column"
          :dismissible="false"
          :retryable="true"
          alternative="右侧的下一步行动 / 智能建议 / 精力负荷都停在空值，不是真实状态"
          @retry="refreshHome"
        />

        <!-- 1. Focused Next Action 卡片 (高对比度深蓝) -->
        <div class="next-action-card ui-col">
          <div class="na-header ui-row ui-row--between">
            <span class="na-kicker">下一步行动</span>
            <span class="na-code" v-if="displayNextAction.caseCode">{{ displayNextAction.caseCode }}</span>
          </div>

          <h3 class="na-title">{{ displayNextAction.taskName }}</h3>
          <p v-if="displayNextAction.description" class="na-desc">{{ displayNextAction.description }}</p>

          <div class="na-actions">
            <button
              class="btn-na-open"
              @click="openNextActionMatter(displayNextAction)"
            >
              <el-icon><Promotion /></el-icon>
              <span>{{ primaryNextAction ? '查看任务' : '查看任务列表' }}</span>
            </button>
          </div>
        </div>

        <!-- 2. Smart Recommendations (智能建议 / AI) -->
        <div class="smart-recs-card ui-col">
          <div class="recs-head ui-row ui-row--between">
            <div class="recs-title-left ui-row">
              <el-icon class="icon-sparkle"><Sparkles /></el-icon>
              <span class="recs-title">{{ t('home.smart_recs') }}</span>
            </div>
            <span class="recs-ai-tag">待办提醒</span>
          </div>

          <div class="recs-body ui-col">
            <div
              v-for="rec in safeRecommendations"
              :key="rec.id"
              class="rec-item ui-row ui-row--top"
            >
              <span class="rec-dot"></span>
              <div class="rec-content ui-col">
                <p v-html="rec.safeText"></p>
                <div class="rec-actions">
                  <button class="btn-rec-action accept" @click="handleRecAction(rec, 'accept')">{{ rec.actionLabel }}</button>
                  <button class="btn-rec-action dismiss" @click="handleRecAction(rec, 'reject')">忽略</button>
                </div>
              </div>
            </div>
          </div>
        </div>

        <!-- 3. 精力负荷与容量 (Energy & Capacity) -->
        <div class="capacity-meter-card ui-col">
          <div class="cap-head ui-row ui-row--between">
            <span class="cap-title">今日任务预估</span>
            <span class="cap-metric-val">{{ committedHours }} / {{ totalCapacityHours }}h</span>
          </div>

          <div
            class="cap-bar-track"
            role="progressbar"
            :aria-label="`今日任务预估负荷 ${capacityPercent}%`"
            :aria-valuenow="capacityPercent"
            aria-valuemin="0"
            :aria-valuemax="Math.max(100, capacityPercent)"
          >
            <div
              class="cap-bar-fill"
              :style="{ width: `${Math.min(100, capacityPercent)}%` }"
              :class="{ 'cap-over': capacityPercent > 85 }"
            ></div>
          </div>
          <p v-if="unestimatedCount" class="estimate-note">{{ unestimatedCount }} 项任务未填写预估时长</p>
          <!-- 画像读失败时 work_hours 退化成 9–18 默认值，负荷百分比是拿这个默认值算的。
               不说明的话，一个理直气壮显示着的"62% 负荷"可能整条推导链的第一环就是假的。 -->
          <p v-if="profileStore.loadError" class="estimate-note estimate-note--warn">
            律师画像读取失败，工时按默认 9:00–18:00 计算
          </p>

          <div class="cap-foot-info ui-row ui-row--between">
            <span class="cap-free">{{ t('home.capacity_free') }}<strong>{{ freeSpaceHours }}</strong></span>
            <span class="cap-percent">{{ t('home.capacity_percent', { percent: capacityPercent }) }}</span>
          </div>
        </div>
      </div>
    </div>

    <!-- ═══ 弹出式早报模态框 ═══ -->
    <BriefingModal
      v-model:visible="showDailyModal"
      type="daily"
      :style-variant="settingsStore.daily_brief_style || 'gazette'"
      :content="briefContent"
      :loading="briefLoading"
      :stale="briefStale"
      :next-action="displayNextAction"
      :redlines="redlineItems"
      :hearings="hardScheduleItems"
      :metrics="{
        committedHours,
        freeSpaceHours,
        waitingCount,
        completedCount: completedTasksCount,
        totalCases: totalCases,
      }"
      @regenerate="regenerateBrief"
    />

    <!-- ═══ 弹出式周报模态框 ═══
         原来这里既没有 :content 也没有 @regenerate：模态框是个空壳，
         页脚那个"重新生成"按钮 emits 的 regenerate 事件没有任何监听器，
         点下去什么都不会发生。现在接上 get_latest_weekly_summary /
         generate_weekly_summary_cmd（后端一直有，只是前端没接）。 -->
    <BriefingModal
      v-model:visible="showWeeklyModal"
      type="weekly"
      :style-variant="settingsStore.weekly_report_style || 'dossier'"
      :date-range="weeklyDateRange"
      :content="weeklyBriefContent"
      :loading="weeklyBriefLoading"
      :next-action="displayNextAction"
      :redlines="redlineItems"
      :hearings="hardScheduleItems"
      :metrics="{
        committedHours,
        freeSpaceHours,
        waitingCount,
        completedCount: completedTasksCount,
        totalCases: totalCases,
      }"
      @regenerate="regenerateWeeklyBrief"
    />
  </div>
</template>

<style scoped>
/* ═══════════════════════════════════════════════════════════
   Today View (Stitch UI v4.5 Layout & Styling)
   ═══════════════════════════════════════════════════════════ */
.today-page-container {
  max-width: 1280px;
  margin: 0 auto;
  padding: 24px 32px 48px;
  gap: 24px;
}

/* ── 顶部日期与操作栏 ── */
.today-hero-header {
  padding-bottom: 0;
  gap: 20px;
}

.header-left { gap: 8px; }

.header-date-title {
  font-size: 28px;
  line-height: 1.3;
  font-weight: 700;
  color: var(--c-text-heading);
  letter-spacing: 0;
  margin: 0;
}

.today-date { margin: 0; color: var(--c-text-secondary); font-size: 13px; }
/* 修前写 repeat(3, ...)，而这块 nav 里有**四**块 .summary-item
   （今日日程 / 到期与逾期 / 等待跟进 / 期限预警）。第 4 块被 grid 挤到
   隐式第二行，又同时命中下面 `.summary-item + .summary-item` 的左分割线规则
   —— 于是它左边缘多一道旁边什么都没有的竖线，左下角还是方的，
   和卡片的 --c-radius-xl 对不上。任何大于 540px 的宽度下都是这个观感。
   （@container max-width:540px 那一档只修了单列的情形。） */
.today-summary { grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 0; background: var(--c-bg-card); border: 1px solid var(--c-border); border-radius: var(--c-radius-xl); }
.summary-item { gap: 12px; padding: 18px 20px; text-align: left; border: 0; background: transparent; color: var(--c-text); cursor: pointer; min-width: 0; border-radius: var(--c-radius-xl); transition: background var(--motion-fast); }
.summary-item + .summary-item { border-left: 1px solid var(--c-border-light); border-top-left-radius: 0; border-bottom-left-radius: 0; }
.summary-item:hover { background: var(--c-bg-subtle); }
.summary-item:active { background: var(--c-bg-selected); }
.summary-item:focus-visible { outline: 2px solid var(--c-primary); outline-offset: -2px; }
.summary-icon { display: grid; place-items: center; width: 36px; height: 36px; border-radius: var(--c-radius-lg); background: var(--c-primary-light); color: var(--c-primary); font-size: 18px; flex-shrink: 0; }
.summary-copy { gap: 3px; }
.summary-label { font-size: 13px; font-weight: 600; }
.summary-hint { color: var(--c-text-secondary); font-size: 12px; }
.summary-value { margin-left: auto; font-size: 28px; line-height: 1; font-weight: 600; font-variant-numeric: tabular-nums; }
.summary-arrow { color: var(--c-text-secondary); font-size: 13px; }
.has-urgent .summary-icon { color: var(--c-danger); background: var(--c-danger-light); }
.has-urgent .summary-value { color: var(--c-danger); }
@container (max-width: 1000px) { .summary-item { padding: 16px 14px; gap: 10px; } .summary-hint, .summary-arrow { display: none; } }
/* 两列中间档。改成 4 列之后必须有这一档：四块砖在 900px 左右的容器里会被压到
   每格 200px 以下，28px 的数字加 36px 的图标就开始换行。
   两列下 `.summary-item + .summary-item` 那道左分割线要重画——
   第 3、4 块换到第二行，该要的是**上边线**而不是左边线，
   且第 3 块回到卡片左下角，圆角必须还给它。 */
@container (max-width: 900px) {
  .today-summary { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .summary-item:nth-child(3) {
    border-left: 0;
    border-top: 1px solid var(--c-border-light);
    border-bottom-left-radius: var(--c-radius-xl);
  }
  .summary-item:nth-child(4) { border-top: 1px solid var(--c-border-light); }
}
@container (max-width: 540px) {
  .today-summary { grid-template-columns: minmax(0, 1fr); }
  .summary-item { padding: 12px 16px; }
  .summary-item + .summary-item { border-left: 0; border-top: 1px solid var(--c-border-light); border-radius: 0; }
  .summary-value { font-size: 24px; }
  .summary-hint, .summary-arrow { display: block; }
}

.header-actions-group { gap: 10px; }

.btn-report-trigger {
  gap: 6px;
  padding: 7px 14px;
  border-radius: var(--c-radius-md);
  border: 1px solid var(--c-border);
  background: var(--c-bg-card);
  color: var(--c-text);
  font-size: 12.5px;
  font-weight: 600;
  cursor: pointer;
  box-shadow: var(--shadow-sm);
  transition:
    border-color var(--motion-fast) var(--ease-out),
    color var(--motion-fast) var(--ease-out),
    background var(--motion-fast) var(--ease-out),
    box-shadow var(--motion-fast) var(--ease-out);
}

.btn-report-trigger:active { background: var(--c-bg-selected); }
.btn-report-trigger:focus-visible { outline: 2px solid var(--c-primary); outline-offset: 2px; }
.btn-report-trigger:hover {
  border-color: var(--c-primary);
  color: var(--c-primary);
  background: var(--c-primary-light);
}

.btn-report-trigger.sub {
  color: var(--c-text-secondary);
}

/* ── 主栅格布局 (8 + 4 架构) ── */
.today-grid-layout {
  grid-template-columns: 1fr;
  gap: 24px;
}

@container (min-width: 880px) {
  .today-grid-layout {
    grid-template-columns: minmax(0, 1.7fr) minmax(260px, 1fr);
  }
}

/* ── 左栏 ── */
.main-column-left { gap: 24px; }

.section-block { gap: 12px; }
.icon-primary { color: var(--c-primary); font-size: 18px; }
.icon-discovery { color: var(--status-discovery); font-size: 18px; }

.sec-heading {
  font-size: 15px;
  font-weight: 700;
  color: var(--c-text-heading);
  margin: 0;
}

.count-badge {
  font-family: var(--font-family);
  font-size: 12px;
  color: var(--c-text-secondary);
  background: var(--c-bg-subtle);
  padding: 2px 8px;
  border-radius: 4px;
}

/* 1. Hard Schedule */
.hard-schedule-card-list {
  gap: 0;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  overflow: hidden;
  box-shadow: var(--shadow-sm);
}

.hard-schedule-row {
  gap: 0;
  padding: 14px 18px;
  border-bottom: 1px solid var(--c-border-light);
  transition: background var(--motion-fast);
}

.hard-schedule-row:last-child {
  border-bottom: none;
}

.hard-schedule-row:hover {
  background: var(--c-bg-hover);
}

.time-col {
  width: 90px;
  gap: 0;
  padding-right: 14px;
  border-right: 1px solid var(--c-border-light);
  flex-shrink: 0;
}

.time-text {
  font-family: var(--font-mono);
  font-size: 12px;
  font-weight: 700;
  color: var(--c-text);
}

.time-sub {
  font-size: 11px;
  color: var(--slate-gray-light);
  margin-top: 2px;
}

.text-risk {
  color: var(--status-risk) !important;
  font-weight: 600;
}

.info-col {
  flex: 1;
  padding-left: 16px;
  gap: 4px;
}

.dot-indicator {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  flex-shrink: 0;
}

.dot-indicator.risk { background: var(--status-risk); }
.dot-indicator.safe { background: var(--status-warning); }

.matter-title {
  font-size: 13.5px;
  font-weight: 600;
  color: var(--c-text-heading);
}

.meta-line {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--slate-gray-light);
}

.track-tag {
  background: var(--c-primary-light);
  color: var(--c-primary);
  padding: 1px 6px;
  border-radius: 3px;
  font-size: 10.5px;
  font-weight: 600;
}

.action-col {
  margin-left: 8px;
}

.btn-icon-jump {
  background: transparent;
  border: none;
  color: var(--slate-gray-light);
  cursor: pointer;
  padding: 6px;
  border-radius: 4px;
  transition:
    background var(--motion-fast) var(--ease-out),
    color var(--motion-fast) var(--ease-out);
}

.btn-icon-jump:active { background: var(--c-bg-selected); }
.btn-icon-jump:focus-visible { outline: 2px solid var(--c-primary); outline-offset: 2px; border-radius: 4px; }
.btn-icon-jump:hover {
  background: var(--c-bg-subtle);
  color: var(--c-primary);
}

/* 2. Today's Commitments */
.commitments-list {
  gap: 0;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  overflow: hidden;
}

.commitment-item {
  gap: 12px;
  padding: 16px;
  background: var(--c-bg-card);
  border: 0;
  border-bottom: 1px solid var(--c-border-light);
  border-radius: 0;
  box-shadow: none;
  transition: background var(--motion-fast) var(--ease-out);
}

.commitment-item:last-child { border-bottom: 0; }
.commitment-item:hover { background: var(--c-bg-subtle); }

.commitment-item.is-overdue { box-shadow: inset 2px 0 0 var(--status-risk); }

.custom-chk {
  width: 16px;
  height: 16px;
  accent-color: var(--c-primary);
  cursor: pointer;
}

.commitment-info {
  flex: 1;
  gap: 2px;
}

.c-title {
  font-size: 13px;
  font-weight: 500;
  color: var(--c-text);
}

.badge-overdue {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 700;
  background: var(--c-danger-light);
  color: var(--c-danger);
  padding: 1px 5px;
  border-radius: 3px;
}

.c-case {
  font-size: 11.5px;
  color: var(--slate-gray-light);
}

.c-category-chip {
  font-family: var(--font-mono);
  font-size: 10px;
  padding: 2px 7px;
  border-radius: 4px;
  background: var(--c-bg-subtle);
  color: var(--slate-gray-light);
}

.c-category-chip.client {
  background: var(--c-primary-light);
  color: var(--c-primary);
  font-weight: 600;
}

/* 3. Waitlist */
.waitlist-grid {
  grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
}

.waitlist-card {
  gap: 0;
  font: inherit;
  text-align: left;
  cursor: pointer;
  position: relative;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  padding: 12px 14px;
  box-shadow: var(--shadow-sm);
  overflow: hidden;
}

.wl-left-accent {
  position: absolute;
  left: 0;
  top: 0;
  bottom: 0;
  width: 3px;
  background: var(--status-discovery);
}

.wl-content {
  gap: 6px;
  padding-left: 4px;
}

.wl-title {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--c-text-heading);
}

.wl-elapsed {
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--slate-gray-light);
}

.wl-progress-track {
  height: 4px;
  background: var(--c-bg-page);
  border-radius: 2px;
  overflow: hidden;
  margin: 2px 0;
}

.wl-progress-fill {
  height: 100%;
  background: var(--status-discovery);
  border-radius: 2px;
}

.wl-foot {
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--slate-gray-light);
}

/* ── 右栏 (4 栏) ── */
.side-column-right { gap: 20px; }

/* 1. Next Action Card (深蓝高对比度)

   修前这块卡片在三套暗色主题里是"看不见的字"：卡片底色写死 var(--c-primary)，
   而 docket-dark 的 --c-primary 是 #8aafff（浅蓝）、solarized-dark 是 #2AA6D6、
   dark 是 #6487D4 —— .na-title / .na-desc 却各自写死 color: #ffffff。
   实测对比度：docket-dark 2.17:1、solarized-dark 2.79:1、dark 3.52:1，
   全部低于 WCAG AA 的 4.5:1。同一张卡片上的 color: var(--c-primary-contrast)
   反而是对的（8.39 / 6.13 / 5.04），只是子元素把它覆盖掉了。
   现在整块卡片统一只认 --c-primary-contrast，8 套主题逐个有值。 */
.next-action-card {
  background: var(--c-primary);
  color: var(--c-primary-contrast);
  border-radius: var(--c-radius-xl);
  padding: 20px;
  box-shadow: var(--shadow-md);
  gap: 12px;
}

.na-kicker {
  font-family: var(--font-mono);
  font-size: 10px;
  font-weight: 700;
  letter-spacing: 0;
  opacity: 0.85;
}

.na-code {
  font-family: var(--font-mono);
  font-size: 10.5px;
  /* 修前 rgba(255,255,255,.15)：暗色主题下这块代码牌该翻成"墨色罩在浅蓝底上"，
     白罩子只会把底色洗得更浅、和近黑的正文糊在一起。用对比色混出 15% 透明层，
     两套方向都自动对。 */
  background: color-mix(in srgb, var(--c-primary-contrast) 15%, transparent);
  padding: 1px 6px;
  border-radius: 4px;
}

.na-title {
  font-size: 15px;
  font-weight: 700;
  margin: 0;
  line-height: 1.4;
  color: var(--c-primary-contrast);
}

.na-desc {
  font-size: 12px;
  line-height: 1.5;
  opacity: 0.85;
  margin: 0;
  color: var(--c-primary-contrast);
}

.na-actions {
  margin-top: 4px;
}

.btn-na-open {
  width: 100%;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  padding: 8px 14px;
  /* 修前 background:#ffffff + color:var(--c-primary)：暗色主题下白底压 #8aafff
     只有 2.17:1。改成"底色用对比色、文字用主色"，8 套主题都自动成立。 */
  background: var(--c-primary-contrast);
  color: var(--c-primary);
  border: none;
  border-radius: var(--c-radius-md);
  font-size: 12px;
  font-weight: 700;
  cursor: pointer;
  transition:
    opacity var(--motion-fast) var(--ease-out),
    transform var(--motion-fast) var(--ease-out),
    box-shadow var(--motion-fast) var(--ease-out);
  box-shadow: var(--shadow-sm);
}

.btn-na-open:hover {
  /* 不用换背景色：透明度压在"对比色"上，浅色主题变灰、暗色主题变亮，方向都对 */
  opacity: 0.88;
  transform: translateY(-1px);
}

.btn-na-open:active { opacity: 1; transform: translateY(0); }

.btn-na-open:focus-visible { outline: 2px solid var(--c-primary-contrast); outline-offset: 2px; }

/* 2. Smart Recommendations */
.smart-recs-card {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  padding: 16px;
  box-shadow: var(--shadow-sm);
  gap: 12px;
}

.recs-head {
  gap: 0;
  padding-bottom: 8px;
.recs-title-left { gap: 6px; }
  border-bottom: 1px dashed var(--c-border-light);
}

.icon-sparkle {
  color: var(--status-success);
  font-size: 16px;
}

.recs-title {
  font-size: 12.5px;
  font-weight: 700;
  color: var(--c-text-heading);
}

.recs-ai-tag {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 700;
  padding: 1px 5px;
  border-radius: 3px;
  background: var(--c-primary-light);
  color: var(--c-primary);
}

.recs-body { gap: 10px; }

.rec-item { gap: 12px; }

.rec-content { gap: 8px; }

.rec-content p {
  font-size: 12px;
  line-height: 1.5;
  color: var(--c-text-regular);
  margin: 0;
}

.rec-actions {
  display: flex;
  gap: 8px;
}

.btn-rec-action {
  font-size: 11px;
  padding: 4px 10px;
  border-radius: 4px;
  border: 1px solid var(--c-border);
  background: var(--c-bg-card);
  cursor: pointer;
  transition:
    border-color var(--motion-fast) var(--ease-out),
    background var(--motion-fast) var(--ease-out),
    color var(--motion-fast) var(--ease-out);
}

.btn-rec-action:active { background: var(--c-bg-selected); }
.btn-rec-action:focus-visible { outline: 2px solid var(--c-primary); outline-offset: 2px; }
.btn-rec-action.accept {
  color: var(--c-primary);
  border-color: var(--c-primary);
}

.btn-rec-action.accept:hover {
  background: var(--c-primary-light);
}

.btn-rec-action.dismiss:hover {
  background: var(--c-bg-hover);
}

.rec-dot {
  width: 6px;
  height: 5px;
  border-radius: 50%;
  background: var(--status-success);
  margin-top: 6px;
  flex-shrink: 0;
}

.rec-item p {
  font-size: 12px;
  line-height: 1.5;
  color: var(--c-text-regular);
  margin: 0;
}

/* 3. Energy & Capacity */
.capacity-meter-card {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  padding: 16px;
  box-shadow: var(--shadow-sm);
  gap: 10px;
}

.cap-title {
  font-size: 12.5px;
  font-weight: 700;
  color: var(--c-text-heading);
}

.cap-metric-val {
  font-family: var(--font-mono);
  font-size: 12px;
  font-weight: 700;
  color: var(--c-primary);
}

.cap-bar-track {
  height: 6px;
  background: var(--c-bg-page);
  border-radius: 3px;
  overflow: hidden;
}

.cap-bar-fill {
  height: 100%;
  background: var(--c-primary);
  border-radius: 3px;
  transition: width 0.4s ease;
}

.cap-bar-fill.cap-over {
  background: var(--status-warning);
}
.section-empty { gap: 12px; padding: 22px 18px; color: var(--c-text-secondary); font-size: 13px; background: var(--c-bg-card); border: 1px dashed var(--c-border-strong); border-radius: var(--c-radius-lg); }
.section-empty button { gap: 6px; border: 0; background: transparent; color: var(--c-primary); font-size: 13px; cursor: pointer; padding: 4px 0; }
.task-open { border: 0; background: transparent; padding: 0; text-align: left; cursor: pointer; font: inherit; color: inherit; }
.task-open:hover { color: var(--c-primary); }
.commitment-info, .info-col, .main-column-left, .side-column-right { min-width: 0; }
.matter-title, .c-title, .wl-title, .na-title { overflow-wrap: anywhere; }
.section-title-row { gap: 0; }
.na-header { gap: 0; }
.cap-head { gap: 0; }
.title-line, .meta-line, .commitment-title-row, .wl-head, .wl-foot, .cap-foot-info { flex-wrap: wrap; }
.wl-head, .wl-foot { gap: 8px; }
.estimate-note { margin: 0; font-size: 12px; color: var(--c-warning); }
.next-action-card { background: var(--c-primary-light); color: var(--c-text); border: 1px solid var(--c-border); box-shadow: none; border-left: 3px solid var(--c-primary); border-radius: 8px; }
.na-title { color: var(--c-text-heading); }
.na-desc { color: var(--c-text-regular); opacity: 1; }
.na-kicker { color: var(--c-primary); font-size: 12px; opacity: 1; }
.btn-na-open { background: var(--c-primary); color: var(--c-primary-contrast); }
.btn-na-open:hover { background: var(--c-primary-hover); }
.smart-recs-card, .capacity-meter-card { background: transparent; border: 0; border-top: 1px solid var(--c-border); border-radius: 0; box-shadow: none; padding: 16px 0; }


.cap-foot-info {
  gap: 0;
  font-size: 11px;
  color: var(--slate-gray-light);
}

.cap-free strong {
  color: var(--c-text);
}

/* ── 顶部刷新按钮 ── */
.is-spinning { animation: home-spin 0.9s linear infinite; }
@keyframes home-spin { to { transform: rotate(360deg); } }
.btn-report-trigger:disabled { opacity: 0.6; cursor: progress; }

/* ── 等待跟进："还有 N 项" 提示 ── */
.section-more { margin: 10px 2px 0; font-size: 12px; color: var(--c-text-secondary); }

/* 画像读失败时按默认工时计算的告警，比"未填写预估"更值得注意 */
.estimate-note--warn { color: var(--c-warning); }
</style>