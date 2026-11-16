<script setup>
import { ref, computed, onMounted, onBeforeUnmount } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import { Refresh, View, Filter } from '../../../shared/icons'
import EmptyState from '../../../shared/components/EmptyState.vue'

const loading = ref(false)
const loadError = ref('')
const aiRuns = ref([])
const selectedPurpose = ref('')
const selectedStatus = ref('')
const showDetailDialog = ref(false)
const selectedRun = ref(null)

// 筛选选项。
// 修前五个选项里只有 writing_suggestion 是真的：实际会写进 ai_runs.purpose 的值是
// ai_chat_panel（tool-caller.ts 的 chat()）、copilot（services/ai.ts）、
// writing_suggestion、以及默认的 ai_chat（src-tauri/src/ai/mod.rs）。
// 于是你在 AI 对话里说的每一句话都记一条 ai_chat_panel，「用途」列直接显示英文
// 原始键名而不是「AI 对话」，下拉框也筛不到它；其余三个选项永远命中 0 条。
const purposeOptions = [
  { value: '', label: '全部用途' },
  { value: 'ai_chat_panel', label: 'AI 对话' },
  { value: 'ai_chat', label: '通用对话' },
  { value: 'copilot', label: '写作助手' },
  { value: 'writing_suggestion', label: '写作建议' },
  { value: 'document_classify', label: '文档分类' },
  { value: 'info_extract', label: '信息提取' },
  { value: 'summary', label: '摘要生成' },
  { value: 'inbox_analyze', label: '收件箱分析' },
]

const statusOptions = [
  { value: '', label: '全部状态' },
  { value: 'completed', label: '已完成' },
  { value: 'failed', label: '失败' },
  { value: 'running', label: '运行中' },
  { value: 'pending', label: '等待中' },
]

const statusTagType = {
  completed: 'success',
  failed: 'danger',
  running: 'warning',
  pending: 'info',
}

const statusLabels = {
  completed: '已完成',
  failed: '失败',
  running: '运行中',
  pending: '等待中',
}

// 过滤后的数据
const filteredRuns = computed(() => {
  let runs = aiRuns.value
  if (selectedPurpose.value) {
    runs = runs.filter(r => r.purpose === selectedPurpose.value)
  }
  if (selectedStatus.value) {
    runs = runs.filter(r => r.status === selectedStatus.value)
  }
  return runs
})

// 统计
const stats = computed(() => ({
  total: aiRuns.value.length,
  completed: aiRuns.value.filter(r => r.status === 'completed').length,
  failed: aiRuns.value.filter(r => r.status === 'failed').length,
  running: aiRuns.value.filter(r => r.status === 'running').length,
}))

let aiRunsReqId = 0

async function loadRuns() {
  // 序号守卫：onMounted 与刷新按钮会并发，慢的那次后到就会把新数据覆盖成旧快照。
  const reqId = ++aiRunsReqId
  loading.value = true
  loadError.value = ''
  try {
    const result = await casyContext.ai.runHistory(200)
    if (reqId !== aiRunsReqId) return
    if (result.ok) {
      aiRuns.value = result.data || []
    } else {
      aiRuns.value = []
      loadError.value = result.error || 'AI 调用记录加载失败'
    }
  } catch (e) {
    // 修前这里没有 try/catch：`casyContext.ai` 在插件系统还没初始化完时是 undefined
    // （context.ts 的 Proxy 对缺失服务返回 undefined，不抛），这句抛 TypeError
    // → onMounted 不接 → loading 永真 → 一直转圈，而错误条要等 loadError 才渲染。
    if (reqId !== aiRunsReqId) return
    aiRuns.value = []
    loadError.value = e instanceof Error ? e.message : 'AI 调用记录加载失败'
  } finally {
    if (reqId === aiRunsReqId) loading.value = false
  }
}

function viewDetail(run) {
  selectedRun.value = run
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
    second: '2-digit',
  })
}

function getPurposeLabel(purpose) {
  const opt = purposeOptions.find(o => o.value === purpose)
  return opt ? opt.label : purpose
}

function truncateHash(hash) {
  if (!hash) return '-'
  return hash.length > 16 ? hash.substring(0, 16) + '...' : hash
}

onMounted(() => {
  loadRuns()
})
onBeforeUnmount(() => { aiRunsReqId++ })
</script>

