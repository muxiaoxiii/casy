<script setup lang="ts">
import { ref, computed, watch, onUnmounted } from 'vue'
import { ArrowDown, Download, Search, Filter, FolderChecked, Plus } from '../../../shared/icons'
import { ElMessage } from 'element-plus'
import { casyContext } from '../../../core/plugin/context'
import { toLocalISODate } from '../../../shared/utils/date'
import { useFiltersStore, type SavedFilter } from '../../../stores/filters'
import type { CaseFilter, CaseRoute, CivilStatus, InvalidationStatus, AdminStatus, TrackType, CaseStatus } from '../../../types'
import {
  CIVIL_STATUS_LABELS,
  INVALIDATION_STATUS_LABELS,
  ADMIN_STATUS_LABELS,
  CASE_ROUTE_LABELS,
} from '../../../types'

interface Props {
  filter: CaseFilter
  groupBy?: string
  total?: number
  exporting?: boolean
}

const props = withDefaults(defineProps<Props>(), {
  groupBy: 'none',
  total: 0,
  exporting: false,
})

const emit = defineEmits([
  'update:filter',
  'search',
  'export',
  'create',
])

const trackOptions = [
  { value: 'patent_invalidation', label: '专利无效' },
  { value: 'admin_litigation', label: '行政诉讼' },
  { value: 'civil_tort', label: '民事侵权' },
  { value: 'other', label: '其他' },
]

const statusOptions = [
  { value: '', label: '全部状态' },
  { value: '进行中', label: '进行中' },
  { value: '已完结', label: '已完结' },
]

// 新状态机：轨道路由选项
const routeOptions = Object.entries(CASE_ROUTE_LABELS).map(([value, label]) => ({ value, label }))

// 新状态机：各轨状态选项
const civilStatusOptions = Object.entries(CIVIL_STATUS_LABELS).map(([value, label]) => ({ value, label }))
const invalidationStatusOptions = Object.entries(INVALIDATION_STATUS_LABELS).map(([value, label]) => ({ value, label }))
const adminStatusOptions = Object.entries(ADMIN_STATUS_LABELS).map(([value, label]) => ({ value, label }))

const sortOptions = [
  { value: 'filing_date', label: '立案日期' },
  { value: 'updated_at', label: '最近更新' },
  { value: 'case_name', label: '案件名称' },
  { value: 'client_name', label: '客户名称' },
]

// 客户搜索
const clientSearchQuery = ref('')
const clientOptions = ref<Array<{ value: string; label: string }>>([])
const clientLoading = ref(false)

// 日期范围
const dateRange = ref<string[]>([])

// 跨类型筛选
const showAdvancedFilter = ref(false)
const deadlineRange = ref<string[]>([])
const hearingRange = ref<string[]>([])
const operatorFilter = ref('')

// 期限快捷选项
const deadlineQuickOptions = [
  { label: '不限', value: '' },
  { label: '今天到期', value: 'today' },
  { label: '3天内到期', value: '3d' },
  { label: '7天内到期', value: '7d' },
  { label: '30天内到期', value: '30d' },
  { label: '已逾期', value: 'overdue' },
]
const deadlineQuick = ref('')

// 保存的筛选方案（后端持久化，设计哲学 §9）
const filtersStore = useFiltersStore()
const showSaveFilterDialog = ref(false)
const savedFilterName = ref('')
const savedFilters = computed(() => filtersStore.filters)

// 搜索防抖
//
// 原实现是 `@input="(v) => { updateSearch(v); onSearchInput() }"`：
// updateSearch 立刻 emit update:filter，而父级绑的是
// `@update:filter="casesStore.setFilter"`（CaseListView.vue:852），
// setFilter 里直接 await loadCases() —— 于是**每敲一个字就打一次全量案件查询**，
// 300ms 防抖排出来的那一次纯粹是多余的第二次。
// 症状：打字时列表狂闪、并发请求互相覆盖（后发的先回），
// 大案量下每个字符都是一次 SQLite 全表扫描。
//
// 改成：输入只写本地 draft（保证打字跟手），update:filter 只在防抖落地时发一次。
// 侧栏搜索早就这么干了（CaseListView.vue:756 onSidebarSearch）。
const searchDraft = ref(props.filter.search || '')
let searchTimer: ReturnType<typeof setTimeout> | null = null

function cancelPendingSearch() {
  if (searchTimer) {
    clearTimeout(searchTimer)
    searchTimer = null
  }
}

