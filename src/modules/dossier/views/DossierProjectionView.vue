<!--
  视图与投影（M1.3）

  设计依据：docs/DOSSIER_PLUGIN_DESIGN_2026-11-13.md §3.3 / §6.5；实施计划 §6 M1.3。

  本界面的边界（与 Rust 侧一致）：
  - **投影是查询，不是物理目录**。四种投影全部在 SQL 里算完，界面内即时切换，
    不复制文件、不改路径、不生成第二套物理目录树——那正是要消除的 56 GB 冗余。
  - **未知留空**。阶段/文书类型没有证据时，分组键是 `unknown`，界面显示"未置明"，
    不用 mtime、当前位置或模型常识补齐。
  - **关联案件不合并**。同专利不同请求方的两个案件在 by_stage 下出现在同一个视图里，
    但仍是两条独立案件，这里把请求方分别列出来，不并成一个。
  - 保存的视图只存查询参数与渲染偏好；`viewSpecJson` 里的缓存可丢，丢了重算。
-->
<script setup>
import { ref, computed, onMounted } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'
import { confirmAction } from '../../../shared/composables/useConfirmAction'

const dossier = casyContext.dossier

const PROJECTION_LABELS = {
  by_case: '个案（按案件分组，组内再按阶段）',
  by_stage: '汇总（按阶段跨案分组）',
  by_evidence: '证据（按证据编号，编号只在案件+提交方作用域内有意义）',
  by_batch: '批次（按提交批次；M1.5 前批次没有事实源，全部报未登记）',
}

const GROUP_KIND_LABELS = {
  case: '案件',
  stage: '阶段',
  evidence: '证据编号',
  batch: '批次',
  unassigned: '未置明',
}

const projection = ref('by_case')
const language = ref('zh')
const caseId = ref('')
const resolvedOnly = ref(false)
const loading = ref(false)
const result = ref(null)
const savedViews = ref([])
const newViewName = ref('')
const savingView = ref(false)

/** 当前展开的分组 key（默认全部展开，避免"看起来少了几组"）。 */
const expanded = ref([])

const groups = computed(() => result.value?.groups || [])
const totals = computed(() => ({
  items: result.value?.totalItems ?? 0,
  blobs: result.value?.distinctBlobs ?? 0,
  bytes: result.value?.totalBytes ?? 0,
  unassigned: result.value?.unassignedCount ?? 0,
}))

function reportError(res, fallback) {
  const message = (res && res.error) || fallback
  ElMessage.error(message)
  return message
}

function formatBytes(value) {
  if (!value) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let size = value
  let unit = 0
  while (size >= 1024 && unit < units.length - 1) {
    size /= 1024
    unit += 1
  }
  return `${size.toFixed(size >= 100 || unit === 0 ? 0 : 1)} ${units[unit]}`
}

async function load() {
  // 两路互不依赖。原来一个 Promise.all：reloadSavedViews 没有 try，
  // dossier 在插件系统就绪前是 undefined 时它先抛（同步发起、await 在
  // runProjection 之后排队），整个 load() 拒绝 → onMounted(load) 不接
  // → loading 永真、投影结果为空、已存视图为空，页面没有任何解释。
  await Promise.all([runProjection().catch(() => {}), reloadSavedViews().catch(() => {})])
}

async function runProjection() {
  loading.value = true
  try {
    const res = await dossier.project({
      projection: projection.value,
      language: language.value,
      caseId: caseId.value.trim() || null,
      resolvedOnly: resolvedOnly.value,
      limit: null,
    })
    if (!res.ok) {
      reportError(res, '投影查询失败')
      result.value = null
      return
    }
    result.value = res.data
    expanded.value = (res.data?.groups || []).map((group) => group.key)
  } finally {
    loading.value = false
  }
}

async function reloadSavedViews() {
  try {
    const res = await dossier.savedViews()
    savedViews.value = res.ok ? res.data || [] : []
  } catch {
    savedViews.value = []
  }
}

async function openSavedView(view) {
  projection.value = view.projection
  language.value = view.language
  const query = view.queryJson || {}
  caseId.value = query.caseId || ''
  resolvedOnly.value = Boolean(query.resolvedOnly)
  await runProjection()
}

