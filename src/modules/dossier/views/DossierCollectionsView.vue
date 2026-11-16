<!--
  集合级视图（M1.7 · 设计文档 §12.1）

  四个内置视图：集合镜像候选 / 快照关系 / 分发集合 / 节选谱系。

  界面边界（与 Rust 侧一致，逐条有测试）：
  - **没有任何删除入口**。§12.1 四条硬规则的第一条：高覆盖率只是候选，
    不是删除理由。每一行的 `deletable` 恒为 false，界面也不因为覆盖率好看
    就长出一个"清理"按钮。要删什么，走登记根自己的流程。
  - **受保护的集合不许碰**。任一侧 `protection_policy` 是 protected 时整行标保护。
  - **集合增减要列出样例**，不能只给一个计数让人猜。
  - **节选谱系没有事实来源时说明原因**。`dossier_representations` 还没建，
    所以这个视图返回的是解释性说明而不是空列表——空列表看起来像"查过了，没有节选"，
    那是谎。
  - 这里唯一能写的是**人对一条集合关系的裁决**（是/不是镜像、是不是快照），
    且必须带一句理由。裁决不是删除。
-->
<script setup>
import { ref, computed, onMounted } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'
import { promptAction } from '../../../shared/composables/useConfirmAction'

const dossier = casyContext.dossier

const views = ref(null)
const threshold = ref(0.9)
const loading = ref(false)
const adjudicating = ref(false)
/** 读取失败的原因。不静默：四个空表格看起来像"查过了，什么都没有"。 */
const loadError = ref('')

const LINK_TYPES = [
  { value: 'mirror', label: '镜像（两侧是同一批内容的两处存放）' },
  { value: 'snapshot', label: '快照（一侧是另一侧某个时间点的全量副本）' },
  { value: 'distribution', label: '分发（一侧是外发批次，与这个目录有交集）' },
  { value: 'unpacked', label: '解包（一侧是从另一侧解出来的）' },
  { value: 'summary', label: '汇总（一侧是从另一侧汇总出来的）' },
]

const STATUS_LABELS = {
  candidate: '候选（未裁决）',
  confirmed: '已确认',
  rejected: '已否定',
}

const percent = (value) => (typeof value === 'number' ? `${(value * 100).toFixed(1)}%` : '未知')
const pathOf = (row, key) => row?.[key] || '路径未登记'
const statusLabel = (status) => STATUS_LABELS[status] || status || '未登记'

const mirrorCandidates = computed(() => views.value?.mirrorCandidates || [])
const snapshotRelations = computed(() => views.value?.snapshotRelations || [])
const distributionSets = computed(() => views.value?.distributionSets || [])
const excerptLineage = computed(() => views.value?.excerptLineage || [])
const notes = computed(() => views.value?.notes || [])
const excerptNote = computed(() => views.value?.excerptLineageNote || '')

function reportError(res, fallback) {
  const message = (res && res.error) || fallback
  ElMessage.error(message)
  return message
}

async function load() {
  loading.value = true
  try {
    const res = await dossier.collectionViews(threshold.value)
    if (!res.ok) {
      views.value = null
      loadError.value = reportError(res, '读取集合级视图失败')
      return
    }
    loadError.value = ''
    views.value = res.data
  } finally {
    loading.value = false
  }
}

/** 人对一条集合关系表态。必须带理由——"确认"总要有个说法。 */
async function adjudicate(row, linkType, status) {
  const question =
    status === 'confirmed'
      ? `确认这两个集合是${linkType === 'mirror' ? '镜像' : '快照'}关系？`
      : '否定这条候选关系？'
  // 原来是 try { await prompt() } catch { return }：把"用户取消"和
  // "输入框根本没打开"混成一码，后者让这个按钮看起来是死的。
  // promptAction 已 trim，且取消返回 null、框没打开返回 null 并自带提示。
  const reason = await promptAction(question, '留下理由', {
    inputPlaceholder: '一句话说明依据，例如：两侧 blob 集合一致，且命名规则不同',
    confirmButtonText: '记下',
    cancelButtonText: '取消',
    failureHint: '理由输入框未能打开，请重试',
  })
  // 用户取消仍然是静默返回；只有真的提交了空理由才走下面那句警告。
  if (reason === null) return
  if (!reason) {
    ElMessage.warning('理由不能为空：没有依据的确认和没有确认一样危险。')
    return
  }
  adjudicating.value = true
  try {
    const res = await dossier.setCollectionLinkStatus({
      sourceCollectionId:
        linkType === 'snapshot' ? row.snapshotCollectionId : row.sourceCollectionId ?? row.collectionId,
      targetCollectionId:
        linkType === 'snapshot' ? row.coveredCollectionId : row.targetCollectionId ?? row.collectionId,
      type: linkType,
      status,
      reason,
    })
    if (!res.ok) {
      reportError(res, '记录裁决失败')
      return
    }
    ElMessage.success('已记下你的裁决。这不改变任何文件，只改变这个视图怎么显示。')
    await load()
  } finally {
    adjudicating.value = false
  }
}