function commitSearch() {
  cancelPendingSearch()
  const next = searchDraft.value
  // 文本没变就别触发一次全量查询（例如外部刚把它设成同一个值）
  if ((props.filter.search || '') === next) return
  emit('update:filter', { ...props.filter, search: next })
}

function onSearchInput(val: string) {
  searchDraft.value = val
  cancelPendingSearch()
  searchTimer = setTimeout(commitSearch, 300)
}

// 外部改写 filter.search（清除全部 / 应用已存方案 / 侧栏搜索）时同步回来，
// 并取消还没跑掉的防抖——否则它会把用户已经清掉的旧关键词又写回去。
watch(
  () => props.filter.search,
  (v) => {
    const next = v || ''
    if (next === searchDraft.value) return
    searchDraft.value = next
    cancelPendingSearch()
  },
)
onUnmounted(() => { cancelPendingSearch(); cancelPendingOperator() })

/** 把一份 CaseFilter 同步到本组件的本地控件 ref（日期/期限/开庭选择器、办案人、搜索框） */
function syncLocalControls(f: Partial<CaseFilter>) {
  dateRange.value = f.dateFrom && f.dateTo ? [f.dateFrom, f.dateTo] : []
  deadlineRange.value = f.deadlineFrom && f.deadlineTo ? [f.deadlineFrom, f.deadlineTo] : []
  hearingRange.value = f.hearingFrom && f.hearingTo ? [f.hearingFrom, f.hearingTo] : []
  operatorFilter.value = f.operator || ''
  cancelPendingOperator()
  searchDraft.value = f.search || ''
  // 修前不同步 clientOptions：el-select 是 filterable + remote，应用一份
  // 存着 client='甲公司' 的方案后，输入框里孤零零显示"甲公司"，下拉列表却是空的
  // ——用户既看不到当前在按谁筛，也没法改（只能先清掉再重新搜）。
  // 把方案里的客户名种回选项，至少让它在列表里可见、可点选、可清掉。
  clientOptions.value = f.client ? [{ value: f.client, label: f.client }] : []
  // 已存方案里的是一个具体区间，不是快捷预设，所以快捷选择器回到"不限"
  deadlineQuick.value = ''
  cancelPendingSearch()
}

function updateTrack(val: TrackType | null) {
  emit('update:filter', { ...props.filter, track: val || null })
}

function updateStatus(val: CaseStatus | null) {
  emit('update:filter', { ...props.filter, status: val || null })
}

function updateRoute(val: CaseRoute | null) {
  emit('update:filter', { ...props.filter, caseRoute: val || null })
}

function updateCivilStatus(val: CivilStatus | null) {
  emit('update:filter', { ...props.filter, civilStatus: val || null })
}

function updateInvalidationStatus(val: InvalidationStatus | null) {
  emit('update:filter', { ...props.filter, invalidationStatus: val || null })
}

function updateAdminStatus(val: AdminStatus | null) {
  emit('update:filter', { ...props.filter, adminStatus: val || null })
}

function updateSortBy(val: string) {
  emit('update:filter', { ...props.filter, sortBy: val })
}

function updateClient(val: string | null) {
  emit('update:filter', { ...props.filter, client: val || null })
}

// 日期范围变化
function onDateRangeChange(val: string[] | null) {
  if (val && val.length === 2) {
    emit('update:filter', {
      ...props.filter,
      dateFrom: val[0],
      dateTo: val[1],
    })
  } else {
    emit('update:filter', {
      ...props.filter,
      dateFrom: null,
      dateTo: null,
    })
  }
}

// 期限快捷选择
function onDeadlineQuickChange(val: string) {
  const today = new Date()
  // 时区（审查 P1-2）：原本用 toISOString()（UTC）取日期，东八区凌晨窗口内
  // "逾期"快捷筛选/今天/3/7/30 天上界会偏一天。改用本地日期序列化。
  const fmt = (d: Date) => toLocalISODate(d)

  if (!val) {
    deadlineRange.value = []
    emit('update:filter', { ...props.filter, deadlineFrom: null, deadlineTo: null })
    return
  }

  if (val === 'overdue') {
    emit('update:filter', {
      ...props.filter,
      deadlineFrom: null,
      deadlineTo: fmt(today),
    })
    deadlineRange.value = []
    return
  }

  let days = 0
  if (val === 'today') days = 0
  else if (val === '3d') days = 3
  else if (val === '7d') days = 7
  else if (val === '30d') days = 30

  const to = new Date(today)
  to.setDate(to.getDate() + days)
  emit('update:filter', {
    ...props.filter,
    deadlineFrom: fmt(today),
    deadlineTo: fmt(to),
  })
  deadlineRange.value = [fmt(today), fmt(to)]
}

