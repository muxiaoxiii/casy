<script setup>
import { useReturnOrigin } from '../../../composables/useReturnOrigin'
import { taskPlanLabel } from '../../../shared/utils/taskSchedule'
import { ref, reactive, computed, onMounted, onUnmounted, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { casyContext } from '../../../core/plugin/context'
import { todayLocalISO } from '../../../shared/utils/date'
import CaseFilesPanel from '../components/CaseFilesPanel.vue'
import CasePersonsPanel from '../../persons/components/CasePersonsPanel.vue'
import WhiteboardEntry from '../../whiteboard/components/WhiteboardEntry.vue'
import { ElMessage } from 'element-plus'
import { confirmAction } from '../../../shared/composables/useConfirmAction'
import {
  ArrowLeft, Edit, Calendar, Finished, Document,
  Folder, Collection, Clock, Warning, Check,
  Plus, CaretRight, Connection, Timer, Lock, CircleCheck, Fold, Expand
} from '../../../shared/icons'
import {
  CIVIL_STATUS_LABELS,
  INVALIDATION_STATUS_LABELS,
  ADMIN_STATUS_LABELS,
} from '../../../types'
import { joinAttorneys } from '../../../core/caseNormalize'
import EmptyState from '../../../shared/components/EmptyState.vue'
import AddRelationDialog from '../components/AddRelationDialog.vue'
import CaseWizard from '../components/CaseWizard.vue'
import CaseAttributes from '../components/CaseAttributes.vue'
import ProcedureBoard from '../components/ProcedureBoard.vue'
import CaseSourceRecords from '../components/CaseSourceRecords.vue'

const route = useRoute()
const router = useRouter()

// ============================================================
// 状态
// ============================================================
const caseData = ref(null)
const loading = ref(false)
const loadError = ref('')
// 分区读取失败（审查 N10）：子加载器失败不得渲染成空列表，集中到一条可重试的错误条
const sectionErrors = ref([])
function noteSectionError(message) {
  if (!sectionErrors.value.includes(message)) sectionErrors.value = [...sectionErrors.value, message]
}
const tasks = ref([])
const hearings = ref([])
const timeline = ref([])
const knowledge = ref([])
const files = ref([])
const relatedCases = ref([])
const validTabs = ['overview','hearings','tasks','tracks','files','persons','whiteboard','timeline','fields']
// overview | hearings | tasks | tracks | files | persons | whiteboard | timeline | fields
const activeTab = ref(validTabs.includes(route.query.tab) ? route.query.tab : (localStorage.getItem('casy_case_detail_last_tab') || 'overview'))

// 编辑状态
const editingGoal = ref(false)
const goalInput = ref('')

// 庭审弹窗与表单
const showHearingDialog = ref(false)
const hearingForm = ref({
  id: '',
  hearingName: '开庭/口审',
  hearingDate: '',
  court: '',
  venue: '',
  judges: '',
  caseLevel: '',
  contactInfo: '',
  actualStatus: '未开',
  lifecycleStatus: 'scheduled',
  changeReason: '',
})
/** 编辑中的开庭原值快照：用于判断本次保存是否构成改期/状态迁移 */
const editingHearingSnapshot = ref(null)

// 关联案件弹窗
const showAddRelationDialog = ref(false)
const showRelatedWizard = ref(false)
const relatedInitial = computed(() => {
  const c = caseData.value || {}
  return {
    clientName:c.clientName || '', opponentName:c.opponentName || '', ourRole:c.ourRole || '', opponentRole:c.opponentRole || '',
    patentName:c.patentName || '', patentAppNo:c.patentAppNo || '', attorneys:c.attorneys || [],
    track:c.track || 'civil_tort', caseRoute:c.caseRoute || '民事诉讼',
    relatedCases:[{caseId:String(caseId.value),relationType:'cross_reference',label:c.caseName || ''}],
  }
})
async function createRelated(data) {
  const result = await casyContext.cases.create(data)
  if (result.ok) {
    ElMessage.success('关联案件已创建')
    await loadRelations()
    router.push({name:'case-detail',params:{id:result.data.id}})
  }
  return result
}

// ============================================================
// 计算属性
// ============================================================
const caseId = computed(() => route.params.id)

const caseTypeLabel = computed(() => {
  const types = {
    computational: '计算型',
    exploratory: '探索型',
    growth: '成长型',
  }
  return types[typeMetrics.value?.caseType] || '待评估'
})

const trackBadges = computed(() => {
  if (!caseData.value) return []
  const badges = []
  const routeStr = caseData.value.caseRoute || ''

  if ((routeStr.includes('专利无效') || caseData.value.invalidationStatus) && caseData.value.invalidationStatus) {
    badges.push({
      track: '专利无效轨',
      status: caseData.value.invalidationStatus,
      label: INVALIDATION_STATUS_LABELS[caseData.value.invalidationStatus] || caseData.value.invalidationStatus,
      tagClass: 'tag purple',
    })
  }

  if ((routeStr.includes('民事诉讼') || caseData.value.civilStatus) && caseData.value.civilStatus) {
    badges.push({
      track: '民事诉讼轨',
      status: caseData.value.civilStatus,
      label: CIVIL_STATUS_LABELS[caseData.value.civilStatus] || caseData.value.civilStatus,
      tagClass: 'tag blue',
    })
  }

  if ((routeStr.includes('行政诉讼') || caseData.value.adminStatus) && caseData.value.adminStatus) {
    badges.push({
      track: '行政诉讼轨',
      status: caseData.value.adminStatus,
      label: ADMIN_STATUS_LABELS[caseData.value.adminStatus] || caseData.value.adminStatus,
      tagClass: 'tag amber',
    })
  }

  return badges
})

const smartTags = computed(() => {
  if (!caseData.value) return []
  const tags = []
  const allTracks = new Set()
  if (caseData.value.track) allTracks.add(caseData.value.track)
  if (caseData.value.rawTrack) allTracks.add(caseData.value.rawTrack)
  
  let hasCivil = false
  let hasCriminal = false
  
  const checkTrack = (t) => {
    if (!t) return
    const tl = t.toLowerCase()
    if (tl.includes('civil') || tl.includes('民事')) hasCivil = true
    if (tl.includes('criminal') || tl.includes('刑事')) hasCriminal = true
  }
  
  checkTrack(caseData.value.track)
  checkTrack(caseData.value.rawTrack)
  
  relatedCases.value.forEach(rc => {
    if (rc.track) {
      allTracks.add(rc.track)
      checkTrack(rc.track)
    }
  })
  
  if (allTracks.size > 1 || relatedCases.value.length > 0) {
    tags.push({ label: '多轨并行', class: 'tag gradient-purple' })
  }
  if (hasCivil && hasCriminal) {
    tags.push({ label: '民刑交织', class: 'tag gradient-red' })
  }
  
  return tags
})

const taskStats = computed(() => {
  const total = tasks.value.length
  const completed = tasks.value.filter(t => t.completed).length
  const pending = tasks.value.filter(t => !t.completed).length
  const overdue = tasks.value.filter(t => {
    if (t.completed) return false
    const due = t.dueDate || t.deadline
    // 时区（审查 P1-2）：原本按 UTC 取"今天"，东八区凌晨窗口内逾期计数偏一天。
    return due && due < todayLocalISO()
  }).length

  return { total, completed, pending, overdue }
})

/** 进度环的扇形角度。total 为 0 时给 0%（不是 100%：一个没有任务的案件
    "推进率 100%" 比 "0%" 更容易让人误解）。 */
const donutPercent = computed(() => {
  if (!taskStats.value.total) return 0
  return Math.round((taskStats.value.completed / taskStats.value.total) * 100)
})

/** 环的背景走内联 style：conic-gradient 的停止点是个运行时值，
   没法用一个静态 class 表达。颜色部分仍然全部是 token，不掺 hex。 */
const donutStyle = computed(() => ({
  background: `conic-gradient(var(--c-primary) ${donutPercent.value}%, var(--gray-200) 0)`,
}))

const nextAction = computed(() => {
  return tasks.value.find(t => !t.completed && t.blocked === 0 && t.taskType === 'action') || null
})

// 顺序项目统计
const sequentialTasks = computed(() => {
  return tasks.value.filter(t => t.sequential).sort((a, b) => a.sequenceOrder - b.sequenceOrder)
})

const sequentialTotalCount = computed(() => sequentialTasks.value.length)
const sequentialCompletedCount = computed(() => sequentialTasks.value.filter(t => t.completed).length)

const sequentialCompletionRate = computed(() => {
  if (sequentialTotalCount.value === 0) return 0
  return Math.round((sequentialCompletedCount.value / sequentialTotalCount.value) * 100)
})

// 案件类型差异化指标
const typeMetrics = ref(null)

/** 后端 CaseTypeMetrics = { caseId, caseType, metrics: {...} }
 *  （commands/cases.rs:282，bindings.ts:103）。五个指标值全在 .metrics 底下，
 *  caseType 才是顶层字段。原来这里直接读 typeMetrics.onTimeRate，
 *  于是卡片恒显示「按时完成率 — / 逾期项 0 / 阶段推进 0 次 / 顺序解锁 0/0」——
 *  比不显示更糟：那是一张理直气壮告诉你"这个案件没有逾期项"的假报表。 */
const metricsValues = computed(() => {
  const m = typeMetrics.value?.metrics
  return m && typeof m === 'object' ? m : {}
})

const metricsCaseType = computed(() => {
  const t = typeMetrics.value?.caseType || 'generic'
  return ['computational', 'exploratory', 'growth'].includes(t) ? t : 'generic'
})

const metricsTypeLabel = computed(() => {
  const labels = { computational: '计算型', exploratory: '探索型', growth: '成长型', generic: '通用' }
  return labels[metricsCaseType.value]
})

function percentText(v) {
  if (v == null) return '—'
  const p = v <= 1 ? v * 100 : v
  return `${Math.round(p)}%`
}

// ============================================================
// 数据加载
// ============================================================
let detailLoad = 0
async function loadCaseData() {
  const request = ++detailLoad
  loading.value = true;loadError.value=''
  sectionErrors.value = []
  try {
  caseData.value = null
  tasks.value = []; hearings.value = []; timeline.value = []; knowledge.value = []; files.value = []; relatedCases.value = []; typeMetrics.value = null
  await loadCase()
  if (request !== detailLoad || !caseData.value) return
  await Promise.all([
    loadHearings(),
    loadTasks(),
    loadTimeline(),
    loadKnowledge(),
    loadFiles(),
    loadTypeMetrics(),
    loadRelations(),
  ])
  }catch(error){if(request===detailLoad)loadError.value=String(error)}
  finally {if (request === detailLoad) loading.value = false}
}

async function loadTypeMetrics() {
  const id = caseId.value; const request = detailLoad
  const result = await casyContext.cases.caseTypeMetrics(id)
  if (id !== caseId.value || request !== detailLoad) return
  if (result.ok && result.data) {
    typeMetrics.value = result.data
  } else {
    typeMetrics.value = null
    noteSectionError(result.error || '案件类型指标读取失败')
  }
}

async function loadCase() {
  const id = caseId.value; const request = detailLoad
  const result = await casyContext.cases.get(id)
  if (id !== caseId.value || request !== detailLoad) return
  if (result.ok) {
    caseData.value = result.data
    goalInput.value = result.data.caseGoal || ''
    loadError.value = ''
  } else {
    // 刷新失败**不能**把已经渲染好的案件清空。
    //
    // case:updated 事件（别的视图或 AI 工具刚保存过）会走这里。
    // 原来失败时无条件 `caseData.value = null`，于是每个 `v-if="caseData"`
    // 的 pane 全部消失，只剩一条没有重试按钮的错误横幅——一次瞬时的
    // 数据库锁 / IPC 超时就能把整个详情页打成白板。
    // 首次加载时 caseData 本来就是 null，不赋值也一样，所以这里什么都不做。
    loadError.value = result.error || '案件不存在或无法读取'
  }
}

/** 开庭变更链（A1）：audit_events 里 hearing_updated 的 before/after/reason */
const hearingAudits = ref([])
const expandedAuditId = ref('')

/** 开庭提醒作业（H3） */
const hearingReminderJobs = ref([])

async function loadHearingReminderJobs() {
  const id = caseId.value; const request = detailLoad
  const result = await casyContext.cases.hearingReminderJobs(id)
  if (id !== caseId.value || request !== detailLoad) return
  if (result.ok) hearingReminderJobs.value = result.data || []
}

async function loadHearingAudits() {
  const id = caseId.value; const request = detailLoad
  const result = await casyContext.cases.entityAuditEvents(id, 'hearing_updated')
  if (id !== caseId.value || request !== detailLoad) return
  if (result.ok) hearingAudits.value = result.data || []
}

/** 某条开庭的变更链（按 hearingId 匹配 payload） */
function auditChainOf(hearingId) {
  return hearingAudits.value
    .filter(item => item.payload?.hearingId === hearingId)
    .slice()
    .sort((a, b) => String(b.createdAt).localeCompare(String(a.createdAt)))
}

async function loadHearings() {
  const id = caseId.value; const request = detailLoad
  const result = await casyContext.cases.listHearings(id)
  if (id !== caseId.value || request !== detailLoad) return
  if (result.ok) {
    hearings.value = result.data || []
  } else noteSectionError(result.error || '开庭排期读取失败')
  await loadHearingAudits()
  await loadHearingReminderJobs()
}

async function loadTasks() {
  const id = caseId.value; const request = detailLoad
  const result = await casyContext.tasks.list({ caseId: id })
  if (id !== caseId.value || request !== detailLoad) return
  if (result.ok) {
    tasks.value = result.data || []
  } else noteSectionError(result.error || '案件任务读取失败')
}

async function loadTimeline() {
  const id = caseId.value; const request = detailLoad
  const result = await casyContext.cases.timeline(id)
  if (id !== caseId.value || request !== detailLoad) return
  if (result.ok) {
    timeline.value = result.data || []
  } else noteSectionError(result.error || '动态轨迹读取失败')
}

async function loadRelations() {
  const id = caseId.value; const request = detailLoad
  const result = await casyContext.cases.relations(id)
  if (id !== caseId.value || request !== detailLoad) return
  if (result.ok) {
    relatedCases.value = result.data || []
  } else noteSectionError(result.error || '关联案件读取失败')
}

async function handleRelationAdded() {
  // 当添加关系并且可能合并数据后，重新加载关联关系以及可能受影响的列表（文件、任务等）
  loadRelations()
  loadFiles()
  loadTasks()
  loadHearings()
}

async function loadKnowledge() {
  const id = caseId.value; const request = detailLoad
  knowledge.value = []
  if (!caseData.value || caseData.value.id !== id) return
  const searchTerms = [...new Set([caseData.value.caseName, caseData.value.clientName].filter(Boolean))]
  const results = await Promise.all(searchTerms.map(term => casyContext.knowledge.search(term)))
  if (id !== caseId.value || request !== detailLoad) return
  const failed = results.find(result => !result.ok)
  if (failed) { noteSectionError(failed.error || '关联知识读取失败'); return }
  knowledge.value = [...new Map(results.flatMap(result => result.data || []).map(item => [item.id, item])).values()]

}

async function loadFiles() {
  const id = caseId.value; const request = detailLoad
  const result = await casyContext.files.list(id)
  if (id !== caseId.value || request !== detailLoad) return
  if (result.ok) {
    files.value = result.data || []
  } else noteSectionError(result.error || '卷宗文件读取失败')
}

// ============================================================
// 操作
// ============================================================
const goBack = useReturnOrigin(() => ({ name: 'cases', query: { caseId: caseId.value } }))

async function saveGoal() {
  if (!caseData.value) return
  const id = caseId.value; const goal = goalInput.value
  const result = await casyContext.cases.update(id, { caseGoal: goal })
  if (id !== caseId.value) return
  if (result.ok) {
    caseData.value.caseGoal = goal
    editingGoal.value = false
    ElMessage.success('案件目标已保存')
  } else ElMessage.error(result.error || '案件目标保存失败')
}

// 庭审 CRUD 操作
function openAddHearing() {
  editingHearingSnapshot.value = null
  hearingForm.value = {
    id: '',
    hearingName: '第' + (hearings.value.length + 1) + '次开庭 / 口审',
    hearingDate: '',
    court: caseData.value?.court || '',
    venue: '',
    judges: caseData.value?.judgePanel || '',
    caseLevel: caseData.value?.caseLevel || '',
    contactInfo: caseData.value?.clerk || '',
    actualStatus: '未开',
  lifecycleStatus: 'scheduled',
  changeReason: '',
  }
  showHearingDialog.value = true
}

function openEditHearing(h) {
  editingHearingSnapshot.value = { hearingDate: h.hearingDate, lifecycleStatus: h.lifecycleStatus || (h.actualStatus==='已开'?'held':'scheduled') }
  hearingForm.value = {
    id: h.id,
    hearingName: h.hearingName || h.hearingRecord || '开庭/口审',
    hearingDate: h.hearingDate,
    court: h.court || '',
    venue: h.venue || '',
    judges: h.judges || '',
    caseLevel: h.caseLevel || '',
    contactInfo: h.contactInfo || '',
    actualStatus: h.actualStatus || '未开',
    lifecycleStatus: h.lifecycleStatus || (h.actualStatus==='已开'?'held':'scheduled'),
    // 预填已有的通知/决定依据。原先恒为 ''，而保存时又会把这个空串原样提交，
    // 后端据此把已记录的依据清空——用户既看不见自己正在覆盖什么，也无从恢复。
    changeReason: h.changeReason || '',
  }
  showHearingDialog.value = true
}

const hearingSaving = ref(false)
/** 开庭列表筛选（H1：OA 开庭信息页按案件/法庭/阶段筛选 + 折叠） */
const hearingFilter = reactive({ status: '', stage: '', keyword: '', upcomingOnly: false })
const hearingCollapsed = ref(false)
const hearingStageChoices = computed(() => {
  const set = new Set()
  for (const h of hearings.value) if (h.caseLevel) set.add(h.caseLevel)
  return [...set]
})
const filteredHearings = computed(() => {
  const kw = hearingFilter.keyword.trim().toLowerCase()
  return hearings.value.filter((h) => {
    if (hearingFilter.status && (h.lifecycleStatus || (h.actualStatus === '已开' ? 'held' : 'scheduled')) !== hearingFilter.status) return false
    if (hearingFilter.stage && h.caseLevel !== hearingFilter.stage) return false
    if (hearingFilter.upcomingOnly && h.actualStatus === '已开') return false
    if (kw) {
      const haystack = [h.hearingName, h.hearingRecord, h.court, h.venue, h.judges, h.caseLevel, h.changeReason].filter(Boolean).join(' ').toLowerCase()
      if (!haystack.includes(kw)) return false
    }
    return true
  })
})

/** 开庭 T-N 倒计时（H3） */
function hearingCountdown(hearingDate) {
  if (!hearingDate) return ''
  const target = new Date(String(hearingDate).replace(' ', 'T'))
  if (Number.isNaN(target.getTime())) return ''
  const days = Math.ceil((target.getTime() - Date.now()) / 86400000)
  if (days < 0) return `已过去 ${-days} 天`
  if (days === 0) return '今天'
  return `还有 ${days} 天`
}

const REMINDER_STATUS_LABELS = {
  pending: '待发送', synced: '已同步', sent: '已发送', delivered: '已送达',
  read: '已读', sync_failed: '同步失败', delivery_unknown: '送达状态未知',
  cancelled: '已取消', dead_lettered: '已搁置',
}

/** 某开庭的提醒回执摘要（H3：改期后原提醒被取消，这里要看得见） */
function reminderSummaryOf(hearingId) {
  const jobs = hearingReminderJobs.value.filter((job) => job.hearingId === hearingId)
  if (!jobs.length) return null
  const sent = jobs.filter((job) => ['sent', 'delivered', 'read', 'synced'].includes(job.status))
  const cancelled = jobs.filter((job) => job.status === 'cancelled')
  const pending = jobs.filter((job) => job.status === 'pending')
  const failed = jobs.filter((job) => ['sync_failed', 'dead_lettered'].includes(job.status))
  const detail = jobs
    .slice()
    .sort((a, b) => String(a.scheduledAt).localeCompare(String(b.scheduledAt)))
    .map((job) => `${job.offsetSnapshot || job.scheduledAt.slice(0, 10)} · ${REMINDER_STATUS_LABELS[job.status] || job.status}${job.channel ? `（${job.channel}）` : ''}`)
  return { total: jobs.length, sent: sent.length, cancelled: cancelled.length, pending: pending.length, failed: failed.length, detail }
}

/** 开庭阶段候选项（OA 2.1.3 起阶段允许自由输入，这里给常用值 + 允许手输） */
const hearingStageOptions = ['一审', '二审', '再审', '发回重审', '执行', '证据交换', '庭前会议', '口头审理']

async function saveHearing() {
  if(hearingSaving.value)return
  const idCase=caseId.value
  const form={...hearingForm.value}
  if (!form.hearingDate) {
    ElMessage.warning('请选择开庭/口审时间')
    return
  }
  // 延期/取消是有法律效力的状态迁移：必须有依据，不能凭印象勾选
  if (['postponed','cancelled'].includes(form.lifecycleStatus) && !form.changeReason?.trim()) {
    ElMessage.warning('标记延期或取消需要填写通知/决定依据')
    return
  }
  const scheduleChanged = form.id
    ? (form.hearingDate !== editingHearingSnapshot.value?.hearingDate || form.lifecycleStatus !== editingHearingSnapshot.value?.lifecycleStatus)
    : form.lifecycleStatus !== 'scheduled'
  hearingSaving.value=true
  try {
  if (form.id) {
    const res = await casyContext.cases.updateHearing(form.id, {
      hearingName: form.hearingName,
      hearingDate: form.hearingDate,
      court: form.court,
      venue: form.venue,
      judges: form.judges,
      caseLevel: form.caseLevel,
      contactInfo: form.contactInfo,
      actualStatus: form.lifecycleStatus==='held'?'已开':'未开',
      lifecycleStatus: form.lifecycleStatus,
      changeReason: form.changeReason,
    })
    if(idCase!==caseId.value)return
    if (res.ok) {
      ElMessage.success('庭审排期已更新')
      if (scheduleChanged) {
        ElMessage.info('原日期的待发送提醒已作废，系统会按新排期重建提醒')
      }
      showHearingDialog.value = false
      await loadHearings()
      await loadCase()
      await loadTimeline()
    } else {
      ElMessage.error(res.error || '更新失败')
    }
  } else {
    const res = await casyContext.cases.createHearing({
      caseId: idCase,
      hearingName: form.hearingName,
      hearingDate: form.hearingDate,
      court: form.court,
      venue: form.venue,
      judges: form.judges,
      caseLevel: form.caseLevel,
      contactInfo: form.contactInfo,
      actualStatus: form.lifecycleStatus==='held'?'已开':'未开',
      lifecycleStatus: form.lifecycleStatus,
      changeReason: form.changeReason,
    })
    if(idCase!==caseId.value)return
    if (res.ok) {
      ElMessage.success('已添加开庭/口审排期')
      showHearingDialog.value = false
      await loadHearings()
      await loadCase()
      await loadTimeline()
    } else {
      ElMessage.error(res.error || '创建失败')
    }
  }
  } finally {hearingSaving.value=false}
}

async function deleteHearing(h) {
  // 确认框没能打开要点出来：删庭审记录不可撤销，静默返回会让用户以为已经删了。
  if (!await confirmAction('删除这条庭审记录？此操作不能撤销。', '确认删除', {
    type: 'warning', failureHint: '删除确认未能打开，请重试',
  })) return
  const res = await casyContext.cases.deleteHearing(h.id)
  if (res.ok) {
    ElMessage.success('庭审记录已删除')
    await loadHearings()
  } else {
    ElMessage.error(res.error || '删除失败')
  }
}

async function toggleHearingStatus(h) {
  const nextStatus = h.actualStatus === '已开' ? '未开' : '已开'
  const res = await casyContext.cases.updateHearing(h.id, { actualStatus: nextStatus })
  if (res.ok) {
    h.actualStatus = nextStatus
    h.lifecycleStatus = nextStatus==='已开'?'held':'scheduled'
    ElMessage.success(`开庭状态已变更为: ${nextStatus}`)
  }
}


async function toggleTaskComplete(task) {
  const result = await casyContext.tasks.toggle(task.id)
  if (result.ok) {
    task.completed = task.completed ? 0 : 1
    ElMessage.success(task.completed ? '已完成' : '已恢复')
    if (task.completed && task.sequential) {
      await unlockNextTask(task)
    }
    await loadTasks()
  } else ElMessage.error(result.error || '更新任务失败')
}

async function unlockNextTask(completedTask) {
  const nextTask = tasks.value.find(t =>
    t.caseId === caseId.value &&
    t.sequential &&
    t.blocked &&
    t.sequenceOrder > completedTask.sequenceOrder
  )

  if (nextTask) {
    // 后端失败时不得本地置 blocked=0 或提示成功——校验 res.ok 后再更新本地。
    const res = await casyContext.tasks.update({
      id: nextTask.id,
      blocked: 0,
    })
    if (!res.ok) return ElMessage.error(res.error || '解锁后续步骤失败')
    nextTask.blocked = 0
    ElMessage.success(`已解锁后续步骤：${nextTask.taskName}`)
  }
}

function openTaskEdit(task) {
  router.push({ name: 'tasks', query: { edit: task.id } })
}

function addNewTask() {
  router.push({ name: 'tasks', query: { capture: 'task', caseId: caseId.value } })
}

function formatDate(dateStr) {
  if (!dateStr) return ''
  const date = new Date(dateStr)
  return date.toLocaleDateString('zh-CN', { month: 'short', day: 'numeric' })
}

/** C2：Tab 分组（概览 / 进程 / 资料 / 关系）——9 个平铺 tab 无分组时认知负担高 */
const tabGroups = computed(() => [
  { label: '概览', tabs: [{ key: 'overview', label: '项目总览' }] },
  {
    label: '进程',
    tabs: [
      { key: 'hearings', label: '开庭口审', count: hearings.value.length },
      { key: 'tasks', label: '任务待办', count: tasks.value.length },
      { key: 'tracks', label: '程序事项' },
      { key: 'timeline', label: '动态轨迹', count: timeline.value.length },
    ],
  },
  {
    label: '资料',
    tabs: [
      { key: 'files', label: '案卷', count: files.value.length },
      { key: 'whiteboard', label: '事实白板' },
      { key: 'fields', label: '全量属性' },
    ],
  },
  { label: '关系', tabs: [{ key: 'persons', label: '实体对象' }] },
])

let unsubscribeUpdated = null
onMounted(() => {
  loadCaseData()
  unsubscribeUpdated = casyContext.on('case:updated', (payload) => {
    const p = payload || {}
    if (!p.id || p.id === caseId.value) {
      loadTimeline()
      loadCase()
      loadHearings()
    }
  })
})

watch(caseId, () => {
  showHearingDialog.value = false; showAddRelationDialog.value = false; showRelatedWizard.value = false; editingGoal.value = false
  loadCaseData()
})
/** C2：记住上次使用的 tab（无 URL 参数时恢复，避免每次进案件都回到总览） */
const LAST_TAB_KEY = 'casy_case_detail_last_tab'
const rememberedTab = validTabs.includes(localStorage.getItem(LAST_TAB_KEY) || '') ? localStorage.getItem(LAST_TAB_KEY) : ''
watch(activeTab, tab => { try { localStorage.setItem(LAST_TAB_KEY, tab) } catch { /* 隐私模式下忽略 */ } })
watch(() => route.query.tab, tab => { activeTab.value = validTabs.includes(tab) ? tab : (rememberedTab || 'overview') })
watch(activeTab, tab => {if(route.query.tab!==tab)router.replace({query:{...route.query,tab}});if(tab==='timeline')void loadTimeline()})

onUnmounted(() => {
  ++detailLoad
  if (unsubscribeUpdated) unsubscribeUpdated()
})
</script>

<template>
  <div class="case-detail-container" v-loading="loading">
    <!-- 顶部返回导航 -->
    <div class="detail-header">
      <button class="btn-back" @click="goBack">
        <el-icon :size="14"><ArrowLeft /></el-icon>
        返回来源页面
      </button>
    </div>

    <el-alert v-if="loadError" :title="loadError" type="error" :closable="false">
      <el-button text @click="loadCaseData">重试</el-button>
    </el-alert>
    <el-alert v-if="sectionErrors.length" :title="`部分案件数据读取失败：${sectionErrors.join('；')}`" type="error" :closable="false"><el-button text @click="loadCaseData">重试</el-button></el-alert>
    <!-- ═══ 案件概要 Hero Card ═══ -->
    <div v-if="caseData" class="ui-row ui-row--top case-hero-card" style="gap:16px">
      <div class="ui-col hero-left" style="gap:6px">
        <h1 class="case-title">{{ caseData.caseName }}</h1>
        <div class="ui-row ui-row--wrap case-subtitle" style="gap:10px">
          <span v-if="caseData.caseNo" class="sub-item mono">{{ caseData.caseNo }}</span>
          <!-- Case 上没有 patentNo，只有 patentAppNo / patentName
               （src/types/index.ts）。原来这里读一个不存在的字段，
               专利号在标题副栏里永远不显示，而概览标签页里其实是有的。 -->
          <span v-if="caseData.patentAppNo" class="sub-item mono">{{ caseData.patentAppNo }}</span>
          <span v-if="caseData.clientName" class="sub-item">客户：{{ caseData.clientName }}</span>
          <span v-if="caseData.court" class="sub-item">受理机构：{{ caseData.court }}</span>
        </div>
        <div class="ui-row ui-row--wrap hero-tags" style="gap:6px">
          <span v-for="b in trackBadges" :key="b.track" :class="b.tagClass">
            {{ b.track }} · {{ b.label }}
          </span>
          <span v-for="t in smartTags" :key="t.label" :class="t.class">
            {{ t.label }}
          </span>
          <span class="tag solid-blue">{{ caseTypeLabel }}</span>
        </div>
      </div>

      <!-- 进度环。
           修前环形是写死的 65%：`background: conic-gradient(var(--c-primary) 65%, …)`，
           而环正中间的数字是真实的 taskStats.completed/taskStats.total。
           于是一个 0/8 的案件显示"空心环 + 0/8"，一个 8/8 的案件显示
           "三分之二满的环 + 8/8"——用户第一眼读到的是环，环在说谎。 -->
      <div class="hero-donut-wrap">
        <div class="ui-row donut-outer" :style="donutStyle">
          <div class="donut-inner">
            <span class="donut-num">{{ taskStats.completed }}/{{ taskStats.total || 0 }}</span>
            <span class="donut-sub">推进率</span>
          </div>
        </div>
      </div>
    </div>

    <!-- ═══ 下一步行动 Hero Card（原则一：顺序项目唯一入口） ═══ -->
    <div v-if="nextAction" class="ui-row next-card" style="gap:12px">
      <!-- 修前是 <div @click>：顺序项目唯一入口的开始按钮键盘走不到。
           #FFFFFF 是硬编码，但这颗图标压在 --c-primary 实底上，改用
           --c-primary-contrast（三个暗色主题的主色不同，白字不一定够对比）。 -->
      <button type="button" class="ui-row play" @click="openTaskEdit(nextAction)" aria-label="开始推进当前步骤">
        <el-icon :size="14" :color="'var(--c-primary-contrast)'"><CaretRight /></el-icon>
      </button>
      <div class="info">
        <div class="n">{{ nextAction.taskName }}</div>
        <div class="s">
          当前唯一可推进 · 完成后自动解锁后续步骤
          <template v-if="nextAction.estimatedMinutes"> · 预计 {{ nextAction.estimatedMinutes }} 分钟</template>
        </div>
      </div>
      <button class="btn-sm primary" @click="openTaskEdit(nextAction)">开始</button>
      <button class="btn-sm" @click="toggleTaskComplete(nextAction)">完成</button>
    </div>

    <!-- ═══ 详情 Tab 切换栏（C2：按 概览 / 进程 / 资料 / 关系 分组）═══ -->
    <!-- 修前：整个 tab 栏和下面所有面板只被 caseData 门住的是顶部那张 Hero Card，
         tab 区一个门闩都没有。loadCaseData 失败时 caseData 保持 null，
         于是页面在"读取失败"横幅下面照常渲染一整套总览：任务统计 0/0/0/0、
         关联案件 (0)、"暂无顺序项目步骤"——一张理直气壮的全员通过单，
         而实际只是没读到。用户没有任何线索知道这些 0 不是真的 0。 -->
    <template v-if="caseData">
    <div class="ui-row detail-tabs" style="gap:6px">
      <template v-for="group in tabGroups" :key="group.label">
        <span class="tab-group-label">{{ group.label }}</span>
        <button
          v-for="tab in group.tabs"
          :key="tab.key"
          type="button"
          class="dtab"
          :class="{ active: activeTab === tab.key }"
          @click="activeTab = tab.key"
        >
          {{ tab.label }}<template v-if="tab.count != null"> · {{ tab.count }}</template>
        </button>
      </template>
    </div>

    <!-- ═══ Tab 1: 项目总览 ═══ -->
    <div v-if="activeTab === 'overview'" class="ui-col tab-pane" style="gap:14px">
      <div class="ui-grid overview-grid">
        <!-- 左列：里程碑与目标 -->
        <div class="card">
          <div class="ui-row ui-row--between ch">
            <span class="t">里程碑与顺序项目</span>
            <span class="s">{{ sequentialCompletedCount }}/{{ sequentialTotalCount }} 步完成</span>
          </div>
          <div class="sep"></div>

          <!-- 案件目标 -->
          <div class="goal-box">
            <div class="ui-row ui-row--between goal-header">
              <span class="goal-label">案件目标</span>
              <button v-if="!editingGoal" class="btn-text" @click="editingGoal = true">编辑</button>
            </div>
            <div v-if="editingGoal" class="goal-edit">
              <input
                v-model="goalInput"
                class="goal-input"
                placeholder="概括本案核心目标..."
                @keyup.enter="saveGoal"
              />
              <div class="goal-ops">
                <button class="btn-sm" @click="editingGoal = false">取消</button>
                <button class="btn-sm primary" @click="saveGoal">保存</button>
              </div>
            </div>
            <div v-else class="goal-text">
              {{ caseData?.caseGoal || '点击编辑设置案件核心目标' }}
            </div>
          </div>

          <!-- 顺序步骤序列 -->
          <div v-if="sequentialTasks.length" class="ui-col seq-list" style="gap:6px">
            <div
              v-for="task in sequentialTasks"
              :key="task.id"
              class="ui-row seq-item" style="gap:10px"
              :class="{
                done: task.completed,
                locked: task.blocked,
                active: !task.completed && !task.blocked,
              }"
            >
              <!-- 修前 <div @click>：勾选完成是这条路径上最常点的东西，键盘走不到。 -->
              <button type="button" class="ui-row seq-check" @click="toggleTaskComplete(task)" :aria-label="task.completed ? '标记为未完成' : '标记为已完成'">
                <el-icon v-if="task.completed" :size="12"><Check /></el-icon>
                <el-icon v-else-if="task.blocked" :size="12"><Lock /></el-icon>
              </button>
              <!-- 修前 <div @click>：打开任务编辑器键盘走不到。 -->
              <button type="button" class="ui-col seq-content" style="gap:2px" @click="openTaskEdit(task)">
                <span class="seq-name">{{ task.taskName }}</span><span v-if="task.planDefined" class="seq-hint">{{ taskPlanLabel(task) }}</span>
                <span v-if="task.blocked" class="seq-hint">等待前置步骤完成</span>
              </button>
              <span v-if="task.completed" class="tag green">已完成</span>
              <span v-else-if="task.blocked" class="tag text-3">已锁定</span>
              <span v-else class="tag solid-blue">当前推进</span>
            </div>
          </div>
          <!-- 修前：presets.tasks 自带 actionText='添加任务'，而这里没接 @action
               （EmptyState.vue:14 自己写明"有 actionText 但没接 @action，按钮点了没反应"）
               → 空态里摆着一颗点了什么都不发生的按钮。
               文案也指错了地方：说"可在任务管理中…添加"，却把用户按向一颗死按钮。
               现在直接送到本案的任务列表（?caseId= 会带上案件筛选）。 -->
          <EmptyState
            v-else
            type="tasks"
            compact
            title="暂无顺序项目步骤"
            description="在任务管理里为本案添加阶段步骤，这里会按顺序列出"
            @action="router.push({ name: 'tasks', query: { caseId } })"
          />
        </div>

        <!-- 右列：统计与指标 -->
        <div class="ui-col vstack" style="gap:14px">
          <!-- 任务统计 -->
          <div class="card">
            <div class="ui-row ui-row--between ch">
              <span class="t">任务统计</span>
              <span class="s">全案看板</span>
            </div>
            <div class="sep"></div>
            <div class="ui-grid task-stats-row" style="gap:8px">
              <button type="button" class="ui-col stat-cell" style="gap:0" aria-label="查看本案全部任务" @click="router.push({ name: 'tasks', query: { caseId } })">
                <span class="num">{{ taskStats.total }}</span>
                <span class="lbl">总计</span>
              </button>
              <button type="button" class="ui-col stat-cell" style="gap:0" aria-label="查看本案待办任务" @click="router.push({ name: 'tasks', query: { caseId } })">
                <span class="num">{{ taskStats.pending }}</span>
                <span class="lbl">待办</span>
              </button>
              <button type="button" class="ui-col stat-cell" style="gap:0" aria-label="查看本案已完成任务" @click="router.push({ name: 'tasks', query: { caseId } })">
                <span class="num text-success">{{ taskStats.completed }}</span>
                <span class="lbl">已完成</span>
              </button>
              <button type="button" class="ui-col stat-cell" style="gap:0" aria-label="查看本案逾期任务" @click="router.push({ name: 'tasks', query: { caseId } })">
                <span class="num" :class="{ 'text-danger': taskStats.overdue > 0 }">{{ taskStats.overdue }}</span>
                <span class="lbl">逾期</span>
              </button>
            </div>
          </div>

          <!-- 差异化指标卡片 -->
          <div v-if="typeMetrics" class="card">
            <div class="ui-row ui-row--between ch">
              <span class="t">{{ metricsTypeLabel }}效能指标</span>
            </div>
            <div class="sep"></div>
            <div class="ui-col metrics-list">
              <template v-if="metricsCaseType === 'computational'">
                <div class="m-row">
                  <span class="m-k">按时完成率</span>
                  <span class="m-v">{{ percentText(metricsValues.onTimeRate) }}</span>
                </div>
                <div class="m-row">
                  <span class="m-k">逾期项</span>
                  <span class="m-v text-danger">{{ metricsValues.overdueCount ?? 0 }}</span>
                </div>
              </template>
              <template v-else-if="metricsCaseType === 'exploratory'">
                <div class="m-row">
                  <span class="m-k">阶段推进</span>
                  <span class="m-v">{{ metricsValues.trackTransitions90d ?? 0 }} 次</span>
                </div>
                <div class="m-row">
                  <span class="m-k">顺序解锁</span>
                  <span class="m-v">{{ metricsValues.blockedResolved ?? 0 }}/{{ metricsValues.blockedTotal ?? 0 }}</span>
                </div>
              </template>
              <template v-else>
                <div class="m-row">
                  <span class="m-k">总完成率</span>
                  <span class="m-v">{{ percentText(metricsValues.completionRate) }}</span>
                </div>
              </template>
            </div>
          </div>

          <!-- 关联资源快速跳转 -->
          <div class="card">
            <div class="ui-row ui-row--between ch">
              <span class="t">关联资源</span>
            </div>
            <div class="sep"></div>
            <div class="ui-col resource-links" style="gap:6px">
              <!-- 修前 <div @click>：切换 tab 的入口键盘走不到。 -->
              <button type="button" class="ui-row res-item" @click="activeTab = 'files'" style="gap:10px">
                <el-icon :size="16" class="res-ico blue"><Folder /></el-icon>
                <span class="res-name">卷宗文件</span>
                <span class="res-count">{{ files.length }}</span>
              </button>
              <button type="button" class="ui-row res-item" @click="router.push({ name: 'knowledge' })" style="gap:10px">
                <el-icon :size="16" class="res-ico purple"><Collection /></el-icon>
                <span class="res-name">关联知识</span>
                <span class="res-count">{{ knowledge.length }}</span>
              </button>
            </div>
          </div>

          <!-- 关联案件快速跳转。
               这里原来写着 `v-if="relatedCases.length > 0 || true"` ——
               一个永真的条件。卡片里除了列表还有"新建关联案 / 添加关联"两个
               按钮，本来就应该常驻，所以直接把条件删掉，比留一个
               自欺欺人的表达式清楚。 -->
          <div class="card">
            <div class="ui-row ui-row--between ch">
              <span class="t">关联案件 ({{ relatedCases.length }})</span>
              <el-button link type="primary" size="small" :icon="Plus" @click="showRelatedWizard = true">新建关联案</el-button>
              <el-button link type="primary" size="small" @click="showAddRelationDialog = true">
                <el-icon><Plus /></el-icon> 添加关联
              </el-button>
            </div>
            <div class="sep"></div>
            <div class="related-cases-list">
              <!-- 修前这里引用了五个全仓库都不存在的 CSS 变量：
                   var(--bg-hover) / var(--text-1) / rgba(var(--primary-rgb),.1) /
                   var(--bg-card) / var(--text-3) / var(--border-light)。
                   自定义属性在计算值阶段非法时，整个声明变成 unset——
                   background 退回 transparent、color 退回 inherit、
                   border 简写退回 `medium none`。用户看到的是三条没有底色、
                   没有边框、和卡片背景糊成一片的纯文字行，只是恰好还能点。
                   本文件别处用的都是 --c-* 那套（--c-bg-hover / --c-text /
                   --c-bg-card / --c-text-secondary / --c-border-light），
                   这里纯粹是抄错了命名空间。
                   另外这行原来是 <div @click>：跳转到另一个案件是个导航动作，
                   键盘走不到，改成 <button>。 -->
              <button
                v-for="rc in relatedCases"
                :key="rc.relationId"
                type="button"
                class="related-case-item"
                @click="router.push({name:'case-detail',params:{id:rc.caseId}})"
              >
                <span class="rc-name">{{ rc.caseName }}</span>
                <span class="ui-row rc-tags">
                  <span class="tag sm rc-track">{{ rc.track }}</span>
                  <span class="tag sm rc-relation">{{ rc.relationType }}</span>
                </span>
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- ═══ Tab 2: 程序期限与统筹 ═══ -->
    <div v-if="activeTab === 'tracks'" class="ui-col tab-pane" style="gap:14px">
      <!-- @changed 必须接：ProcedureBoard 存了一条程序事件之后，
           兄弟面板（时间轴 / 开庭列表）不重查就一直是保存前的数据，
           要等整个视图重新挂载才更新。CaseListView.vue:1492 一直接着，
           只有详情页漏了。 -->
      <ProcedureBoard
        :case-id="String(caseId)"
        @changed="loadTimeline(); loadHearings()"
        @open-case="router.push({name:'case-detail',params:{id:$event},query:{tab:'tracks'}})"
      />
    </div>

    <!-- ═══ Tab 3: 案卷管理 ═══ -->
    <div v-if="activeTab === 'files'" class="ui-col tab-pane" style="gap:14px">
      <CaseFilesPanel :case-id="caseId" :case-no="caseData?.caseNo" />
    </div>

    <!-- ═══ Tab: 实体对象（W6 · Capacities 式单一事实源） ═══ -->
    <div v-if="activeTab === 'persons'" class="ui-col tab-pane" style="gap:14px">
      <CasePersonsPanel :case-id="caseId" />
    </div>

    <!-- ═══ Tab: 事实白板（W7 · LiquidText 式事实节点网络） ═══ -->
    <div v-if="activeTab === 'whiteboard'" class="ui-col tab-pane" style="gap:14px">
      <WhiteboardEntry :case-id="caseId" />
    </div>

    <!-- ═══ Tab 4: 动态轨迹 ═══ -->
    <div v-if="activeTab === 'timeline'" class="ui-col tab-pane" style="gap:14px">
      <div class="card">
        <div class="ui-row ui-row--between ch">
          <span class="t">动态轨迹</span>
          <span class="s">案件生命周期全记录</span>
        </div>
        <div class="sep"></div>
        <div v-if="timeline.length" class="timeline-stream">
          <div v-for="(item, idx) in timeline" :key="idx" class="t-row">
            <div class="t-date">{{ item.eventDate || item.date || item.createdAt?.slice(5, 10) }}</div>
            <div class="t-track"><div class="t-dot"></div></div>
            <div class="ui-col t-body" style="gap:2px">
              <div class="t-head">
                <span class="t-title">{{ item.title || item.action || '动态' }}</span>
                <span v-if="item.author" class="t-author">{{ item.author }}</span>
              </div>
              <div v-if="item.detail || item.description" class="t-desc">{{ item.detail || item.description }}</div>
              <el-button v-if="item.sourceTable==='procedure_events' || item.sourceTable==='hearings'" text @click="activeTab=item.sourceTable==='hearings'?'hearings':'tracks'">查看 / 维护原记录</el-button>
            </div>
          </div>
        </div>
        <div v-else class="empty-hint"><EmptyState type="custom" compact hide-action title="暂无动态记录" /></div>
      </div>
    </div>
    <!-- ═══ Tab: 开庭与口审排期 ═══ -->
    <div v-if="activeTab === 'hearings'" class="ui-col tab-pane" style="gap:14px">
      <div class="card">
        <div class="ui-row ui-row--between ch">
          <div>
            <span class="t">开庭与口审排期记录</span>
            <span class="s">历次出庭/口审信息沉淀 (共 {{ hearings.length }} 次<template v-if="filteredHearings.length !== hearings.length">，筛选出 {{ filteredHearings.length }} 次</template>)</span>
          </div>
          <div class="ui-row" style="gap:8px">
            <button class="btn-sm" @click="hearingCollapsed = !hearingCollapsed">
              <el-icon><Fold v-if="!hearingCollapsed" /><Expand v-else /></el-icon>
              <span>{{ hearingCollapsed ? '展开列表' : '折叠列表' }}</span>
            </button>
            <button class="btn-sm primary" @click="openAddHearing">
              <el-icon><Plus /></el-icon>
              <span>添加开庭/口审</span>
            </button>
          </div>
        </div>
        <div class="sep"></div>

        <div v-if="hearings.length && !hearingCollapsed" class="hearing-filters">
          <el-input v-model="hearingFilter.keyword" size="small" clearable placeholder="搜索轮次/法庭/法官/依据" style="width: 220px" />
          <el-select v-model="hearingFilter.status" size="small" clearable placeholder="状态" style="width: 130px">
            <el-option value="scheduled" label="已排期" />
            <el-option value="held" label="已开庭" />
            <el-option value="postponed" label="延期待定" />
            <el-option value="cancelled" label="已取消" />
          </el-select>
          <el-select v-model="hearingFilter.stage" size="small" clearable placeholder="阶段" style="width: 130px">
            <el-option v-for="stage in hearingStageChoices" :key="stage" :value="stage" :label="stage" />
          </el-select>
          <el-checkbox v-model="hearingFilter.upcomingOnly" size="small">仅看未开</el-checkbox>
        </div>

        <div v-if="filteredHearings.length" class="hearings-table-wrap">
          <table class="data-table">
            <thead>
              <tr>
                <th style="width: 18%">庭审/口审轮次</th>
                <th style="width: 16%">开庭时间</th>
                <th style="width: 16%">审理法院/机构</th>
                <th style="width: 14%">合议庭/法官</th>
                <th style="width: 14%">法庭/地点</th>
                <th style="width: 10%">状态</th>
                <th style="width: 12%">操作</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="h in filteredHearings" :key="h.id">
                <td>
                  <strong>{{ h.hearingName || h.hearingRecord || '开庭/口审' }}</strong>
                  <div v-if="h.caseLevel" class="text-xs text-text-muted">{{ h.caseLevel }}</div>
                  <small v-if="h.changeReason">变更依据：{{ h.changeReason }}</small>
                  <div v-if="auditChainOf(h.id).length" class="hearing-audit">
                    <button class="btn-sm" @click="expandedAuditId = expandedAuditId === h.id ? '' : h.id">
                      {{ expandedAuditId === h.id ? '收起变更链' : `查看变更链 (${auditChainOf(h.id).length})` }}
                    </button>
                    <ol v-if="expandedAuditId === h.id" class="hearing-audit-list">
                      <li v-for="item in auditChainOf(h.id)" :key="item.id">
                        <span class="audit-time">{{ String(item.createdAt).replace('T', ' ').slice(0, 19) }}</span>
                        <span class="audit-change">
                          {{ item.payload?.before?.date || '—' }} → {{ item.payload?.after?.date || '—' }}
                          <template v-if="item.payload?.after?.status">（{{ item.payload?.after?.status }}）</template>
                        </span>
                        <span v-if="item.payload?.before?.venue !== item.payload?.after?.venue" class="audit-venue">
                          地点：{{ item.payload?.before?.venue || '—' }} → {{ item.payload?.after?.venue || '—' }}
                        </span>
                        <span v-if="item.payload?.reason" class="audit-reason">依据：{{ item.payload?.reason }}</span>
                      </li>
                    </ol>
                  </div>
                </td>
                <td>
                  <div class="font-mono text-primary font-semibold">{{ h.hearingDate }}</div>
                  <small v-if="hearingCountdown(h.hearingDate)" class="hearing-countdown">{{ hearingCountdown(h.hearingDate) }}</small>
                  <div v-if="reminderSummaryOf(h.id)" class="hearing-reminders">
                    <span class="reminder-line">
                      提醒：已发 {{ reminderSummaryOf(h.id).sent }} / {{ reminderSummaryOf(h.id).total }}
                      <template v-if="reminderSummaryOf(h.id).pending"> · 待发 {{ reminderSummaryOf(h.id).pending }}</template>
                      <template v-if="reminderSummaryOf(h.id).cancelled"> · 已取消 {{ reminderSummaryOf(h.id).cancelled }}</template>
                      <template v-if="reminderSummaryOf(h.id).failed"> · 失败 {{ reminderSummaryOf(h.id).failed }}</template>
                    </span>
                    <!-- 修前 trigger="hover"：reference 是个能聚焦的 el-button，但聚焦从不展开
     气泡——键盘用户永远读不到"提醒明细"，而那正是判断"提醒到底发没发"的唯一地方。 -->
                    <el-popover v-if="reminderSummaryOf(h.id).detail.length" placement="right" :width="280" trigger="hover focus">
                      <template #reference><el-button text size="small">明细</el-button></template>
                      <ol class="reminder-detail">
                        <li v-for="(line, index) in reminderSummaryOf(h.id).detail" :key="index">{{ line }}</li>
                      </ol>
                    </el-popover>
                  </div>
                </td>
                <td>{{ h.court || caseData?.court || '—' }}</td>
                <td>{{ h.judges || caseData?.judgePanel || '—' }}</td>
                <td>{{ h.venue || '—' }}</td>
                <td>
                  <el-tag
                    :type="h.actualStatus === '已开' ? 'success' : 'warning'"
                    size="small"
                    style="cursor: pointer"
                    @click="openEditHearing(h)"
                  >
                    {{ ({scheduled:'已排期',held:'已开庭',postponed:'延期待定',cancelled:'已取消'})[h.lifecycleStatus] || h.actualStatus || '待开庭' }}
                  </el-tag>
                </td>
                <td>
                  <div class="ui-row row-ops">
                    <button class="btn-text" @click="openEditHearing(h)">编辑</button>
                    <button class="btn-text btn-danger" @click="deleteHearing(h)">删除</button>
                    <button class="btn-text" @click="activeTab='tracks'">收转文与修订记录</button>
                  </div>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
        <!-- 筛完是空 和 本来就是空，说的是两件不同的事。
             原来是同一个 v-else：筛选把所有开庭都排除掉时，正文会叫用户
             "点击右上角添加开庭"——让他去录一条他已经录过的数据，
             而表头上其实写着"筛选出 0 次"。
             修前这里的条件是 `filteredHearings.length && hearings.length`，
             和上面表格的 v-if 一模一样，于是两头都不对：
             · 筛出结果时，表格和"没有符合当前筛选的开庭"**同时**渲染（上下摞着）；
             · 筛出 0 条时两个 v-if 都不成立、v-else-if 也不成立 → 卡片正文全空，
               没有表、没有空态、没有任何一句话。 -->
        <EmptyState
          v-if="!filteredHearings.length && hearings.length"
          type="search"
          compact
          title="没有符合当前筛选的开庭"
          description="调整上方筛选条件，或清空筛选查看全部开庭"
        />
        <!-- 修前：presets.calendar 的 actionText 是"添加日程"，而这是一个**开庭**
             列表；按钮没接 @action，点了什么都不发生。文案还把用户指向
             "右上角按钮"，等于让空态里的主按钮去描述别人的功能。
             现在按钮直接开新增开庭弹窗，文案也跟着改。 -->
        <EmptyState
          v-else-if="!hearings.length"
          type="calendar"
          compact
          title="暂无开庭排期"
          description="录入庭审/口审的时间、法庭与合议庭，期限引擎会按它排提醒"
          @action="openAddHearing"
        />
      </div>
    </div>

    <!-- ═══ Tab: 任务与待办事项 ═══ -->
    <div v-if="activeTab === 'tasks'" class="ui-col tab-pane" style="gap:14px">
      <div class="card">
        <div class="ui-row ui-row--between ch">
          <div>
            <span class="t">本案关联任务与待办</span>
            <span class="s">{{ taskStats.completed }}/{{ taskStats.total }} 项已完成</span>
          </div>
          <button class="btn-sm primary" @click="addNewTask">
            <el-icon><Plus /></el-icon>
            <span>添加任务</span>
          </button>
        </div>
        <div class="sep"></div>

        <div v-if="tasks.length" class="tasks-table-wrap">
          <table class="data-table">
            <thead>
              <tr>
                <th style="width: 8%">状态</th>
                <th style="width: 36%">任务名称与详情</th>
                <th style="width: 14%">优先级</th>
                <th style="width: 16%">截止日期</th>
                <th style="width: 14%">责任人</th>
                <th style="width: 12%">操作</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="t in tasks" :key="t.id" :class="{ 'row-done': t.completed }">
                <td>
                  <el-checkbox
                    :model-value="Boolean(t.completed)"
                    @change="toggleTaskComplete(t)"
                  />
                </td>
                <td>
                  <div class="task-title" :class="{ done: t.completed }">{{ t.taskName }}</div>
                  <div v-if="t.description" class="task-desc">{{ t.description }}</div>
                </td>
                <td>
                  <el-tag
                    v-if="t.priority === 'urgent_important'"
                    type="danger"
                    size="small"
                  >
                    紧急且重要
                  </el-tag>
                  <el-tag
                    v-else-if="t.priority === 'important'"
                    type="warning"
                    size="small"
                  >
                    重要
                  </el-tag>
                  <el-tag
                    v-else-if="t.priority === 'urgent'"
                    type="danger"
                    size="small"
                  >
                    紧急
                  </el-tag>
                  <el-tag v-else size="small" type="info">普通</el-tag>
                </td>
                <td>
                  <span class="font-mono text-xs">{{ t.deadline || t.dueDate || '—' }}</span>
                </td>
                <td>{{ t.assignee || '—' }}</td>
                <td>
                  <div class="ui-row row-ops">
                    <button class="btn-text" @click="openTaskEdit(t)">编辑</button>
                  </div>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
        <!-- 修前：同样是一颗没接 @action 的"添加任务"死按钮。现在打开新建待办弹窗，
             与右上角那颗主按钮做同一件事。 -->
        <EmptyState
          v-else
          type="tasks"
          compact
          title="本案暂无关联任务"
          description="把本案的下一步拆成待办，期限与进度会跟着一起算"
          @action="addNewTask"
        />
      </div>
    </div>

    <div v-if="activeTab === 'fields'" class="ui-col tab-pane" style="gap:14px">
      <CaseAttributes v-if="caseData" :case-data="caseData" @saved="loadCase" />
      <CaseSourceRecords :case-id="String(caseId)" />
    </div>
    </template>

    <!-- caseData 读不到时（上面的模板整块不渲染），这里给一句人能行动的话。
         原来这种情况下 tab 栏和所有面板照常渲染，用户看到的是一堆 0，
         分不清"这个案件真的是空的"和"根本没读上来"。 -->
    <div v-else-if="!loading" class="card ui-col" style="gap:8px;align-items:flex-start">
      <span class="t">案件内容读取失败</span>
      <span class="s">上面的错误说明写了原因。可以点「重试」再读一次，或先返回列表换一个案件。</span>
      <button class="btn-sm primary" @click="loadCaseData">重试</button>
    </div>

    <!-- 庭审排期新增/编辑弹窗 -->
    <el-dialog
      v-model="showHearingDialog"
      :title="hearingForm.id ? '编辑开庭/口审排期' : '新增开庭/口审排期'"
      width="540px"
      destroy-on-close
    >
      <el-form label-width="110px" size="small">
        <el-form-item label="庭审轮次/名称" required>
          <el-input v-model="hearingForm.hearingName" placeholder="例如: 一审第一次开庭 / 口头审理" />
        </el-form-item>
        <el-form-item label="开庭/口审时间" required>
          <el-date-picker
            v-model="hearingForm.hearingDate"
            type="datetime"
            placeholder="选择日期"
            value-format="YYYY-MM-DD HH:mm:ss"
            style="width: 100%"
          />
        </el-form-item>
        <el-form-item label="审理法院/机构">
          <el-input v-model="hearingForm.court" placeholder="审理法院名称" />
        </el-form-item>
        <el-form-item label="法庭/地点">
          <el-input v-model="hearingForm.venue" placeholder="例如: 第五法庭 / 线上腾讯会议" />
        </el-form-item>
        <el-form-item label="承办法官/合议庭">
          <el-input v-model="hearingForm.judges" placeholder="法官姓名" />
        </el-form-item>
        <el-form-item label="案件阶段/审级">
          <el-select v-model="hearingForm.caseLevel" filterable allow-create default-first-option clearable placeholder="可选择或直接输入，例如: 一审 / 二审 / 发回重审" style="width: 100%">
            <el-option v-for="stage in hearingStageOptions" :key="stage" :value="stage" :label="stage" />
          </el-select>
        </el-form-item>
        <el-form-item label="书记员/联系方式">
          <el-input v-model="hearingForm.contactInfo" placeholder="联系电话或书记员姓名" />
        </el-form-item>
