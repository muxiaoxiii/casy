<script setup lang="ts">
/**
 * KanbanView - 看板视图
 *
 * 按案件轨道路由动态渲染列，支持拖拽切换阶段。
 * 根据 case_route 自动切换：民事诉讼看板 / 专利无效看板 / 行政诉讼看板
 */
import { ref, computed, onMounted, onUnmounted, watch, type Component } from 'vue'
import { useRouter } from 'vue-router'
import { VueDraggable } from 'vue-draggable-plus'
import {
  List,
  Document,
  ScaleToOriginal,
  SwitchButton,
  CircleCheck,
} from '../../../shared/icons'
import { useCasesStore } from '../../../stores/cases'
import { todayLocalISO } from '../../../shared/utils/date'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'
import type { Case, CaseRoute, CivilStatus, InvalidationStatus, AdminStatus } from '../../../types'
import CaseViewSwitcher from '../components/CaseViewSwitcher.vue'
import {
  CIVIL_STATUS_LABELS,
  INVALIDATION_STATUS_LABELS,
  ADMIN_STATUS_LABELS,
  CASE_ROUTE_LABELS,
} from '../../../types'

const router = useRouter()
const casesStore = useCasesStore()
const loading = ref(true)
const activeRoute = ref<CaseRoute>('民事诉讼')

// FLIP 重排时长。修前 `:animation="200"` 写死 200ms：
// prefers-reduced-motion: reduce 的用户也会看到拖拽落位时的位移动画。
// theme.css 的全局兜底只作用于 CSS transition/animation，管不到组件 prop。
const reduceMotion = ref(
  typeof window !== 'undefined' && Boolean(window.matchMedia?.('(prefers-reduced-motion: reduce)').matches),
)
const dragAnimation = computed(() => (reduceMotion.value ? 0 : 200))

// ==================== 看板列定义 ====================

interface KanbanColumn {
  key: string
  title: string
  icon: Component
  color: string
  statuses: string[]
  /** 拖进这一列时写入的状态。一列可以容纳多个状态（例如"结案"同时装
   *  enforcement 和 closed），但落库只能写一个——不指定就会退化成
   *  statuses[0]，而 civilColumns 的"结案"列 statuses[0] 恰好是
   *  enforcement（执行中），于是往"结案"拖一格，案件变成"执行中"。 */
  dropStatus: string
}

/** 民事诉讼看板（5 列） */
const civilColumns: KanbanColumn[] = [
  { key: 'intake', title: '待办', icon: List, color: '#6b7280', statuses: ['intake', 'filed'], dropStatus: 'filed' },
  { key: 'pre_trial', title: '庭前', icon: Document, color: '#3b82f6', statuses: ['pre_hearing', 'in_trial', 'awaiting_verdict'], dropStatus: 'in_trial' },
  { key: 'special', title: '特殊', icon: ScaleToOriginal, color: '#f59e0b', statuses: ['settled', 'appeal_period', 'suspended'], dropStatus: 'suspended' },
  { key: 'appeal', title: '上诉/再审', icon: SwitchButton, color: '#ef4444', statuses: ['second_instance', 'second_verdict', 'retrial'], dropStatus: 'second_instance' },
  { key: 'closed', title: '结案', icon: CircleCheck, color: '#10b981', statuses: ['enforcement', 'closed'], dropStatus: 'closed' },
]

/** 专利无效看板（3 列） */
const invalidationColumns: KanbanColumn[] = [
  { key: 'preparing', title: '待办', icon: List, color: '#6b7280', statuses: ['preparing', 'filed'], dropStatus: 'preparing' },
  { key: 'review', title: '审理', icon: ScaleToOriginal, color: '#3b82f6', statuses: ['pre_oral', 'oral_done', 'awaiting_decision'], dropStatus: 'pre_oral' },
  { key: 'decided', title: '已决', icon: CircleCheck, color: '#10b981', statuses: ['decision_issued'], dropStatus: 'decision_issued' },
]

