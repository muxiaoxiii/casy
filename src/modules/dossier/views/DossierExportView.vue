<!--
  导出（M1.4 / M1.5 / M1.6）

  设计依据：docs/DOSSIER_PLUGIN_DESIGN_2026-11-13.md §3.2 / §6.5 / §8.1；实施计划 §6。

  本界面的边界（与 Rust 侧一致，逐条有测试）：
  - **目标位置硬检查**。导出目标与任何一条登记根相交就直接拒绝，不是警告。
    这里在选择目标时就把这个约束写在最显眼处，避免选了再报错。
  - **冲突即停**。目标已存在就停止该项并报错，绝不自动追加 `-1`。
  - **排除规则是保密义务，不是可选功能**。内部批注、分析稿、报价信息默认全排除；
    每一项都可以单独关，但关掉是显式决定，这里会让它看起来像显式决定。
  - **计划预览先于一切写入**。执行前必须能看见：将导出多少个文件、预计体积、
    将排除哪些、目标路径、以及信息保留检查的警告清单（§6.5）。
  - **导出即披露**。完成时后端按规格里声明的收件方种类建一条披露事件；
    没有声明就不建，并在回执里说明为什么——不猜收件方。
  - **ZIP 是产出，不是凭据**（§8.1 的 ZIP-as-evidence 是读，这里是写，
    两件事不同代码路径，不共用假设）。包内清单与 manifest 一致；
    大包流式写入，不全量载入内存。
  - 格式统一（统一转 PDF / Word→PDF）在 M1.4 **未实现**：仓库里唯一的文档转换入口
    只出 markdown，而新增 Rust 依赖必须先停下来问人。这里不提供假的选项。
-->
<script setup>
import { ref, computed, onMounted } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'
import { confirmAction } from '../../../shared/composables/useConfirmAction'

const dossier = casyContext.dossier

const dimensions = ref(null)
const dimensionsError = ref('')
const specs = ref([])
const activeSpecId = ref('')
const targetPath = ref('')
const planning = ref(false)
const running = ref(false)
const batches = ref([])
const activeExportId = ref('')
const plan = ref(null)
const coverage = ref(null)
const recovering = ref(false)
const lastRun = ref(null)

/** 排除规则默认全开（律所保密义务）。 */
const rules = ref({
  internalAnnotations: true,
  analysisDrafts: true,
  quoteInfo: true,
  extraNameContains: [],
  excludedFileIds: [],
})

/** 形态取舍默认全放行。 */
const form = ref({
  includeExtensions: [],
  excludeExtensions: [],
  minBytes: null,
  maxBytes: null,
  categories: [],
})

const attachments = ref({
  coverPage: true,
  tableOfContents: true,
  fileManifest: true,
  checksumManifest: true,
  // M2.6：附带变更摘要。默认**关**——它给每项各生成一份行级对比，
  // 没勾的人不该在导出物里发现一份说不清来源的文档。
  changeSummary: false,
  maxFilesPerPart: 0,
  maxBytesPerPart: 0,
})

const outputFormat = ref('directory')
const zipOptions = ref({ compressionLevel: null, includeManifest: true })

/**
 * 披露意图。`recipientKind` 是**必填**：它决定完成时建哪一类披露事件。
 * 留空的后端会拒，这里先说清楚为什么必填，而不是等报错。
 */
const disclosure = ref({ recipient: '', recipientKind: '', channel: '', note: '' })

const specName = ref('')
const projection = ref('by_case')
const language = ref('zh')
const namingPolicyId = ref('')
const policies = ref([])

const activeSpec = computed(
  () => specs.value.find((spec) => spec.id === activeSpecId.value) || null,
)
const activeBatch = computed(
  () => batches.value.find((batch) => batch.id === activeExportId.value) || null,
)
const selectedItems = computed(() => (plan.value?.items || []).filter((item) => !item.excludedBecause))
const excludedItems = computed(() => (plan.value?.items || []).filter((item) => item.excludedBecause))
const unsupportedUnifications = computed(() => dimensions.value?.unsupportedFormatUnifications || [])

/** 信息保留检查的警告清单（§6.5）：原名里的案号/专利号/证据编号/版本标签没进新名的，全在这里。 */
const lostFragmentItems = computed(() =>
  selectedItems.value.filter((item) => item.lostFragments?.length > 0),
)
const lostFragmentCount = computed(() =>
  lostFragmentItems.value.reduce((sum, item) => sum + item.lostFragments.length, 0),
)

/** 预计体积：只统计入选项里登记过体积的。没登记体积的不猜，按 0 计并在界面上说明。 */
const estimatedBytes = computed(() =>
  selectedItems.value.reduce((sum, item) => sum + (item.fileSize || 0), 0),
)
const unknownSizeCount = computed(
  () => selectedItems.value.filter((item) => item.fileSize === null || item.fileSize === undefined).length,
)

