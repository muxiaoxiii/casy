<script setup>
import { ref, computed, onMounted } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'
import { Refresh, Filter, View } from '../../../shared/icons'
import { promptAction } from '../../../shared/composables/useConfirmAction'
import EmptyState from '../../../shared/components/EmptyState.vue'

const loading = ref(false)
const decisions = ref([])
const selectedType = ref('')
const selectedStatus = ref('')
const showDetailDialog = ref(false)
const selectedDecision = ref(null)

// 决策类型选项
const typeOptions = [
  { value: '', label: '全部类型' },
  { value: 'appeal', label: '上诉' },
  { value: 'settle', label: '和解' },
  { value: 'accept', label: '受理' },
  { value: 'refuse', label: '拒绝' },
  { value: 'recommend_today', label: '推荐今日' },
  { value: 'recommend_priority', label: '推荐优先级' },
  { value: 'recommend_estimate', label: '推荐预估' },
  { value: 'recommend_schedule', label: '推荐排期' },
  { value: 'recommend_action', label: '推荐行动' },
  { value: 'recommend_followup', label: '推荐跟进' },
  { value: 'other', label: '其他' },
]

const statusOptions = [
  { value: '', label: '全部状态' },
  { value: 'proposed', label: '待确认' },
  { value: 'confirmed', label: '已确认' },
  { value: 'rejected', label: '已拒绝' },
  { value: 'voided', label: '已作废' },
]

const statusTagType = {
  proposed: 'warning',
  confirmed: 'success',
  rejected: 'danger',
  voided: 'info',
}

const statusLabels = {
  proposed: '待确认',
  confirmed: '已确认',
  rejected: '已拒绝',
  voided: '已作废',
}

// 确认等级颜色 / 文案。
// ⚠️ 这两个对象连同 `ConfirmDialog.vue`（src/modules/ai/components/，356 行、全仓库
// 零引用）是同一批被孤儿的"声明式确认等级"机制：requestConfirm（context.ts:479）
// 实际走的是 ElMessageBox，没有用到这里。全仓库 grep 无第二个消费方。
// 只记录不删——按模块 06 对孤儿组件的先例，删 356 行是产品判断而非打磨。
const confirmLevelColors = {
  L1: '#67C23A',
  L2: '#E6A23C',
  L3: '#F56C6C',
}

const confirmLevelLabels = {
  L1: '可读确认',
  L2: '逐项确认',
  L3: '双人复核',
}

// 过滤后的数据
const filteredDecisions = computed(() => {
  let list = decisions.value
  if (selectedType.value) {
    list = list.filter(d => d.decisionType === selectedType.value)
  }
  if (selectedStatus.value) {
    list = list.filter(d => d.status === selectedStatus.value)
  }
  return list
})

// 统计
const stats = computed(() => ({
  total: decisions.value.length,
  proposed: decisions.value.filter(d => d.status === 'proposed').length,
  confirmed: decisions.value.filter(d => d.status === 'confirmed').length,
  rejected: decisions.value.filter(d => d.status === 'rejected').length,
}))

let decisionsReqId = 0

async function loadDecisions() {
  // 序号守卫：三个调用点（onMounted / 刷新按钮 / markReviewed 成功路径，后者还没 await）
  // 没有任何互斥，谁最后 resolve 谁赢。冷启动那次 onMounted 请求慢（库被占），
  // 用户先在待复核卡里把 X 作废（B 请求返回，表格正确显示 voided），
  // 然后 A 迟到的旧快照覆盖回来——表格显示 confirmed，库里是 voided，
  // 屏幕上再没有任何东西会纠正它。
  const reqId = ++decisionsReqId
  loading.value = true
  decisionsError.value = ''
  try {
    const result = await casyContext.ai.listDecisions({ limit: 200 })
    if (reqId !== decisionsReqId) return
    if (result.ok) {
      decisions.value = result.data || []
    } else {
      decisions.value = []
      decisionsError.value = result.error || '决策记录加载失败'
    }
  } catch (e) {
    // 同文件另外两个 loader（AIAuditView / AICompanionView 的五个 loader）都有
    // try/catch+finally，这里原来是全文件唯一没有的。listDecisions 只转 tauriCallSafe
    // （按设计不 reject），所以当前不可达；但 registerServices 中途抛错、或未来有人给
    // Service 加 async 初始化时，症状是表格永久转圈、decisionsError 永不赋值——
    // 没有错误条、没有重试按钮、没有任何出口。按邻居的写法补齐。
    if (reqId !== decisionsReqId) return
    decisions.value = []
    decisionsError.value = e instanceof Error && e.message ? e.message : '决策记录加载失败'
  } finally {
    if (reqId === decisionsReqId) loading.value = false
  }
}

