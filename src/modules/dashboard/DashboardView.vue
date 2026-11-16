<script setup lang="ts">
import { ref, onMounted, onUnmounted, computed } from 'vue'
import { Refresh, ArrowRight, TrendCharts, PieChart, Histogram, Calendar } from '../../shared/icons'
import { useRouter } from 'vue-router'
import { ElMessage } from 'element-plus'
import { casyContext } from '../../core/plugin/context'
import type { MonthTrendPoint, NameCount, TodayKpis, UpcomingHearing } from '../../types/bindings'
import AreaLineChart from '../../shared/charts/AreaLineChart.vue'
import DonutChart from '../../shared/charts/DonutChart.vue'
import HBarChart from '../../shared/charts/HBarChart.vue'
import GanttTimeline from '../../shared/charts/GanttTimeline.vue'
import EmptyState from '../../shared/components/EmptyState.vue'

const router = useRouter()
const trend = ref<MonthTrendPoint[]>([])
const statusDist = ref<NameCount[]>([])
const trackDist = ref<NameCount[]>([])
const hearings = ref<UpcomingHearing[]>([])
const kpis = ref<TodayKpis | null>(null)
const loading = ref(false)
const months = ref(6)
const updatedAt = ref('')
const errors = ref<Record<string, string>>({})
const now = ref(new Date())
let refreshQueued = false
let active = true
let dayTimer: ReturnType<typeof setInterval>
const unlisteners: Array<() => void> = []
const statusLabels: Record<string, string> = { active: '在办案件', done: '已结案件' }
const statusColors: Record<string, string> = { active: 'var(--c-primary)', paused: 'var(--c-warning)', done: 'var(--c-success)', archived: 'var(--c-text-secondary)' }
const tracks: Record<string, { label: string; color: string }> = {
  patent_invalidation: { label: '专利无效', color: 'var(--c-info)' },
  civil_tort: { label: '民事诉讼', color: 'var(--c-primary)' },
  admin_litigation: { label: '行政诉讼', color: 'var(--c-warning)' },
  arbitration: { label: '仲裁', color: 'var(--c-success)' },
  // 原来这张表只有四项，而 cases.track 的取值域是**四个**：
  // schema.rs:15 的 CHECK(track IN ('patent_invalidation','admin_litigation',
  // 'civil_tort','other'))。缺的正是 'other'——于是"非诉 / 常年顾问"的
  // 案子在看板上显示成原文 'other'，配一个和其他柱子撞色的蓝。
  // （后端那句 COALESCE(NULLIF(track,''),'未分类') 在有 CHECK 的前提下
  // 永远走不到，'未分类' 是不可能出现的 label，不用为它加条目。）
  other: { label: '非诉 / 其他', color: 'var(--c-text-secondary)' },
}
const statusDonutData = computed(() => statusDist.value.map(d => ({
  ...d, key: d.label, label: statusLabels[d.label] || d.label,
  color: statusColors[d.label] || 'var(--c-text-secondary)',
})))
const trackData = computed(() => trackDist.value.map(d => ({
  ...d, key: d.label, label: tracks[d.label]?.label || d.label, color: tracks[d.label]?.color || 'var(--c-info)',
})))
// 后端 get_monthly_task_trend **每个月都返回一个点**（commands/dashboard.rs:92-115
// 无条件 push），所以 `trend.length === 0` 在请求成功时永远不成立，
// 模板里那句"近 N 个月暂无任务记录"是死分支。用户真正想知道的是
// "这段时间是不是一件都没有"，所以判据改成"所有点都是 0"。
const trendIsFlat = computed(() => trend.value.length > 0 && trend.value.every(point => !point.created && !point.completed))
const metrics = computed(() => [
  { key: 'todayEvents', label: '今日庭审', value: kpis.value?.todayEvents, color: 'var(--c-primary)', target: { name: 'calendar', query: { view: 'day' } } },
  { key: 'dueToday', label: '今日到期', value: kpis.value?.dueToday, color: 'var(--c-text)', target: { name: 'tasks', query: { tab: 'all', metric: 'dueToday' } } },
  { key: 'waitingOverdue', label: '等待超时', value: kpis.value?.waitingOverdue, color: 'var(--c-warning)', target: { name: 'tasks', query: { tab: 'waiting', metric: 'waitingOverdue' } } },
  { key: 'reviewDue', label: '需回顾', value: kpis.value?.reviewDue, color: 'var(--c-danger)', target: { name: 'tasks', query: { tab: 'review' } } },
])
/** 看板只预览这么多场庭审。后端没有 LIMIT（`3eaf7f7` 为了修 50 行截断故意去掉的），
 *  而 GanttTimeline 是一场一行、没有虚拟化——庭审密集的月份能把这一节撑到几百行，
 *  把另外三块顶出屏幕。完整的交给日历议程视图。 */