async function saveCurrentAsView() {
  const name = newViewName.value.trim()
  if (!name) {
    ElMessage.warning('视图名称不能为空')
    return
  }
  savingView.value = true
  try {
    const res = await dossier.saveSavedView({
      viewId: null,
      name,
      query: {
        projection: projection.value,
        language: language.value,
        caseId: caseId.value.trim() || null,
        resolvedOnly: resolvedOnly.value,
        limit: null,
      },
      exportable: false,
    })
    if (!res.ok) {
      reportError(res, '保存视图失败')
      return
    }
    ElMessage.success(`已保存视图「${name}」。同名再存会覆盖，不会多出一份。`)
    newViewName.value = ''
    await reloadSavedViews()
  } finally {
    savingView.value = false
  }
}

async function removeSavedView(view) {
  // 修前点一下就直接删。Dossier 家族里其它带破坏性的入口都过了确认关
  // （Revisions.remove / Retention.run / Snapshot / Export / Intake.executeBuild），
  // 唯独这个"删掉一个别人存好的视图"没有——而保存的视图是团队共享的查询参数，
  // 删掉的人不一定是建它的人。视图本身可重建（查询参数都在），
  // 但"刚才那份按证据编号排的跑哪去了"会变成一次口头追认。
  if (!await confirmAction(
    `删除视图「${view.name}」？其查询参数与渲染偏好会一并移除。`,
    '确认删除视图',
    { type: 'warning', confirmButtonText: '删除', confirmButtonClass: 'el-button--danger',
      failureHint: '删除确认未能打开，未删除任何视图' },
  )) return
  const res = await dossier.deleteSavedView(view.id)
  if (!res.ok) {
    reportError(res, '删除视图失败')
    return
  }
  ElMessage.success(`已删除视图「${view.name}」。`)
  await reloadSavedViews()
}

onMounted(load)
</script>