function viewDetail(decision) {
  selectedDecision.value = decision
  showDetailDialog.value = true
}

function formatTime(timeStr) {
  if (!timeStr) return '-'
  const d = new Date(timeStr)
  return d.toLocaleString('zh-CN', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  })
}

function getTypeLabel(type) {
  const opt = typeOptions.find(o => o.value === type)
  return opt ? opt.label : type
}

function parseBasis(basis) {
  if (!basis) return null
  try {
    return typeof basis === 'string' ? JSON.parse(basis) : basis
  } catch {
    return null
  }
}

// ============================================================
// 待复核决策（get_pending_decision_reviews / mark_decision_reviewed / run_recursive_check）
// ============================================================
const pendingReviews = ref([])
const pendingLoading = ref(false)
const pendingError = ref('')
const decisionsError = ref('')
// 用集合而不是单值：每个 ref 只存一个 id，而守卫是逐行的。两张卡片同时在飞时，
// 第二次赋值会盖掉第一次，第一个请求完成时又把槽位无条件清成 null——
// 于是仍在飞的那一行转圈消失、按钮提前复活，用户可以在核对还没回来时就把决策作废。
const reviewBusyIds = ref([])               // 正在写回复核结果的决策 id 集合
const recursiveCheckingIds = ref([])        // 正在递归核对的决策 id 集合
const recursiveResults = ref({})            // id -> { consistent, gaps, aiUsed }

async function loadPendingReviews() {
  pendingLoading.value = true
  pendingError.value = ''
  try {
    const result = await casyContext.ai.pendingDecisionReviews()
    if (result.ok) {
      pendingReviews.value = result.data || []
    } else pendingError.value = result.error || '待复核决策读取失败'
  } catch (e) {
    // 同上：pendingDecisionReviews 当前不抛，补齐是为了"服务注册失败/未来 async 初始化"
    // 时不要让待复核卡片永久转圈。
    pendingError.value = e instanceof Error && e.message ? e.message : '待复核决策读取失败'
  } finally {
    pendingLoading.value = false
  }
}

/** 复核：仍有效 / 已失效（失效需填说明） */
async function markReviewed(item, stillValid) {
  let note = null
  if (!stillValid) {
    // 原来 catch{ return // 用户取消 }：输入框没能打开时"标记已失效"按钮
    // 完全没反应，也看不出和取消有什么区别。
    const value = await promptAction(
      '请填写失效说明（将追加到决策依据，决策将被作废）',
      '标记已失效',
      {
        confirmButtonText: '确认作废',
        cancelButtonText: '取消',
        inputPlaceholder: '如：案件已和解，该决策不再适用',
        inputValidator: (v) => (v && v.trim() ? true : '请填写失效说明'),
        failureHint: '失效说明输入框未能打开，请重试',
      }
    )
    if (value === null) return
    note = value
  }

  reviewBusyIds.value = [...reviewBusyIds.value, item.id]
  const result = await casyContext.ai.markDecisionReviewed(item.id, stillValid, note)
  reviewBusyIds.value = reviewBusyIds.value.filter(id => id !== item.id)

  if (result.ok) {
    ElMessage.success(stillValid ? '已标记为仍有效' : '决策已作废')
    pendingReviews.value = pendingReviews.value.filter(d => d.id !== item.id)
    delete recursiveResults.value[item.id]
    loadDecisions()
  } else {
    ElMessage.error(result.error || '复核操作失败')
  }
}

/** L3 递归核对：AI 核对决策与案件状态的一致性，失败时降级为规则核对 */
async function runRecursiveCheck(item) {
  recursiveCheckingIds.value = [...recursiveCheckingIds.value, item.id]
  const result = await casyContext.ai.runRecursiveCheck(item.id)
  recursiveCheckingIds.value = recursiveCheckingIds.value.filter(id => id !== item.id)

  if (result.ok && result.data) {
    recursiveResults.value = { ...recursiveResults.value, [item.id]: result.data }
    if (!result.data.consistent) {
      ElMessage.warning(`发现 ${result.data.gaps?.length || 0} 处不一致，请人工确认`)
    }
  } else {
    ElMessage.error(result.error || '递归核对失败，请稍后重试')
  }
}

