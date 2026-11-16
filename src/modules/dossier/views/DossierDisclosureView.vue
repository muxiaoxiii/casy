<!--
  披露历史（M1.5 / 不变量 20）

  设计依据：docs/DOSSIER_PLUGIN_DESIGN_2026-11-13.md §3.2；实施计划 §6 M1.5。

  这个界面要回答一个问题，而且只能回答这一个问题：
  **什么时间，把哪些文件的哪个版本，发给了谁。**

  界面边界（与 Rust 侧一致，逐条有测试）：
  - **纯查询**。没有任何写入口——披露事件是导出完成时由后端自动建的，
    这里不许手补、不许手改、不许删。手补一条就等于伪造交付历史。
  - **manifest 永久保留**。导出的字节可以按保留策略清掉，
    `dossier_exports.manifest_json` 与披露事件不行：数据库里有触发器拦住
    清空与删除（v56）。所以这个视图在字节被清掉之后照样答得出来。
  - **没有披露记录必须说出来**。规格没声明收件方种类时，后端不建事件，
    并在 `disclosure_note` 里写明原因；界面照原样显示，不美化。
  - **未知留空**。收件人、渠道、时间没登记就显示"未登记"，不猜。
-->
<script setup>
import { ref, computed, onMounted } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'

const dossier = casyContext.dossier

const events = ref([])
const activeEventId = ref('')
const filters = ref({ eventType: '', recipientKind: '', caseId: '', blobSha256: '' })
const fileIdQuery = ref('')
const loading = ref(false)
/** 读取失败的原因。不静默：空列表看起来像"查过了，没有披露记录"。 */
const loadError = ref('')

const RECIPIENT_LABELS = {
  client: '委托人',
  court: '法院',
  opposing: '对方当事人',
  internal: '内部',
  agent: '代理机构',
  other: '其他',
}

const EVENT_LABELS = {
  export_client: '导出给委托人',
  export_court: '导出给法院',
  export_opposing: '导出给对方当事人',
  export_internal: '导出给内部',
  draft: '起草',
  review: '审核',
  send: '发出',
  submit: '提交',
  receive: '收到',
  disclose: '披露',
  note: '备注',
  other: '其他',
}

const recipientLabel = (kind) => RECIPIENT_LABELS[kind] || kind || '未登记'
const eventLabel = (type) => EVENT_LABELS[type] || type || '未登记'

const activeEvent = computed(
  () => events.value.find((event) => event.id === activeEventId.value) || null,
)
const selectedCount = computed(() => activeEvent.value?.items?.length ?? 0)

function reportError(res, fallback) {
  const message = (res && res.error) || fallback
  ElMessage.error(message)
  return message
}

async function load() {
  loading.value = true
  try {
    const res = await dossier.disclosureEvents({
      eventType: filters.value.eventType || null,
      recipientKind: filters.value.recipientKind || null,
      caseId: filters.value.caseId || null,
      blobSha256: filters.value.blobSha256 || null,
    })
    if (!res.ok) {
      events.value = []
      activeEventId.value = ''
      loadError.value = reportError(res, '读取披露历史失败')
      return
    }
    loadError.value = ''
    events.value = res.data || []
    // 之前选中的还在就留着；不在了就落到第一条。
    // 默认展开第一条：这个界面是要人"看见发出去的每个版本"，
    // 一进来只有一行汇总等于什么都没答。
    if (activeEventId.value && !events.value.some((event) => event.id === activeEventId.value)) {
      activeEventId.value = events.value[0]?.id || ''
    } else if (!activeEventId.value) {
      activeEventId.value = events.value[0]?.id || ''
    }
  } finally {
    loading.value = false
  }
}

/** 反查某个文件实例发出过哪些版本。 */
async function lookupByFile() {
  const fileId = fileIdQuery.value.trim()
  if (!fileId) {
    ElMessage.warning('请输入 file id')
    return
  }
  // 同上：dossier 在插件系统就绪前是 undefined 时这里抛 TypeError，
  // 而原来的代码只判 !res.ok——用户点了"反查"什么都不会发生。
  let res
  try {
    res = await dossier.disclosuresForFile(fileId)
  } catch (e) {
    reportError({ error: e instanceof Error ? e.message : '' }, '反查失败')
    return
  }
  if (!res.ok) {
    reportError(res, '反查失败')
    return
  }
  events.value = res.data || []
  activeEventId.value = events.value[0]?.id || ''
  ElMessage.success(`该文件实例共 ${events.value.length} 条披露记录。`)
}