onMounted(load)
</script>

<template>
  <div class="dossier-collections">
    <header class="dossier-header">
      <div>
        <h1>集合级视图</h1>
        <p class="dossier-subtitle">
          目录之间的关系：谁是另一处的镜像、谁是另一侧某个时间点的快照、
          哪个目录和外发批次有交集、节选是从哪一页抽出来的。
          <strong>这里没有任何删除入口</strong>——高覆盖率只是候选，不是删除理由。
        </p>
      </div>
      <el-button size="small" :loading="loading" @click="load">重新计算</el-button>
    </header>

    <el-alert
      v-if="loadError"
      type="error"
      :closable="false"
      show-icon
      title="读取失败——下面四个视图是空的，不是「查过了，什么都没有」"
      class="dossier-alert"
    >
      {{ loadError }}
    </el-alert>

    <el-alert
      type="warning"
      :closable="false"
      show-icon
      title="四条硬规则"
      class="dossier-alert"
    >
      <ol class="dossier-rules">
        <li>高覆盖率只是候选；界面不得据此给出删除入口。</li>
        <li>任一侧受保护就不许碰，整行标为保护。</li>
        <li>集合增减要看得见样例，不能只给一个计数。</li>
        <li>页码映射未确认时显示"页码未确认"，不隐藏整行。</li>
      </ol>
    </el-alert>

    <section class="dossier-panel">
      <h2>计算参数</h2>
      <div class="dossier-spec-bar">
        <label class="dossier-threshold">
          镜像判定阈值
          <el-input-number
            v-model="threshold"
            size="small"
            :min="0.1"
            :max="1"
            :step="0.05"
            :precision="2"
            @change="load"
          />
        </label>
        <span class="dossier-hint">
          两侧互相覆盖率都要达到这个数才算候选。默认 0.9 是<strong>占位值</strong>，
          什么样的库算镜像，最终要人定（见 docs/DOSSIER_ISSUES.md C-12）。
        </span>
      </div>
      <div class="dossier-stats">
        <el-tag size="small" type="info">本次阈值 {{ percent(views?.mirrorThreshold ?? threshold) }}</el-tag>
        <el-tag size="small" type="info">参与比较的集合 {{ views?.collectionsConsidered ?? 0 }}</el-tag>
        <el-tag size="small" v-if="views?.collectionsTruncated" type="warning">
          被上限截掉 {{ views.collectionsTruncated }} 个
        </el-tag>
      </div>
      <el-alert
        v-for="(note, index) in notes"
        :key="index"
        type="info"
        :closable="false"
        show-icon
        class="dossier-alert"
      >
        {{ note }}
      </el-alert>
    </section>

    <section class="dossier-panel">
      <h2>集合镜像候选（{{ mirrorCandidates.length }}）</h2>
      <el-table :data="mirrorCandidates" size="small" max-height="300">
        <el-table-column label="两侧" min-width="300">
          <template #default="{ row }">
            <div>{{ pathOf(row, 'sourcePath') }}</div>
            <div class="dossier-dim dossier-mono">{{ row.sourceCollectionId }}</div>
            <div class="dossier-arrow">↕</div>
            <div>{{ pathOf(row, 'targetPath') }}</div>
            <div class="dossier-dim dossier-mono">{{ row.targetCollectionId }}</div>
          </template>
        </el-table-column>
        <el-table-column label="共同 blob" width="100">
          <template #default="{ row }">{{ row.commonBlobCount }}</template>
        </el-table-column>
        <el-table-column label="A→B / B→A" width="140">
          <template #default="{ row }">
            {{ percent(row.sourceCoverage) }} / {{ percent(row.targetCoverage) }}
          </template>
        </el-table-column>
        <el-table-column label="路径一致率" width="120">
          <template #default="{ row }">{{ percent(row.pathConsistency) }}</template>
        </el-table-column>
        <el-table-column label="名称变化率" width="120">
          <template #default="{ row }">{{ percent(row.nameChangeRate) }}</template>
        </el-table-column>
        <el-table-column label="集合增减" width="180">
          <template #default="{ row }">
            <div>仅 A 有 {{ row.onlyInSourceCount }} 个</div>
            <div>仅 B 有 {{ row.onlyInTargetCount }} 个</div>
            <div v-if="row.contentChangedAtSamePath" class="dossier-warn">
              同路径换内容 {{ row.contentChangedAtSamePath }} 个
            </div>
          </template>
        </el-table-column>
        <el-table-column label="样例" min-width="240" show-overflow-tooltip>
          <template #default="{ row }">
            <div v-for="sample in row.onlyInSourceSamples" :key="`s-${sample}`">仅 A：{{ sample }}</div>
            <div v-for="sample in row.onlyInTargetSamples" :key="`t-${sample}`">仅 B：{{ sample }}</div>
            <span v-if="!row.onlyInSourceSamples?.length && !row.onlyInTargetSamples?.length" class="dossier-dim">
              两侧内容集合完全一致
            </span>
          </template>
        </el-table-column>
        <el-table-column label="状态" width="150">
          <template #default="{ row }">
            <el-tag size="small" :type="row.status === 'confirmed' ? 'success' : row.status === 'rejected' ? 'danger' : 'info'">
              {{ statusLabel(row.status) }}
            </el-tag>
            <div v-if="row.protected" class="dossier-warn">受保护</div>
          </template>
        </el-table-column>
        <el-table-column label="裁决" width="150">
          <template #default="{ row }">
            <el-button size="small" link :disabled="row.protected" @click="adjudicate(row, 'mirror', 'confirmed')">
              是镜像
            </el-button>
            <el-button size="small" link :disabled="row.protected" @click="adjudicate(row, 'mirror', 'rejected')">
              不是
            </el-button>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">按当前阈值没有镜像候选。</span>
        </template>
      </el-table>
    </section>

    <section class="dossier-panel">
      <h2>快照关系（{{ snapshotRelations.length }}）</h2>
      <el-table :data="snapshotRelations" size="small" max-height="280">
        <el-table-column label="快照方（更早的全量副本）" min-width="260">
          <template #default="{ row }">
            <div>{{ pathOf(row, 'snapshotPath') }}</div>
            <div class="dossier-dim dossier-mono">{{ row.snapshotCollectionId }}</div>
          </template>
        </el-table-column>
        <el-table-column label="快照时间" width="170">
          <template #default="{ row }">{{ row.capturedAt || '未登记' }}</template>
        </el-table-column>
        <el-table-column label="覆盖" width="100">
          <template #default="{ row }">{{ percent(row.coverage) }}</template>
        </el-table-column>
        <el-table-column label="被覆盖方（之后新增）" min-width="260">
          <template #default="{ row }">
            <div>{{ pathOf(row, 'coveredPath') }}</div>
            <div class="dossier-dim dossier-mono">{{ row.coveredCollectionId }}</div>
          </template>
        </el-table-column>
        <el-table-column label="新增 / 同路径换内容" width="180">
          <template #default="{ row }">
            <div>新增 {{ row.addedInCovered }} 个</div>
            <div v-if="row.contentChangedAtSamePath" class="dossier-warn">
              同路径换内容 {{ row.contentChangedAtSamePath }} 个
            </div>
          </template>
        </el-table-column>
        <el-table-column label="新增样例" min-width="220" show-overflow-tooltip>
          <template #default="{ row }">
            <div v-for="sample in row.addedSamples" :key="sample">{{ sample }}</div>
            <span v-if="!row.addedSamples?.length" class="dossier-dim">快照之后没有新增</span>
          </template>
        </el-table-column>
        <el-table-column label="状态" width="150">
          <template #default="{ row }">
            <el-tag size="small" :type="row.status === 'confirmed' ? 'success' : row.status === 'rejected' ? 'danger' : 'info'">
              {{ statusLabel(row.status) }}
            </el-tag>
            <div v-if="row.protected" class="dossier-warn">受保护</div>
          </template>
        </el-table-column>
        <el-table-column label="裁决" width="150">
          <template #default="{ row }">
            <el-button size="small" link :disabled="row.protected" @click="adjudicate(row, 'snapshot', 'confirmed')">
              是快照
            </el-button>
            <el-button size="small" link :disabled="row.protected" @click="adjudicate(row, 'snapshot', 'rejected')">
              不是
            </el-button>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">没有找到快照关系（要求快照方内容是被覆盖方的子集）。</span>
        </template>
      </el-table>
    </section>

    <section class="dossier-panel">
      <h2>分发集合（{{ distributionSets.length }}）</h2>
      <p class="dossier-hint">
        一个目录与一次外发批次的交集。"发出去的和目录不完全一样"这件事，
        由 <code>仅目录有</code> / <code>仅批次有</code> 两列说出来。
      </p>
      <el-table :data="distributionSets" size="small" max-height="280">
        <el-table-column label="目录" min-width="260">
          <template #default="{ row }">
            <div>{{ pathOf(row, 'collectionPath') }}</div>
            <div class="dossier-dim dossier-mono">{{ row.collectionId }}</div>
          </template>
        </el-table-column>
        <el-table-column label="保护策略" width="120">
          <template #default="{ row }">
            <el-tag size="small" :type="row.protectionPolicy === 'protected' ? 'warning' : 'info'">
              {{ row.protectionPolicy }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="外发批次" min-width="220">
          <template #default="{ row }">
            <div>{{ row.recipient || '收件人未登记' }}（{{ row.recipientKind || '未登记' }}）</div>
            <div class="dossier-dim">{{ row.occurredAt || '时间未登记' }}</div>
          </template>
        </el-table-column>
        <el-table-column label="交集 / 批次" width="130">
          <template #default="{ row }">
            {{ row.intersectionCount }} / {{ row.eventItemCount }}
          </template>
        </el-table-column>
        <el-table-column label="交集占比" width="110">
          <template #default="{ row }">{{ percent(row.intersectionRatio) }}</template>
        </el-table-column>
        <el-table-column label="仅目录有 / 仅批次有" width="170">
          <template #default="{ row }">
            <div>仅目录有 {{ row.onlyInCollectionCount }} 个</div>
            <div>仅批次有 {{ row.onlyInEventCount }} 个</div>
          </template>
        </el-table-column>
        <el-table-column label="样例" min-width="220" show-overflow-tooltip>
          <template #default="{ row }">
            <div v-for="sample in row.samples" :key="sample">{{ sample }}</div>
            <span v-if="!row.samples?.length" class="dossier-dim">无</span>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">
            还没有分发集合。导出完成并记下披露事件之后，这里才会出现目录与批次的交集。
          </span>
        </template>
      </el-table>
    </section>

    <section class="dossier-panel">
      <h2>节选谱系（{{ excerptLineage.length }}）</h2>
      <el-alert
        v-if="excerptNote"
        type="warning"
        :closable="false"
        show-icon
        title="这个视图为什么是空的"
        class="dossier-alert"
      >
        {{ excerptNote }}
      </el-alert>
      <el-table :data="excerptLineage" size="small" max-height="260">
        <el-table-column prop="derivationId" label="派生记录" min-width="220" show-overflow-tooltip />
        <el-table-column prop="kind" label="类型" width="120" />
        <el-table-column label="源 / 派生" min-width="260" show-overflow-tooltip>
          <template #default="{ row }">
            {{ row.sourceRepresentationId || '未登记' }} → {{ row.derivedRepresentationId || '未登记' }}
          </template>
        </el-table-column>
        <el-table-column label="页码映射" min-width="220">
          <template #default="{ row }">
            <span v-if="row.pageMap">{{ JSON.stringify(row.pageMap) }}</span>
            <span v-else-if="row.pageMapConfirmed === false" class="dossier-warn">页码未确认</span>
            <span v-else class="dossier-dim">无页码映射</span>
          </template>
        </el-table-column>
        <el-table-column label="状态" width="120">
          <template #default="{ row }">{{ statusLabel(row.status) }}</template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">没有节选派生记录。</span>
        </template>
      </el-table>
    </section>
  </div>
</template>

<style scoped>
.dossier-collections {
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

.dossier-warn {
  color: var(--el-color-warning);
  font-size: 12px;
}

.dossier-arrow {
  text-align: center;
  opacity: 0.5;
}

.dossier-alert {
  margin-bottom: 4px;
}

.dossier-rules {
  margin: 0;
  padding-left: 18px;
}

.dossier-panel h2 {
  margin: 0 0 8px;
  font-size: 15px;
}

.dossier-spec-bar {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
  align-items: center;
  margin-bottom: 8px;
}

.dossier-threshold {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
}

.dossier-hint {
  display: block;
  margin: 4px 0 0;
  font-size: 12px;
  opacity: 0.75;
}

.dossier-stats {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
</style>