const HEARING_PREVIEW_LIMIT = 30
const hearingsTotal = ref(0)
const hearingsTruncated = computed(() => hearingsTotal.value > HEARING_PREVIEW_LIMIT)
/**
 * 本文件所有路由跳转的唯一出口。
 *
 * 四个 KPI target 与四张图卡的跳转参数都逐一核对过落在目标视图的白名单里：
 * CALENDAR_VIEWS 含 'day'/'agenda'，tasks 的 perspectives 含 'all'/'waiting'/'review'，
 * metricLabel 含 dueToday/waitingOverdue，CaseListView 的 trackOptions 覆盖 ?track=，
 * 路由表里有 'cases' / 'case-detail' / 'calendar' 三个名字。
 *
 * router.push 返回的 Promise 仍要接：全局路由守卫一旦 reject，裸调就是一次
 * unhandled rejection —— 用户点了卡片没反应，控制台也没有任何线索。
 */
function go(target: Parameters<typeof router.push>[0]) {
  router.push(target).catch((error) => {
    console.warn('[Casy] 看板跳转失败:', error)
    ElMessage.warning('目标页面暂时无法打开，请从左侧导航进入')
  })
}
/** 区块总数，用于判断"全挂"和"挂了一半"。loadPart 的 key 就这五个。 */
const PART_COUNT = 5
/**
 * 头部那句状态。原来模板写的是
 * `updatedAt && !loading ? (有错误 ? '部分数据未更新' : '更新于 HH:mm')`，
 * 而 `updatedAt` 是无条件盖戳的——于是整体挂掉之后紧接着一次只成功一部分的
 * 刷新，会显示一个**新鲜的**"更新于 HH:mm"，而仍然失败的那几块悄悄停在空数据上，
 * 用户无从知道哪几块是旧的。
 * 现在：全成功才报时间；有失败就直说，全失败和部分失败分开说。
 */
const loadSummary = computed(() => {
  const failed = Object.keys(errors.value).length
  if (failed === 0) return updatedAt.value ? `更新于 ${updatedAt.value}` : ''
  return failed >= PART_COUNT ? '数据未能更新' : '部分数据未更新'
})

// Settle sections independently so one unavailable service cannot erase other results.
async function loadPart<T>(key: string, request: () => Promise<{ ok: boolean; data?: T; error?: string }>, assign: (data: T) => void) {
  try {
    const result = await request()
    if (!result.ok || result.data == null) throw new Error(result.error || '数据暂不可用')
    assign(result.data)
  } catch (error) {
    errors.value[key] = error instanceof Error ? error.message : '加载失败'
  }
}
async function load() {
  if (!active) return
  if (loading.value) { refreshQueued = true; return }
  loading.value = true
  errors.value = {}
  kpis.value = null
  trend.value = []; statusDist.value = []; trackDist.value = []; hearings.value = []; hearingsTotal.value = 0
  await Promise.all([
    loadPart('trend', () => casyContext.dashboard.monthlyTaskTrend(months.value), data => { trend.value = data }),
    loadPart('status', () => casyContext.cases.stats(), data => { statusDist.value = [{ label: 'active', value: data.active }, { label: 'done', value: data.closed }] }),
    loadPart('track', () => casyContext.dashboard.trackDistribution(), data => { trackDist.value = data }),
    loadPart('hearings', () => casyContext.dashboard.upcomingHearings(30), data => {
      hearingsTotal.value = data.length
      hearings.value = data.slice(0, HEARING_PREVIEW_LIMIT)
    }),
    loadPart('kpis', () => casyContext.dashboard.todayKpis(), data => { kpis.value = data }),
  ])
  // 只在"至少有一部分成功了"的时候盖更新时间，否则时间戳是假的。
  // 全挂的情形由 loadSummary 说"数据未能更新"，不显示任何时间。
  if (Object.keys(errors.value).length < PART_COUNT) {
    updatedAt.value = new Date().toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit' })
  }
  loading.value = false
  if (refreshQueued) { refreshQueued = false; await load() }
}
onMounted(() => {
  void load()
  for (const event of ['inbox:confirmed', 'case:created', 'case:updated', 'case:deleted', 'case:imported', 'task:created', 'task:completed']) {
    unlisteners.push(casyContext.on(event, () => { void load() }))
  }
  dayTimer = setInterval(() => {
    const date = new Date()
    if (date.toDateString() !== now.value.toDateString()) void load()
    now.value = date
  }, 60_000)
})
onUnmounted(() => { active = false; clearInterval(dayTimer); unlisteners.forEach(off => off()) })
</script>