function basisSummary(basis) {
  const parsed = parseBasis(basis)
  if (!parsed) return basis || ''
  if (parsed.reason) return String(parsed.reason)
  return JSON.stringify(parsed)
}

onMounted(() => {
  loadDecisions()
  loadPendingReviews()
})
</script>

<template>
  <div class="decisions-view ui-col">
    <!-- 统计卡片 -->
    <div class="stats-row ui-row">
      <el-card shadow="never" class="stat-card">
        <div class="stat-value">{{ stats.total }}</div>
        <div class="stat-label">总决策</div>
      </el-card>
      <el-card shadow="never" class="stat-card stat-warning">
        <div class="stat-value">{{ stats.proposed }}</div>
        <div class="stat-label">待确认</div>
      </el-card>
      <el-card shadow="never" class="stat-card stat-success">
        <div class="stat-value">{{ stats.confirmed }}</div>
        <div class="stat-label">已确认</div>
      </el-card>
      <el-card shadow="never" class="stat-card stat-danger">
        <div class="stat-value">{{ stats.rejected }}</div>
        <div class="stat-label">已拒绝</div>
      </el-card>
    </div>

    <!-- 待复核决策 -->
    <el-alert v-if="pendingError" :title="`待复核决策读取失败：${pendingError}`" type="error" :closable="false" style="margin-bottom: 12px"><el-button text @click="loadPendingReviews">重试</el-button></el-alert>
    <el-card v-if="pendingLoading || pendingReviews.length > 0" shadow="never" class="review-card" v-loading="pendingLoading">
      <template #header>
        <div class="review-header ui-row">
          <strong>待复核决策</strong>
          <el-tag v-if="pendingReviews.length > 0" type="warning" size="small">{{ pendingReviews.length }} 条到期</el-tag>
        </div>
      </template>

      <div v-for="item in pendingReviews" :key="item.id" class="review-item">
        <div class="review-main">
          <div class="review-title-row">
            <el-tag size="small" type="info">{{ item.entityType }}</el-tag>
            <span class="review-type">{{ getTypeLabel(item.decisionType) }}</span>
            <span class="review-due">复核到期：{{ item.reviewDue || '-' }}</span>
          </div>
          <div class="review-decision">{{ item.decision }}</div>
          <div v-if="item.basis" class="review-basis">依据：{{ basisSummary(item.basis) }}</div>

          <!-- 递归核对结果 -->
          <div v-if="recursiveResults[item.id]" class="recursive-result">
            <template v-if="recursiveResults[item.id].consistent">
              <span class="recursive-ok">核对一致（{{ recursiveResults[item.id].aiUsed ? 'AI' : '规则' }}核对）</span>
            </template>
            <template v-else>
              <span class="recursive-warn">
                发现缺口（{{ recursiveResults[item.id].aiUsed ? 'AI' : '规则' }}核对）：
              </span>
              <ul class="gap-list">
                <li v-for="(gap, i) in recursiveResults[item.id].gaps" :key="i">{{ gap }}</li>
              </ul>
            </template>
          </div>
        </div>

        <div class="review-actions">
          <el-button
            size="small"
            :loading="recursiveCheckingIds.includes(item.id)"
            :disabled="reviewBusyIds.includes(item.id)"
            @click="runRecursiveCheck(item)"
          >递归核对</el-button>
          <el-button
            size="small"
            type="success"
            :loading="reviewBusyIds.includes(item.id)"
            :disabled="recursiveCheckingIds.includes(item.id)"
            @click="markReviewed(item, true)"
          >仍有效</el-button>
          <el-button
            size="small"
            type="danger"
            :loading="reviewBusyIds.includes(item.id)"
            :disabled="recursiveCheckingIds.includes(item.id)"
            @click="markReviewed(item, false)"
          >已失效</el-button>
        </div>
      </div>
    </el-card>

    <!-- 筛选工具栏 -->
    <el-alert v-if="decisionsError" :title="`决策记录读取失败：${decisionsError}`" type="error" :closable="false" style="margin-bottom: 12px"><el-button text @click="loadDecisions">重试</el-button></el-alert>
    <div class="filter-bar ui-row ui-row--between">
      <div class="filter-left">
        <el-icon><Filter /></el-icon>
        <el-select v-model="selectedType" size="small" style="width: 140px;">
          <el-option v-for="opt in typeOptions" :key="opt.value" :label="opt.label" :value="opt.value" />
        </el-select>
        <el-select v-model="selectedStatus" size="small" style="width: 120px;">
          <el-option v-for="opt in statusOptions" :key="opt.value" :label="opt.label" :value="opt.value" />
        </el-select>
      </div>
      <el-button :icon="Refresh" size="small" @click="loadDecisions">刷新</el-button>
    </div>

    <!-- 数据表格 -->
    <el-table
      :data="filteredDecisions"
      v-loading="loading"
      stripe
      size="small"
      style="width: 100%;"
      @row-click="viewDetail"
      row-class-name="clickable-row"
    >
      <el-table-column prop="entityType" label="实体类型" width="90">
        <template #default="{ row }">
          <el-tag size="small" type="info">{{ row.entityType }}</el-tag>
        </template>
      </el-table-column>
      <el-table-column prop="decisionType" label="决策类型" width="130">
        <template #default="{ row }">
          {{ getTypeLabel(row.decisionType) }}
        </template>
      </el-table-column>
      <el-table-column prop="decision" label="决策内容" min-width="200" show-overflow-tooltip />
      <el-table-column prop="status" label="状态" width="100">
        <template #default="{ row }">
          <el-tag :type="statusTagType[row.status]" size="small">
            {{ statusLabels[row.status] || row.status }}
          </el-tag>
        </template>
      </el-table-column>
      <el-table-column prop="aiModel" label="AI 模型" width="120" />
      <el-table-column prop="createdAt" label="创建时间" width="140">
        <template #default="{ row }">
          {{ formatTime(row.createdAt) }}
        </template>
      </el-table-column>
      <el-table-column label="操作" width="60" fixed="right">
        <template #default="{ row }">
          <el-button :icon="View" size="small" text @click.stop="viewDetail(row)" />
        </template>
      </el-table-column>
    </el-table>

    <!-- 上限提示：listDecisions 写死 limit 200，服务端 clamp 到 1..=500，
         不告诉用户的话，超过 200 条之后记录会无声消失，而上面的统计卡还是按
         decisions.length 算的——卡片本身就在加强"200 就是全部"这个错觉。 -->
    <div v-if="decisions.length >= 200" class="list-cap-note">仅显示最近 200 条，更早的记录未加载</div>

    <!-- 空状态 / 筛选无结果 -->
    <div v-if="!loading && !decisionsError && filteredDecisions.length === 0" class="empty-state">
      <EmptyState
        v-if="selectedType || selectedStatus"
        type="search"
        title="没有找到结果"
        description="尝试调整类型或状态筛选条件"
        action-text="清除筛选"
        @action="selectedType = ''; selectedStatus = ''"
      />
      <EmptyState v-else type="custom" hide-action title="暂无决策记录" />
    </div>

    <!-- 详情对话框 -->
    <el-dialog v-model="showDetailDialog" title="决策详情" width="560">
      <div v-if="selectedDecision" class="detail-content">
        <el-descriptions :column="2" border size="small">
          <el-descriptions-item label="ID" :span="2">
            <span class="monospace">{{ selectedDecision.id }}</span>
          </el-descriptions-item>
          <el-descriptions-item label="实体类型">{{ selectedDecision.entityType }}</el-descriptions-item>
          <el-descriptions-item label="实体 ID">
            <span class="monospace">{{ selectedDecision.entityId }}</span>
          </el-descriptions-item>
          <el-descriptions-item label="决策类型">{{ getTypeLabel(selectedDecision.decisionType) }}</el-descriptions-item>
          <el-descriptions-item label="状态">
            <el-tag :type="statusTagType[selectedDecision.status]" size="small">
              {{ statusLabels[selectedDecision.status] || selectedDecision.status }}
            </el-tag>
          </el-descriptions-item>
          <el-descriptions-item label="决策内容" :span="2">
            {{ selectedDecision.decision }}
          </el-descriptions-item>
          <el-descriptions-item label="AI 建议" :span="2">
            {{ selectedDecision.aiAdvice || '-' }}
          </el-descriptions-item>
          <el-descriptions-item label="AI 模型">{{ selectedDecision.aiModel || '-' }}</el-descriptions-item>
          <el-descriptions-item label="创建时间">{{ formatTime(selectedDecision.createdAt) }}</el-descriptions-item>
        </el-descriptions>

        <!-- 决策依据 -->
        <div v-if="selectedDecision.basis" class="basis-section">
          <h4>决策依据</h4>
          <pre class="basis-json">{{ parseBasis(selectedDecision.basis) ? JSON.stringify(parseBasis(selectedDecision.basis), null, 2) : selectedDecision.basis }}</pre>
        </div>
      </div>
      <template #footer>
        <el-button @click="showDetailDialog = false">关闭</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<style scoped>