/** 行政诉讼看板（3 列） */
const adminColumns: KanbanColumn[] = [
  { key: 'first', title: '一审', icon: Document, color: '#3b82f6', statuses: ['filed', 'pre_hearing', 'in_trial', 'awaiting_verdict', 'verdict_issued'], dropStatus: 'in_trial' },
  { key: 'second', title: '二审', icon: SwitchButton, color: '#ef4444', statuses: ['second_instance'], dropStatus: 'second_instance' },
  { key: 'closed', title: '结案', icon: CircleCheck, color: '#10b981', statuses: ['closed'], dropStatus: 'closed' },
]

function routeContainsTrack(route: CaseRoute | null | undefined, track: '民事诉讼' | '专利无效' | '行政诉讼'): boolean {
  const value = route || '民事诉讼'
  return value === '三轨并行' || value.includes(track)
}

function statusFieldForRoute(route: CaseRoute): 'civilStatus' | 'invalidationStatus' | 'adminStatus' {
  if (route.includes('专利无效')) return 'invalidationStatus'
  if (route.includes('行政诉讼') && !route.includes('民事诉讼')) return 'adminStatus'
  return 'civilStatus'
}

/** 当前激活的列定义 */
const activeColumns = computed<KanbanColumn[]>(() => {
  const field = statusFieldForRoute(activeRoute.value)
  if (field === 'invalidationStatus') return invalidationColumns
  if (field === 'adminStatus') return adminColumns
  return civilColumns
})

// 轨道选项（只显示有案件的轨道）
const routeOptions = computed(() => {
  const routes = new Set<CaseRoute>()
  for (const c of casesStore.cases) {
    if (c.caseRoute) routes.add(c.caseRoute)
  }
  // 至少显示民事诉讼
  routes.add('民事诉讼')
  return Array.from(routes)
})

// 每列的案件数据
const columnCases = ref<Record<string, Case[]>>({})

// 将案件分配到列
function assignCasesToColumns(allCases: Case[]) {
  const result: Record<string, Case[]> = {}
  for (const col of activeColumns.value) {
    result[col.key] = []
  }

  // 根据当前激活轨道筛选案件
  const filtered = allCases.filter((c) => {
    const route = c.caseRoute || '民事诉讼'
    switch (activeRoute.value) {
      case '民事诉讼':
        return routeContainsTrack(route, '民事诉讼')
      case '专利无效':
        return routeContainsTrack(route, '专利无效')
      case '行政诉讼':
        return routeContainsTrack(route, '行政诉讼')
      case '民事诉讼+专利无效':
        return route === '民事诉讼+专利无效' || route === '三轨并行'
      case '民事诉讼+行政诉讼':
        return route === '民事诉讼+行政诉讼' || route === '三轨并行'
      case '专利无效+行政诉讼':
        return route === '专利无效+行政诉讼' || route === '三轨并行'
      default:
        return true
    }
  })

  for (const c of filtered) {
    // 根据当前轨道取对应状态
    let status: string | null = null
    const statusField = statusFieldForRoute(activeRoute.value)
    status = c[statusField] || null

    let placed = false
    for (const col of activeColumns.value) {
      if (status && col.statuses.includes(status)) {
        result[col.key].push(c)
        placed = true
        break
      }
    }
    if (!placed) {
      // 未匹配的放入第一列
      const firstKey = activeColumns.value[0]?.key
      if (firstKey) result[firstKey].push(c)
    }
  }

  columnCases.value = result
}

// 格式化日期
function formatDate(dateStr: string | null): string {
  if (!dateStr) return ''
  const d = new Date(dateStr)
  const month = d.getMonth() + 1
  const day = d.getDate()
  return `${month}/${day}`
}

// 获取当前轨道的状态标签
function getStatusLabel(c: Case): string {
  const field = statusFieldForRoute(activeRoute.value)
  if (field === 'invalidationStatus') return c.invalidationStatus ? INVALIDATION_STATUS_LABELS[c.invalidationStatus] : ''
  if (field === 'adminStatus') return c.adminStatus ? ADMIN_STATUS_LABELS[c.adminStatus] : ''
  return c.civilStatus ? CIVIL_STATUS_LABELS[c.civilStatus] : ''
}