<el-form-item label="改期 / 延期 / 取消的通知或决定依据"><el-input v-model="hearingForm.changeReason" type="textarea" placeholder="申请延期不等于获准；仅有申请时保留原排期。多次开庭分别新建记录。" /></el-form-item>
        <el-form-item label="出庭状态">
          <el-select v-model="hearingForm.lifecycleStatus"><el-option value="scheduled" label="已排期"/><el-option value="held" label="已开庭"/><el-option value="postponed" label="延期待定（已获准，等待新排期）"/><el-option value="cancelled" label="已取消（有正式依据）"/></el-select>
        </el-form-item>
        <p v-if="['postponed','cancelled'].includes(hearingForm.lifecycleStatus) && !hearingForm.changeReason?.trim()" class="form-warning">
          标记延期或取消必须填写依据（通知/决定文号）；申请延期不等于获准，仅有申请时请保留"已排期"。
        </p>
      </el-form>
      <template #footer>
        <el-button size="small" @click="showHearingDialog = false">取消</el-button>
        <el-button type="primary" size="small" :loading="hearingSaving" @click="saveHearing">保存</el-button>
      </template>
    </el-dialog>
    <AddRelationDialog
      v-model="showAddRelationDialog"
      :currentCaseId="caseId"
      @relation-added="handleRelationAdded"
    />
    <CaseWizard v-model="showRelatedWizard" :initial-case="relatedInitial" :submit="createRelated" />
  </div>
