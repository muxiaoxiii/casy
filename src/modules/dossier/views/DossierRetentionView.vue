<!--
  M2.5 保留、pin、hold 与销毁流程。

  设计依据：实施计划 §7 M2.5；外部参照 iManage Disposition Manager
  （保留 = 事件 + 期间，hold 生成任务但不执行）与 NetDocuments
  （策略只标记候选，批量删除要管理员二次确认）。

  这个界面要守住五件事：
  1. **策略只标记候选，不删东西**。预览 = 候选 + 阻挡两份清单，
     阻挡那份必须和候选一样长——只给"能删的那份"，看起来就像其他的都不存在。
  2. **没有起点就拒绝执行**。`event_field` 为空 = 不知道从哪天算起。
  3. **pin 是两个独立开关**：DB 触发器兜底 + 清理路径显式排除。
     界面说明这两层，因为"pin 有多可靠"取决于这个答案。
  4. **两级授权**：提出 ≠ 审批；approver != proposer。缺一个直接拒。
  5. **逻辑执行 ≠ 物理删除**。执行报告明说"这一批没有 unlink 任何文件"。
     物理回收是另一条更高权限的路径（append_only / protected 根直接拒）。
-->
<script setup>
import { ref, computed, onMounted } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'
import { confirmAction, promptAction } from '../../../shared/composables/useConfirmAction'

const dossier = casyContext.dossier

const ACTIONS = ['archive', 'delete_candidate', 'purge', 'review_only']
const ACTION_LABELS = {
  archive: '归档',
  delete_candidate: '标记为删除候选',
  purge: '物理回收',
  review_only: '只标记待人工复核',
}
const PIN_TARGET_TYPES = ['revision', 'blob', 'file', 'document', 'collection', 'export']

const dimensions = ref(null)
const actor = ref('')
/**
 * 这个界面会话里"谁提出了当前批次"。**这只是界面侧的提前拦截**——
 * 真正的权威在 Rust：`approve_dossier_destruction_operation` 会读
 * `dossier_operations.actor` 与审批人比对，同一人直接拒。
 * 这里挡一道，是为了不必每次都让后端报错才知道规则。
 */
const proposer = ref('')
const policies = ref([])
const pins = ref([])
const holds = ref([])
const plan = ref(null)
const runReport = ref(null)
const loadError = ref('')
const busy = ref(false)

/** 新策略表单。curveJson 空 = 用内置的错峰保留曲线。 */
const form = ref({
  policyId: '',
  name: '',
  action: 'delete_candidate',
  eventField: '',
  curveJson: '',
  enabled: true,
})

const activeHolds = computed(() => holds.value.filter((hold) => !hold.releasedAt))
const activePins = computed(() => pins.value.filter((pin) => !pin.releasedAt))
const planBlocked = computed(() => plan.value?.blocked ?? [])
const planCandidates = computed(() => plan.value?.candidates ?? [])

function reportError(res, fallback) {
  const message = (res && res.error) || fallback
  ElMessage.error(message)
  return message
}

async function loadAll() {
  const [policyResult, pinResult, holdResult] = await Promise.all([
    dossier.retentionPolicies(),
    dossier.retentionPins(null, false),
    dossier.retentionHolds(false),
  ])
  const failed = [policyResult, pinResult, holdResult].find((res) => !res.ok)
  if (failed) {
    policies.value = []
    pins.value = []
    holds.value = []
    loadError.value = reportError(failed, '读取保留数据失败')
    return
  }
  loadError.value = ''
  policies.value = policyResult.data || []
  pins.value = pinResult.data || []
  holds.value = holdResult.data || []
}