<template>
  <div class="dash-page" :aria-busy="loading">
    <header class="dash-header ui-row ui-row--between">
      <div><h1>数据看板</h1><p>{{ now.toLocaleDateString('zh-CN', { month: 'long', day: 'numeric', weekday: 'long' }) }}</p></div>
      <div class="dash-actions ui-row">
        <span v-if="!loading && loadSummary" class="updated-at" role="status">{{ loadSummary }}</span>
        <el-button :icon="Refresh" :loading="loading" aria-label="刷新看板" title="刷新看板" @click="load" circle />
      </div>
    </header>
    <div v-if="errors.kpis" class="data-error ui-row" role="alert">今日指标加载失败 <el-button text @click="load">重试</el-button></div>
    <div class="kpi-row ui-grid">
      <button v-for="metric in metrics" :key="metric.key" type="button" class="kpi-card" :disabled="metric.value == null" @click="go(metric.target)">
        <span class="kk ui-row ui-row--between">{{ metric.label }}<el-icon><ArrowRight /></el-icon></span>
        <span class="kv" :style="{ color: metric.color }">{{ metric.value ?? '待加载' }}<small v-if="metric.value != null">项</small></span>
      </button>
    </div>
    <div class="charts-grid">
      <section class="chart-section">
        <header class="section-header ui-row ui-row--between"><h2 class="ui-row"><el-icon><TrendCharts /></el-icon>月度任务趋势</h2>
          <el-radio-group v-model="months" size="small" :disabled="loading" aria-label="统计周期" @change="load">
            <el-radio-button :value="6">6 个月</el-radio-button><el-radio-button :value="12">12 个月</el-radio-button>
          </el-radio-group>
        </header>
        <el-skeleton v-if="loading" :rows="4" animated />
        <div v-else-if="errors.trend" class="data-error ui-row" role="alert">任务趋势加载失败 <el-button text @click="load">重试</el-button></div>
        <AreaLineChart v-else-if="trend.length && !trendIsFlat" :data="trend" :height="210" />
        <div v-else class="chart-empty ui-row"><EmptyState type="custom" compact hide-action :title="`近 ${months} 个月暂无任务记录`" /></div>
      </section>
      <section class="chart-section">
        <header class="section-header ui-row ui-row--between"><h2 class="ui-row"><el-icon><PieChart /></el-icon>案件状态</h2><el-button text @click="go('/cases')">全部案件<el-icon><ArrowRight /></el-icon></el-button></header>
        <el-skeleton v-if="loading" :rows="4" animated />
        <div v-else-if="errors.status" class="data-error ui-row" role="alert">案件统计加载失败 <el-button text @click="load">重试</el-button></div>
        <DonutChart v-else-if="statusDonutData.some(d => d.value > 0)" :data="statusDonutData" :size="170" center-sub="案件总数" :interactive="false" />
        <div v-else class="chart-empty ui-row"><EmptyState type="custom" compact hide-action title="暂无案件" /></div>
      </section>
      <section class="chart-section">
        <header class="section-header ui-row ui-row--between"><h2 class="ui-row"><el-icon><Histogram /></el-icon>案件轨道分布</h2><span v-if="!loading && !errors.track" class="section-meta">{{ trackDist.reduce((sum, d) => sum + d.value, 0) }} 件</span></header>
        <el-skeleton v-if="loading" :rows="3" animated />
        <div v-else-if="errors.track" class="data-error ui-row" role="alert">案件统计加载失败 <el-button text @click="load">重试</el-button></div>
        <HBarChart v-else :data="trackData" @select="item => go({ name: 'cases', query: { track: item.key } })" />
      </section>
      <section class="chart-section">
        <header class="section-header ui-row ui-row--between"><h2 class="ui-row"><el-icon><Calendar /></el-icon>近期庭审</h2><span class="section-meta">未来 30 天<span v-if="!loading && !errors.hearings"> · {{ hearingsTotal }} 场<template v-if="hearingsTruncated">（预览前 {{ HEARING_PREVIEW_LIMIT }} 场）</template></span><el-button text @click="go({ name: 'calendar', query: { view: 'agenda' } })">查看全部<el-icon><ArrowRight /></el-icon></el-button></span></header>
        <el-skeleton v-if="loading" :rows="3" animated />
        <div v-else-if="errors.hearings" class="data-error ui-row" role="alert">庭审排期加载失败 <el-button text @click="load">重试</el-button></div>
        <GanttTimeline v-else-if="hearings.length" :items="hearings" :window-days="30" @select="item => go(item.caseId ? { name: 'case-detail', params: { id: item.caseId } } : { name: 'calendar' })" />
        <div v-else class="chart-empty ui-row"><EmptyState type="custom" compact hide-action title="未来 30 天暂无庭审安排" /></div>
      </section>
    </div>
  </div>