</template>

<style scoped>
.dtab{border:0;background:transparent;font:inherit}
/* ============================================================
   案件详情 · Slate 设计规范
   ============================================================ */
.case-detail-container {
  max-width: 1320px;
  margin: 0 auto;
  padding: 16px 20px 32px;
}

.detail-header {
  margin-bottom: 12px;
}

.btn-back {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  background: transparent;
  border: none;
  font-size: 13px;
  color: var(--c-text-secondary);
  cursor: pointer;
  padding: 4px 0;
  transition: color var(--motion-fast) var(--ease-out);
}

.btn-back:hover {
  color: var(--c-primary);
}

/* ── 案件概要 Hero ─────────────────────────────────────────── */
.case-hero-card {
  background: var(--c-surface);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  padding: 16px 18px;
  margin-bottom: 14px;
  box-shadow: var(--shadow-sm);
}

.hero-left {
  flex: 1;
  min-width: 0;
}

.case-title {
  font-size: 18px;
  font-weight: 700;
  color: var(--c-text-heading);
  letter-spacing: -0.2px;
  margin: 0;
}

.case-subtitle {
  font-size: 12px;
  color: var(--c-text-secondary);
}

.sub-item.mono {
  font-family: var(--font-mono);
}

.hero-tags {
  margin-top: 4px;
}