async function savePolicy() {
  if (!actor.value.trim()) {
    ElMessage.warning('请先填你的名字——保留策略要能回答「是谁定的」')
    return
  }
  if (!form.value.name.trim()) {
    ElMessage.warning('策略要有名字')
    return
  }
  if (!form.value.eventField.trim()) {
    // 这不是可选的：iManage 的保留期永远是「事件 + 期间」。
    // 原来是 `.catch(() => false)`：确认框没能打开时被当成"用户选择回去填"，
    // 静默不保存——按钮看着像坏了。cancelAction 会区分那两种情况。
    const confirmed = await confirmAction(
      '还没填「保留期起点字段」。不知道从哪天算起，这条策略以后跑不了，会被拒。确定要保存吗？',
      '没有起点',
      { type: 'warning', confirmButtonText: '仍然保存', cancelButtonText: '回去填',
        failureHint: '确认框未能打开，请重试' },
    )
    if (!confirmed) return
  }
  busy.value = true
  try {
    const res = await dossier.saveRetentionPolicy(
      form.value.policyId.trim() || null,
      {
        name: form.value.name.trim(),
        scopeQueryJson: null,
        curveJson: form.value.curveJson.trim() || null,
        action: form.value.action,
        eventField: form.value.eventField.trim() || null,
        enabled: form.value.enabled,
      },
      actor.value.trim(),
    )
    if (!res.ok) {
      reportError(res, '保存策略失败')
      return
    }
    ElMessage.success('策略已保存。')
    resetForm()
    await loadAll()
  } finally {
    busy.value = false
  }
}

function editPolicy(policy) {
  form.value = {
    policyId: policy.id,
    name: policy.name,
    action: policy.action,
    eventField: policy.eventField || '',
    curveJson: policy.curve?.tiers?.length ? JSON.stringify(policy.curve) : '',
    enabled: policy.enabled,
  }
}

function resetForm() {
  form.value = {
    policyId: '',
    name: '',
    action: 'delete_candidate',
    eventField: '',
    curveJson: '',
    enabled: true,
  }
}

/** 从策略行直接预览：省掉一次 id 输入，也不会让用户输错 id。 */
async function previewWith(policy) {
  const res = await dossier.previewDestruction(policy.id)
  if (!res.ok) {
    reportError(res, '预览失败')
    return
  }
  plan.value = res.data
  proposer.value = ''
  runReport.value = null
  if (!plan.value.candidateCount) {
    ElMessage.info('这条策略现在没有任何可处理项。')
  }
}

/** pin。理由必填——「为什么不许删」必须是能写给外人看的一句话。 */
async function pin() {
  if (!actor.value.trim()) {
    ElMessage.warning('请先填你的名字')
    return
  }
  // 三段 prompt 原来各自 try/catch{ return }：把"用户取消"和
  // "输入框根本没打开"混成一码，后者让 pin 按钮看起来完全没反应。
  const targetType = await promptAction(
    'pin 什么？',
    'pin',
    {
      inputPlaceholder: PIN_TARGET_TYPES.join(' / '),
      confirmButtonText: '下一步',
      cancelButtonText: '取消',
      failureHint: '对象类型输入框未能打开，请重试',
    },
  )
  if (targetType === null) return
  if (!PIN_TARGET_TYPES.includes(targetType)) {
    ElMessage.warning(`对象类型只能是：${PIN_TARGET_TYPES.join(' / ')}`)
    return
  }
  const targetId = await promptAction('对象 id', 'pin', {
    inputPlaceholder: 'revision id / file id / ...',
    confirmButtonText: '下一步',
    cancelButtonText: '取消',
    failureHint: '对象 id 输入框未能打开，请重试',
  })
  if (targetId === null) return
  const reason = await promptAction(
    '为什么不许动它？这句话要能写给外人看。',
    'pin 理由',
    { inputPlaceholder: '例如：本案唯一原件，诉讼中不得销毁', confirmButtonText: 'pin', cancelButtonText: '取消',
      failureHint: 'pin 理由输入框未能打开，请重试' },
  )
  if (reason === null) return
  const res = await dossier.pinObject(targetType, targetId, reason, actor.value.trim())
  if (!res.ok) {
    reportError(res, 'pin 失败')
    return
  }
  ElMessage.success('已 pin。两层开关都生效了。')
  await loadAll()
}