function formatSize(bytes) {
  if (bytes === null || bytes === undefined) return '未知'
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`
  return `${(bytes / 1024 / 1024).toFixed(1)} MiB`
}

function shortHash(hash) {
  if (!hash) return '未登记'
  return hash.length > 16 ? `${hash.slice(0, 16)}…` : hash
}

onMounted(load)
</script>

<template>
  <div class="dossier-disclosure">
    <header class="dossier-header">
      <div>
        <h1>披露历史</h1>
        <p class="dossier-subtitle">
          什么时间，把哪些文件的<strong>哪个版本</strong>，发给了谁。
          每次导出完成由后端自动记一条；这个界面<strong>只读</strong>——
          手补一条就是伪造交付历史。
        </p>
      </div>
      <el-button size="small" :loading="loading" @click="load">刷新</el-button>
    </header>

    <el-alert
      v-if="loadError"
      type="error"
      :closable="false"
      show-icon
      title="读取失败——下面的事件列表是空的，不是「查过了，没有披露记录」"
      class="dossier-alert"
    >
      {{ loadError }}
    </el-alert>

    <el-alert
      type="info"
      :closable="false"
      show-icon
      title="manifest 永久保留，字节可以清"
      class="dossier-alert"
    >
      导出的产物文件可以按保留策略清理；<strong>manifest 与披露事件不行</strong>——
      数据库 v56 有触发器拦着清空和删除。所以哪怕产物目录已经不在，
      "发过哪个版本给谁"依然答得出来。
    </el-alert>

    <section class="dossier-panel">
      <h2>筛选</h2>
      <div class="dossier-filters">
        <label>
          事件类型
          <el-select v-model="filters.eventType" size="small" clearable placeholder="不限" @change="load">
            <el-option label="导出给委托人" value="export_client" />
            <el-option label="导出给法院" value="export_court" />
            <el-option label="导出给对方当事人" value="export_opposing" />
            <el-option label="导出给内部" value="export_internal" />
            <el-option label="起草" value="draft" />
            <el-option label="审核" value="review" />
            <el-option label="发出" value="send" />
            <el-option label="提交" value="submit" />
            <el-option label="收到" value="receive" />
            <el-option label="披露" value="disclose" />
            <el-option label="备注" value="note" />
          </el-select>
        </label>
        <label>
          收件方种类
          <el-select v-model="filters.recipientKind" size="small" clearable placeholder="不限" @change="load">
            <el-option label="委托人" value="client" />
            <el-option label="法院" value="court" />
            <el-option label="对方当事人" value="opposing" />
            <el-option label="内部" value="internal" />
            <el-option label="代理机构" value="agent" />
            <el-option label="其他" value="other" />
          </el-select>
        </label>
        <label>
          案件 id
          <el-input v-model="filters.caseId" size="small" clearable placeholder="留空 = 不限" @change="load" />
        </label>
        <label>
          blob 哈希
          <el-input
            v-model="filters.blobSha256"
            size="small"
            clearable
            placeholder="某个内容版本发给过谁"
            @change="load"
          />
        </label>
      </div>
      <div class="dossier-spec-bar">
        <el-input
          v-model="fileIdQuery"
          size="small"
          style="width: 320px"
          placeholder="file id：这个文件实例发出过哪些版本"
          @keyup.enter="lookupByFile"
        />
        <el-button size="small" @click="lookupByFile">按文件实例反查</el-button>
      </div>
    </section>

    <section class="dossier-panel">
      <h2>事件（{{ events.length }}）</h2>
      <el-table
        :data="events"
        size="small"
        max-height="280"
        highlight-current-row
        @current-change="(row) => (activeEventId = row?.id || '')"
      >
        <el-table-column label="时间" width="170">
          <template #default="{ row }">{{ row.occurredAt || '未登记' }}</template>
        </el-table-column>
        <el-table-column label="事件" width="150">
          <template #default="{ row }">
            <el-tag size="small" :type="row.type?.startsWith('export_') ? 'success' : 'info'">
              {{ eventLabel(row.type) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="发给谁" width="180">
          <template #default="{ row }">
            <span v-if="row.recipient">{{ row.recipient }}</span>
            <span v-else class="dossier-dim">未登记</span>
            <el-tag v-if="row.recipientKind" size="small" type="info" class="dossier-kind">
              {{ recipientLabel(row.recipientKind) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="渠道" width="110">
          <template #default="{ row }">
            <span v-if="row.channel">{{ row.channel }}</span>
            <span v-else class="dossier-dim">未登记</span>
          </template>
        </el-table-column>
        <el-table-column label="导出批次 / 规格" min-width="240" show-overflow-tooltip>
          <template #default="{ row }">
            <template v-if="row.exportId">
              <span class="dossier-mono">{{ row.exportId }}</span>
              <span class="dossier-dim"> · {{ row.specName || row.specId || '规格未登记' }}</span>
            </template>
            <span v-else class="dossier-dim">非导出事件</span>
          </template>
        </el-table-column>
        <el-table-column label="文件数" width="90">
          <template #default="{ row }">{{ row.itemCount ?? 0 }}</template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">还没有披露记录。</span>
        </template>
      </el-table>
    </section>

    <section v-if="activeEvent" class="dossier-panel">
      <h2>逐项：发出去的每个文件的哪个版本</h2>
      <dl class="dossier-detail">
        <dt>操作者</dt>
        <dd>{{ activeEvent.actor || '未登记' }}</dd>
        <dt>说明</dt>
        <dd>{{ activeEvent.subject || '未登记' }}</dd>
        <dt>事件内容</dt>
        <dd>
          <pre class="dossier-mono dossier-payload">{{ JSON.stringify(activeEvent.payload ?? {}, null, 2) }}</pre>
        </dd>
      </dl>

      <el-table :data="activeEvent.items || []" size="small" max-height="320">
        <el-table-column prop="relativePath" label="发出时的相对路径" min-width="260" show-overflow-tooltip>
          <template #default="{ row }">{{ row.relativePath || row.destination || '未登记' }}</template>
        </el-table-column>
        <el-table-column prop="fileName" label="文件名" min-width="180" show-overflow-tooltip />
        <el-table-column label="内容版本（blob）" width="200">
          <template #default="{ row }">
            <span class="dossier-mono" :title="row.blobSha256 || ''">{{ shortHash(row.blobSha256) }}</span>
          </template>
        </el-table-column>
        <el-table-column label="体积" width="100">
          <template #default="{ row }">{{ formatSize(row.fileSize) }}</template>
        </el-table-column>
        <el-table-column prop="destination" label="目标位置" min-width="200" show-overflow-tooltip>
          <template #default="{ row }">{{ row.destination || '未登记' }}</template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">
            这条事件没有逐项记录（{{ selectedCount }} 项）。非导出事件本来就没有文件清单。
          </span>
        </template>
      </el-table>
    </section>
  </div>
</template>

<style scoped>
.dossier-disclosure {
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

.dossier-mono {
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 12px;
  word-break: break-all;
}

.dossier-payload {
  margin: 0;
  white-space: pre-wrap;
}

.dossier-kind {
  margin-left: 6px;
}

.dossier-alert {
  margin-bottom: 4px;
}

.dossier-panel h2 {
  margin: 0 0 8px;
  font-size: 15px;
}

.dossier-filters {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
  gap: 10px;
  margin-bottom: 10px;
}

.dossier-filters label {
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: 12px;
}

.dossier-spec-bar {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
  margin-bottom: 6px;
}

.dossier-detail {
  margin: 8px 0;
}

.dossier-detail dt {
  font-size: 12px;
  opacity: 0.7;
}

.dossier-detail dd {
  margin: 2px 0 8px;
}
</style>