.hero-donut-wrap {
  flex-shrink: 0;
}

.donut-outer {
  width: 54px;
  height: 54px;
  border-radius: 50%;
  background: conic-gradient(var(--c-primary) 65%, var(--gray-200) 0);
  justify-content: center;
}

.donut-inner {
  width: 42px;
  height: 42px;
  border-radius: 50%;
  background: var(--c-surface);
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
}

.donut-num {
  font-size: 11px;
  font-weight: 700;
  color: var(--c-primary);
  line-height: 1;
}

.donut-sub {
  font-size: 8px;
  color: var(--c-text-secondary);
  transform: scale(0.9);
}

/* ── 下一步行动 Hero ───────────────────────────────────────── */
.next-card {
  padding: 12px 14px;
  border-radius: var(--c-radius-lg);
  background: var(--c-primary-light);
  border: 1px solid var(--c-primary-lighter);
  margin-bottom: 14px;
}

.next-card .play {
  width: 32px;
  height: 32px;
  padding: 0;
  border: none;
  border-radius: 50%;
  background: var(--c-primary);
  justify-content: center;
  flex-shrink: 0;
  cursor: pointer;
  /* 修前没有任何 transition / :active：这是"顺序项目唯一入口"的开始按钮，
     按下去屏幕上什么变化都没有。 */
  transition: transform var(--motion-fast) var(--ease-spring), box-shadow var(--motion-fast) var(--ease-out);
}
.next-card .play:active { transform: scale(0.9); }
.next-card .play:focus-visible { outline: none; box-shadow: 0 0 0 2px var(--focus-ring); }