// 获取当前轨道的状态字段名（用于拖拽更新）
function getStatusFieldName(): string {
  return statusFieldForRoute(activeRoute.value)
}

// 拖拽结束 → 更新案件状态
//
// 原来是 `@change` + `evt.added?.element`——那是 vuedraggable（Sortable）
// 的 API。本项目的依赖是 **vue-draggable-plus**，它的 DraggableEvent
// 继承自 SortableEvent，只有 { item, oldIndex, newIndex, data, clonedData, … }，
// 没有 added / removed / moved（见 node_modules/vue-draggable-plus/dist/
// useDraggable.d.ts）。于是 `evt.added` 恒为 undefined，
// `if (!added?.element) return` 每次都命中——整条拖拽写库路径是死代码。
//
// 症状：卡片 visually 被移过去（库内部的 onAdd 已经通过 v-model 改了
// columnCases），但没有 update、没有日志、没有提示，看板从此和数据库
// 不一致，一直错到组件重新挂载。用户以为状态改了。
//
// 改成 `@add` + `evt.data`（拖动的那个 Case 对象）。
async function onDragAdd(columnKey: string, evt: { data?: Case }) {
  const col = activeColumns.value.find((c) => c.key === columnKey)
  if (!col) return

  const caseItem = evt.data
  if (!caseItem?.id) return

  const newStatus = col.dropStatus
  if (!newStatus) return

  const statusField = getStatusFieldName()

  // 本来就已经在这一列里的，什么都不用做（列内容纳多个状态）
  const currentStatus = (caseItem as unknown as Record<string, unknown>)[statusField]
  if (currentStatus === newStatus || col.statuses.includes(currentStatus as string)) return

  // 更新案件状态。服务未就绪时 `casyContext.cases` 是 undefined（Proxy 对缺失
  // 服务返回 undefined，不抛），这两句会抛 TypeError——而拖拽回调是 vue-draggable
  // 直接调的，没人接这个拒绝：卡片停在错误的列里，屏幕上什么都没有。
  let result
  try {
    result = await casyContext.cases.update(caseItem.id, { [statusField]: newStatus })
  } catch (e) {
    ElMessage.error(e instanceof Error ? e.message : '状态更新失败，已还原')
    await reloadFromStore()
    return
  }

  try {
    if (result.ok) {
      caseItem[statusField as keyof Case] = newStatus as never
      // 记录到 case_track_history。修前这句在 try 块**外面**（try 只包住 update），
      // 于是 addLog 抛出去时：没人接这个拒绝（拖拽回调是 vue-draggable 直接调的）、
      // 不弹任何提示、reloadFromStore() 也不跑——卡片停在错误的列里，
      // 屏幕上什么都没有，而数据库其实已经改成功了。
      const logResult = await casyContext.cases.addLog({
        caseId: caseItem.id,
        eventSummary: `看板拖拽: ${CASE_ROUTE_LABELS[activeRoute.value]}状态变更为「${newStatus}」`,
        eventType: 'record',
        eventDate: todayLocalISO(),
        content: `通过看板拖拽，${statusField} 从「${currentStatus || '未分类'}」变更为「${newStatus}」`,
      })
      if (logResult.ok) ElMessage.success('案件状态已更新')
      else ElMessage.warning(`状态已更新，但变更记录写入失败：${logResult.error || '未知原因'}`)
      await reloadFromStore()
    } else {
      // 失败：回滚视图到数据真实态（可拖拽组件已乐观移动，必须重拉纠正）
      ElMessage.error(result.error || '状态更新失败，已还原')
      await reloadFromStore()
    }
  } catch (e) {
    ElMessage.error(e instanceof Error ? e.message : '状态更新失败，已还原')
    await reloadFromStore()
  }
}

/** 重拉案件并重新分列。抽出来是因为三条路径都要做同一件事，且重拉本身也可能抛 */
async function reloadFromStore() {
  try {
    await casesStore.loadCases()
    assignCasesToColumns(casesStore.cases)
  } catch (e) {
    console.error('[Casy] 案件看板重新加载失败:', e instanceof Error ? e.message : e)
  }
}