<template>
  <div class="audit-view ui-col">
    <!-- 统计卡片 -->
    <div class="stats-row ui-row">
      <el-card shadow="never" class="stat-card">
        <div class="stat-value">{{ stats.total }}</div>
        <div class="stat-label">总调用</div>
      </el-card>
      <el-card shadow="never" class="stat-card stat-success">
        <div class="stat-value">{{ stats.completed }}</div>
        <div class="stat-label">成功</div>
      </el-card>
      <el-card shadow="never" class="stat-card stat-danger">
        <div class="stat-value">{{ stats.failed }}</div>
        <div class="stat-label">失败</div>
      </el-card>
      <el-card shadow="never" class="stat-card stat-warning">
        <div class="stat-value">{{ stats.running }}</div>
        <div class="stat-label">运行中</div>
      </el-card>
    </div>

    <el-alert v-if="loadError" :title="`AI 调用记录读取失败：${loadError}`" type="error" :closable="false" style="margin-bottom: 12px"><el-button text @click="loadRuns">重试</el-button></el-alert>
    <!-- 筛选工具栏 -->
    <div class="filter-bar ui-row ui-row--between">
      <div class="filter-left">
        <el-icon><Filter /></el-icon>
        <el-select v-model="selectedPurpose" size="small" style="width: 140px;">
          <el-option v-for="opt in purposeOptions" :key="opt.value" :label="opt.label" :value="opt.value" />
        </el-select>
        <el-select v-model="selectedStatus" size="small" style="width: 120px;">
          <el-option v-for="opt in statusOptions" :key="opt.value" :label="opt.label" :value="opt.value" />
        </el-select>
      </div>
      <el-button :icon="Refresh" size="small" @click="loadRuns">刷新</el-button>
    </div>

    <!-- 数据表格 -->
    <el-table
      :data="filteredRuns"
      v-loading="loading"
      stripe
      size="small"
      style="width: 100%;"
      @row-click="viewDetail"
      row-class-name="clickable-row"
    >
      <el-table-column prop="provider" label="提供商" width="100" />
      <el-table-column prop="model" label="模型" width="150" />
      <el-table-column prop="purpose" label="用途" width="130">
        <template #default="{ row }">
          {{ getPurposeLabel(row.purpose) }}
        </template>
      </el-table-column>
      <el-table-column prop="status" label="状态" width="100">
        <template #default="{ row }">
          <el-tag :type="statusTagType[row.status]" size="small">
            {{ statusLabels[row.status] || row.status }}
          </el-tag>
        </template>
      </el-table-column>
      <el-table-column prop="inputHash" label="输入哈希" width="140">
        <template #default="{ row }">
          <span class="hash-text">{{ truncateHash(row.inputHash) }}</span>
        </template>
      </el-table-column>
      <el-table-column prop="outputHash" label="输出哈希" width="140">
        <template #default="{ row }">
          <span class="hash-text">{{ truncateHash(row.outputHash) }}</span>
        </template>
      </el-table-column>
      <el-table-column prop="createdAt" label="创建时间" width="150">
        <template #default="{ row }">
          {{ formatTime(row.createdAt) }}
        </template>
      </el-table-column>
      <el-table-column prop="completedAt" label="完成时间" width="150">
        <template #default="{ row }">
          {{ formatTime(row.completedAt) }}
        </template>
      </el-table-column>
      <el-table-column label="操作" width="60" fixed="right">
        <template #default="{ row }">
          <el-button :icon="View" size="small" text @click.stop="viewDetail(row)" />
        </template>
      </el-table-column>
    </el-table>

    <div v-if="aiRuns.length >= 200" class="list-cap-note">仅显示最近 200 条，更早的记录未加载</div>

    <!-- 空状态 -->
    <div v-if="!loading && !loadError && filteredRuns.length === 0" class="empty-state">
      <!-- 筛选为空和真的没有记录必须分开：stats 是按未筛选的 aiRuns 算的，
           选中一个没有命中的用途时会同时出现"总调用 200"和"暂无 AI 调用记录"，
           用户会以为审计全局坏了。两个 el-select 都不是 clearable，
           原来唯一的出路是手动改回"全部用途"。 -->
      <EmptyState
        v-if="selectedPurpose || selectedStatus"
        type="search"
        title="没有找到结果"
        description="尝试调整用途或状态筛选条件"
        action-text="清除筛选"
        @action="selectedPurpose = ''; selectedStatus = ''"
      />
      <EmptyState v-else type="custom" hide-action title="暂无 AI 调用记录" />
    </div>

    <!-- 详情对话框 -->
    <el-dialog v-model="showDetailDialog" title="AI 调用详情" width="560">
      <div v-if="selectedRun" class="detail-content">
        <el-descriptions :column="2" border size="small">
          <el-descriptions-item label="ID" :span="2">
            <span class="monospace">{{ selectedRun.id }}</span>
          </el-descriptions-item>
          <el-descriptions-item label="提供商">{{ selectedRun.provider }}</el-descriptions-item>
          <el-descriptions-item label="模型">{{ selectedRun.model }}</el-descriptions-item>
          <el-descriptions-item label="用途">{{ getPurposeLabel(selectedRun.purpose) }}</el-descriptions-item>
          <el-descriptions-item label="状态">
            <el-tag :type="statusTagType[selectedRun.status]" size="small">
              {{ statusLabels[selectedRun.status] || selectedRun.status }}
            </el-tag>
          </el-descriptions-item>
          <el-descriptions-item label="输入哈希" :span="2">
            <span class="monospace">{{ selectedRun.inputHash || '-' }}</span>
          </el-descriptions-item>
          <el-descriptions-item label="输出哈希" :span="2">
            <span class="monospace">{{ selectedRun.outputHash || '-' }}</span>
          </el-descriptions-item>
          <el-descriptions-item label="创建时间">{{ formatTime(selectedRun.createdAt) }}</el-descriptions-item>
          <el-descriptions-item label="完成时间">{{ formatTime(selectedRun.completedAt) }}</el-descriptions-item>
        </el-descriptions>
      </div>
      <template #footer>
        <el-button @click="showDetailDialog = false">关闭</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<style scoped>
.audit-view {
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
  /* 修前 #303133：暗色主题下 1.29:1 ——「总调用/成功/失败/运行中」四个大数字不可见 */
  color: var(--c-text);
}

.stat-label {
  font-size: 12px;
  color: var(--gray-400);
  margin-top: 4px;
}

/* 修前 Element Plus 默认色，不随主题翻面 */
.stat-success .stat-value { color: var(--c-success); }
.stat-danger .stat-value { color: var(--c-danger); }
.stat-warning .stat-value { color: var(--c-warning); }

.filter-left {
  display: flex;
  align-items: center;
  gap: 8px;
  color: var(--gray-400);
}

.hash-text {
  font-family: monospace;
  font-size: 12px;
  /* 修前 #606266，暗色主题下 2.75:1：输入/输出哈希两列读不出来 */
  color: var(--c-text-secondary);
}

.monospace {
  font-family: monospace;
  font-size: 12px;
  word-break: break-all;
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
  max-height: 400px;
  overflow-y: auto;
}
</style>