.next-card .info {
  flex: 1;
  min-width: 0;
}

.next-card .info .n {
  font-size: 13px;
  font-weight: 600;
  color: var(--c-text);
}

.next-card .info .s {
  font-size: 11.5px;
  color: var(--c-primary);
  margin-top: 2px;
}

/* ── Detail Tabs ───────────────────────────────────────────── */
.detail-tabs {
  border-bottom: 1px solid var(--c-border);
  margin-bottom: 16px;
  padding-bottom: 0;
}

.dtab {
  padding: 8px 14px;
  font-size: 13px;
  font-weight: 500;
  color: var(--c-text-regular);
  cursor: pointer;
  border-bottom: 2px solid transparent;
  margin-bottom: -1px;
  /* 修前 transition: all + 没有 :active。tab 是整页点得最频的控件之一，
     all 会把 font-weight 一起插值（weight 不可插值，浏览器每帧跳字）；
     补 :active 让"按下去"有反馈。 */
  transition: color var(--motion-fast) var(--ease-out), border-bottom-color var(--motion-fast) var(--ease-out);
}

.dtab:hover {
  color: var(--c-text);
}

.dtab:active { transform: translateY(1px); }

.dtab.active {
  color: var(--c-primary);
  border-bottom-color: var(--c-primary);
  font-weight: 600;
}