function goToCase(caseItem: Case) {
  router.push({ name: 'case-detail', params: { id: caseItem.id } })
}

// 切换轨道时重新分配
watch(activeRoute, () => {
  assignCasesToColumns(casesStore.cases)
})

// 用户在设置里切换"减少动态效果"时，看板开着也要跟着变
const reduceMotionQuery = typeof window !== 'undefined' ? window.matchMedia?.('(prefers-reduced-motion: reduce)') : undefined
reduceMotionQuery?.addEventListener?.('change', (e) => { reduceMotion.value = e.matches })
onUnmounted(() => reduceMotionQuery?.removeEventListener?.('change', (e) => { reduceMotion.value = e.matches }))

onMounted(async () => {
  loading.value = true
  try {
    await casesStore.loadCases()
    // 默认显示有案件的轨道
    if (routeOptions.value.length > 0) {
      activeRoute.value = routeOptions.value[0]
    }
    assignCasesToColumns(casesStore.cases)
  } catch (e) {
    // 修前这里没有 try/catch：loadCases 内部若抛（服务未就绪时 casyContext.cases
    // 是 undefined，Proxy 对缺失服务返回 undefined、不抛），loading 永真，
    // 看板永远停在"加载中..."，而错误条要等 casesStore.listError 才渲染。
    console.error('[Casy] 案件看板加载失败:', e instanceof Error ? e.message : e)
  } finally {
    loading.value = false
  }
})
</script>

<template>
  <div class="kanban-page">
    <div class="ui-row ui-row--between kanban-header">
      <h2>案件看板</h2>
      <div class="ui-row kanban-controls" style="gap:12px">
        <!-- 三个案件视图各放一个切换器：进来看板之后仍能横跳到列表/关系网络，
             不只能原路返回。 -->
        <CaseViewSwitcher />
        <el-segmented
          v-model="activeRoute"
          :options="routeOptions"
          size="small"
        />
        <el-button text @click="router.push({ name: 'cases' })">← 返回列表</el-button>
      </div>
    </div>

    <el-alert v-if="casesStore.listError" :title="casesStore.listError" type="error" :closable="false"><el-button text @click="casesStore.loadCases()">重试</el-button></el-alert>
    <div v-if="loading" class="kanban-loading">加载中...</div>

    <div v-else class="ui-row kanban-board" style="gap:12px">
      <div
        v-for="col in activeColumns"
        :key="col.key"
        class="kanban-column"
      >
        <div class="ui-row column-header" :style="{ borderTopColor: col.color, gap: '6px' }">
          <el-icon class="column-icon" :color="col.color" :size="15">
            <component :is="col.icon" />
          </el-icon>
          <span class="column-title">{{ col.title }}</span>
          <el-badge :value="columnCases[col.key]?.length || 0" :max="99" class="column-count" />
        </div>

        <VueDraggable
          v-model="columnCases[col.key]"
          group="kanban"
          item-key="id"
          class="ui-col column-body"
          ghost-class="kanban-ghost"
          drag-class="kanban-drag"
          :animation="dragAnimation"
          @add="(evt: any) => onDragAdd(col.key, evt)"
        >
          <!-- 修前是 <div @click>：看板卡片是进案件详情的入口，键盘完全走不到。
               注意它在 VueDraggable 内部，而拖拽本身已由库处理键盘外的操作，
               这里补 Enter/Space 打开详情。 -->
          <div
            v-for="caseItem in columnCases[col.key]"
            :key="caseItem.id"
            class="kanban-card"
            role="button"
            :tabindex="0"
            :aria-label="`打开案件 ${caseItem.caseName || '未命名'}`"
            @click="goToCase(caseItem)"
            @keydown.enter.prevent="goToCase(caseItem)"
            @keydown.space.prevent="goToCase(caseItem)"
          >
            <div class="ui-row ui-row--top ui-row--between card-top" style="gap:4px">
              <span class="ui-truncate card-case-name">{{ caseItem.caseName || '未命名' }}</span>
              <el-tag v-if="getStatusLabel(caseItem)" size="small" effect="plain" type="info">
                {{ getStatusLabel(caseItem) }}
              </el-tag>
            </div>
            <div class="ui-truncate card-case-no">{{ caseItem.caseNo || '—' }}</div>
            <div class="ui-truncate card-parties">
              <span>{{ caseItem.clientName || '—' }}</span>
              <span class="vs">vs</span>
              <span>{{ caseItem.opponentName || '—' }}</span>
            </div>
            <div class="card-route">
              <el-tag size="small" effect="plain">
                {{ CASE_ROUTE_LABELS[caseItem.caseRoute] || caseItem.caseRoute || '民事诉讼' }}
              </el-tag>
            </div>
          </div>

          <div v-if="!columnCases[col.key]?.length" class="column-empty">
            拖拽案件到此处
          </div>
        </VueDraggable>
      </div>
    </div>
  </div>
