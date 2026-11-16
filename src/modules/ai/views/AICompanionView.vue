<script setup>
import { ref, computed, onMounted, onBeforeUnmount, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { casyContext } from '../../../core/plugin/context'
import { todayLocalISO } from '../../../shared/utils/date'
import { ElMessage } from 'element-plus'
import { 
  ChatDotRound, 
  List, 
  Document, 
  DataBoard,
  Setting,
  Warning
} from '../../../shared/icons'
import AIChatPanel from '../components/AIChatPanel.vue'
import EmptyState from '../../../shared/components/EmptyState.vue'
import AIAuditView from './AIAuditView.vue'
import DecisionsView from './DecisionsView.vue'
import { useTasksStore } from '../../../stores/tasks'

const tasksStore = useTasksStore()

const route = useRoute()
const router = useRouter()

// 工具统计（插件系统异步初始化，就绪后刷新）
const tools = ref([])
const toolStats = computed(() => {
  const categories = {}
  tools.value.forEach(t => {
    const cat = t.category || 'other'
    categories[cat] = (categories[cat] || 0) + 1
  })
  return { total: tools.value.length, categories }
})

function refreshTools() {
  const next = casyContext.getTools().filter(tool => typeof tool.policy?.write === 'boolean')
  // 修前是无条件赋值：tools 换个新数组引用 → toolStats 重算 → validTabs 重算
  // （它每次求值都返回**新的数组字面量**）→ 下面那个多源 watch 按元素 Object.is
  // 比较，新数组恒被判为"变了" → 回调第一行把 route.query.tab 重新盖回 activeTab。
  // activeTab 从不回写 URL，所以这个覆盖看不出来源：从 /ai?tab=decisions 进来，
  // 用户点"AI 对话"，600ms 后（以及每次在设置页改工具策略）被无条件弹回决策记录。
  // 工具集没变就别换引用——plugins:ready 那次是真的会变，深链照样生效。
  const prev = tools.value
  if (prev.length === next.length && prev.every((t, i) => t.name === next[i].name)) return
  tools.value = next
}

let stopTools = () => {}
const stopPolicy = casyContext.on('tools:policy-changed', refreshTools)
let refreshTimer
onMounted(() => {
  refreshTools()
  stopTools = casyContext.on('plugins:ready', () => refreshTools())
  // 防御：插件可能已在挂载前就绪（事件已错过），延迟兜底刷新一次
  refreshTimer = setTimeout(refreshTools, 600)
})

onBeforeUnmount(() => { stopPolicy(); stopTools(); clearTimeout(refreshTimer) })

// 支持从外部跳转定位 tab（如决策复核横幅 → /ai?tab=decisions）
// 插件系统是异步初始化的，toolStats.total 会在挂载后从 0 变成 N
// 两个常量提到外面：computed 每次求值都返回新数组字面量的话，只要 tools 换一次引用
// （refreshTools 哪怕内容没变也会换），watch 就必然重跑一遍并把 activeTab 盖回 URL。
const TABS_BASE = ['recommend', 'chat', 'audit', 'decisions']
const TABS_WITH_TOOLS = [...TABS_BASE, 'tools']
const validTabs = computed(() => (toolStats.value.total > 0 ? TABS_WITH_TOOLS : TABS_BASE))
const activeTab = ref(validTabs.value.includes(route.query.tab) ? route.query.tab : 'chat')

// 两个来源都要盯：原来只 watch route.query.tab，于是 /ai?tab=tools 这种深链
// 在插件就绪前落在"对话"上，plugins:ready 之后 tools tab 出现了，视图却不切过去。
// 同时兜住反向情况：tools tab 在用户眼前消失时，activeTab 不能留在已不存在的 pane 上
// （el-tabs 不会自动改 clamp，所有 pane 都会 v-show=false，内容区整块变白）。
watch(
  [() => route.query.tab, validTabs],
  () => {
    const tab = route.query.tab
    if (validTabs.value.includes(tab)) activeTab.value = tab
    else if (!validTabs.value.includes(activeTab.value)) activeTab.value = 'chat'
  },
  { immediate: true }
)
const aiConfig = ref(null)
const aiUsage = ref(null)
const loading = ref(false)
const configError = ref('')

// AI 状态摘要
const statusSummary = computed(() => {
  const todayCalls = aiUsage.value?.usedToday ?? 0
  const dailyLimit = aiConfig.value?.dailyLimit ?? 50
  const remaining = dailyLimit === 0 ? '不限' : Math.max(0, dailyLimit - todayCalls)
  const mode = aiConfig.value?.mode ?? 'noop'

  return {
    todayCalls,
    dailyLimit,
    remaining,
    mode,
    modeLabel: mode === 'noop' ? '规则匹配' : mode === 'ollama' ? 'Ollama' : 'OpenAI',
    // 修前 modeColor 是 #909399 / #67C23A，配 el-tag 的 effect="dark"（白字压底）
    // 分别是 3.07:1 / 2.22:1——12px 标签文字偏淡。改用 el-tag 的 type，让 Element Plus
    // 自己在亮/暗两套配色里挑，不必在这里手算对比度。
    modeType: mode === 'noop' ? 'info' : 'success',
  }
})

async function loadAIData() {
  loading.value = true
  configError.value = ''
  try {
    const [configResult, usageResult] = await Promise.all([
      casyContext.settings.aiConfig(),
      casyContext.settings.aiUsage(),
    ])

    if (configResult.ok) {
      aiConfig.value = configResult.data
    }
    if (usageResult.ok) {
      aiUsage.value = usageResult.data
    }
    const failure = [configResult, usageResult].find(result => !result.ok)
    if (failure) configError.value = failure.error || 'AI 状态加载失败'
  } catch (e) {
    // 修前这里没有 try/catch：插件系统还没初始化完时 casyContext.settings 是 undefined
    // （Proxy 对缺失服务返回 undefined，不抛），这句抛 TypeError → onMounted 不接
    // → loading 永真，而错误条要等 configError 才渲染，用户没有任何出口。
    configError.value = e instanceof Error ? e.message : 'AI 状态加载失败'
  } finally {
    loading.value = false
  }
}

// ============================================================
// 今日推荐（真实后端：get_today_recommendations，规则排序 §11.6）
// ============================================================
const recommendations = ref([])
const followupSuggestions = ref([])
const recommendSource = ref('rule')
const recommendDegraded = ref(false)
const recommendLoading = ref(false)
const recommendFallbackError = ref('')

/** 规则兜底：后端不可用时按 due_date 本地排序 */
function buildFallbackRecommendations() {
  // 时区（审查 P1-2）：原本用 toISOString()（UTC）取"今天"，凌晨窗口内昨天到期不判逾期。
  const today = todayLocalISO()
  return [...tasksStore.pendingTasks]
    .sort((a, b) => {
      const da = a.dueDate || '9999'
      const db = b.dueDate || '9999'
      if (da !== db) return da.localeCompare(db)
      return (b.flagged || 0) - (a.flagged || 0)
    })
    .slice(0, 5)
    .map(t => ({
      taskId: t.id,
      taskName: t.taskName,
      caseName: null,
      reason: t.dueDate
        ? (t.dueDate < today ? `已逾期，截止 ${t.dueDate}` : `截止 ${t.dueDate}`)
        : '按优先级规则排序',
      dueDate: t.dueDate || null,
      estimatedMinutes: t.estimatedMinutes || null,
    }))
}

async function loadRecommendations() {
  recommendLoading.value = true
  try {
    const result = await casyContext.ai.todayRecommendations()
    if (result.ok && result.data) {
      recommendations.value = result.data.recommendations || []
      followupSuggestions.value = result.data.followupSuggestions || []
      recommendSource.value = result.data.source || 'rule'
      recommendDegraded.value = false
    } else {
      // 降级：本地规则排序
      recommendations.value = buildFallbackRecommendations()
      followupSuggestions.value = []
      recommendDegraded.value = true
      // 兜底排序读的是 tasksStore.pendingTasks。任务列表本身加载失败时 store 不清空
      // tasks、只把原因记进 listError，于是兜底跑在一个空列表上——用户会同时看到
      // "已按截止日期规则本地排序"和"暂无推荐"两句互相矛盾的话，且找不到真正的原因。
      recommendFallbackError.value = tasksStore.listError || ''
    }
  } catch (e) {
    // 服务未就绪时这里是 TypeError。兜底降级比转圈更诚实：本地规则排序照样能看，
    // 同时把真正的原因显示出来，而不是让"推荐"页永远停在加载中。
    recommendations.value = buildFallbackRecommendations()
    followupSuggestions.value = []
    recommendDegraded.value = true
    recommendFallbackError.value = e instanceof Error ? e.message : '今日推荐读取失败'
  } finally {
    recommendLoading.value = false
  }
}

/** 采纳推荐：记录决策 + 移入今日 */
async function adoptRecommendation(rec) {
  const decisionResult = await casyContext.ai.recordDecision({
    entityType: 'task',
    entityId: rec.taskId,
    decisionType: 'recommend_today',
    decision: 'adopt',
    basis: rec.reason || null,
    status: 'confirmed',
  })
  // 留痕与移入今日必须同成败：原来这里不看 record_decision 的返回值，
  // 写入失败（SQLite 被备份/同步锁住、CHECK 约束不满足）时 moveToToday 照样成功，
  // 用户看到绿色"已移入今日"，而 §11.6 的决策留痕永久缺失，且决策记录页看不出任何异常。
  if (!decisionResult.ok) {
    ElMessage.error(decisionResult.error || '决策记录失败，已取消移入今日')
    return
  }
  const moveResult = await tasksStore.moveToToday(rec.taskId)
  if (moveResult.ok) {
    ElMessage.success(`已将「${rec.taskName}」移入今日`)
    recommendations.value = recommendations.value.filter(r => r.taskId !== rec.taskId)
  } else {
    ElMessage.error(moveResult.error || '移入今日失败')
  }
}

/** 拒绝推荐：记录决策 */
async function rejectRecommendation(rec) {
  const result = await casyContext.ai.recordDecision({
    entityType: 'task',
    entityId: rec.taskId,
    decisionType: 'recommend_today',
    decision: 'reject',
    basis: rec.reason || null,
    status: 'rejected',
  })
  if (result.ok) {
    recommendations.value = recommendations.value.filter(r => r.taskId !== rec.taskId)
    // 不说"后续推荐将参考"：recommender.rs 只按 due_date/flagged/priority/start_bucket
    // 打分，从不读 decisions 表，拒绝对明天的推荐没有任何影响。
    // 承诺一个系统没有的行为比不说话更糟——用户以为它在学，其实没有。
    ElMessage.info('已记录拒绝')
  } else {
    // 失败必须给反馈：否则用户不知道点没点上，会再点一次，
    // 第二次成功时决策记录里就多出一条重复的 reject。
    ElMessage.error(result.error || '决策记录失败')
  }
}

// ============================================================
// 学习洞察（§11.9 行为学习闭环）
// ============================================================
const learningAnalysis = ref(null)
const learningDegraded = ref(false)
const calibrating = ref(false)

async function loadLearningAnalysis() {
  try {
    const result = await casyContext.ai.learningAnalysis()
    if (result.ok && result.data) {
      learningAnalysis.value = result.data
      learningDegraded.value = false
    } else {
      learningAnalysis.value = null
      learningDegraded.value = true
    }
  } catch (e) {
    // 服务未就绪时这里是 TypeError；降级标志让这一区显示"暂不可用"而不是空白
    learningAnalysis.value = null
    learningDegraded.value = true
    console.warn('[Casy] 学习洞察读取失败:', e instanceof Error ? e.message : e)
  }
}

async function applyCalibration() {
  calibrating.value = true
  try {
    const result = await casyContext.ai.applyCalibration()
    if (result.ok && result.data) {
      ElMessage.success(`已校准 ${result.data.calibratedCount} 条任务的预估耗时`)
      await loadLearningAnalysis()
    } else {
      ElMessage.error(result.error || '校准失败')
    }
  } catch (e) {
    ElMessage.error(e instanceof Error ? e.message : '校准失败')
  } finally {
    calibrating.value = false
  }
}

/** 耗时统计行的准确度展示 */
function accuracyLabel(accuracy) {
  if (accuracy == null) return '-'
  return `${Math.round(accuracy * 100)}%`
}

// ============================================================
// 记忆确认区（蒸馏候选）
// ============================================================
const pendingMemories = ref([])
const memoriesDegraded = ref(false)
const memoriesLoading = ref(false)

async function loadPendingMemories() {
  // 没有自己的 loading 位：两个数组初值都是 []，空态分支在挂载时立刻渲染，
  // 用户会先看到一句"没有待确认的候选记忆"再变成有内容——一次假的空结果。
  memoriesLoading.value = true
  try {
    const result = await casyContext.ai.pendingMemories()
    if (result.ok) {
      pendingMemories.value = result.data || []
      memoriesDegraded.value = false
    } else {
      pendingMemories.value = []
      memoriesDegraded.value = true
    }
  } catch (e) {
    pendingMemories.value = []
    memoriesDegraded.value = true
    console.warn('[Casy] 候选记忆读取失败:', e instanceof Error ? e.message : e)
  } finally {
    memoriesLoading.value = false
  }
}

async function confirmMemory(item) {
  const result = await casyContext.ai.confirmMemory(item.id, true)
  if (result.ok) {
    pendingMemories.value = pendingMemories.value.filter(m => m.id !== item.id)
    ElMessage.success('已采纳并沉淀到知识库')
  } else {
    ElMessage.error(result.error || '操作失败')
  }
}

async function dismissMemory(item) {
  const result = await casyContext.ai.dismissMemory(item.id)
  if (result.ok) {
    pendingMemories.value = pendingMemories.value.filter(m => m.id !== item.id)
    ElMessage.info('已忽略')
  } else {
    ElMessage.error(result.error || '操作失败')
  }
}

function memoryLayerLabel(layer) {
  const map = { working: '工作记忆', episodic: '情景记忆', semantic: '语义记忆' }
  return map[layer] || layer
}

// ============================================================
// 关联洞察确认区（隐性关联学习，照记忆确认区模式）
// ============================================================
const pendingInsights = ref([])
const insightsDegraded = ref(false)
const insightsLoading = ref(false)
const generatingInsights = ref(false)

async function loadPendingInsights() {
  insightsLoading.value = true
  try {
    const result = await casyContext.ai.pendingInsights()
    if (result.ok) {
      pendingInsights.value = result.data || []
      insightsDegraded.value = false
    } else {
      pendingInsights.value = []
      insightsDegraded.value = true
    }
  } catch (e) {
    pendingInsights.value = []
    insightsDegraded.value = true
    console.warn('[Casy] 关联洞察读取失败:', e instanceof Error ? e.message : e)
  } finally {
    insightsLoading.value = false
  }
}

async function runInsightsAnalysis() {
  generatingInsights.value = true
  try {
    const result = await casyContext.ai.generateInsights()
    if (result.ok && result.data) {
      const inserted = result.data.inserted ?? 0
      // AI 未配置 / 调用失败时 inserted 同样是 0（后端回报 degraded）。
      // 原来两种情形都弹"分析完成，暂无新增洞察"，用户没配 AI 却被告知分析完成，
      // 会以为库里真的没有隐性关联。
      if (result.data.degraded) {
        ElMessage.warning('AI 后端未配置或调用失败，本轮未做关联分析')
      } else {
        ElMessage.success(inserted > 0 ? `新增 ${inserted} 条关联洞察` : '分析完成，暂无新增洞察')
      }
      insightsDegraded.value = false
      await loadPendingInsights()
    } else {
      // 失败必须说出原因（AI 未配置？库被锁？）。原来只置 degraded，
      // 而 degraded 也是列表加载失败用的同一个旗，于是一次"分析失败"会渲染成
      // "关联洞察服务暂不可用"，旁边那个重试按钮还只重跑列表、不重跑分析。
      ElMessage.error(result.error || '关联洞察分析失败')
      insightsDegraded.value = true
    }
  } catch (e) {
    // 同文件的 applyCalibration 和五个 loader 都用了 finally，这里是唯一漏的。
    // generateInsights 当前只转 tauriCallSafe 不抛；一旦抛出（服务注册失败等），
    // "立即分析"按钮 :loading="generatingInsights" 会永久转圈并禁用。
    ElMessage.error(e instanceof Error && e.message ? e.message : '关联洞察分析失败')
    insightsDegraded.value = true
  } finally {
    generatingInsights.value = false
  }
}

async function confirmInsight(item, sinkToKnowledge) {
  const result = await casyContext.ai.confirmInsight(item.id, sinkToKnowledge)
  if (result.ok) {
    pendingInsights.value = pendingInsights.value.filter(i => i.id !== item.id)
    ElMessage.success(sinkToKnowledge ? '已采纳并沉淀到知识库' : '已确认')
    loadPendingInsights()
  } else {
    ElMessage.error(result.error || '操作失败')
  }
}

async function dismissInsight(item) {
  const result = await casyContext.ai.dismissInsight(item.id)
  if (result.ok) {
    pendingInsights.value = pendingInsights.value.filter(i => i.id !== item.id)
    ElMessage.info('已忽略')
    loadPendingInsights()
  } else {
    ElMessage.error(result.error || '操作失败')
  }
}

/** sourceRef 为 JSON [{table, id}]，返回可点击的来源对象数组 */
function insightSourceRefs(sourceRef) {
  const refs = Array.isArray(sourceRef) ? sourceRef : sourceRef ? [sourceRef] : []
  return refs
    .map(r => {
      if (!r || !r.table) return null
      // 映射表名到路由
      const routeMap = {
        cases: { name: 'case-detail', params: { id: r.id } },
        tasks: { name: 'tasks', query: { edit: r.id } },
        knowledge_items: { name: 'knowledge' },
        decisions: { name: 'ai', query: { tab: 'decisions' } },
      }
      return {
        label: `${r.table}:${r.id ?? ''}`,
        route: routeMap[r.table] || null,
        table: r.table,
        id: r.id,
      }
    })
    .filter(Boolean)
}

/** 兼容旧代码的字符串版本 */
function insightSourceLabel(sourceRef) {
  return insightSourceRefs(sourceRef).map(r => r.label).join('、')
}

/** 点击来源跳转到原始数据 */
function navigateToSource(source) {
  if (!source || !source.route) return
  if (source.table === 'cases') {
    router.push({ name: 'case-detail', params: { id: source.id } })
  } else if (source.table === 'tasks') {
    router.push({ name: 'tasks', query: { edit: source.id } })
  } else if (source.table === 'knowledge_items') {
    router.push({ name: 'knowledge' })
  } else if (source.table === 'decisions') {
    router.push({ name: 'ai', query: { tab: 'decisions' } })
  }
}

// ============================================================
// 报表历史（smart_summaries，§11.3 报表浏览）
// ============================================================
const summaryTab = ref('daily') // daily 每日早报 / weekly 每周总结
const summaries = ref([])
const summariesDegraded = ref(false)
const summariesLoading = ref(false)
const expandedSummaryId = ref(null)
let summariesRequest = 0

async function loadSummaries() {
  // 请求序号：summaryTab 的切换没有防抖也没有 :disabled，
  // 快速点"每周总结/每日早报"会让两个请求在飞。旧响应后到就会把周报数据
  // 留在标着"每日早报"的面板里，屏幕上没有任何异常提示。
  const request = ++summariesRequest
  summariesLoading.value = true
  try {
    const result = await casyContext.ai.listSummaries(summaryTab.value, 20)
    // 过期响应直接丢：loading 归更新的请求管，这里不许动它
    if (request !== summariesRequest) return
    if (result.ok) {
      summaries.value = result.data || []
      summariesDegraded.value = false
    } else {
      summaries.value = []
      summariesDegraded.value = true
    }
  } catch (e) {
    // 服务未就绪时这里是 TypeError。过期响应照样不管 loading。
    if (request !== summariesRequest) return
    summaries.value = []
    summariesDegraded.value = true
    console.warn('[Casy] 总结列表读取失败:', e instanceof Error ? e.message : e)
  } finally {
    if (request === summariesRequest) summariesLoading.value = false
  }
}

watch(summaryTab, () => {
  expandedSummaryId.value = null
  loadSummaries()
})

function toggleSummary(id) {
  expandedSummaryId.value = expandedSummaryId.value === id ? null : id
}

/** 极简 Markdown 渲染：标题/列表/加粗（同 HomeView 早报，不引入新依赖） */
function renderMarkdown(md) {
  if (!md) return ''
  const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
  const inline = (s) => esc(s).replace(/\*\*(.+?)\*\*/g, '<strong>$1</strong>')
  let html = ''
  let inList = false
  for (const line of md.split('\n')) {
    const t = line.trim()
    if (t.startsWith('- ') || t.startsWith('* ')) {
      if (!inList) { html += '<ul>'; inList = true }
      html += `<li>${inline(t.slice(2))}</li>`
      continue
    }
    if (inList) { html += '</ul>'; inList = false }
    if (!t) continue
    if (t.startsWith('### ')) html += `<h5>${inline(t.slice(4))}</h5>`
    else if (t.startsWith('## ')) html += `<h4>${inline(t.slice(3))}</h4>`
    else if (t.startsWith('# ')) html += `<h3>${inline(t.slice(2))}</h3>`
    else html += `<p>${inline(t)}</p>`
  }
  if (inList) html += '</ul>'
  return html
}

// 审查 P2-1：v-html 里直接调用 renderMarkdown(s.content) 会在每次重渲染都重跑渲染函数。
// 这里预计算 renderedContent，仅在 summaries 变化时渲染一次（内容来自 AI/规则引擎，需先转义）。
const renderedSummaries = computed(() =>
  (summaries.value || []).map(s => ({ ...s, renderedContent: renderMarkdown(s.content) }))
)

onMounted(async () => {
  loadAIData()
  // 六个 loader 互不依赖，任何一个抛异常都不该让后面几个整批不跑：
  // 服务未就绪时 `casyContext.<svc>` 是 undefined（Proxy 对缺失服务返回 undefined，
  // 不抛），方法调用会 TypeError，而这里原来是串在同一条 async 链上。
  try { await tasksStore.loadTasks() } catch (e) { console.warn('[Casy] 任务列表加载异常:', e instanceof Error ? e.message : e) }
  loadRecommendations()
  loadLearningAnalysis()
  loadPendingMemories()
  loadPendingInsights()
  loadSummaries()
})
</script>

<template>
  <div class="ai-companion-page">
    <el-alert v-if="configError" :title="configError" type="error" :closable="false"><el-button text @click="loadAIData">重试</el-button></el-alert>
    <!-- 页面头部 -->
    <div class="page-header ui-row ui-row--between">
      <div class="header-left">
        <h3>AI 智伴</h3>
        <span class="header-desc">智能对话 · 工具调用 · 审计追踪</span>
      </div>
    </div>

    <!-- AI 状态摘要 -->
    <div class="status-bar">
      <div class="status-item ui-row">
        <span class="status-label">AI 模式</span>
        <el-tag :type="statusSummary.modeType" size="small">
          {{ statusSummary.modeLabel }}
        </el-tag>
      </div>
      <el-divider direction="vertical" />
      <div class="status-item ui-row">
        <span class="status-label">今日调用</span>
        <span class="status-value">{{ configError ? '暂不可用' : statusSummary.todayCalls }}</span>
      </div>
      <el-divider direction="vertical" />
      <div class="status-item ui-row">
        <span class="status-label">剩余配额</span>
        <span class="status-value" :class="{ 'text-warning': statusSummary.remaining !== '不限' && statusSummary.remaining < 10 }">
          {{ configError ? '暂不可用' : statusSummary.remaining }}
        </span>
      </div>
      <el-divider direction="vertical" />
      <div class="status-item ui-row">
        <span class="status-label">已注册工具</span>
        <span class="status-value">{{ toolStats.total }}</span>
      </div>
    </div>

    <!-- 主要内容区 -->
    <el-tabs v-model="activeTab" class="main-tabs">
      <el-tab-pane name="recommend">
        <template #label>
          <el-icon><DataBoard /></el-icon>
          <span>今日推荐</span>
        </template>
        <div class="recommend-section" v-loading="recommendLoading">
          <div class="recommend-header">
            <h4>AI 推荐决策引擎</h4>
            <span class="recommend-sub">
              {{ recommendSource === 'ai' ? 'AI 智能推荐' : '基于规则排序（due_date + flagged + 案件阶段）' }}
            </span>
          </div>

          <!-- 降级提示条：推荐服务不可用 → 本地规则排序兜底 -->
          <div v-if="recommendDegraded" class="degrade-banner" role="alert">
            <el-icon><Warning /></el-icon>
            <span v-if="recommendFallbackError">任务列表加载失败（{{ recommendFallbackError }}），暂无可用推荐</span>
            <span v-else>推荐服务不可用，已按截止日期规则本地排序</span>
            <el-button text @click="loadRecommendations">重试</el-button>
          </div>

          <div class="recommend-cards">
            <div class="recommend-card">
              <div class="recommend-card-title">
                今日任务推荐
              </div>
              <div class="recommend-card-body">
                <div v-for="(rec, idx) in recommendations" :key="rec.taskId" class="recommend-item">
                  <span class="recommend-order">{{ idx + 1 }}</span>
                  <div class="recommend-info">
                    <div class="recommend-name">{{ rec.taskName }}</div>
                    <div class="recommend-reason">
                      {{ rec.reason }}
                      <template v-if="rec.estimatedMinutes"> · 预估 {{ rec.estimatedMinutes }} 分钟</template>
                      <template v-if="rec.caseName"> · {{ rec.caseName }}</template>
                    </div>
                  </div>
                  <el-button size="small" type="primary" plain @click="adoptRecommendation(rec)">采纳</el-button>
                  <el-button size="small" text @click="rejectRecommendation(rec)">拒绝</el-button>
                </div>
                <div v-if="recommendations.length === 0" class="recommend-empty ui-text ui-text--secondary">
                  <EmptyState type="custom" compact hide-action title="暂无推荐" />
                </div>
              </div>
            </div>

            <div class="recommend-card">
              <div class="recommend-card-title">
                等待跟进建议
              </div>
              <div class="recommend-card-body">
                <div v-for="item in followupSuggestions" :key="item.taskId" class="recommend-item">
                  <div class="recommend-info">
                    <div class="recommend-name">{{ item.taskName }}</div>
                    <div class="recommend-reason">
                      {{ item.reason }}
                      <template v-if="item.waitingFor"> · 等 {{ item.waitingFor }}</template>
                      <template v-if="item.waitingDays"> · 已等 {{ item.waitingDays }} 天</template>
                    </div>
                  </div>
                </div>
                <div v-if="followupSuggestions.length === 0" class="recommend-empty ui-text ui-text--secondary">
                  无需跟进
                </div>
              </div>
            </div>
          </div>

          <!-- 学习洞察（§11.9 行为学习闭环） -->
          <div class="recommend-card insight-card">
            <div class="recommend-card-title">
              学习洞察
              <el-button
                size="small"
                type="primary"
                plain
                class="insight-action"
                :loading="calibrating"
                :disabled="learningDegraded || !learningAnalysis || !learningAnalysis.pendingCalibrationCount"
                @click="applyCalibration"
              >
                一键校准预估
                <template v-if="learningAnalysis && learningAnalysis.pendingCalibrationCount">
                  （{{ learningAnalysis.pendingCalibrationCount }} 条待校准）
                </template>
              </el-button>
            </div>
            <div class="recommend-card-body">
              <div v-if="learningDegraded" class="degrade-banner" role="alert">
                <el-icon><Warning /></el-icon>
                <span>学习分析数据暂不可用</span>
                <el-button text @click="loadLearningAnalysis">重试</el-button>
              </div>
              <template v-else-if="learningAnalysis">
                <div v-if="learningAnalysis.lastCalibratedAt" class="insight-meta">
                  上次校准：{{ learningAnalysis.lastCalibratedAt }}，累计校准 {{ learningAnalysis.calibratedTaskCount }} 条
                </div>
                <div class="insight-grid">
                  <div class="insight-block">
                    <div class="insight-block-title">耗时校准</div>
                    <div v-if="learningAnalysis.durationStats.length === 0" class="recommend-empty ui-text ui-text--secondary">样本不足</div>
                    <div v-for="s in learningAnalysis.durationStats" :key="s.taskPattern" class="insight-row">
                      <span class="insight-key">{{ s.taskPattern }}</span>
                      <span class="insight-val">
                        预估 {{ Math.round(s.avgEstimated) }}′ → 实际 {{ Math.round(s.avgActual) }}′
                        · 准确度 {{ accuracyLabel(s.accuracy) }} · {{ s.sampleCount }} 样本
                      </span>
                    </div>
                  </div>
                  <div class="insight-block">
                    <div class="insight-block-title">活跃时段</div>
                    <div v-if="learningAnalysis.activityPatterns.length === 0" class="recommend-empty ui-text ui-text--secondary">样本不足</div>
                    <div v-for="p in learningAnalysis.activityPatterns.slice(0, 5)" :key="p.hour" class="insight-row">
                      <span class="insight-key">{{ p.hour }}:00</span>
                      <span class="insight-val">完成 {{ p.completions }} 次 · {{ Math.round(p.percentage * 100) }}%</span>
                    </div>
                  </div>
                  <div class="insight-block">
                    <div class="insight-block-title">延期模式</div>
                    <div v-if="learningAnalysis.delayPatterns.length === 0" class="recommend-empty ui-text ui-text--secondary">无明显延期模式</div>
                    <div v-for="d in learningAnalysis.delayPatterns" :key="d.caseType" class="insight-row">
                      <span class="insight-key">{{ d.caseType }}</span>
                      <span class="insight-val">
                        平均延期 {{ d.avgDelayDays.toFixed(1) }} 天 · 延期率 {{ Math.round(d.delayRate * 100) }}%
                      </span>
                    </div>
                  </div>
                </div>
              </template>
              <div v-else class="recommend-empty ui-text ui-text--secondary">加载中…</div>
            </div>
          </div>

          <!-- 记忆确认区（蒸馏候选） -->
          <div class="recommend-card insight-card">
            <div class="recommend-card-title">
              记忆确认区
              <span class="recommend-sub" style="margin-left: 8px">蒸馏候选需人工确认后才入库</span>
            </div>
            <div class="recommend-card-body" v-loading="memoriesLoading">
              <div v-if="memoriesDegraded" class="degrade-banner" role="alert">
                <el-icon><Warning /></el-icon>
                <span>记忆服务暂不可用</span>
                <el-button text @click="loadPendingMemories">重试</el-button>
              </div>
              <template v-else>
                <div v-for="m in pendingMemories" :key="m.id" class="recommend-item">
                  <div class="recommend-info">
                    <div class="recommend-name">{{ m.content }}</div>
                    <div class="recommend-reason">
                      {{ memoryLayerLabel(m.layer) }} · 置信度 {{ Math.round((m.confidence || 0) * 100) }}%
                      <template v-if="m.createdAt"> · {{ m.createdAt.substring(0, 10) }}</template>
                    </div>
                  </div>
                  <el-button size="small" type="primary" plain @click="confirmMemory(m)">采纳入库</el-button>
                  <el-button size="small" text @click="dismissMemory(m)">忽略</el-button>
                </div>
                <div v-if="!memoriesLoading && pendingMemories.length === 0" class="recommend-empty ui-text ui-text--secondary">
                  没有待确认的候选记忆
                </div>
              </template>
            </div>
          </div>

          <!-- 关联洞察确认区（隐性关联学习 §3.2 通道 B） -->
          <div class="recommend-card insight-card">
            <div class="recommend-card-title">
              关联洞察
              <span class="recommend-sub" style="margin-left: 8px">隐性关联需人工确认后才生效</span>
              <el-button
                size="small"
                type="primary"
                plain
                class="insight-action"
                :loading="generatingInsights"
                @click="runInsightsAnalysis"
              >
                立即分析
              </el-button>
            </div>
            <div class="recommend-card-body" v-loading="insightsLoading">
              <div v-if="insightsDegraded" class="degrade-banner" role="alert">
                <el-icon><Warning /></el-icon>
                <span>关联洞察服务暂不可用</span>
                <el-button text @click="loadPendingInsights">重试</el-button>
              </div>
              <template v-else>
                <div v-for="ins in pendingInsights" :key="ins.id" class="recommend-item">
                  <div class="recommend-info">
                    <div class="recommend-name">{{ ins.title }}</div>
                    <div class="recommend-reason">{{ ins.content }}</div>
                    <div class="recommend-reason">
                      置信度 {{ Math.round((ins.confidence || 0) * 100) }}%
                      <template v-if="insightSourceRefs(ins.sourceRef).length">
                        · 来源
                        <template v-for="(src, idx) in insightSourceRefs(ins.sourceRef)" :key="idx">
                          <el-link
                            v-if="src.route"
                            type="primary"
                            :underline="false"
                            style="font-size: 12px; vertical-align: baseline;"
                            @click="navigateToSource(src)"
                          >{{ src.label }}</el-link>
                          <span v-else style="font-size: 12px;">{{ src.label }}</span>
                          <span v-if="idx < insightSourceRefs(ins.sourceRef).length - 1">、</span>
                        </template>
                      </template>
                    </div>
                  </div>
                  <el-button size="small" type="primary" plain @click="confirmInsight(ins, true)">采纳入库</el-button>
                  <el-button size="small" plain @click="confirmInsight(ins, false)">确认</el-button>
                  <el-button size="small" text @click="dismissInsight(ins)">忽略</el-button>
                </div>
                <div v-if="!insightsLoading && pendingInsights.length === 0" class="recommend-empty ui-text ui-text--secondary">
                  没有待确认的关联洞察，可点击「立即分析」手动生成
                </div>
              </template>
            </div>
          </div>

          <!-- 报表历史（smart_summaries，§11.3 报表浏览） -->
          <div class="recommend-card insight-card">
            <div class="recommend-card-title">
              报表历史
              <el-radio-group v-model="summaryTab" size="small" class="insight-action">
                <el-radio-button value="daily">每日早报</el-radio-button>
                <el-radio-button value="weekly">每周总结</el-radio-button>
              </el-radio-group>
            </div>
            <div class="recommend-card-body" v-loading="summariesLoading">
              <template v-if="summariesDegraded">
                <div class="degrade-banner" role="alert">
                  <el-icon><Warning /></el-icon>
                  <span>报表历史读取失败</span>
                  <el-button text @click="loadSummaries">重试</el-button>
                </div>
              </template>
              <template v-else>
                <div v-for="s in renderedSummaries" :key="s.id" class="summary-item">
                  <!-- 修前是裸 div + @click：报表历史的展开/收起是这里唯一的交互，
                       键盘用户完全摸不到（全局 :focus-visible 描边救不了不可聚焦元素）。 -->
                  <div
                    class="summary-head"
                    role="button"
                    tabindex="0"
                    :aria-expanded="expandedSummaryId === s.id"
                    @click="toggleSummary(s.id)"
                    @keydown.enter.prevent="toggleSummary(s.id)"
                    @keydown.space.prevent="toggleSummary(s.id)"
                  >
                    <span class="summary-period">{{ s.periodStart || '-' }} ~ {{ s.periodEnd || '-' }}</span>
                    <el-tag
                      size="small"
                      :type="s.narrativeSource === 'ai' ? 'success' : 'info'"
                      effect="plain"
                    >
                      {{ s.narrativeSource === 'ai' ? 'AI' : '规则' }}
                    </el-tag>
                    <span class="summary-time">{{ (s.createdAt || '').substring(0, 16) }}</span>
                  </div>
                  <div
                    v-if="expandedSummaryId === s.id"
                    class="summary-content"
                    v-html="s.renderedContent"
                  ></div>
                </div>
                <div v-if="summaries.length === 0 && !summariesLoading" class="recommend-empty ui-text ui-text--secondary">
                  <EmptyState type="custom" compact hide-action
                    :title="`暂无${summaryTab === 'daily' ? '每日早报' : '每周总结'}记录，生成后会出现在这里`" />
                </div>
              </template>
            </div>
          </div>

          <div class="recommend-note">
            <el-icon><Warning /></el-icon>
            推荐与校准由规则引擎生成。配置 AI 后端后可启用智能推荐。
          </div>
        </div>
      </el-tab-pane>

      <el-tab-pane name="chat">
        <template #label>
          <el-icon><ChatDotRound /></el-icon>
          <span>AI 对话</span>
        </template>
        <AIChatPanel />
      </el-tab-pane>

      <el-tab-pane name="audit">
        <template #label>
          <el-icon><List /></el-icon>
          <span>审计日志</span>
        </template>
        <AIAuditView />
      </el-tab-pane>

      <el-tab-pane name="decisions">
        <template #label>
          <el-icon><Document /></el-icon>
          <span>决策记录</span>
        </template>
        <DecisionsView />
      </el-tab-pane>

      <el-tab-pane name="tools" v-if="toolStats.total > 0">
        <template #label>
          <el-icon><Setting /></el-icon>
          <span>工具目录</span>
        </template>
        <div class="tools-section">
          <el-card shadow="never">
            <template #header>
              <div class="card-header ui-row ui-row--between">
                <span>已启用工具</span><el-button text @click="router.push({path:'/settings',query:{tab:'tools'}})">管理工具策略</el-button>
                <el-tag size="small">{{ toolStats.total }} 个</el-tag>
              </div>
            </template>
            
            <div class="tool-categories">
              <el-tag 
                v-for="(count, category) in toolStats.categories" 
                :key="category"
                class="category-tag"
              >
                {{ category }}: {{ count }}
              </el-tag>
            </div>
            
            <div class="tool-list ui-col">
              <div 
                v-for="tool in tools" 
                :key="tool.name"
                class="tool-item"
              >
                <div class="tool-info ui-row">
                  <span class="tool-name">{{ tool.name }}</span>
                  <span class="tool-category">{{ tool.category || 'other' }}</span>
                </div>
                <div class="tool-description">{{ tool.description }}</div>
              </div>
            </div>
          </el-card>
        </div>
      </el-tab-pane>
    </el-tabs>
  </div>
</template>

<style scoped>
.ai-companion-page {
  padding: 20px;
  height: 100%;
  display: flex;
  flex-direction: column;
}

.page-header {
  margin-bottom: 16px;
}

.page-header h3 {
  margin: 0;
  font-size: 20px;
  font-weight: 600;
}

.header-desc {
  color: var(--c-text-secondary);
  font-size: 13px;
  margin-left: 12px;
}

.status-bar {
  display: flex;
  align-items: center;
  gap: 16px;
  padding: 12px 16px;
  /* 修前 #f9fafb：同卡片内 .status-value 没有 color，继承 var(--c-text)（暗色主题
     里是 #F5F7FA 一类近白），白字压近白底 = 1.05:1 —— solarized-dark / dark /
     docket-dark 下「今日调用 / 剩余配额 / 已注册工具」三个数字完全不可见。 */
  background: var(--c-bg-subtle);
  border: 1px solid var(--c-border-light);
  border-radius: 8px;
  margin-bottom: 16px;
}

.status-label {
  color: var(--c-text-secondary);
  font-size: 13px;
}

.status-value {
  font-weight: 500;
  /* 修前没有 color：暗色主题下继承近白，压在 #f9fafb 上看不见 */
  color: var(--c-text);
}

.text-warning {
  /* 修前 #e6a23c（Element Plus 默认色，不随主题翻面） */
  color: var(--c-warning);
}

.main-tabs {
  flex: 1;
  display: flex;
  flex-direction: column;
}

.main-tabs :deep(.el-tabs__content) {
  flex: 1;
  overflow: hidden;
}

.main-tabs :deep(.el-tab-pane) {
  height: 100%;
}

.tools-section {
  height: 100%;
  overflow-y: auto;
}

.tool-categories {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-bottom: 16px;
}

.category-tag {
  text-transform: capitalize;
}

.tool-item {
  padding: 12px;
  /* 修前 #e5e7eb */
  border: 1px solid var(--c-border);
  border-radius: 6px;
}

.tool-info {
  margin-bottom: 4px;
}

.tool-name {
  font-weight: 500;
  /* 修前 #3b82f6 */
  color: var(--c-primary);
}

.tool-category {
  font-size: 12px;
  color: var(--c-text-secondary);
  /* 修前 #f3f4f6：暗色主题里一枚白 chip */
  background: var(--c-bg-subtle);
  padding: 2px 6px;
  border-radius: 4px;
}

.tool-description {
  font-size: 13px;
  color: var(--c-text-secondary);
}

/* 推荐引擎样式（设计哲学 §11.6） */
.recommend-section {
  padding: 16px 0;
}

.recommend-header {
  margin-bottom: 16px;
}

.recommend-header h4 {
  margin: 0 0 4px;
  font-size: 16px;
  font-weight: 600;
  color: var(--c-text);
}

.recommend-sub {
  font-size: 12px;
  color: var(--c-text-secondary);
}

.recommend-cards {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 16px;
  margin-bottom: 16px;
}

/* 窄窗口下不重排的话，两栏各剩一半宽度，任务名和推荐理由全被截断 */
@media (max-width: 900px) {
  .recommend-cards { grid-template-columns: 1fr; }
}

.recommend-card {
  /* 修前 #FFFFFF：卡片内所有正文都是 var(--c-text)（暗色主题里是 #F5F7FA 一类近白），
     白字压白底 = 1.05:1 ——「今日推荐」tab 的任务名、推荐理由、学习洞察三栏、
     候选记忆正文、关联洞察标题、报表历史周期，在三个暗色主题下**完全不可见**，
     用户看到几张纯白方块，以为没有数据。 */
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: 8px;
  overflow: hidden;
}

.recommend-card-title {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 12px 16px;
  font-size: 14px;
  font-weight: 600;
  color: var(--c-text);
  border-bottom: 1px solid var(--c-border-light);
}

.recommend-icon {
  font-size: 18px;
}

.recommend-card-body {
  padding: 8px;
}

.recommend-item {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 12px;
  border-radius: 6px;
  border: 1px solid var(--c-border);
  margin-bottom: 8px;
  /* 修前 transition: all：all 会把 padding/border-radius 一起插值 */
  transition: background var(--motion-fast) var(--ease-out),
    border-color var(--motion-fast) var(--ease-out);
}

.recommend-item:hover {
  border-color: var(--c-border-strong);
  /* 修前 #EDF1F8：行内文字是 var(--c-text)（暗色下近白），鼠标划过任意一条推荐，
     该行文字当场消失（1.06:1），移开又出现。 */
  background: var(--c-bg-hover);
}

.recommend-item:active {
  background: var(--c-bg-selected);
}

.recommend-item:focus-visible {
  outline: 2px solid var(--c-primary);
  outline-offset: 1px;
}

.recommend-order {
  width: 24px;
  height: 24px;
  border-radius: 6px;
  /* 修前 #EDF1F8 配 var(--c-primary)：暗色主题里一枚白底序号，3.12:1 */
  background: var(--c-primary-light);
  color: var(--c-primary);
  font-size: 12px;
  font-weight: 700;
  display: grid;
  place-items: center;
  flex-shrink: 0;
}

.recommend-info {
  flex: 1;
  min-width: 0;
}

.recommend-name {
  font-size: 13px;
  font-weight: 500;
  color: var(--c-text);
}

.recommend-reason {
  font-size: 11px;
  color: var(--c-text-secondary);
  margin-top: 2px;
}

.recommend-empty {
  text-align: center;
  padding: 24px;
}

.recommend-note {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 10px 14px;
  /* 修前 #F7F1E3 / #E4D3A8 / #7A5B24：暗色主题里是一块亮奶油板 */
  background: var(--c-warning-light);
  border: 1px solid var(--c-warning);
  border-radius: 6px;
  font-size: 12px;
  color: var(--c-warning);
}

/* 降级提示条（琥珀底） */
.degrade-banner {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 12px;
  margin-bottom: 12px;
  /* 修前 #F7F1E3 / #E4D3A8 / #7A5B24：暗色主题里是一块亮奶油板 */
  background: var(--c-warning-light);
  border: 1px solid var(--c-warning);
  border-radius: 6px;
  font-size: 12px;
  color: var(--c-warning);
}

/* 学习洞察 / 记忆确认 */
.insight-card {
  margin-bottom: 16px;
}

.insight-action {
  margin-left: auto;
}

.insight-meta {
  font-size: 12px;
  color: var(--c-text-secondary);
  padding: 4px 12px 8px;
}

.insight-grid {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 12px;
  padding: 4px 12px 12px;
}

/* 修前整个文件零 @media：三栏在窄窗口下不重排，每栏被压成一条。
   对照 AIChatPanel 给自己的 starter grid 补了 900px 断点。 */
@media (max-width: 900px) {
  .insight-grid { grid-template-columns: 1fr; }
}

.insight-block {
  border: 1px solid var(--c-border-light);
  border-radius: 6px;
  padding: 8px 10px;
}

.insight-block-title {
  font-size: 12px;
  font-weight: 600;
  color: var(--c-text-regular);
  margin-bottom: 6px;
}

.insight-row {
  display: flex;
  justify-content: space-between;
  gap: 8px;
  font-size: 12px;
  padding: 3px 0;
}

.insight-key {
  color: var(--c-text);
  font-weight: 500;
  flex-shrink: 0;
}

.insight-val {
  color: var(--c-text-secondary);
  text-align: right;
}

/* 报表历史 */
.summary-item {
  border: 1px solid var(--c-border);
  border-radius: 6px;
  margin: 0 4px 8px;
  overflow: hidden;
}

.summary-head {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 12px;
  cursor: pointer;
  /* 修前只有 background、没有曲线，落到浏览器默认 ease，不在
     --ease-out / --ease-spring / --ease-in 之列 */
  transition: background var(--motion-fast) var(--ease-out);
}

.summary-head:hover {
  /* 修前 #EDF1F8：同色文字是 var(--c-text)（暗色下近白），划过报表历史标题行时
     该行文字当场消失（1.06:1） */
  background: var(--c-bg-hover);
}

.summary-head:active {
  background: var(--c-bg-selected);
}

.summary-head:focus-visible {
  outline: 2px solid var(--c-primary);
  outline-offset: -2px;
}

.summary-period {
  flex: 1;
  min-width: 0;
  font-size: 13px;
  font-weight: 500;
  color: var(--c-text);
}

.summary-time {
  font-size: 11px;
  color: var(--c-text-secondary);
  flex-shrink: 0;
}

.summary-content {
  padding: 4px 12px 12px;
  border-top: 1px solid var(--c-border-light);
  font-size: 13px;
  color: var(--c-text-regular);
  line-height: 1.7;
}

.summary-content :deep(h3),
.summary-content :deep(h4),
.summary-content :deep(h5) {
  margin: 8px 0 4px;
  font-size: 13px;
  color: var(--c-text);
}

.summary-content :deep(ul) {
  margin: 4px 0;
  padding-left: 18px;
}

.summary-content :deep(p) {
  margin: 4px 0;
}
</style>