/* ── Tab Pane ──────────────────────────────────────────────── */

.overview-grid {
  grid-template-columns: 1.5fr 1fr;
  gap: 14px;
  align-items: start;
}


/* ── 卡片 ──────────────────────────────────────────────────── */
.card {
  background: var(--c-surface);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  padding: 14px;
  box-shadow: var(--shadow-sm);
}


.card .ch .t {
  font-size: 13px;
  font-weight: 600;
  color: var(--c-text-heading);
}

.card .ch .s {
  font-size: 11px;
  color: var(--c-text-secondary);
}

.card .sep {
  height: 1px;
  background: var(--c-border-light);
  margin: 10px 0;
}

/* ── 目标框 ────────────────────────────────────────────────── */
.goal-box {
  background: var(--gray-50);
  border: 1px solid var(--c-border-light);
  border-radius: var(--c-radius);
  padding: 10px 12px;
  margin-bottom: 12px;
}

.goal-header {
  margin-bottom: 4px;
}

.goal-label {
  font-size: 11px;
  font-weight: 600;
  color: var(--c-text-secondary);
}

/* 修前 .btn-text 一个 transition 都没有（同文件的 .btn-back / .res-item /
   .stat-cell 都有），而它散落在编辑/保存这类"点完要等结果"的地方——
   鼠标移上去颜色瞬闪，看起来像页面抖了一下。 */