// 期限范围变化
function onDeadlineRangeChange(val: string[] | null) {
  deadlineQuick.value = ''
  if (val && val.length === 2) {
    emit('update:filter', { ...props.filter, deadlineFrom: val[0], deadlineTo: val[1] })
  } else {
    emit('update:filter', { ...props.filter, deadlineFrom: null, deadlineTo: null })
  }
}

// 开庭日期范围变化
function onHearingRangeChange(val: string[] | null) {
  if (val && val.length === 2) {
    emit('update:filter', { ...props.filter, hearingFrom: val[0], hearingTo: val[1] })
  } else {
    emit('update:filter', { ...props.filter, hearingFrom: null, hearingTo: null })
  }
}

// 办案人变化
//
// 修前是 `@input="onOperatorChange"` 直接 emit update:filter —— 而父级绑的是
// `@update:filter="casesStore.setFilter"`（CaseListView），setFilter 里直接
// `await loadCases()`。于是**每敲一个字就打一次全量案件查询**，和上面
// 搜索框那个 300ms 防抖要修的是同一个 bug，只有搜索框被修了。
// 症状：办案人栏打字时列表狂闪、并发请求互相覆盖、大案量下每个字符一次
// SQLite 全表扫描。
// 同一个药方：输入只写本地 draft，防抖落地时才 emit 一次。
let operatorTimer: ReturnType<typeof setTimeout> | null = null

function cancelPendingOperator() {
  if (operatorTimer) {
    clearTimeout(operatorTimer)
    operatorTimer = null
  }
}

function commitOperator() {
  cancelPendingOperator()
  const next = operatorFilter.value
  if ((props.filter.operator || '') === next) return
  emit('update:filter', { ...props.filter, operator: next || null })
}

function onOperatorChange(val: string) {
  operatorFilter.value = val
  cancelPendingOperator()
  operatorTimer = setTimeout(commitOperator, 300)
}

// 远程搜索客户
async function remoteClientSearch(query: string) {
  if (!query) {
    clientOptions.value = []
    return
  }
  clientLoading.value = true
  try {
    const result = await casyContext.cases.search(query)
    if (result.ok && result.data) {
      // 从搜索结果中提取唯一的客户名
      const clients = [...new Set(result.data.map((c) => c.clientName).filter(Boolean))]
      clientOptions.value = clients.map((name) => ({ value: name, label: name }))
    } else {
      // 搜索失败不能静默：原来这里没有 else，clientOptions 保持上一次的值，
      // 下拉框里列着一批和当前查询无关的客户名，用户选谁都是错的。
      clientOptions.value = []
      ElMessage.error(result.error || '客户检索失败')
    }
  } finally {
    clientLoading.value = false
  }
}

// 保存当前筛选方案（存后端 saved_filters，entity_type='cases'）
async function saveFilter() {
  // 修前：名字为空就静静 return——点了「保存」屏幕上什么都不会发生，
  // 用户只会以为是功能坏了。
  if (!savedFilterName.value.trim()) {
    ElMessage.warning('请先给这个筛选方案起个名字')
    return
  }
  const result = await filtersStore.saveFilter({
    module: 'cases',
    name: savedFilterName.value.trim(),
    filter: { ...props.filter },
    groupBy: props.groupBy,
  })
  if (result.ok) {
    ElMessage.success('筛选方案已保存')
    showSaveFilterDialog.value = false
    savedFilterName.value = ''
  } else {
    ElMessage.error(result.error || '保存失败')
  }
}

// 加载已保存的筛选方案
function loadFilter(filterConfig: SavedFilter) {
  // 必须把本地控件 ref 也同步过来。原实现只 emit update:filter + search，
  // 于是应用一个带 dateFrom/dateTo 的方案后，顶部的日期选择器**视觉上是空的**，
  // 而筛选其实生效着——用户既看不到当前生效的范围，也没法通过清空选择器去掉它
  // （清空会 emit 出另一份和生效中不一致的 filter）。
  syncLocalControls(filterConfig.filter)
  emit('update:filter', { ...filterConfig.filter })
  emit('search')
}