async function unpin(pin) {
  // 同上：输入框没能打开时"释放 pin"按钮看着是死的
  const reason = await promptAction('为什么不 pin 了？', '释放 pin', {
    inputPlaceholder: '例如：诉讼已终结，保留期改为按法定期限',
    confirmButtonText: '释放',
    cancelButtonText: '取消',
    failureHint: '释放理由输入框未能打开，请重试',
  })
  if (reason === null) return
  const res = await dossier.releasePin(pin.id, reason, actor.value.trim())
  if (!res.ok) {
    reportError(res, '释放 pin 失败')
    return
  }
  ElMessage.success('已释放。')
  await loadAll()
}

async function createHold() {
  if (!actor.value.trim()) {
    ElMessage.warning('请先填你的名字')
    return
  }
  // 同上：两段 prompt 原来各自 try/catch{ return }
  const name = await promptAction('hold 叫什么名字？', '新建 hold', {
    inputPlaceholder: '例如：2026 诉讼保全',
    confirmButtonText: '下一步',
    cancelButtonText: '取消',
    failureHint: 'hold 名称输入框未能打开，请重试',
  })
  if (name === null) return
  const reason = await promptAction('为什么挂 hold？', 'hold 理由', {
    inputPlaceholder: '例如：法院已下保全裁定，暂缓一切销毁',
    confirmButtonText: '创建',
    cancelButtonText: '取消',
    failureHint: 'hold 理由输入框未能打开，请重试',
  })
  if (reason === null) return
  // scopeQueryJson 留空 = 全局 hold。这是最保守的方向：范围读不出来时挡住一切，
  // 而不是放行一切。
  const res = await dossier.createRetentionHold(name, null, reason, actor.value.trim())
  if (!res.ok) {
    reportError(res, '创建 hold 失败')
    return
  }
  ElMessage.success('hold 已生效。到期任务照常生成、可审批，但不执行。')
  await loadAll()
}

async function releaseHold(hold) {
  const res = await dossier.releaseRetentionHold(hold.id, actor.value.trim())
  if (!res.ok) {
    reportError(res, '释放 hold 失败')
    return
  }
  ElMessage.success('已释放。之前被挡住的到期任务现在可以继续跑。')
  await loadAll()
}

async function preview() {
  if (!policies.value.length) {
    ElMessage.warning('先建一条策略')
    return
  }
  // 同上：预览只出清单不删东西，输入框没能打开要点出来
  const policyId = await promptAction('跑哪条策略？**只出清单，不删任何东西。**', '预览', {
    inputPlaceholder: '策略 id',
    confirmButtonText: '生成清单',
    cancelButtonText: '取消',
    failureHint: '策略 id 输入框未能打开，请重试',
  })
  if (policyId === null) return
  const res = await dossier.previewDestruction(policyId)
  if (!res.ok) {
    reportError(res, '预览失败')
    return
  }
  plan.value = res.data
  proposer.value = ''
  runReport.value = null
  if (!plan.value.candidateCount) {
    ElMessage.info('这条策略现在没有任何可处理项。')
  }
}

async function generateOperation() {
  if (!plan.value) {
    ElMessage.warning('先生成预览清单')
    return
  }
  if (!actor.value.trim()) {
    ElMessage.warning('请先填你的名字——「谁提出的」必须留痕')
    return
  }
  const res = await dossier.generateDestructionOperation(plan.value.policyId, actor.value.trim())
  if (!res.ok) {
    reportError(res, '生成操作批次失败')
    return
  }
  plan.value = res.data
  proposer.value = actor.value.trim()
  ElMessage.success('批次已创建，等人审批。')
}

async function approve() {
  if (!plan.value) {
    ElMessage.warning('先生成预览清单')
    return
  }
  if (!actor.value.trim()) {
    ElMessage.warning('请先填审批人名字')
    return
  }
  if (proposer.value && proposer.value === actor.value.trim()) {
    ElMessage.error('审批人不能是提出人。这是两级授权，缺一层就不成立。')
    return
  }
  const res = await dossier.approveDestructionOperation(plan.value.operationId, actor.value.trim())
  if (!res.ok) {
    reportError(res, '审批失败')
    return
  }
  plan.value = res.data
  ElMessage.success('已审批。')
}