.btn-text {
  background: transparent;
  border: none;
  font-size: 11px;
  color: var(--c-primary);
  cursor: pointer;
  transition: color var(--motion-fast) var(--ease-out), opacity var(--motion-fast) var(--ease-out);
}
.btn-text:hover { color: var(--c-primary-hover, var(--c-primary)); opacity: .85; }
.btn-text:active { opacity: .7; }

.goal-text {
  font-size: 12.5px;
  color: var(--c-text);
  line-height: 1.5;
}

/* 修前 `background: #fff` 且没有 color：暗色三主题下 body 的
   var(--c-text) 是 #F5F7FA / #EEE8D5，等于在纯白输入框里写白字——
   用户根本看不见自己打进去的办案目标。 */
.goal-input {
  width: 100%;
  padding: 6px 8px;
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius);
  font-size: 12px;
  outline: none;
  background: var(--c-surface);
  color: var(--c-text);
  transition: border-color var(--motion-fast) var(--ease-out), box-shadow var(--motion-fast) var(--ease-out);
}
.goal-input:focus {
  border-color: var(--c-primary);
  box-shadow: 0 0 0 2px var(--focus-ring);
}

.goal-ops {
  display: flex;
  justify-content: flex-end;
  gap: 6px;
  margin-top: 6px;
}

/* ── 顺序步骤列表 ──────────────────────────────────────────── */

.seq-item {
  padding: 8px 10px;
  border: 1px solid var(--c-border-light);
  border-radius: var(--c-radius);
  background: var(--c-surface);
  /* 修前 transition: all —— .seq-item 上有 padding/border-radius/opacity，
     all 会把它们一起插值，状态切换时整张卡会"抖"一下尺寸。 */
  transition: border-color var(--motion-fast) var(--ease-out), background var(--motion-fast) var(--ease-out);
}

.seq-item.active {
  border-color: var(--c-primary-lighter);
  background: var(--c-primary-light);
}

.seq-item.locked {
  opacity: 0.65;
}

/* 下面几颗原先是 <div @click>，本轮改成了 <button type="button">（键盘可达），
   所以要把浏览器默认按钮外观抹掉，否则会出现按钮底框和聚焦外框。 */
.seq-check {
  width: 18px;
  height: 18px;
  padding: 0;
  border-radius: 50%;
  border: 1.5px solid var(--gray-300);
  background: transparent;
  justify-content: center;
  cursor: pointer;
  flex-shrink: 0;
  color: var(--c-success-contrast);
  transition: background var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out);
}
.seq-check:active { transform: scale(0.88); }
.seq-check:focus-visible { outline: none; box-shadow: 0 0 0 2px var(--focus-ring); }

.seq-item.done .seq-check {
  background: var(--c-success);
  border-color: var(--c-success);
  color: var(--c-success-contrast);
}

.seq-content {
  flex: 1;
  padding: 0;
  border: none;
  background: transparent;
  text-align: left;
  cursor: pointer;
  min-width: 0;
  color: inherit;
}
.seq-content:focus-visible {
  outline: none;
  border-radius: var(--c-radius);
  box-shadow: 0 0 0 2px var(--focus-ring);
}

.seq-name {
  font-size: 12.5px;
  font-weight: 500;
  color: var(--c-text);
}

.seq-hint {
  font-size: 10.5px;
  color: var(--c-text-secondary);
}

/* ── 任务统计格子 ──────────────────────────────────────────── */
.task-stats-row {
  grid-template-columns: repeat(4, 1fr);
}

/* 这四个格子是可点的（跳到任务页按案件筛选），所以必须是 <button> 而不是 <div>：
   原来是 div + @click，键盘和读屏软件完全到不了。改成 button 之后要把浏览器
   默认按钮样式清掉，并把 focus-visible 补上（全局那条只对可聚焦元素生效）。 */
.stat-cell {
  align-items: center;
  padding: 8px;
  background: var(--gray-50);
  border: 0;
  border-radius: var(--c-radius);
  font: inherit;
  color: var(--c-text);
  text-align: center;
  cursor: pointer;
  transition: background var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out);
}

.stat-cell:hover {
  background: var(--c-bg-hover);
}

.stat-cell:active {
  transform: scale(0.98);
}

.stat-cell:focus-visible {
  outline: 2px solid var(--c-primary);
  outline-offset: 2px;
}

.stat-cell .num {
  font-size: 16px;
  font-weight: 700;
  color: var(--c-text-heading);
}

.stat-cell .lbl {
  font-size: 10.5px;
  color: var(--c-text-secondary);
  margin-top: 2px;
}

/* ── 指标行 ────────────────────────────────────────────────── */

.m-row {
  display: flex;
  justify-content: space-between;
  align-items: center;
  font-size: 12px;
}

.m-k {
  color: var(--c-text-regular);
}

.m-v {
  font-weight: 600;
  font-family: var(--font-mono);
}

/* ── 资源链接 ──────────────────────────────────────────────── */

.res-item {
  padding: 8px 10px;
  border: none;
  background: transparent;
  text-align: left;
  color: inherit;
  border-radius: var(--c-radius);
  cursor: pointer;
  transition: background var(--motion-fast) var(--ease-out);
}

.res-item:hover {
  background: var(--c-bg-hover);
}
.res-item:active { transform: scale(0.995); }
.res-item:focus-visible {
  outline: none;
  box-shadow: 0 0 0 2px var(--focus-ring);
}

.res-name {
  flex: 1;
  font-size: 12.5px;
  color: var(--c-text);
}

.res-count {
  font-size: 11px;
  color: var(--c-text-secondary);
  font-family: var(--font-mono);
}

.res-ico.blue { color: var(--c-primary); }
.res-ico.purple { color: var(--c-info); }

/* ── 关联案件快速跳转 ──────────────────────────────────────── */
/* 补漏：.related-cases-list / .resource-links / .metrics-list / .vstack /
   .row-ops / .empty-hint 这几个类在模板里挂了一路，但一个规则都没有。
   前三个只是"有个类名没样式"（flex 的 gap 都在行内 style 里补了，暂时不出错）；
   .row-ops 是开庭表和任务表里那排操作按钮的容器——**完全没有定义**，
   于是按钮之间没有间距、也不参与 flex 对齐，看起来像粘在一起。 */