.decisions-view {
  gap: 12px;
}

.stats-row {
  gap: 12px;
}

.stat-card {
  flex: 1;
  text-align: center;
  padding: 4px 0;
}

.stat-card :deep(.el-card__body) {
  padding: 12px;
}

.stat-value {
  font-size: 24px;
  font-weight: 600;
  /* 修前 #303133：el-card 在暗色主题里是 --c-bg-card（#181D27 一类深底），
     深灰压深底 = 1.29:1 ——「决策记录」页四角统计卡的 24px 数字完全不可见。 */
  color: var(--c-text);
}

.stat-label {
  font-size: 12px;
  color: var(--gray-400);
  margin-top: 4px;
}

/* 修前 Element Plus 默认色 #67C23A/#F56C6C/#E6A23C，不随主题翻面 */
.stat-success .stat-value { color: var(--c-success); }
.stat-danger .stat-value { color: var(--c-danger); }
.stat-warning .stat-value { color: var(--c-warning); }

.filter-left {
  display: flex;
  align-items: center;
  gap: 8px;
  color: var(--gray-400);
}

.monospace {
  font-family: monospace;
  font-size: 12px;
}

.clickable-row {
  cursor: pointer;
}

.list-cap-note {
  padding: 8px 12px;
  font-size: 11.5px;
  color: var(--c-text-secondary);
  text-align: center;
  border-top: 1px dashed var(--c-border-light);
}