</template>

<style scoped>
.dash-page { padding: 28px 32px 48px; max-width: 1320px; margin: 0 auto; }
.dash-header, .dash-actions, .section-header { gap: 12px; }
.dash-header { margin-bottom: 24px; }
.dash-header h1 { font-size: 24px; line-height: 1.4; margin: 0; color: var(--c-text-heading); }
.dash-header p, .updated-at, .section-meta { font-size: 12px; color: var(--c-text-secondary); }
.dash-header p { margin-top: 4px; }
.kpi-row { grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 0; border-block: 1px solid var(--c-border); margin-bottom: 12px; }
.kpi-card { border: 0; border-right: 1px solid var(--c-border); background: transparent; text-align: left; font: inherit; padding: 20px; min-width: 0; cursor: pointer; transition: background var(--motion-base) var(--ease-out); }
.kpi-card:first-child { padding-left: 0; }
.kpi-card:last-child { border-right: 0; }
.kpi-card:hover:not(:disabled) { background: var(--c-bg-hover); }
.kpi-card:active:not(:disabled) { background: var(--c-bg-selected); }
.kpi-card:focus-visible { outline: 2px solid var(--c-primary); outline-offset: -2px; }
.kpi-card:disabled { cursor: default; }
.kk { font-size: 13px; color: var(--c-text-secondary); }
.kk .el-icon { opacity: .5; }
.kv { display: block; font-size: 32px; line-height: 1.2; font-weight: 650; font-variant-numeric: tabular-nums; margin-top: 12px; }
.kpi-card:disabled .kv { font-size: 16px; }
.kv small { font-size: 12px; font-weight: 400; margin-left: 8px; color: var(--c-text-secondary); }
.charts-grid { display: grid; grid-template-columns: minmax(0, 1.2fr) minmax(0, 1fr); column-gap: 32px; }
.chart-section { min-width: 0; padding: 24px 0; border-bottom: 1px solid var(--c-border); min-height: 230px; }
.section-header { min-height: 32px; margin-bottom: 20px; flex-wrap: wrap; }
.section-header h2 { font-size: 14px; font-weight: 600; margin: 0; }
.section-header h2 .el-icon { color: var(--c-text-secondary); }
.chart-empty, .data-error { justify-content: center; min-height: 160px; font-size: 13px; color: var(--c-text-secondary); }
.data-error { color: var(--c-danger); }
.dash-page > .data-error { min-height: 40px; justify-content: flex-start; }
@media (max-width: 1100px) { .charts-grid { grid-template-columns: minmax(0, 1fr); } }

</style>