</template>

<style scoped>
.kanban-page {
  height: calc(100vh - 80px);
  display: flex;
  flex-direction: column;
}

.kanban-header {
  margin-bottom: 16px;
  flex-shrink: 0;
}

.kanban-header h2 {
  margin: 0;
  font-size: 18px;
  font-weight: 500;
}


/* 修前 color:#999：暗色三主题下这一行"加载中..."是浅灰压在深色页面上，
   对比度约 2:1，等于看不见。 */
.kanban-loading {
  text-align: center;
  padding: 60px;
  color: var(--c-text-secondary);
}

.kanban-board {
  flex: 1;
  overflow-x: auto;
  overflow-y: hidden;
  padding-bottom: 8px;
}

.kanban-column {
  min-width: 240px;
  max-width: 280px;
  flex: 1;
  display: flex;
  flex-direction: column;
  background: var(--gray-50);
  border-radius: 8px;
  border-top: 3px solid transparent;
}

.column-header {
  padding: 12px;
  font-size: 13px;
  font-weight: 500;
  /* 修前 color:#303133 + border-bottom:#ebeef5。列容器是 var(--gray-50)，
     而它在暗色三主题里分别是 #002B36 / #111318——深灰标题压在深底上，
     一条近白的下边框横在暗色页面上。 */
  color: var(--c-text);
  border-bottom: 1px solid var(--c-border);
}

.column-icon {
  font-size: 14px;
}

.column-title {
  flex: 1;
}

.column-count {
  flex-shrink: 0;
}

.column-body {
  flex: 1;
  overflow-y: auto;
  padding: 8px;
  min-height: 100px;
}

.column-empty {
  text-align: center;
  color: var(--gray-300);
  font-size: 12px;
  padding: 32px 8px;
}

/* 修前 background:#fff + border:#ebeef5：暗色主题下整个看板是一块深色板子，
   上面戳着几张纯白卡片——最刺眼的一类硬编码。
   阴影改用 token（--shadow-md 每个主题按自己的墨色配对）。 */
.kanban-card {
  background: var(--c-surface);
  border-radius: 6px;
  padding: 10px;
  cursor: pointer;
  transition: box-shadow var(--motion-base) var(--ease-out), transform var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out);
  border: 1px solid var(--c-border);
}

.kanban-card:hover {
  box-shadow: var(--shadow-md);
}
/* 修前没有 :active。整张卡就是一个按钮（点它进案件详情），
   按下时必须给反馈。 */
.kanban-card:active { transform: scale(0.985); }

.kanban-ghost {
  opacity: 0.4;
}

.kanban-drag {
  transform: rotate(2deg);
  box-shadow: var(--shadow-lg);
}


.card-case-name {
  font-size: 13px;
  font-weight: 500;
  color: var(--c-text);
  flex: 1;
}

.card-case-no {
  font-size: 11px;
  color: var(--gray-400);
  margin-top: 4px;
}

.card-parties {
  font-size: 11px;
  /* 修前 #606266：暗色主题下当事人一行几乎读不到。 */
  color: var(--c-text-secondary);
  margin-top: 6px;
}

.card-parties .vs {
  color: var(--gray-300);
  margin: 0 4px;
}

.card-route {
  margin-top: 6px;
}
</style>