// 删除已保存的筛选方案
async function deleteFilter(id: string) {
  const result = await filtersStore.deleteFilter(id)
  if (result.ok) {
    ElMessage.success('已删除')
  } else {
    ElMessage.error(result.error || '删除失败')
  }
}

// 清除所有筛选
function clearFilters() {
  emit('update:filter', {
    track: null,
    client: null,
    court: null,
    status: null,
    search: '',
    sortBy: 'filing_date',
    dateFrom: null,
    dateTo: null,
    deadlineFrom: null,
    deadlineTo: null,
    hearingFrom: null,
    hearingTo: null,
    operator: null,
    // 新状态机筛选
    civilStatus: null,
    invalidationStatus: null,
    adminStatus: null,
    caseRoute: null,
  })
  dateRange.value = []
  deadlineRange.value = []
  hearingRange.value = []
  deadlineQuick.value = ''
  operatorFilter.value = ''
  // 不清掉挂起的防抖，它会把用户刚清空的办案人又写回 filter
  cancelPendingOperator()
  searchDraft.value = ''
  cancelPendingSearch()
  emit('search')
}

// 初始化：从后端加载已保存的筛选方案
filtersStore.loadFilters('cases')
</script>

<template>
  <div class="filter-bar">
    <div class="ui-grid filter-primary-row">
      <el-input
        :model-value="searchDraft"
        placeholder="搜索案件名称、案号、当事人..."
        clearable
        class="case-search"
        :prefix-icon="Search"
        @input="onSearchInput"
        @clear="searchDraft = ''; commitSearch()"
      />
      <el-select
        :model-value="filter.track"
        clearable
        placeholder="全部轨道"
        style="width: 140px"
        @change="updateTrack"
      >
        <el-option v-for="opt in trackOptions" :key="opt.value" :label="opt.label" :value="opt.value" />
      </el-select>
      <el-select
        :model-value="filter.status || ''"
        clearable
        placeholder="全部状态"
        style="width: 120px"
        @change="updateStatus"
      >
        <el-option v-for="opt in statusOptions" :key="opt.value" :label="opt.label" :value="opt.value" />
      </el-select>
      <span class="total-count">{{ total }} 件</span>
      <el-button :icon="Filter" @click="showAdvancedFilter = !showAdvancedFilter">
        {{ showAdvancedFilter ? '收起筛选' : '更多筛选' }}
      </el-button>
      <el-button type="primary" :icon="Plus" @click="emit('create')">新建案件</el-button>
    </div>

    <div v-if="showAdvancedFilter" class="advanced-filter-panel">
      <div class="ui-grid advanced-filter-grid">
        <el-select :model-value="filter.client" clearable filterable remote reserve-keyword placeholder="客户" :remote-method="remoteClientSearch" :loading="clientLoading" @change="updateClient">
          <el-option v-for="opt in clientOptions" :key="opt.value" :label="opt.label" :value="opt.value" />
        </el-select>
        <el-select :model-value="filter.caseRoute || ''" clearable placeholder="案件路由" @change="updateRoute">
          <el-option v-for="opt in routeOptions" :key="opt.value" :label="opt.label" :value="opt.value" />
        </el-select>
        <el-select :model-value="filter.civilStatus || ''" clearable placeholder="民事诉讼状态" @change="updateCivilStatus">
          <el-option v-for="opt in civilStatusOptions" :key="opt.value" :label="opt.label" :value="opt.value" />
        </el-select>
        <el-select :model-value="filter.invalidationStatus || ''" clearable placeholder="无效程序状态" @change="updateInvalidationStatus">
          <el-option v-for="opt in invalidationStatusOptions" :key="opt.value" :label="opt.label" :value="opt.value" />
        </el-select>
        <el-select :model-value="filter.adminStatus || ''" clearable placeholder="行政诉讼状态" @change="updateAdminStatus">
          <el-option v-for="opt in adminStatusOptions" :key="opt.value" :label="opt.label" :value="opt.value" />
        </el-select>
        <el-date-picker v-model="dateRange" type="daterange" range-separator="至" start-placeholder="立案起" end-placeholder="立案止" format="YYYY-MM-DD" value-format="YYYY-MM-DD" @change="onDateRangeChange" />
        <el-select
          v-model="deadlineQuick"
          placeholder="期限快捷"
          clearable
          @change="onDeadlineQuickChange"
        >
          <el-option v-for="opt in deadlineQuickOptions" :key="opt.value" :label="opt.label" :value="opt.value" />
        </el-select>
        <el-date-picker v-model="deadlineRange" type="daterange" range-separator="至" start-placeholder="期限起" end-placeholder="期限止" format="YYYY-MM-DD" value-format="YYYY-MM-DD" @change="onDeadlineRangeChange" />
        <el-date-picker v-model="hearingRange" type="daterange" range-separator="至" start-placeholder="开庭起" end-placeholder="开庭止" format="YYYY-MM-DD" value-format="YYYY-MM-DD" @change="onHearingRangeChange" />
        <el-input v-model="operatorFilter" placeholder="办案人" clearable @input="onOperatorChange" @clear="commitOperator" @blur="commitOperator" />
        <el-select :model-value="filter.sortBy" placeholder="排序方式" @change="updateSortBy">
          <el-option v-for="opt in sortOptions" :key="opt.value" :label="opt.label" :value="opt.value" />
        </el-select>
      </div>
      <div class="advanced-actions">
        <el-button text @click="clearFilters">清除全部</el-button>
        <el-dropdown v-if="savedFilters.length > 0" trigger="click">
          <el-button text :icon="FolderChecked">已保存方案 <el-icon><ArrowDown /></el-icon></el-button>
          <template #dropdown>
            <el-dropdown-menu>
              <!-- 修前 @click 挂在里面的 div 上，而 el-dropdown-item 渲染出的
                   可聚焦元素是外层那个 role="menuitem" 的 <li>：Element Plus 自己
                   处理 li 上的 Enter/Space，派发的是 li 的 click——DOM click
                   从不会冒泡到子 div 的处理器。结果是已保存方案只能用鼠标点。
                   现在把 @click 提到 el-dropdown-item 本身（键盘和鼠标都命中），
                   删除按钮留在内部并用 .stop 防止误应用。 -->
              <el-dropdown-item v-for="sf in savedFilters" :key="sf.id" @click="loadFilter(sf)">
                <div class="saved-filter-item">
                  <span>{{ sf.name }}</span>
                  <el-button size="small" type="danger" text @click.stop="deleteFilter(sf.id)">删除</el-button>
                </div>
              </el-dropdown-item>
            </el-dropdown-menu>
          </template>
        </el-dropdown>
        <el-button text type="primary" @click="showSaveFilterDialog = true">保存当前筛选</el-button>
        <el-button text :loading="exporting" @click="emit('export')"><el-icon><Download /></el-icon>导出 CSV</el-button>
      </div>
    </div>

    <!-- 保存筛选方案弹窗 -->
    <el-dialog v-model="showSaveFilterDialog" title="保存筛选方案" width="480">
      <el-form label-width="80px">
        <el-form-item label="方案名称">
          <el-input v-model="savedFilterName" placeholder="如：我的待办、本月到期案件" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="showSaveFilterDialog = false">取消</el-button>
        <el-button type="primary" @click="saveFilter">保存</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<style scoped>