.empty-state {
  padding: 40px 0;
}

.detail-content {
  max-height: 500px;
  overflow-y: auto;
}

.basis-section {
  margin-top: 16px;
}

.basis-section h4 {
  margin: 0 0 8px 0;
  font-size: 14px;
  /* 修前 #303133，暗色主题下 1.29:1：「决策依据」小标题不可见 */
  color: var(--c-text);
}

.basis-json {
  /* 修前 var(--gray-50)：暗色主题里是 #111318 一类近黑，配 12px 等宽 JSON
     几乎读不出来 */
  background: var(--c-bg-subtle);
  padding: 12px;
  border-radius: 4px;
  font-family: monospace;
  font-size: 12px;
  /* 修前 #606266，暗色主题下 3.03:1 */
  color: var(--c-text-secondary);
  overflow-x: auto;
  margin: 0;
}

/* 待复核决策 */
.review-card :deep(.el-card__body) {
  padding: 8px 16px;
}

.review-header {
  gap: 12px;
}

.review-item {
  display: flex;
  justify-content: space-between;
  align-items: flex-start;
  gap: 16px;
  padding: 10px 0;
  /* 修前 #F3F4F6：暗色主题里一条近白分隔线 */
  border-bottom: 1px solid var(--c-border-light);
}

.review-item:last-child {
  border-bottom: none;
}

.review-main {
  flex: 1;
  min-width: 0;
}

.review-title-row {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 4px;
}

.review-type {
  font-size: 12px;
  color: var(--gray-400);
}

.review-due {
  font-size: 12px;
  color: var(--c-warning);
}

.review-decision {
  font-size: 13px;
  /* 修前 #303133，暗色主题下 1.29:1：待复核决策区每一条的决策正文不可见 */
  color: var(--c-text);
  line-height: 1.5;
}

.review-basis {
  font-size: 12px;
  color: var(--gray-400);
  margin-top: 2px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.recursive-result {
  margin-top: 6px;
  font-size: 12px;
  line-height: 1.6;
}

.recursive-ok {
  color: var(--c-success);
}

.recursive-warn {
  color: var(--c-warning);
}

.gap-list {
  margin: 2px 0 0;
  padding-left: 18px;
  color: var(--c-warning);
}

.review-actions {
  display: flex;
  gap: 4px;
  flex-shrink: 0;
}

.review-actions .el-button + .el-button {
  margin-left: 0;
}
</style>