<template>
  <div class="dossier-projection">
    <header class="dossier-header">
      <div>
        <h1>视图与投影</h1>
        <p class="dossier-subtitle">
          同一个库，四种看法。<strong>投影是查询，不是物理目录</strong>：切换不复制文件、
          不改路径、不生成第二套目录树。没有证据的分组显示"未置明"，不用 mtime 或当前位置猜。
        </p>
      </div>
      <el-button size="small" :loading="loading" @click="load">刷新</el-button>
    </header>

    <section class="dossier-panel">
      <h2>查询</h2>
      <div class="dossier-query-bar">
        <el-select v-model="projection" size="small" style="width: 320px" @change="runProjection">
          <el-option
            v-for="(label, key) in PROJECTION_LABELS"
            :key="key"
            :value="key"
            :label="label"
          />
        </el-select>
        <el-select v-model="language" size="small" style="width: 110px" @change="runProjection">
          <el-option label="中文" value="zh" />
          <el-option label="English" value="en" />
          <el-option label="其他" value="other" />
        </el-select>
        <el-input
          v-model="caseId"
          placeholder="只看某个案件（case id，可空）"
          size="small"
          style="width: 260px"
          clearable
        />
        <el-checkbox v-model="resolvedOnly" size="small" @change="runProjection">
          只显示已裁决归属的材料
        </el-checkbox>
        <el-button type="primary" size="small" :loading="loading" @click="runProjection">
          查询
        </el-button>
      </div>

      <p class="dossier-hint">
        {{ PROJECTION_LABELS[projection] }}
      </p>

      <div class="dossier-stats">
        <el-tag size="small">材料 {{ totals.items }} 项</el-tag>
        <el-tag size="small" type="info">去重 blob {{ totals.blobs }} 个</el-tag>
        <el-tag size="small" type="info">{{ formatBytes(totals.bytes) }}</el-tag>
        <el-tag v-if="totals.unassigned > 0" size="small" type="warning">
          未置明 {{ totals.unassigned }} 项
        </el-tag>
      </div>
    </section>

    <section class="dossier-panel">
      <h2>分组</h2>
      <el-empty
        v-if="groups.length === 0 && !loading"
        description="没有材料进入任何分组。"
        :image-size="60"
      />
      <el-collapse v-else v-model="expanded">
        <el-collapse-item
          v-for="group in groups"
          :key="group.key"
          :name="group.key"
          :title="`${group.label} · ${GROUP_KIND_LABELS[group.groupKind] || group.groupKind} · ${
            group.items.length
          } 项 · ${formatBytes(group.totalBytes)}`"
        >
          <!-- 关联案件簇：同专利不同请求方。只是"出现在同一个视图"，不合并。 -->
          <el-alert
            v-for="cluster in group.linkedPatentGroups"
            :key="cluster.patentAppNo"
            type="info"
            :closable="false"
            show-icon
            class="dossier-alert"
          >
            <strong>关联案件簇</strong>（专利 {{ cluster.patentAppNo }}，不同请求方）：
            <span v-for="(item, index) in cluster.cases" :key="item.id">
              <span v-if="index > 0">、</span>
              {{ item.clientName || '请求方未置明' }}（{{ item.caseNo || item.caseName || item.id }}，
              {{ item.itemCount }} 项）
            </span>
            <span class="dossier-dim">
              ——两个案件仍是两条独立记录，不并成一个案件。
            </span>
          </el-alert>

          <el-table :data="group.items" size="small" max-height="420">
            <el-table-column prop="fileName" label="文件名" min-width="220" show-overflow-tooltip />
            <el-table-column label="阶段" width="140">
              <template #default="{ row }">
                <span v-if="row.stageBasis === 'observed'">{{ row.stage }}</span>
                <span v-else-if="row.stage" class="dossier-dim">{{ row.stage }}（分类兜底）</span>
                <span v-else class="dossier-dim">未置明</span>
              </template>
            </el-table-column>
            <el-table-column label="文书类型" width="120">
              <template #default="{ row }">
                <span class="dossier-dim">{{ row.docType || '未置明' }}</span>
              </template>
            </el-table-column>
            <el-table-column label="证据编号" width="120">
              <template #default="{ row }">
                <span class="dossier-dim">{{ row.evidenceLabel || '—' }}</span>
              </template>
            </el-table-column>
            <el-table-column label="归因置信度" width="130">
              <template #default="{ row }">
                <el-tag v-if="row.intakeConfidence" size="small" type="info">
                  {{ row.intakeConfidence }}
                </el-tag>
                <span v-else class="dossier-dim">无 intake 记录</span>
              </template>
            </el-table-column>
            <el-table-column label="大小" width="100">
              <template #default="{ row }">{{ formatBytes(row.fileSize) }}</template>
            </el-table-column>
            <el-table-column label="路径" min-width="200" show-overflow-tooltip>
              <template #default="{ row }">
                <span class="dossier-dim dossier-mono">
                  {{ row.rootUri || '' }}{{ row.relativePath ? `/${row.relativePath}` : '' }}
                </span>
              </template>
            </el-table-column>
          </el-table>

          <p v-if="group.cases.length > 1" class="dossier-hint">
            本分组的贡献案件（{{ group.cases.length }} 个，互不合并）：
            <span v-for="(item, index) in group.cases" :key="item.id">
              <span v-if="index > 0">、</span>
              {{ item.caseNo || item.caseName || item.id }}（{{ item.itemCount }} 项）
            </span>
          </p>
        </el-collapse-item>
      </el-collapse>
    </section>

    <section class="dossier-panel">
      <h2>保存的视图</h2>
      <p class="dossier-hint">
        只存查询参数与渲染偏好。<code>viewSpecJson</code> 里的缓存可丢，丢了重算。
      </p>
      <el-table :data="savedViews" size="small" max-height="240">
        <el-table-column prop="name" label="名称" width="200" />
        <el-table-column prop="projection" label="投影" width="110" />
        <el-table-column prop="language" label="语言" width="80" />
        <el-table-column label="可导出" width="90">
          <template #default="{ row }">
            <el-tag :type="row.exportable ? 'success' : 'info'" size="small">
              {{ row.exportable ? '是' : '否' }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="操作" width="180">
          <template #default="{ row }">
            <el-button size="small" @click="openSavedView(row)">打开</el-button>
            <el-button size="small" type="danger" plain @click="removeSavedView(row)">删除</el-button>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">还没有保存的视图。</span>
        </template>
      </el-table>

      <div class="dossier-new-view">
        <el-input
          v-model="newViewName"
          placeholder="视图名称（同名再存会覆盖）"
          size="small"
          style="width: 280px"
        />
        <el-button type="primary" size="small" :loading="savingView" @click="saveCurrentAsView">
          保存当前查询
        </el-button>
      </div>
    </section>
  </div>
</template>

<style scoped>
.dossier-projection {
  display: flex;
  flex-direction: column;
  gap: 12px;
  padding: 12px;
  overflow: auto;
}

.dossier-header h1 {
  margin: 0 0 4px;
  font-size: 18px;
}

.dossier-dim {
  opacity: 0.65;
  font-size: 12px;
}

.dossier-hint {
  margin: 6px 0 0;
  font-size: 12px;
  opacity: 0.75;
}

.dossier-mono {
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 12px;
}

.dossier-query-bar {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
}

.dossier-stats {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 8px;
}

.dossier-alert {
  margin-bottom: 8px;
}

.dossier-new-view {
  display: flex;
  gap: 8px;
  margin-top: 10px;
}
</style>