.filter-bar {
  background: transparent;
  border-bottom: 1px solid var(--c-border);
  padding: 10px 0 14px;
  margin-bottom: 16px;
}

.filter-primary-row {
  grid-template-columns: minmax(260px, 1fr) 140px 120px auto auto auto;
  align-items: center;
  gap: 8px;
}

.case-search {
  min-width: 0;
}

.filter-row {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.filter-row + .filter-row {
  margin-top: 8px;
}

.filter-left {
  display: flex;
  gap: 8px;
  align-items: center;
  flex-wrap: wrap;
}

.filter-right {
  display: flex;
  gap: 12px;
  align-items: center;
}

.total-count {
  color: var(--c-text-secondary);
  font-size: 12px;
  white-space: nowrap;
}

.saved-filter-item {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 12px;
  min-width: 160px;
}

.advanced-filter-panel {
  margin-top: 10px;
  border-radius: 8px;
  background: var(--c-bg-subtle);
  padding: 12px;
}

.advanced-filter-grid {
  grid-template-columns: repeat(4, minmax(150px, 1fr));
  gap: 8px;
}

.advanced-actions {
  display: flex;
  justify-content: flex-end;
  align-items: center;
  gap: 2px;
  margin-top: 8px;
}

@media (max-width: 1100px) {
  .filter-primary-row {
    grid-template-columns: minmax(220px, 1fr) 130px 120px auto auto;
  }

  .total-count {
    display: none;
  }

  .advanced-filter-grid {
    grid-template-columns: repeat(3, minmax(150px, 1fr));
  }
}


</style>