/** 按"每包文件数上限"估一个分包数。实际分包数由后端定，这里只是让人先有个数。 */
const estimatedPartCount = computed(() => {
  if (!attachments.value.maxFilesPerPart || !attachments.value.maxBytesPerPart) {
    return attachments.value.maxFilesPerPart
      ? Math.ceil(selectedItems.value.length / attachments.value.maxFilesPerPart)
      : 1
  }
  return Math.max(
    Math.ceil(selectedItems.value.length / attachments.value.maxFilesPerPart),
    Math.ceil(estimatedBytes.value / attachments.value.maxBytesPerPart),
  )
})

const plannedZipPaths = computed(() => {
  if (!plan.value || outputFormat.value === 'directory') return []
  const base = plan.value.zipBaseName || '导出'
  const parts = Math.max(1, estimatedPartCount.value)
  const names = []
  for (let index = 1; index <= parts; index += 1) {
    names.push(parts > 1 ? `${base}.part${String(index).padStart(2, '0')}.zip` : `${base}.zip`)
  }
  return names
})

function formatBytes(bytes) {
  if (!bytes) return '0 B'
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)} MiB`
  return `${(bytes / 1024 / 1024 / 1024).toFixed(2)} GiB`
}

function reportError(res, fallback) {
  const message = (res && res.error) || fallback
  ElMessage.error(message)
  return message
}

function splitList(text) {
  return String(text || '')
    .split(/[\s,，]+/)
    .map((value) => value.trim())
    .filter(Boolean)
}

/**
 * 三个 loader 的请求序号。理由同其它 dossier 视图：`const dossier =
 * casyContext.dossier` 在 `initializePluginSystem()` 完成前挂载的实例里
 * 存下的是 undefined（Proxy 对缺失服务不抛），之后每次调用都抛 TypeError。
 * 这里 `load()` 是 `await reloadSpecs(); await reloadBatches()` 串起来的，
 * 前半抛了后半永远不跑——规格列表空了，批次列表也空了，
 * 用户看到的是一个"没有导出规格"的空页面，没有任何原因。
 *
 * 只补错误处理与请求序号。导出规格、manifest、批次回滚的语义
 * （不变量 20「导出是披露事件，manifest 不可清」）全部保持原样。
 */
let specsSeq = 0
let batchesSeq = 0

async function load() {
  // 四路互不依赖，任一抛不影响其它三路出数据
  const [dims, policyResult] = await Promise.all([
    dossier.exportDimensions().catch(() => ({ ok: false, error: '维度说明读取失败' })),
    dossier.namingPolicies().catch(() => ({ ok: false, error: '命名策略读取失败' })),
  ])
  dimensions.value = dims.ok ? dims.data : null
  // 修前 dims 失败时 dimensions 静默变 null，而它的唯一消费者
  // `unsupportedUnifications`（:96）跟着变空数组 —— 下面那条
  // "格式统一在 M1.4 未实现"的告警里 <strong> 一个都不渲染，
  // 整句退化成"仓库里唯一的文档转换入口…所以 在规格校验期就被拒"。
  // 读者无法区分"后端没说不支持哪些格式"和"这条说明没读到"。
  dimensionsError.value = dims.ok ? '' : (dims.error || '维度说明读取失败')
  policies.value = policyResult.ok ? policyResult.data || [] : []
  await reloadSpecs()
  await reloadBatches()
}

async function reloadSpecs() {
  const request = ++specsSeq
  try {
    const res = await dossier.exportSpecs()
    if (request !== specsSeq) return
    specs.value = res.ok ? res.data || [] : []
    if (!activeSpecId.value && specs.value.length > 0) {
      await selectSpec(specs.value[0].id)
    }
  } catch (e) {
    if (request !== specsSeq) return
    specs.value = []
    reportError({ error: e instanceof Error ? e.message : '' }, '导出规格读取失败')
  }
}

async function reloadBatches() {
  const request = ++batchesSeq
  try {
    const res = await dossier.exports(activeSpecId.value || null)
    if (request !== batchesSeq) return
    batches.value = res.ok ? res.data || [] : []
  } catch (e) {
    if (request !== batchesSeq) return
    batches.value = []
    reportError({ error: e instanceof Error ? e.message : '' }, '导出批次读取失败')
  }
}

async function selectSpec(specId) {
  activeSpecId.value = specId
  const spec = specs.value.find((item) => item.id === specId)
  if (!spec) return
  specName.value = spec.name
  projection.value = spec.projection
  language.value = spec.language
  namingPolicyId.value = spec.namingPolicyId || ''
  targetPath.value = spec.targetPathTemplate
  rules.value = {
    internalAnnotations: spec.exclusionRulesJson?.internalAnnotations ?? true,
    analysisDrafts: spec.exclusionRulesJson?.analysisDrafts ?? true,
    quoteInfo: spec.exclusionRulesJson?.quoteInfo ?? true,
    extraNameContains: spec.exclusionRulesJson?.extraNameContains || [],
    excludedFileIds: spec.exclusionRulesJson?.excludedFileIds || [],
  }
  form.value = {
    includeExtensions: spec.formFilterJson?.includeExtensions || [],
    excludeExtensions: spec.formFilterJson?.excludeExtensions || [],
    minBytes: spec.formFilterJson?.minBytes ?? null,
    maxBytes: spec.formFilterJson?.maxBytes ?? null,
    categories: spec.formFilterJson?.categories || [],
  }
  attachments.value = {
    coverPage: spec.attachmentsJson?.coverPage ?? true,
    tableOfContents: spec.attachmentsJson?.tableOfContents ?? true,
    fileManifest: spec.attachmentsJson?.fileManifest ?? true,
    checksumManifest: spec.attachmentsJson?.checksumManifest ?? true,
    changeSummary: spec.attachmentsJson?.changeSummary ?? false,
    maxFilesPerPart: spec.attachmentsJson?.maxFilesPerPart ?? 0,
    maxBytesPerPart: spec.attachmentsJson?.maxBytesPerPart ?? 0,
  }
  outputFormat.value = spec.outputFormat || 'directory'
  zipOptions.value = {
    compressionLevel: spec.outputOptionsJson?.compressionLevel ?? null,
    includeManifest: spec.outputOptionsJson?.includeManifest ?? true,
  }
  disclosure.value = {
    recipient: spec.disclosureJson?.recipient || '',
    recipientKind: spec.disclosureJson?.recipientKind || '',
    channel: spec.disclosureJson?.channel || '',
    note: spec.disclosureJson?.note || '',
  }
  await reloadBatches()
}

function newSpec() {
  activeSpecId.value = ''
  specName.value = ''
  targetPath.value = ''
  projection.value = 'by_case'
  language.value = 'zh'
  namingPolicyId.value = ''
  outputFormat.value = 'directory'
  zipOptions.value = { compressionLevel: null, includeManifest: true }
  disclosure.value = { recipient: '', recipientKind: '', channel: '', note: '' }
  rules.value = {
    internalAnnotations: true,
    analysisDrafts: true,
    quoteInfo: true,
    extraNameContains: [],
    excludedFileIds: [],
  }
  attachments.value = {
    coverPage: true,
    tableOfContents: true,
    fileManifest: true,
    checksumManifest: true,
    changeSummary: false,
    maxFilesPerPart: 0,
    maxBytesPerPart: 0,
  }
}

async function saveSpec() {
  if (!specName.value.trim()) {
    ElMessage.warning('规格名称不能为空')
    return
  }
  if (!targetPath.value.trim()) {
    ElMessage.warning('目标位置不能为空')
    return
  }
  if (!disclosure.value.recipientKind) {
    ElMessage.warning('请先声明这次导出是发给谁的——披露事件按这个分类，不猜。')
    return
  }
  const level = zipOptions.value.compressionLevel
  if (level !== null && level !== '' && (!Number.isInteger(Number(level)) || Number(level) < 0 || Number(level) > 9)) {
    ElMessage.warning('压缩级别只能是 0–9 的整数；0 = 不压缩只存储。')
    return
  }
  const res = await dossier.saveExportSpec({
    specId: activeSpecId.value || null,
    input: {
      name: specName.value.trim(),
      scopeQuery: { projection: null, language: null, caseId: null, resolvedOnly: false, limit: null },
      projection: projection.value,
      language: language.value,
      namingPolicyId: namingPolicyId.value || null,
      formFilter: form.value,
      exclusionRules: rules.value,
      attachments: attachments.value,
      outputFormat: outputFormat.value,
      targetPathTemplate: targetPath.value.trim(),
      conflictPolicy: 'fail',
      disclosure: {
        recipient: disclosure.value.recipient.trim(),
        recipientKind: disclosure.value.recipientKind,
        channel: disclosure.value.channel.trim(),
        note: disclosure.value.note.trim(),
      },
      outputOptions: {
        compressionLevel: level === null || level === '' ? null : Number(level),
        includeManifest: zipOptions.value.includeManifest,
      },
    },
  })
  if (!res.ok) {
    reportError(res, '保存导出规格失败')
    return
  }
  ElMessage.success('规格已保存。未支持的输出格式/格式统一在校验期就被拒，不会等到写文件。')
  await reloadSpecs()
  await selectSpec(res.data.id)
}

async function deleteSpec() {
  if (!activeSpecId.value) return
  const ok = await confirmAction(
    '删除规格？已有导出批次的规格删不掉——manifest 是披露历史凭据。',
    '确认删除',
    { type: 'warning' },
    { failureHint: '确认框未能打开，本次未删除规格，请重试' },
  )
  if (!ok) return
  const res = await dossier.deleteExportSpec(activeSpecId.value)
  if (!res.ok) {
    reportError(res, '删除规格失败')
    return
  }
  newSpec()
  await reloadSpecs()
}

async function createPlan() {
  if (!activeSpecId.value) {
    ElMessage.warning('请先保存规格')
    return
  }
  planning.value = true
  try {
    const res = await dossier.planExport(activeSpecId.value, '界面操作')
    if (!res.ok) {
      reportError(res, '计划失败')
      return
    }
    plan.value = res.data
    lastRun.value = null
    ElMessage.success(
      `计划就绪：入选 ${selectedItems.value.length} 项，排除 ${res.data.excludedCount} 项。还没有写任何文件。`,
    )
  } finally {
    planning.value = false
  }
}

async function runPlan() {
  if (!plan.value) {
    ElMessage.warning('请先计划')
    return
  }
  // 信息保留警告必须让人明确点头，不能一个 alert 就过去。
  if (lostFragmentItems.value.length > 0) {
    const ok = await confirmAction(
      `有 ${lostFragmentItems.value.length} 个文件的原名片段（案号/专利号/证据编号/版本标签等）没有进入新名，共 ${lostFragmentCount.value} 处。仍要继续吗？`,
      '信息保留检查',
      { type: 'warning', confirmButtonText: '我确认继续', cancelButtonText: '回去改命名' },
      { failureHint: '确认框未能打开，本次未继续，请重试' },
    )
    if (!ok) return
  }
  running.value = true
  try {
    const res = await dossier.runExport(plan.value.exportId)
    if (!res.ok) {
      reportError(res, '导出失败')
      await reloadBatches()
      return
    }
    activeExportId.value = res.data.exportId
    lastRun.value = res.data
    await refreshCoverage()
    await reloadBatches()
    if (res.data.state === 'completed') {
      ElMessage.success(`导出完成，覆盖 ${(res.data.coverage.coverageRatio * 100).toFixed(2)}%。`)
    } else {
      ElMessage.error(
        `导出未全覆盖（覆盖 ${res.data.coverage.coveredCount}/${res.data.coverage.sourceBlobCount}）。批次已标记失败，可回滚。`,
      )
    }
  } finally {
    running.value = false
  }
}

async function refreshCoverage() {
  if (!activeExportId.value) return
  // 修前不清空 coverage 就 await。点 B 行时，A 批的覆盖证明 dl、
  // 缺失/多出 blob 两个 el-alert、以及「回滚本批写入」按钮会一起留在屏幕上
  // 直到 B 的响应回来（v-if="coverage" 在在飞期间为真）。
  // 用户在这个窗口里点「回滚」，滚的是另一批——按钮文案与行为不一致。
  coverage.value = null
  try {
    const res = await dossier.exportCoverage(activeExportId.value)
    if (res.ok) coverage.value = res.data
    else { reportError(res, '覆盖证明读取失败'); coverage.value = null }
  } catch (e) {
    reportError({ error: e instanceof Error ? e.message : String(e) }, '覆盖证明读取失败')
    coverage.value = null
  }
}

async function rollback() {
  if (!activeExportId.value) return
  const ok = await confirmAction(
    '回滚会删除本批自己写下的文件、本批建出来的空目录，以及本批写下的 ZIP。不碰别人的文件。确定？',
    '确认回滚',
    { type: 'warning' },
    { failureHint: '确认框未能打开，本次未回滚，请重试' },
  )
  if (!ok) return
  const res = await dossier.rollbackExport(activeExportId.value)
  if (!res.ok) {
    reportError(res, '回滚失败')
    return
  }
  ElMessage.success(`已删除 ${res.data} 个本批写入的文件。`)
  await reloadBatches()
}

async function recover() {
  recovering.value = true
  try {
    const res = await dossier.recoverExports()
    if (!res.ok) {
      reportError(res, '恢复失败')
      return
    }
    const items = res.data || []
    if (items.length === 0) {
      ElMessage.success('没有未完成的导出。')
    } else {
      ElMessage.success(`处置了 ${items.length} 个未完成批次。`)
    }
    await reloadBatches()
  } finally {
    recovering.value = false
  }
}

function stateTagType(state) {
  if (state === 'completed') return 'success'
  if (state === 'failed') return 'danger'
  return 'warning'
}

onMounted(load)
</script>

<template>
  <div class="dossier-export">
    <header class="dossier-header">
      <div>
        <h1>导出</h1>
        <p class="dossier-subtitle">
          导出物是<strong>拷贝</strong>，不是链接。目标位置<strong>不得落在任何登记根之内</strong>——
          这是硬检查，不是警告。目标已存在即停止该项，<strong>绝不自动追加 <code>-1</code></strong>。
          导出完成即记一条<strong>披露事件</strong>：什么时间把哪些文件的哪个版本发给了谁。
        </p>
      </div>
      <el-button size="small" :loading="recovering" @click="recover">恢复未完成导出</el-button>
    </header>

    <el-alert
      type="warning"
      :closable="false"
      show-icon
      title="格式统一在 M1.4 未实现"
      class="dossier-alert"
    >
      仓库里唯一的文档转换入口（<code>commands/conversion.rs</code>）只出 markdown，没有
      docx→PDF 能力；而新增 Rust 依赖必须先停下来问人。所以
      <strong v-for="mode in unsupportedUnifications" :key="mode">{{ mode }} </strong>
      在规格校验期就被拒——不静默按"原样"导出。
      <span v-if="dimensionsError" class="dossier-dim-error" role="status">
        （上面这份清单来自 <code>export_dimensions</code>，本次读取失败：{{ dimensionsError }}——
        空列表是没读到，不代表没有格式限制。）
      </span>
    </el-alert>

    <section class="dossier-panel">
      <h2>导出规格</h2>
      <div class="dossier-spec-bar">
        <el-select
          v-model="activeSpecId"
          size="small"
          style="width: 260px"
          placeholder="选择规格"
          clearable
          @change="selectSpec"
        >
          <el-option v-for="spec in specs" :key="spec.id" :value="spec.id" :label="spec.name" />
        </el-select>
        <el-button size="small" @click="newSpec">新建</el-button>
        <el-button
          size="small"
          type="danger"
          plain
          :disabled="!activeSpecId"
          @click="deleteSpec"
        >
          删除
        </el-button>
      </div>

      <div class="dossier-form">
        <label>
          规格名称
          <el-input v-model="specName" size="small" placeholder="例如：中文卷·一审" />
        </label>
        <label>
          目标位置
          <el-input
            v-model="targetPath"
            size="small"
            placeholder="例如：/Users/me/Exports/甲案-中文卷"
          />
          <span class="dossier-hint">
            支持 <code>{specName}</code> / <code>{language}</code> / <code>{date}</code> 占位符。
            与任何登记根相交都会被拒。
          </span>
        </label>
        <label>
          投影
          <el-select v-model="projection" size="small">
            <el-option label="个案（按案件）" value="by_case" />
            <el-option label="汇总（按阶段跨案）" value="by_stage" />
            <el-option label="证据编号" value="by_evidence" />
            <el-option label="提交批次" value="by_batch" />
          </el-select>
        </label>
        <label>
          语言
          <el-select v-model="language" size="small">
            <el-option label="中文" value="zh" />
            <el-option label="English" value="en" />
            <el-option label="其他" value="other" />
          </el-select>
        </label>
        <label>
          命名策略
          <el-select v-model="namingPolicyId" size="small" clearable placeholder="不指定 = 原名原样">
            <el-option
              v-for="policy in policies"
              :key="policy.id"
              :value="policy.id"
              :label="`${policy.name}（${policy.language}，术语表 v${policy.glossaryVersion}）`"
            />
          </el-select>
        </label>
        <label>
          输出格式
          <el-select v-model="outputFormat" size="small">
            <el-option label="目录" value="directory" />
            <el-option label="ZIP" value="zip" />
            <el-option label="目录 + ZIP" value="both" />
          </el-select>
          <span class="dossier-hint">
            ZIP 是<strong>产出</strong>，与 §8.1 的"ZIP 作为凭据"是两件事，
            不共用代码路径。大包流式写入，不全量载入内存。
          </span>
        </label>
      </div>
    </section>

    <section v-if="outputFormat !== 'directory'" class="dossier-panel">
      <h2>ZIP 选项</h2>
      <div class="dossier-form">
        <label>
          压缩级别（0–9）
          <el-input
            v-model="zipOptions.compressionLevel"
            size="small"
            placeholder="留空 = 库默认档"
          />
          <span class="dossier-hint">0 = 不压缩只存储；越大越慢越小。</span>
        </label>
      </div>
      <el-checkbox v-model="zipOptions.includeManifest">包内附带清单</el-checkbox>
      <p class="dossier-hint">
        关掉之后包里只剩文件本身——收件方拿到的东西<strong>没有自证材料</strong>。
        包内 <code>00-导出清单.json</code> 与库里的 manifest 逐字段一致。
      </p>
    </section>

    <section class="dossier-panel">
      <h2>排除规则</h2>
      <p class="dossier-hint">
        三项默认全开——这是律所保密义务，不是可选功能。每一项都可以单独关，
        但关掉是<strong>显式决定</strong>，界面上就该看起来像显式决定。
      </p>
      <div class="dossier-switches">
        <el-checkbox v-model="rules.internalAnnotations">排除内部批注</el-checkbox>
        <el-checkbox v-model="rules.analysisDrafts">排除分析稿 / 过程稿</el-checkbox>
        <el-checkbox v-model="rules.quoteInfo">排除报价与费用信息</el-checkbox>
      </div>
      <div class="dossier-form">
        <label>
          附加排除（文件名子串）
          <el-input
            :model-value="rules.extraNameContains.join(', ')"
            size="small"
            placeholder="逗号分隔；不预设任何值"
            @update:model-value="(value) => (rules.extraNameContains = splitList(value))"
          />
        </label>
        <label>
          显式排除的 file id
          <el-input
            :model-value="rules.excludedFileIds.join(', ')"
            size="small"
            placeholder="逗号分隔"
            @update:model-value="(value) => (rules.excludedFileIds = splitList(value))"
          />
        </label>
      </div>
    </section>

    <section class="dossier-panel">
      <h2>形态取舍与附加生成物</h2>
      <div class="dossier-form">
        <label>
          扩展名白名单
          <el-input
            :model-value="form.includeExtensions.join(', ')"
            size="small"
            placeholder="空 = 不限"
            @update:model-value="(value) => (form.includeExtensions = splitList(value))"
          />
        </label>
        <label>
          扩展名黑名单
          <el-input
            :model-value="form.excludeExtensions.join(', ')"
            size="small"
            placeholder="空 = 不限"
            @update:model-value="(value) => (form.excludeExtensions = splitList(value))"
          />
        </label>
        <label>
          分类白名单
          <el-input
            :model-value="form.categories.join(', ')"
            size="small"
            placeholder="case_files.category；空 = 不限"
            @update:model-value="(value) => (form.categories = splitList(value))"
          />
        </label>
        <label>
          每包文件数上限
          <el-input-number
            v-model="attachments.maxFilesPerPart"
            size="small"
            :min="0"
            controls-position="right"
            style="width: 100%"
          />
          <span class="dossier-hint">0 = 不分包。实际分包数由后端定。</span>
        </label>
        <label>
          每包字节上限
          <el-input-number
            v-model="attachments.maxBytesPerPart"
            size="small"
            :min="0"
            :step="1048576"
            controls-position="right"
            style="width: 100%"
          />
          <span class="dossier-hint">0 = 不分包。</span>
        </label>
      </div>
      <div class="dossier-attachment-switches">
        <el-checkbox v-model="attachments.coverPage">封面页</el-checkbox>
        <el-checkbox v-model="attachments.tableOfContents">目录页</el-checkbox>
        <el-checkbox v-model="attachments.fileManifest">文件清单</el-checkbox>
        <el-checkbox v-model="attachments.checksumManifest">SHA-256 校验清单</el-checkbox>
        <el-checkbox v-model="attachments.changeSummary">附带变更摘要</el-checkbox>
      </div>
      <p class="dossier-hint">
        变更摘要给每一项各做一份对比，基准是**同一文件实例的前一版**；没有更早版本、
        或抽不出文本层的项会在文档里逐条说明——"没对比"和"对比过了，没有差异"不是一回事。
      </p>
      <p class="dossier-hint">
        目录页的页码列明确写"未生成"——M1.4 不做 PDF 排版，填 1,2,3 会是编造。
      </p>
      <div class="dossier-spec-bar">
        <el-button type="primary" size="small" @click="saveSpec">保存规格</el-button>
        <el-button size="small" :loading="planning" @click="createPlan">
          计划（只写库，不碰文件）
        </el-button>
        <el-button
          type="success"
          size="small"
          :loading="running"
          :disabled="!plan"
          @click="runPlan"
        >
          执行导出
        </el-button>
      </div>
    </section>

    <section class="dossier-panel">
      <h2>披露意图</h2>
      <p class="dossier-hint">
        导出完成时后端按这里声明的收件方种类建披露事件。留空<strong>不建事件</strong>，
        并在回执里说明原因——不会替你猜收件方。
      </p>
      <div class="dossier-form">
        <label>
          收件方
          <el-input v-model="disclosure.recipient" size="small" placeholder="例如：请求方甲 / 北京知识产权法院" />
        </label>
        <label>
          收件方种类（必填）
          <el-select v-model="disclosure.recipientKind" size="small" placeholder="请选择">
            <el-option label="委托人" value="client" />
            <el-option label="法院" value="court" />
            <el-option label="对方当事人" value="opposing" />
            <el-option label="内部" value="internal" />
            <el-option label="代理机构" value="agent" />
            <el-option label="其他" value="other" />
          </el-select>
        </label>
        <label>
          渠道
          <el-input v-model="disclosure.channel" size="small" placeholder="例如：mail / 系统送达 / 现场递交" />
        </label>
        <label>
          备注
          <el-input v-model="disclosure.note" size="small" placeholder="一句话说明这次导出" />
        </label>
      </div>
    </section>

    <section v-if="plan" class="dossier-panel">
      <h2>计划预览</h2>
      <p class="dossier-hint">
        下面这些在<strong>写任何文件之前</strong>就要看清楚：导出几个文件、多大、排掉了谁、
        写到哪里、以及新名会不会丢信息。
      </p>
      <div class="dossier-stats">
        <el-tag size="small" type="success">入选 {{ selectedItems.length }} 项</el-tag>
        <el-tag size="small" type="info">排除 {{ excludedItems.length }} 项</el-tag>
        <el-tag size="small" type="primary">预计体积 {{ formatBytes(estimatedBytes) }}</el-tag>
        <el-tag size="small" type="info">投影 {{ plan.projection }} / {{ plan.language }}</el-tag>
        <el-tag size="small" type="info">术语表 v{{ plan.glossaryVersion }}</el-tag>
        <el-tag v-if="lostFragmentItems.length" size="small" type="warning">
          信息保留警告 {{ lostFragmentCount }} 处
        </el-tag>
      </div>
      <dl class="dossier-detail">
        <dt>目标路径</dt>
        <dd class="dossier-mono">{{ plan.targetPath }}</dd>
        <dt v-if="outputFormat !== 'directory'">将写出的包</dt>
        <dd v-if="outputFormat !== 'directory'" class="dossier-mono">
          {{ plannedZipPaths.join('、') || '（分包数由后端定）' }}
        </dd>
      </dl>
      <p class="dossier-hint dossier-mono">源 blob 集合指纹：{{ plan.blobSetFingerprint }}</p>
      <p v-if="unknownSizeCount" class="dossier-hint dossier-warn-text">
        其中 {{ unknownSizeCount }} 项没有登记体积，按 0 计入预计体积——
        所以这个数字是<strong>下限</strong>，不是承诺。
      </p>

      <el-alert
        v-if="lostFragmentItems.length"
        type="warning"
        :closable="false"
        show-icon
        title="信息保留检查：原名里的这些片段没有进入新名"
        class="dossier-alert"
      >
        <p class="dossier-hint">
          这不是相似度比较，是逐片段比对（§6.5）。案号、专利号、证据编号、
          作者标记、版本标签丢任何一个，这份导出物就可能认不回它是哪一份。
          执行前会要求你明确确认。
        </p>
        <ul class="dossier-warn-list">
          <li v-for="item in lostFragmentItems" :key="item.fileId">
            <strong>{{ item.renderedFilename }}</strong>
            <ul class="dossier-sub-list">
              <li v-for="(fragment, index) in item.lostFragments" :key="`${item.fileId}-${index}`">
                <span class="dossier-tag">{{ fragment.kind }}</span>
                <code>{{ fragment.fragment }}</code>
                —— {{ fragment.reason }}
              </li>
            </ul>
          </li>
        </ul>
      </el-alert>

      <h3>入选（{{ selectedItems.length }}）</h3>
      <el-table :data="selectedItems" size="small" max-height="300">
        <el-table-column prop="destination" label="目标相对路径" min-width="320" show-overflow-tooltip />
        <el-table-column label="登记指纹" width="220">
          <template #default="{ row }">
            <span class="dossier-dim dossier-mono">{{ row.expectedSha256 || '未登记' }}</span>
          </template>
        </el-table-column>
        <el-table-column label="大小" width="110">
          <template #default="{ row }">{{ row.fileSize ? formatBytes(row.fileSize) : '未知' }}</template>
        </el-table-column>
        <el-table-column label="信息保留" width="120">
          <template #default="{ row }">
            <span v-if="row.lostFragments?.length" class="dossier-warn-text">
              {{ row.lostFragments.length }} 处警告
            </span>
            <span v-else class="dossier-dim">原名信息完整</span>
          </template>
        </el-table-column>
      </el-table>

      <h3>排除（{{ excludedItems.length }}）</h3>
      <el-table :data="excludedItems" size="small" max-height="240">
        <el-table-column prop="renderedFilename" label="文件名" min-width="220" show-overflow-tooltip />
        <el-table-column prop="excludedBecause" label="原因" min-width="260" show-overflow-tooltip />
        <template #empty>
          <span class="dossier-dim">没有材料被排除。</span>
        </template>
      </el-table>
    </section>

    <section class="dossier-panel">
      <h2>导出批次与覆盖证明</h2>
      <el-table :data="batches" size="small" max-height="260" @row-click="(row) => { activeExportId = row.id; void refreshCoverage() }">
        <el-table-column prop="createdAt" label="时间" width="170" />
        <el-table-column label="状态" width="130">
          <template #default="{ row }">
            <el-tag :type="stateTagType(row.state)" size="small">{{ row.state }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="targetPath" label="目标" min-width="220" show-overflow-tooltip />
        <el-table-column label="指纹" width="200">
          <template #default="{ row }">
            <span class="dossier-dim dossier-mono">{{ row.blobSetFingerprint || '—' }}</span>
          </template>
        </el-table-column>
        <el-table-column label="披露" width="110">
          <template #default="{ row }">
            <span v-if="row.processEventId" class="dossier-dim">已记录</span>
            <span v-else class="dossier-dim">未记录</span>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">还没有导出批次。</span>
        </template>
      </el-table>

      <template v-if="lastRun">
        <el-alert
          v-if="lastRun.disclosureEventId"
          type="success"
          :closable="false"
          show-icon
          title="已记一条披露事件"
          class="dossier-alert"
        >
          什么时间把哪些文件的哪个版本发给了谁，都在"披露历史"里可查。
        </el-alert>
        <el-alert
          v-else-if="lastRun.disclosureNote"
          type="warning"
          :closable="false"
          show-icon
          title="没有建披露事件"
          class="dossier-alert"
        >
          {{ lastRun.disclosureNote }}
        </el-alert>
      </template>

      <template v-if="activeBatch">
        <el-alert
          v-if="activeBatch.error"
          type="error"
          :closable="false"
          show-icon
          title="失败原因"
          class="dossier-alert"
        >
          {{ activeBatch.error }}
        </el-alert>

        <div v-if="coverage" class="dossier-coverage">
          <h3>覆盖证明</h3>
          <dl class="dossier-detail">
            <dt>源选择集指纹</dt>
            <dd class="dossier-mono">{{ coverage.sourceFingerprint || '—' }}</dd>
            <dt>导出产物指纹</dt>
            <dd class="dossier-mono">{{ coverage.productFingerprint || '—' }}</dd>
            <dt>覆盖</dt>
            <dd>
              {{ coverage.coveredCount }} / {{ coverage.sourceBlobCount }}
              <el-tag :type="coverage.fullCoverage ? 'success' : 'danger'" size="small">
                {{ (coverage.coverageRatio * 100).toFixed(2) }}%
              </el-tag>
              <el-tag :type="coverage.fullCoverage ? 'success' : 'danger'" size="small">
                {{ coverage.fullCoverage ? '全覆盖' : '未全覆盖' }}
              </el-tag>
            </dd>
          </dl>

          <el-alert
            v-if="coverage.missing.length"
            type="error"
            :closable="false"
            show-icon
            title="缺失的 blob（源里有、产物里没有）"
            class="dossier-alert"
          >
            <ul class="dossier-warn-list">
              <li v-for="hash in coverage.missing" :key="hash" class="dossier-mono">{{ hash }}</li>
            </ul>
          </el-alert>

          <el-alert
            v-if="coverage.extra.length"
            type="error"
            :closable="false"
            show-icon
            title="多出的 blob（产物里有、源里没有）"
            class="dossier-alert"
          >
            <ul class="dossier-warn-list">
              <li v-for="hash in coverage.extra" :key="hash" class="dossier-mono">{{ hash }}</li>
            </ul>
          </el-alert>

          <el-alert
            v-if="coverage.failures.length"
            type="warning"
            :closable="false"
            show-icon
            title="逐项失败原因"
            class="dossier-alert"
          >
            <ul class="dossier-warn-list">
              <li v-for="(reason, index) in coverage.failures" :key="index">{{ reason }}</li>
            </ul>
          </el-alert>

          <el-button size="small" type="danger" plain @click="rollback">回滚本批写入</el-button>
        </div>
      </template>
    </section>
  </div>
</template>

<style scoped>
.dossier-export {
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

/* 读取失败要能和"真的不支持这些格式"区分开：不能只是透明度低一点。 */
.dossier-dim-error {
  display: block;
  margin-top: 4px;
  font-size: 12px;
  color: var(--c-danger);
}

.dossier-hint {
  display: block;
  margin: 4px 0 0;
  font-size: 12px;
  opacity: 0.75;
}

.dossier-warn-text {
  color: var(--el-color-warning);
}

.dossier-mono {
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 12px;
  word-break: break-all;
}

/* 修前 background: var(--el-fill-color-dark)：theme.css 只重映射了
   --el-fill-color-light / -lighter（:167-168/:585-586），**没有 -dark**。
   本仓库也从不给 <html> 加 .dark 类，所以它在所有主题下恒为
   Element Plus 默认的 #ebedf0。这个 chip 出现在 :799-803 的
   lost-fragment 清单里，文字继承 var(--c-text)，暗色主题下
   #F5F7FA on #ebedf0 = 1.09:1 ——导出流程里最重要的一条警告
   （"原名里的案号/专利号/证据编号没有进入新名"）逐条列出，
   用户却看不出丢的是哪一类片段。 */
.dossier-tag {
  display: inline-block;
  margin-right: 6px;
  padding: 0 4px;
  border-radius: 3px;
  background: var(--c-bg-subtle);
  color: var(--c-text-secondary);
  font-size: 11px;
}

.dossier-sub-list {
  margin: 2px 0 6px;
  padding-left: 16px;
  list-style: disc;
}

.dossier-alert {
  margin-bottom: 4px;
}

.dossier-spec-bar {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
  margin-bottom: 10px;
}

.dossier-form {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
  gap: 10px;
  margin-bottom: 10px;
}

.dossier-form label {
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: 12px;
}

.dossier-switches {
  display: flex;
  flex-wrap: wrap;
  gap: 16px;
  margin-bottom: 10px;
}

.dossier-attachment-switches {
  display: flex;
  flex-wrap: wrap;
  gap: 16px;
  margin-bottom: 6px;
}

.dossier-stats {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-bottom: 8px;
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

.dossier-warn-list {
  margin: 4px 0 0;
  padding-left: 18px;
}

.dossier-coverage h3 {
  margin: 12px 0 4px;
  font-size: 14px;
}

.dossier-export h3 {
  margin: 12px 0 4px;
  font-size: 14px;
}
</style>