async function run() {
  if (!plan.value) {
    ElMessage.warning('先生成预览清单')
    return
  }
  if (!actor.value.trim()) {
    ElMessage.warning('请先填执行者名字')
    return
  }
  // 原来是 `.catch(() => false)`：确认框没能打开被当成"用户取消"，
  // 而这一步是要进审计的销毁执行，静默失败说不过去。
  const confirmed = await confirmAction(
    '执行这个批次？这一步是**逻辑执行**：标记状态、留审计，不会 unlink 任何文件，也不会删任何版本行。物理回收是另一条更高权限的路径。',
    '确认执行',
    { type: 'warning', confirmButtonText: '执行', cancelButtonText: '取消',
      failureHint: '执行确认未能打开，请重试' },
  )
  if (!confirmed) return
  const res = await dossier.runDestructionOperation(plan.value.operationId, actor.value.trim())
  if (!res.ok) {
    reportError(res, '执行失败')
    return
  }
  runReport.value = res.data
  await loadAll()
}

async function purge() {
  if (!actor.value.trim()) {
    ElMessage.warning('请先填你的名字')
    return
  }
  // 三段 prompt 原来各自 try/catch{ return }。物理回收是全应用权限最高的
  // 一条路径，输入框没能打开时静默返回等于按钮坏了还没人知道。
  const blob = await promptAction(
    '物理回收哪个已归档内容？这是更高权限的独立路径：要审批过的批次、执行者不能是提出人、没有生效 pin、根没挂 append_only。',
    '物理回收',
    { inputPlaceholder: 'blob sha256', confirmButtonText: '下一步', cancelButtonText: '取消',
      failureHint: 'blob 输入框未能打开，请重试' },
  )
  if (blob === null) return
  const rootId = await promptAction('在哪个根下？', '物理回收', {
    inputPlaceholder: 'root id',
    confirmButtonText: '下一步',
    cancelButtonText: '取消',
    failureHint: 'root id 输入框未能打开，请重试',
  })
  if (rootId === null) return
  const operationId = await promptAction('关联哪一条已审批批次？', '物理回收', {
    inputPlaceholder: 'operation id',
    confirmButtonText: '检查',
    cancelButtonText: '取消',
    failureHint: '批次 id 输入框未能打开，请重试',
  })
  if (operationId === null) return
  const res = await dossier.purgeArchivedBlob(blob, rootId, actor.value.trim(), operationId)
  if (!res.ok) {
    reportError(res, '物理回收被拒绝')
    return
  }
  // 这个命令只跑边界并留痕，不执行 unlink——界面必须说清，否则看的人会以为文件没了。
  ElMessage.success(res.data || '边界检查通过，已留痕（未执行 unlink）。')
}

onMounted(async () => {
  // retentionDimensions 与 loadAll 互不依赖。原来一个 await 串下来：
  // dossier 在插件系统就绪前是 undefined 时第一行就抛，loadAll 永远不跑，
  // 整个"保留与销毁"页只剩标题。
  const res = await dossier.retentionDimensions().catch(() => ({ ok: false, error: '维度说明读取失败' }))
  dimensions.value = res.ok ? res.data : null
  await loadAll()
})
</script>