.related-cases-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.related-case-item {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 6px;
  width: 100%;
  padding: 10px 12px;
  border: 1px solid transparent;
  border-radius: var(--c-radius);
  background: var(--c-bg-hover);
  text-align: left;
  cursor: pointer;
  transition:
    background var(--motion-fast) var(--ease-out),
    border-color var(--motion-fast) var(--ease-out),
    transform var(--motion-fast) var(--ease-out);
}
.related-case-item:hover {
  background: var(--c-bg-subtle);
  border-color: var(--c-border);
}
.related-case-item:active { transform: scale(0.99); }
.related-case-item:focus-visible {
  outline: none;
  border-color: var(--c-primary);
  box-shadow: 0 0 0 2px var(--focus-ring);
}

.rc-name {
  font-size: 13px;
  font-weight: 500;
  color: var(--c-text);
}

.rc-tags { gap: 6px; }

.rc-track {
  background: var(--c-primary-light);
  color: var(--c-primary);
}

.rc-relation {
  background: var(--c-bg-card);
  color: var(--c-text-secondary);
  border: 1px solid var(--c-border-light);
}

.row-ops {
  display: flex;
  align-items: center;
  gap: 6px;
}

/* 补漏：开庭表和任务表里用了几个 Tailwind 命名的工具类
   （.font-mono / .text-primary / .font-semibold / .text-xs / .text-text-muted），
   本项目没有 Tailwind，这些类一个都没定义过——开庭日期本该等宽加粗主色，
   实际渲染成普通正文。值全部走既有 token。
   （命名不统一这件事留到模块 11 的共享工具类收敛时再改，这里先让样式生效。） */
.font-mono { font-family: var(--font-mono); }
.text-primary { color: var(--c-primary); }
.font-semibold { font-weight: 600; }
.text-xs { font-size: 11px; }
.text-text-muted { color: var(--c-text-muted); }

/* ── 程序期限与统筹 ──────────────────────────────────────────────── */
.tracks-container {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.track-panel {
  border: 1px solid var(--c-border-light);
  border-radius: var(--c-radius);
  padding: 12px 14px;
}

.track-panel-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  margin-bottom: 12px;
}

.tp-title {
  font-size: 13px;
  font-weight: 600;
  color: var(--c-text);
}

.track-stepper {
  display: flex;
  align-items: center;
  gap: 10px;
}

.tp-step {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--c-text-secondary);
}

.tp-step.active {
  color: var(--c-text);
  font-weight: 500;
}

.tp-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--c-primary);
}

.tp-dot.muted {
  background: var(--gray-300);
}

.tp-line {
  flex: 1;
  height: 1px;
  background: var(--c-border);
}

/* ── 动态轨迹时间线 ────────────────────────────────────────── */
.timeline-stream {
  display: flex;
  flex-direction: column;
}

.t-row {
  display: flex;
  gap: 12px;
  min-height: 38px;
}

.t-date {
  width: 48px;
  font-size: 11px;
  color: var(--c-text-secondary);
  font-family: var(--font-mono);
  text-align: right;
  padding-top: 2px;
  flex-shrink: 0;
}

.t-track {
  width: 12px;
  display: flex;
  justify-content: center;
  position: relative;
  flex-shrink: 0;
}

.t-track::before {
  content: "";
  position: absolute;
  top: 0;
  bottom: 0;
  left: 50%;
  width: 1px;
  background: var(--c-border);
}

.t-row:first-child .t-track::before { top: 6px; }
.t-row:last-child .t-track::before { height: 6px; }

.t-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--c-primary);
  margin-top: 6px;
  z-index: 1;
}

.t-body {
  flex: 1;
  padding-bottom: 10px;
}

.t-summary {
  font-size: 12.5px;
  color: var(--c-text);
  font-weight: 500;
}

.t-detail {
  font-size: 11px;
  color: var(--c-text-secondary);
}

/* 补漏：模板里 (.t-head) 实际渲染的是 .t-title / .t-author / .t-desc，
   但本地样式块只定义了 .t-date/.t-track/.t-dot/.t-body/.t-summary/.t-detail
   ——后两个从来没有元素用。结果整条动态没有任何排版层级：标题不加粗、
   作者不弱化、描述不缩小，三条信息一样重，一条动态轨迹读起来像一堵字墙。
   min-width:0 + ellipsis：标题栏是 flex 行，长标题会把 .t-author 挤出行外。 */
.t-head {
  display: flex;
  align-items: baseline;
  gap: 8px;
  min-width: 0;
}

.t-title {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12.5px;
  font-weight: 600;
  color: var(--c-text);
}

.t-author {
  flex-shrink: 0;
  font-size: 11px;
  color: var(--c-text-muted);
}

.t-desc {
  font-size: 11.5px;
  color: var(--c-text-secondary);
  line-height: 1.55;
  overflow-wrap: anywhere;
}

/* ── 药丸标签 ──────────────────────────────────────────────── */
.tag {
  display: inline-flex;
  align-items: center;
  height: 18px;
  padding: 0 7px;
  border-radius: 999px;
  font-size: 10px;
  font-weight: 500;
  white-space: nowrap;
}

.tag.blue { background: var(--c-primary-light); color: var(--c-primary); }
.tag.purple { background: var(--c-info-light); color: var(--c-info); }
.tag.green { background: var(--c-success-light); color: var(--c-success); }
.tag.amber { background: var(--c-warning-light); color: var(--c-warning); }
.tag.red { background: var(--c-danger-light); color: var(--c-danger); }
.tag.solid-blue { background: var(--c-primary); color: var(--c-primary-contrast); }
.tag.text-3 { background: var(--gray-100); color: var(--c-text-secondary); }
/* 补漏：`smartTags`（:177/:180）推的 'tag gradient-purple' / 'tag gradient-red'
   两个类此前在全仓库没有任何定义，于是"多轨并行 / 民刑交织"两颗药丸只剩 .tag
   的底子——一个没有底色也没有字色的空心圆角框。
   直接复用 .tag.purple / .tag.red 的语义 token：不搞真渐变，
   渐变里必然要写 hex，而那正是暗色主题下必瞎的那一类。 */
.tag.gradient-purple { background: var(--c-info-light); color: var(--c-info); }
.tag.gradient-red { background: var(--c-danger-light); color: var(--c-danger); }
/* `.tag.sm` 同样没有定义过。关联案件卡里两颗小药丸用的是它。 */
.tag.sm { height: 16px; padding: 0 6px; font-size: 9.5px; }

.btn-sm {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  height: 24px;
  padding: 0 9px;
  border-radius: var(--c-radius);
  font-size: 11px;
  font-weight: 500;
  cursor: pointer;
  border: 1px solid var(--c-border);
  background: var(--c-surface);
  color: var(--c-text-regular);
  font-family: inherit;
  /* 修前 transition: all + 没有 :active。all 会把 height/padding/border-radius
     一起插值；这颗按钮在开庭表、任务表、Hero 卡里到处都是，是全页最密的控件。 */
  transition: background var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out);
}

.btn-sm:hover {
  border-color: var(--gray-400);
  color: var(--c-text);
}

.btn-sm:active { transform: translateY(1px); }

.btn-sm.primary {
  background: var(--c-primary);
  color: var(--c-primary-contrast);
  border-color: transparent;
}

.btn-sm.primary:hover {
  background: var(--c-primary-hover);
}

.btn-sm.primary:active { transform: translateY(1px); }

.text-danger { color: var(--c-danger) !important; }
.text-success { color: var(--c-success) !important; }

/* ── 表格与列表布局 ────────────────────────────────────────── */
.hearings-table-wrap,
.tasks-table-wrap {
  overflow-x: auto;
}
.hearing-filters { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; padding: 10px 0; }
.form-warning { margin: 0 0 8px; font-size: 12px; color: var(--c-warning); line-height: 1.6; }
.hearing-audit { margin-top: 4px; }
.hearing-countdown { display: block; color: var(--c-warning); font-size: 11px; }
.hearing-reminders { margin-top: 2px; font-size: 11px; color: var(--c-text-secondary); }
.reminder-detail { margin: 0; padding-left: 16px; font-size: 12px; line-height: 1.8; }
.hearing-audit-list { margin: 6px 0 0; padding-left: 16px; font-size: 12px; color: var(--c-text-regular); line-height: 1.8; }
.hearing-audit-list .audit-time { color: var(--c-text-secondary); margin-right: 8px; font-variant-numeric: tabular-nums; }
.hearing-audit-list .audit-change { font-weight: 600; }
.hearing-audit-list .audit-venue, .hearing-audit-list .audit-reason { display: block; color: var(--c-text-secondary); }

.data-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 12.5px;
  text-align: left;
}

.data-table th {
  padding: 8px 12px;
  background: var(--c-bg-subtle, #f8fafc);
  color: var(--c-text-secondary, #64748b);
  font-weight: 600;
  border-bottom: 1px solid var(--c-border);
  font-size: 11.5px;
}

.data-table td {
  padding: 10px 12px;
  border-bottom: 1px solid var(--c-border-light, #f1f5f9);
  vertical-align: middle;
}

.data-table tr:hover td {
  background: var(--c-bg-hover, #f8fafc);
}

.data-table tr.row-done td {
  opacity: 0.65;
}

.task-title {
  font-weight: 500;
  color: var(--c-text-main, #1e293b);
}

.task-title.done {
  text-decoration: line-through;
  color: var(--c-text-muted, #94a3b8);
}

.task-desc {
  font-size: 11px;
  color: var(--c-text-muted, #64748b);
  margin-top: 2px;
}


/* ── 全量字段网格编辑 ──────────────────────────────────────── */
.fields-grid-layout {
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 16px 24px;
}

.field-item {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.field-item.full-width {
  grid-column: 1 / -1;
}

.field-label {
  font-size: 11.5px;
  font-weight: 600;
  color: var(--c-text-secondary, #64748b);
}

.field-val {
  font-size: 13px;
  color: var(--c-text-main, #1e293b);
  padding: 4px 0;
  min-height: 24px;
}
.tab-group-label { align-self: center; padding: 0 4px; font-size: 11px; color: var(--c-text-secondary); }
.detail-tabs { flex-wrap: wrap; row-gap: 6px; }
</style>