<template>
  <div class="dossier-retention">
    <header class="dossier-header">
      <div>
        <h1>保留与销毁</h1>
        <p class="dossier-subtitle">
          策略<strong>只标记候选</strong>。销毁走两级授权：提出 ≠ 审批，执行是<strong>逻辑</strong>的——
          不 unlink 任何文件。物理回收是另一条更高权限的路径。
        </p>
      </div>
      <el-button size="small" @click="loadAll">刷新</el-button>
    </header>

    <el-alert
      v-if="loadError"
      type="error"
      :closable="false"
      show-icon
      title="读取失败——下面三张表是空的，不是「查过了，没有」"
      class="dossier-alert"
    >
      {{ loadError }}
    </el-alert>

    <div class="dossier-spec-bar">
      <el-input v-model="actor" size="small" style="width: 180px" placeholder="你的名字（必填）" />
    </div>

    <!-- pin 的两个独立开关。这一段的措辞直接回答「pin 到底有多可靠」。 -->
    <el-alert type="warning" :closable="false" show-icon title="pin 是在两个层同时生效的" class="dossier-alert">
      <ol class="dossier-rules">
        <li>
          <strong>数据库层</strong>：v58 触发器 <code>trg_dossier_revisions_pinned_kept</code> /
          <code>trg_dossier_blobs_pinned_kept</code>。任何 DELETE 碰到有生效 pin 的
          版本或内容，直接报错——包括从别的工具连上来改也一样。
        </li>
        <li>
          <strong>清理路径</strong>：候选推导与执行时<strong>显式排除</strong>已 pin 的对象，
          所以它根本不会进候选清单（否则界面上会出现一条"能删"的 pin 对象，然后执行才失败）。
        </li>
      </ol>
      <p class="dossier-hint">
        两层都要。只有 DB 层：候选清单照样列出来，用户看到一个"可删"的 pin 对象；
        只有清理层：另一个写入方（脚本、别的界面、将来的新功能）绕过清理逻辑 DELETE，pin 就形同虚设。
      </p>
    </el-alert>

    <section class="dossier-panel">
      <h2>策略</h2>
      <el-table :data="policies" size="small" max-height="260">
        <el-table-column prop="name" label="名称" min-width="140" show-overflow-tooltip />
        <el-table-column label="动作" width="140">
          <template #default="{ row }">{{ ACTION_LABELS[row.action] || row.action }}</template>
        </el-table-column>
        <el-table-column label="保留期起点" min-width="160" show-overflow-tooltip>
          <template #default="{ row }">
            <span v-if="row.eventField">{{ row.eventField }}</span>
            <el-tag v-else size="small" type="danger">未定起点</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="曲线" min-width="180" show-overflow-tooltip>
          <template #default="{ row }">
            {{ row.curve?.tiers?.length || 0 }} 档
            <span v-if="row.curve?.maxAgeSeconds" class="dossier-dim">
              / 绝对上限 {{ Math.round(row.curve.maxAgeSeconds / 86400) }} 天
            </span>
          </template>
        </el-table-column>
        <el-table-column label="状态" width="90">
          <template #default="{ row }">
            <el-tag size="small" :type="row.enabled ? 'success' : 'info'">
              {{ row.enabled ? '启用' : '停用' }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="操作" width="120">
          <template #default="{ row }">
            <el-button size="small" link @click="editPolicy(row)">编辑</el-button>
            <el-button size="small" link @click="previewWith(row)">预览</el-button>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">还没有策略。</span>
        </template>
      </el-table>

      <div class="dossier-form">
        <h3>{{ form.policyId ? '改策略' : '新策略' }}</h3>
        <el-input v-model="form.name" size="small" placeholder="策略名" style="width: 200px" />
        <el-select v-model="form.action" size="small" style="width: 180px">
          <el-option v-for="a in ACTIONS" :key="a" :label="ACTION_LABELS[a] || a" :value="a" />
        </el-select>
        <el-input
          v-model="form.eventField"
          size="small"
          placeholder="保留期起点字段，如 finalized_at"
          style="width: 240px"
        />
        <el-switch v-model="form.enabled" active-text="启用" inactive-text="停用" />
        <el-input
          v-model="form.curveJson"
          size="small"
          type="textarea"
          :rows="2"
          placeholder="曲线 JSON，留空用内置错峰保留（30s/1h → 1h/1d → 1d/30d → weekly）"
        />
        <div class="dossier-form-actions">
          <el-button size="small" type="primary" :loading="busy" @click="savePolicy">保存</el-button>
          <el-button v-if="form.policyId" size="small" @click="resetForm">取消编辑</el-button>
        </div>
      </div>
    </section>

    <section class="dossier-panel">
      <h2>pin（{{ activePins.length }} 条生效中）</h2>
      <div class="dossier-spec-bar">
        <el-button size="small" type="primary" :disabled="!actor" @click="pin">pin 一个对象</el-button>
      </div>
      <el-table :data="pins" size="small" max-height="240">
        <el-table-column label="对象" min-width="220" show-overflow-tooltip>
          <template #default="{ row }">
            <el-tag size="small">{{ row.targetType }}</el-tag>
            <span class="dossier-mono"> {{ row.targetId }}</span>
          </template>
        </el-table-column>
        <el-table-column label="理由" min-width="200" show-overflow-tooltip>
          <template #default="{ row }">{{ row.reason }}</template>
        </el-table-column>
        <el-table-column label="操作人" width="110">
          <template #default="{ row }">{{ row.pinnedBy || '未登记' }}</template>
        </el-table-column>
        <el-table-column label="状态" width="150">
          <template #default="{ row }">
            <el-tag v-if="!row.releasedAt" size="small" type="success">生效中</el-tag>
            <span v-else class="dossier-dim">已释放 {{ row.releasedAt }}</span>
          </template>
        </el-table-column>
        <el-table-column label="操作" width="90">
          <template #default="{ row }">
            <el-button v-if="!row.releasedAt" size="small" link type="danger" @click="unpin(row)">
              释放
            </el-button>
            <span v-else class="dossier-dim">—</span>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">没有 pin。</span>
        </template>
      </el-table>
    </section>

    <section class="dossier-panel">
      <h2>hold（{{ activeHolds.length }} 条生效中）</h2>
      <div class="dossier-spec-bar">
        <el-button size="small" type="primary" :disabled="!actor" @click="createHold">挂一条 hold</el-button>
      </div>
      <el-alert type="info" :closable="false" show-icon class="dossier-alert">
        hold 生效期间，到期任务<strong>照常生成、照常可审批，但不执行</strong>（iManage 的模式）。
        范围读不出来时按全局 hold 处理——挡住一切比放行一切安全。
      </el-alert>
      <el-table :data="holds" size="small" max-height="200">
        <el-table-column prop="name" label="名称" min-width="140" show-overflow-tooltip />
        <el-table-column label="理由" min-width="200" show-overflow-tooltip>
          <template #default="{ row }">{{ row.reason }}</template>
        </el-table-column>
        <el-table-column label="范围" width="120">
          <template #default="{ row }">
            <el-tag size="small" :type="row.scopeQueryJson ? 'info' : 'warning'">
              {{ row.scopeQueryJson ? '有范围' : '全局' }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="状态" width="150">
          <template #default="{ row }">
            <el-tag v-if="!row.releasedAt" size="small" type="success">生效中</el-tag>
            <span v-else class="dossier-dim">已释放 {{ row.releasedAt }}</span>
          </template>
        </el-table-column>
        <el-table-column label="操作" width="90">
          <template #default="{ row }">
            <el-button v-if="!row.releasedAt" size="small" link type="danger" @click="releaseHold(row)">
              释放
            </el-button>
            <span v-else class="dossier-dim">—</span>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">没有 hold。</span>
        </template>
      </el-table>
    </section>

    <section class="dossier-panel">
      <h2>销毁清单</h2>
      <div class="dossier-spec-bar">
        <el-button size="small" :loading="busy" @click="preview">跑策略出清单</el-button>
        <el-button v-if="plan" size="small" :disabled="!actor" @click="generateOperation">
          落成操作批次（提出）
        </el-button>
        <el-button v-if="plan" size="small" :disabled="!actor" @click="approve">审批</el-button>
        <el-button v-if="plan" size="small" :disabled="!actor" @click="run">逻辑执行</el-button>
      </div>

      <div v-if="plan" class="dossier-stats">
        <el-tag size="small" type="info">曲线判衰 {{ plan.decayedCount }}</el-tag>
        <el-tag size="small" :type="planCandidates.length ? 'warning' : 'success'">
          候选 {{ plan.candidateCount }}
        </el-tag>
        <el-tag v-if="planBlocked.length" size="small" type="danger">被挡 {{ planBlocked.length }}</el-tag>
        <el-tag size="small">批次 {{ plan.state }}</el-tag>
        <el-tag v-if="plan.approvedBy" size="small" type="success">审批人 {{ plan.approvedBy }}</el-tag>
      </div>

      <p v-if="plan && !planBlocked.length" class="dossier-hint">
        这条策略没有被任何东西挡住的项。那通常意味着 pin / hold 一条都没挂——
        不是"清理很干净"，而是"现在没有任何保护"。
      </p>

      <h3>候选（{{ planCandidates.length }}）</h3>
      <el-table :data="planCandidates" size="small" max-height="260">
        <el-table-column label="版本" width="180">
          <template #default="{ row }">
            <strong>{{ row.versionLabel }}</strong>
            <div class="dossier-dim dossier-mono">{{ row.revisionId }}</div>
          </template>
        </el-table-column>
        <el-table-column label="判定" min-width="200" show-overflow-tooltip>
          <template #default="{ row }">{{ row.decision.reason }}</template>
        </el-table-column>
        <el-table-column label="保护" width="100">
          <template #default="{ row }">{{ row.protection || '未登记' }}</template>
        </el-table-column>
        <el-table-column label="结论" min-width="160" show-overflow-tooltip>
          <template #default="{ row }">
            <el-tag size="small" :type="row.verdict.includes('不能') ? 'danger' : 'warning'">
              {{ row.verdict }}
            </el-tag>
          </template>
        </el-table-column>
      </el-table>

      <template v-if="planBlocked.length">
        <h3>被挡下的（{{ planBlocked.length }}）</h3>
        <p class="dossier-hint">
          这份清单和候选一样长。只给"能删的那份"，看起来就像其他的都不存在。
        </p>
        <el-table :data="planBlocked" size="small" max-height="260">
          <el-table-column label="版本" width="180">
            <template #default="{ row }">
              <strong>{{ row.versionLabel }}</strong>
              <div class="dossier-dim dossier-mono">{{ row.revisionId }}</div>
            </template>
          </el-table-column>
          <el-table-column label="挡着它的东西" min-width="220" show-overflow-tooltip>
            <template #default="{ row }">
              <div v-if="row.blockedByPin"><el-tag size="small" type="danger">pin</el-tag></div>
              <div v-if="row.blockedByHold"><el-tag size="small" type="danger">hold</el-tag></div>
              <div v-if="row.blockedByProtection">
                <el-tag size="small" type="danger">{{ row.blockedByProtection }}</el-tag>
              </div>
              <span class="dossier-dim">{{ row.decision.reason }}</span>
            </template>
          </el-table-column>
          <el-table-column label="结论" min-width="160" show-overflow-tooltip>
            <template #default="{ row }">{{ row.verdict }}</template>
          </el-table-column>
        </el-table>
      </template>

      <el-alert
        v-if="runReport"
        type="warning"
        :closable="false"
        show-icon
        title="这一批没有删除任何文件"
        class="dossier-alert"
      >
        处理 {{ runReport.processed }} 条，跳过 {{ runReport.skipped }} 条。
        {{ runReport.note }}
        <div v-if="runReport.skipReasons?.length" class="dossier-hint">
          <div v-for="(reason, index) in runReport.skipReasons" :key="index">{{ reason }}</div>
        </div>
      </el-alert>

      <div class="dossier-spec-bar dossier-purge">
        <el-button size="small" type="danger" plain :disabled="!actor" @click="purge">
          物理回收（更高权限）
        </el-button>
        <span class="dossier-hint">
          要审批过的批次 + 执行者 ≠ 提出人 + 无生效 pin + 根没挂 append_only。
          这个按钮只跑边界并留痕，不执行 unlink。
        </span>
      </div>
    </section>
  </div>
</template>

<style scoped>
.dossier-retention {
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

.dossier-panel h3 {
  margin: 12px 0 6px;
  font-size: 13px;
}

.dossier-spec-bar {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
  margin-bottom: 8px;
}

.dossier-purge {
  margin-top: 12px;
  padding-top: 8px;
  border-top: 1px dashed var(--el-border-color);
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

.dossier-form {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin-top: 12px;
  padding: 10px;
  border: 1px solid var(--el-border-color);
  border-radius: 4px;
}

.dossier-form h3 {
  margin: 0;
  font-size: 13px;
}

.dossier-form-actions {
  display: flex;
  gap: 8px;
}
</style>
