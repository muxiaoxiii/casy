<!--
  任务 09：文件夹拖入预整理、压缩包透视、三级归属、标准案卷核心骨架。

  设计依据：追加需求《文件夹拖入预整理、压缩包透视、三级归属与标准案卷核心骨架》
  §1–§7；双跑道分工定稿第 2、3 条。

  这个界面的存在理由只有一句：**在按下「执行」之前，让人看清会出什么。**

  所以它严格分成三段，每段之间没有「顺手点下去」的路：

  1. 只读扫描 —— 不写任何东西。展示带序号的精简分组序列与三级归属，
     每条推断的依据都必须看得见（看不到依据的推断等于没有推断）。
  2. 计划预览 —— 仍然不写。回答：复制多少个文件、多大体积、排除哪些、
     目标在哪、信息保留警告有哪些、骨架四部分各自落在哪。
  3. 执行 —— 到这里才第一次落字节。执行后逐项回执。

  另外两件事写在显眼处，因为它们是这个功能最容易被误用的地方：

  - **拖入树全程只读。** 原结构本身是证据，所以一个字节都不动；
    这也是「原路径映射」之所以可信的唯一原因。
  - **阶段二的投影是虚拟的。** 界面内切换投影不生成第二套物理目录树；
    要实体产物必须走派生导出，且目标在骨架根与所有已登记根之外。
-->
<script setup>
import { ref, computed, onMounted } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'
import { confirmAction } from '../../../shared/composables/useConfirmAction'

const dossier = casyContext.dossier

const dimensions = ref(null)
const sourceRoot = ref('')
const skeletonRoot = ref('')
const actor = ref('')
const excludedDirsText = ref('')

const preview = ref(null)
const builds = ref([])
const manifest = ref(null)
const report = ref(null)
const projection = ref('by_case')
const projected = ref(null)
const derivationTarget = ref('')

const busy = ref('')
const loadError = ref('')
/**
 * busy 一个 ref 兼了两个职："哪个按钮在转"和"有没有事在跑"。修前它只承担前者：
 * 五个动作各自 `busy.value = 'x'`，`finally { busy.value = '' }`，
 * **没有任何一处检查 busy 是否已有值**。两个后果：
 *   ① 扫描进行中点「算执行计划」→ busy 从 'scan' 变 'plan'，扫描的 finally
 *      又把它清成 '' → 两个按钮同时停转，而计划那次还在跑，界面说"闲着了"；
 *   ② 更糟的是停转窗口里可以再点一次。执行段（materialize / executeBuild）
 *      是全界面**唯一落物理字节**的两段，后端不会拒绝第二次 build ——
 *      用户会拿到两份实体组织副本，而这正是这个插件要消除的东西。
 * 现在每个动作进门先过这把闩，占用中直接告知而不是静默吞掉点击。
 */
function claim(name) {
  if (busy.value) {
    ElMessage.warning('有操作正在进行，等它完成再试')
    return false
  }
  busy.value = name
  return true
}
/** 三级筛选。空 = 全看。 */
const levelFilter = ref('')
/** 这一批会走哪一档护栏。**按下执行之前就要问**，不是执行完再补。 */
const guardrail = ref(null)
/** AI 初筛结果。**只是建议**——没有一条会自动落盘。 */
const screens = ref([])

const LEVEL_LABELS = {
  confirmed: '第一类·可直接采纳',
  inferred_likely: '第二类·推断，需确认',
  doubtful: '第三类·存疑，需核查',
}

const TIME_LABELS = {
  drafted: '成文',
  received: '收发',
  submitted: '提交',
  unknown: '时间未知',
}

const WARNING_LABELS = {
  unreadable: '读不出内容',
  doubtful: '存疑待核查',
  missing: '疑似缺失',
  preservation: '信息保留警告',
  conflict: '冲突',
}

const RULE_LABELS = {
  in_container: '包内条目',
  same_directory: '同目录',
}

const visibleGroups = computed(() => {
  if (!preview.value) return []
  if (!levelFilter.value) return preview.value.groups
  return preview.value.groups.filter((group) => group.attributionLevel === levelFilter.value)
})

const visibleWarnings = computed(() => {
  if (!preview.value) return []
  const order = ['preservation', 'conflict', 'unreadable', 'doubtful', 'missing']
  return [...preview.value.warnings].sort((a, b) => order.indexOf(a.kind) - order.indexOf(b.kind))
})

const unreadableCount = computed(
  () => (preview.value?.warnings || []).filter((warning) => warning.kind === 'unreadable').length,
)
const doubtfulCount = computed(
  () => (preview.value?.warnings || []).filter((warning) => warning.kind === 'doubtful').length,
)
const missingCount = computed(
  () => (preview.value?.warnings || []).filter((warning) => warning.kind === 'missing').length,
)

/** 这一批的归属级别集合，用来问护栏走哪一档。 */
function batchLevelsOf(plan) {
  const levels = new Set()
  for (const group of plan.groups) levels.add(group.attributionLevel)
  return [...levels]
}

function reportError(res, fallback) {
  const message = (res && res.error) || fallback
  ElMessage.error(message)
  return message
}

function excludedDirs() {
  return excludedDirsText.value
    .split(/[,，\s]+/)
    .map((value) => value.trim())
    .filter(Boolean)
}

/**
 * 三个 loader 的请求序号。理由同其它 dossier 视图：`const dossier =
 * casyContext.dossier` 在 `initializePluginSystem()` 完成前挂载的实例里
 * 存下的是 undefined（Proxy 对缺失服务不抛），之后每次调用都抛 TypeError，
 * 而 `onMounted` 是 `Promise.all([...])`——一个抛，整页空白且没有原因。
 *
 * 只补错误处理与请求序号，不改任何 IPC 入参出参、不改任何业务判定。
 */
let dimensionsSeq = 0
let buildsSeq = 0
let manifestSeq = 0

async function loadDimensions() {
  const request = ++dimensionsSeq
  try {
    const res = await dossier.skeletonDimensions()
    if (request !== dimensionsSeq) return
    dimensions.value = res.ok ? res.data : null
  } catch (e) {
    if (request !== dimensionsSeq) return
    dimensions.value = null
    // 修前 catch 里只把 dimensions 清成 null 就完了。两个后果：
    // (1) :835 于是渲染"还没有构建批次。"——读取失败时这句话
    //     **断言了一个应用并不知道的事实**；
    // (2) dimensions 为 null 时 :757 的投影下拉静默退到硬编码的
    //     ['by_case','by_stage','by_evidence','by_batch']，与后端
    //     dimensions.projections 可能不一致——而本文件 :140-144 自己说过，
    //     "避免前端硬编码字符串漂移"正是 list_dossier_scan_modes 存在的理由。
    // loadError 已经存在，:418-427 也早就把它渲染成 el-alert，
    // 标题还特意写着"读取失败——下面的列表是空的，不是'没有数据'"，
    // 只是这两个 loader 从来没接进去。
    loadError.value = e instanceof Error ? e.message : '投影维度读取失败'
  }
}

async function loadBuilds() {
  const request = ++buildsSeq
  try {
    const res = await dossier.listSkeletonBuilds()
    if (request !== buildsSeq) return
    builds.value = res.ok ? res.data || [] : []
  } catch (e) {
    if (request !== buildsSeq) return
    builds.value = []
    // 同 loadDimensions：修前静默清空，"还没有构建批次。"会冒充事实。
    loadError.value = e instanceof Error ? e.message : '构建批次读取失败'
  }
}

onMounted(async () => {
  loadError.value = ''
  // 两个 loader 互不依赖，一个抛不该拖掉另一个
  await Promise.all([loadDimensions().catch(() => {}), loadBuilds().catch(() => {})])
})

/** 第一段：只读扫描。不写任何东西。 */
async function scanTree() {
  if (!sourceRoot.value.trim()) {
    ElMessage.warning('先填拖入的文件夹路径')
    return
  }
  if (!claim('scan')) return
  try {
    const res = await dossier.scanDroppedTree(sourceRoot.value.trim(), excludedDirs())
    if (!res.ok) {
      reportError(res, '扫描失败')
      return
    }
    preview.value = res.data
    report.value = null
    manifest.value = null
    await askGuardrail(res.data)
    if (!res.data.groups.length) {
      ElMessage.warning('没扫到可整理的文件。路径下面可能是空的，或者全被排除了。')
    }
  } finally {
    busy.value = ''
  }
}

/**
 * 问护栏：这一批批量采纳走轻档还是重档。
 * 在按下「执行」之前问——重档要求完整确认，界面得先说清楚要确认什么。
 */
async function askGuardrail(plan) {
  const res = await dossier.adoptionGuardrail({
    levels: batchLevelsOf(plan),
    caseCount: plan.groups.length,
    hasInformationPreservationWarning: plan.warnings.some(
      (warning) => warning.kind === 'preservation' || warning.kind === 'conflict',
    ),
  })
  guardrail.value = res.ok ? res.data : null
}

/** 第二段：算计划。仍然不写。 */
async function planBuild() {
  if (!sourceRoot.value.trim() || !skeletonRoot.value.trim()) {
    ElMessage.warning('拖入文件夹与骨架根都要填')
    return
  }
  if (!claim('plan')) return
  try {
    const res = await dossier.planSkeleton({
      sourceRoot: sourceRoot.value.trim(),
      skeletonRoot: skeletonRoot.value.trim(),
      actor: actor.value.trim(),
      excludedDirs: excludedDirs(),
    })
    if (!res.ok) {
      reportError(res, '算不出计划')
      return
    }
    preview.value = res.data
    if (res.data.warnings.some((warning) => warning.kind === 'preservation' || warning.kind === 'conflict')) {
      ElMessage.warning('有计划带信息保留警告或冲突，执行前先看完警告清单。')
    }
    await askGuardrail(res.data)
  } finally {
    busy.value = ''
  }
}

/** 第三段：执行。到这里才第一次落字节。 */
async function executeBuild() {
  if (!sourceRoot.value.trim() || !skeletonRoot.value.trim()) {
    ElMessage.warning('拖入文件夹与骨架根都要填')
    return
  }
  if (!actor.value.trim()) {
    ElMessage.warning('请先填操作者——骨架要能说清是谁整理的')
    return
  }
  // 修前单击即执行。而同模块内其他每一个写动作都有闸门：
  // Export 的 runPlan/deleteSpec/rollback、Snapshot 的 createArchiveCopies、
  // Sync 的 reclaimQuarantined（还要求原样复述候选清单）、Retention 的 run、
  // Revisions 的 remove、Locks 的 forceRelease——唯独这一个落 N 份物理副本的
  // 动作没有。而本视图的设计目标就写在文件头 :13：
  // "在按下「执行」之前，让人看清会出什么"——计划预览段确实做了，
  // 执行按钮本身却不过确认关。
  const confirmed = await confirmAction(
    `将按当前计划在「${skeletonRoot.value.trim()}」下写入实体组织副本。此操作会落字节，请确认计划预览无误。`,
    '执行实体组织',
    { type: 'warning', confirmButtonText: '执行', cancelButtonText: '取消',
      failureHint: '执行确认未能打开，本次未写入，请重试' },
  )
  if (!confirmed) return
  if (!claim('build')) return
  try {
    const res = await dossier.createSkeletonBuild({
      sourceRoot: sourceRoot.value.trim(),
      skeletonRoot: skeletonRoot.value.trim(),
      actor: actor.value.trim(),
      excludedDirs: excludedDirs(),
    })
    if (!res.ok) {
      reportError(res, '执行失败')
      return
    }
    report.value = res.data
    ElMessage.success(
      `骨架已落地：${res.data.written} 份物理副本，跳过 ${res.data.skipped}，失败 ${res.data.failed}`,
    )
    await Promise.all([loadBuilds(), loadManifest()])
  } finally {
    busy.value = ''
  }
}

async function loadManifest() {
  if (!skeletonRoot.value.trim()) return
  const request = ++manifestSeq
  try {
    const res = await dossier.readSkeletonManifest(skeletonRoot.value.trim())
    if (request !== manifestSeq) return
    manifest.value = res.ok ? res.data : null
  } catch (e) {
    if (request !== manifestSeq) return
    manifest.value = null
    loadError.value = e instanceof Error ? e.message : 'manifest 读取失败'
  }
}

/** 重跑一条中断的批次。 */
async function resumeBuild(build) {
  if (!claim('resume')) return
  try {
    const res = await dossier.runSkeletonBuild(build.id)
    if (!res.ok) {
      reportError(res, '重跑失败')
      return
    }
    report.value = res.data
    ElMessage.success(`批次已到 ${res.data.state}`)
    await Promise.all([loadBuilds(), loadManifest()])
  } finally {
    busy.value = ''
  }
}

/** 阶段二：虚拟投影。只算不写。 */
async function runProjection() {
  if (!skeletonRoot.value.trim()) {
    ElMessage.warning('先填骨架根')
    return
  }
  if (!claim('project')) return
  try {
    const res = await dossier.projectSkeleton(skeletonRoot.value.trim(), projection.value)
    if (!res.ok) {
      reportError(res, '投影失败')
      return
    }
    projected.value = res.data
  } finally {
    busy.value = ''
  }
}

/** 阶段二：实体派生。目标必须在骨架根与所有已登记根之外。 */
async function materialize() {
  const build = builds.value.find((item) => item.state === 'completed')
  if (!build) {
    ElMessage.warning('先完成一次骨架构建')
    return
  }
  if (!derivationTarget.value.trim()) {
    ElMessage.warning('先填派生目标——它必须在骨架根与所有已登记根之外')
    return
  }
  if (!claim('derive')) return
  try {
    const res = await dossier.materializeDerivation({
      buildId: build.id,
      projection: projection.value,
      targetRoot: derivationTarget.value.trim(),
      actor: actor.value.trim() || '未记录',
    })
    if (!res.ok) {
      reportError(res, '派生失败')
      return
    }
    ElMessage.success(`已写出 ${res.data.written} 份到 ${res.data.targetPath}`)
  } finally {
    busy.value = ''
  }
}

/** 第三类核查：两条路径都在这里入口，**初筛结果不得跳过人工确认直接落盘**。 */
async function checkDoubtful(group, mode) {
  if (mode === 'manual') {
    const label = '人工核查'
    if (!claim('check')) return
    try {
      // 第三类在人工核查前的临时落点是 99-存疑待核查；核查确认后迁入对应子类。
      // 这里只把依据展开给人看，**不自动落盘**——两条路径都不跳过人工确认。
      ElMessage.info(`${label}：已展开 ${group.count} 条依据，逐条看完再确认。`)
    } finally {
      busy.value = ''
    }
    return
  }

  // AI 初筛：只取首页/关键片段，结果连同原文依据写观察记录，**不动骨架**。
  const build = builds.value.find((item) => item.state === 'completed')
  const fileId = group.fileIds[0]
  if (!build || !fileId) {
    ElMessage.warning('AI 初筛需要一条已完成的构建批次和具体条目——先跑一次实体组织。')
    return
  }
  if (!claim('check')) return
  try {
    const res = await dossier.screenDoubtful({
      buildId: build.id,
      fileId,
      actor: actor.value.trim(),
    })
    if (!res.ok) {
      reportError(res, 'AI 初筛失败')
      return
    }
    screens.value = [{ ...res.data, groupOrdinal: group.ordinal }, ...screens.value]
    if (res.data.degraded) {
      ElMessage.warning(`初筛降级：${res.data.degraded}`)
    } else {
      ElMessage.info('初筛完成。结果已连同原文依据存档，**确认后才落盘**。')
    }
  } finally {
    busy.value = ''
  }
}

function warningKindLabel(kind) {
  return WARNING_LABELS[kind] || kind
}

function bytes(value) {
  if (!value) return '0 B'
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB']
  let current = value
  let unit = 0
  while (current >= 1024 && unit + 1 < units.length) {
    current /= 1024
    unit += 1
  }
  return `${current.toFixed(unit === 0 ? 0 : 1)} ${units[unit]}`
}
</script>

<template>
  <div class="dossier-intake">
    <header class="dossier-header">
      <div>
        <h1>拖入整理与案卷骨架</h1>
        <p class="dossier-subtitle">
          <strong>拖入的文件夹全程只读，一个字节都不动。</strong>
          实体组织落到独立的 managed 骨架根；历史存量根（如 NAS 总库）走
          <router-link to="/dossier/library">资料库</router-link>原地只读登记，不搬动。
        </p>
      </div>
    </header>

    <el-alert type="warning" :closable="false" show-icon title="三条硬边界" class="dossier-alert">
      <p>1. 物理字节只在 <code>02-案件相关实体卷宗/</code> 下存一份；同一内容的其它出现位置只记索引。</p>
      <p>2. 没有软链接、硬链接、reflink。</p>
      <p>3. 目标冲突即停那一项并报错，<strong>绝不自动追加 -1</strong>。</p>
    </el-alert>

    <el-alert
      v-if="loadError"
      type="error"
      :closable="false"
      show-icon
      title="读取失败——下面的列表是空的，不是「没有数据」"
      class="dossier-alert"
    >
      {{ loadError }}
    </el-alert>

    <!-- ── 第一段：拖入入口 ──────────────────────────────────────────── -->
    <section class="dossier-panel">
      <h2>拖入的文件夹与骨架根</h2>
      <div class="dossier-spec-bar">
        <el-input v-model="sourceRoot" size="small" style="width: 320px" placeholder="拖入的文件夹（只读）" />
        <el-input v-model="skeletonRoot" size="small" style="width: 320px" placeholder="骨架根（独立的一棵树）" />
        <el-input v-model="actor" size="small" style="width: 130px" placeholder="操作者（你）" />
      </div>
      <div class="dossier-spec-bar">
        <el-input
          v-model="excludedDirsText"
          size="small"
          style="width: 320px"
          placeholder="扫描时跳过的目录名，逗号分隔（如 .git, node_modules）"
        />
        <el-button size="small" :loading="busy === 'scan'" @click="scanTree">只读扫描</el-button>
        <el-button size="small" :loading="busy === 'plan'" @click="planBuild">算执行计划</el-button>
        <el-button size="small" type="primary" :loading="busy === 'build'" @click="executeBuild">
          执行实体组织
        </el-button>
      </div>
      <p class="dossier-hint">
        「只读扫描」不写任何东西；「算执行计划」也不写；只有「执行」会第一次落字节。
        骨架根不许落在拖入文件夹里面或上面——那会把「复制进骨架」变成原地整理，
        而原结构是证据。
      </p>
      <p v-if="dimensions" class="dossier-hint">
        不支持透视的容器：{{ dimensions.unsupportedContainers.join('、') }}。
        {{ dimensions.unsupportedContainerNotice }}
      </p>
    </section>

    <!-- ── 第一段产出：精简分组序列 ─────────────────────────────────── -->
    <section v-if="preview" class="dossier-panel">
      <el-alert
        v-if="guardrail && guardrail.tier === 'heavy'"
        type="warning"
        :closable="false"
        show-icon
        title="这一批走重档护栏：执行前要完整确认"
        class="dossier-alert"
      >
        <p>{{ guardrail.reason }}</p>
        <p v-if="guardrail.heavyCase">触发情形：{{ guardrail.heavyCase }}</p>
        <p>重档一律要逐项确认，没有「批量采纳」这个捷径。</p>
      </el-alert>
      <el-alert
        v-else-if="guardrail && guardrail.tier === 'light'"
        type="info"
        :closable="false"
        show-icon
        title="这一批走轻档护栏"
        class="dossier-alert"
      >
        <p>{{ guardrail.reason }}</p>
      </el-alert>

      <h2>
        精简分组序列
        <span class="dossier-dim">按序号展开，每组看得见文件数与路径样例</span>
      </h2>
      <div class="dossier-spec-bar">
        <el-select v-model="levelFilter" size="small" style="width: 200px" placeholder="按三级归属筛选" clearable>
          <el-option
            v-for="(label, value) in LEVEL_LABELS"
            :key="value"
            :label="label"
            :value="value"
          />
        </el-select>
        <span class="dossier-dim">
          源文件 {{ preview.sourceFileCount }} 个 → 物理副本 {{ preview.physicalCopyCount }} 份
          （按内容去重）· {{ bytes(preview.totalBytes) }}
        </span>
      </div>

      <el-table :data="visibleGroups" size="small" max-height="320">
        <el-table-column label="#" width="56" prop="ordinal" />
        <el-table-column label="这一组是什么" min-width="220">
          <template #default="{ row }">
            <div>{{ row.label }}</div>
            <div class="dossier-dim">
              {{ RULE_LABELS[row.rule] || row.rule }} · {{ row.count }} 份
              <span v-if="row.category"> · {{ row.category }}</span>
            </div>
          </template>
        </el-table-column>
        <el-table-column label="归属" width="150">
          <template #default="{ row }">
            <el-tag :type="row.attributionLevel === 'confirmed' ? 'success' : row.attributionLevel === 'doubtful' ? 'danger' : 'warning'" size="small">
              {{ LEVEL_LABELS[row.attributionLevel] || row.attributionLevel }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="推断依据（必须看得见）" min-width="260">
          <template #default="{ row }">
            <ol v-if="row.evidence.length" class="dossier-evidence">
              <li v-for="(reason, index) in row.evidence" :key="index">{{ reason }}</li>
            </ol>
            <span v-else class="dossier-dim">（无依据）</span>
          </template>
        </el-table-column>
        <el-table-column label="路径样例" min-width="200">
          <template #default="{ row }">
            <div v-for="path in row.samplePaths" :key="path" class="dossier-mono">{{ path }}</div>
          </template>
        </el-table-column>
        <el-table-column label="操作" width="220">
          <template #default="{ row }">
            <template v-if="row.attributionLevel === 'doubtful'">
              <el-button size="small" link @click="checkDoubtful(row, 'manual')">人工核查</el-button>
              <el-button size="small" link @click="checkDoubtful(row, 'ai')">AI 初筛</el-button>
            </template>
            <el-button
              v-else-if="row.attributionLevel === 'inferred_likely'"
              size="small"
              link
              @click="checkDoubtful(row, 'manual')"
            >
              看依据再确认
            </el-button>
            <span v-else class="dossier-dim">轻档可批量采纳</span>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">这个筛选下没有分组。</span>
        </template>
      </el-table>

      <el-alert
        v-if="doubtfulCount"
        type="info"
        :closable="false"
        show-icon
        :title="`第三类 ${doubtfulCount} 项：两条核查路径都不可跳过人工确认`"
        class="dossier-alert"
      >
        <p>人工核查：预览文件元信息/摘要/内容并手工指定归属。</p>
        <p>
          AI 初筛：只取首页/关键片段给出建议与原文依据，结果连同依据一并存档；
          <strong>初筛结果不直接落盘</strong>。
        </p>
      </el-alert>

      <!-- AI 初筛结果。**只是建议**：界面上没有「采纳」按钮一步落盘，
           人要自己判断，然后走明确的确认动作。 -->
      <div v-if="screens.length" class="dossier-screens">
        <h3 class="dossier-subhead">AI 初筛结果 <span class="dossier-dim">建议而已，未落盘</span></h3>
        <div v-for="(screen, index) in screens" :key="index" class="dossier-screen">
          <div class="dossier-spec-bar">
            <span class="dossier-mono">{{ screen.originalName }}</span>
            <el-tag size="small" :type="screen.suggestion === 'unknown' ? 'warning' : 'info'">
              建议：{{ screen.suggestion }}
            </el-tag>
            <el-tag size="small" type="info">类型：{{ screen.docType }}</el-tag>
            <el-tag size="small" type="danger">需人工确认</el-tag>
          </div>
          <p class="dossier-hint"><strong>原文依据：</strong>{{ screen.rationale }}</p>
          <p class="dossier-hint">
            <strong>实际送出的片段（{{ screen.excerptChars }} 字符）：</strong>
            {{ screen.excerpt }}
          </p>
          <p v-if="screen.degraded" class="dossier-hint dossier-warn">
            <strong>降级：</strong>{{ screen.degraded }}
          </p>
          <p class="dossier-hint dossier-dim">
            已存档到字段观察记录（source_type = ai，id {{ screen.observationId || '未写入' }}）。
            骨架条目没有改动。
          </p>
        </div>
      </div>
    </section>

    <!-- ── 第二段产出：计划预览 ─────────────────────────────────────── -->
    <section v-if="preview" class="dossier-panel">
      <h2>计划预览 <span class="dossier-dim">按下执行之前必须看完这些</span></h2>

      <div class="dossier-stats dossier-mb">
        <el-tag size="small">源文件 {{ preview.sourceFileCount }}</el-tag>
        <el-tag size="small" type="success">物理副本 {{ preview.physicalCopyCount }}</el-tag>
        <el-tag size="small">{{ bytes(preview.totalBytes) }}</el-tag>
        <el-tag v-if="unreadableCount" size="small" type="danger">读不出 {{ unreadableCount }}</el-tag>
        <el-tag v-if="doubtfulCount" size="small" type="warning">存疑 {{ doubtfulCount }}</el-tag>
        <el-tag v-if="missingCount" size="small" type="warning">疑似缺失 {{ missingCount }}</el-tag>
      </div>

      <h3 class="dossier-subhead">目标路径</h3>
      <p class="dossier-hint">
        骨架根 <span class="dossier-mono">{{ preview.skeletonRoot }}</span>
        · 实体卷宗 <span class="dossier-mono">{{ preview.skeletonRoot }}/02-案件相关实体卷宗/</span>
        · 每个文件的落点是 <span class="dossier-mono">分类 / 原始父目录 / 原名</span>——
        <strong>保留原名，不自动改名</strong>。
      </p>

      <h3 class="dossier-subhead">将排除哪些 <span class="dossier-dim">排除是静默发生的，所以逐项列出理由</span></h3>
      <el-table :data="preview.excluded" size="small" max-height="200">
        <el-table-column label="路径" min-width="280">
          <template #default="{ row }">
            <span class="dossier-mono">{{ row.path }}</span>
          </template>
        </el-table-column>
        <el-table-column label="为什么排除" min-width="320">
          <template #default="{ row }">{{ row.reason }}</template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">没有排除项：每个源文件都会有一份物理副本。</span>
        </template>
      </el-table>

      <h3 class="dossier-subhead">骨架四部分各自的落点</h3>
      <el-table :data="preview.partTargets" size="small" max-height="200">
        <el-table-column label="部分" width="260">
          <template #default="{ row }">{{ row[0] }}</template>
        </el-table-column>
        <el-table-column label="落点" min-width="300">
          <template #default="{ row }">
            <span class="dossier-mono">{{ row[1] }}</span>
          </template>
        </el-table-column>
      </el-table>

      <h3 class="dossier-subhead">信息保留检查的警告清单</h3>
      <el-table :data="visibleWarnings" size="small" max-height="280">
        <el-table-column label="类别" width="140">
          <template #default="{ row }">
            <el-tag
              :type="row.kind === 'unreadable' || row.kind === 'conflict' ? 'danger' : row.kind === 'missing' ? 'warning' : 'info'"
              size="small"
            >
              {{ warningKindLabel(row.kind) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="说明" min-width="320">
          <template #default="{ row }">{{ row.detail }}</template>
        </el-table-column>
        <el-table-column label="涉及路径" min-width="220">
          <template #default="{ row }">
            <div v-for="path in row.paths.slice(0, 4)" :key="path" class="dossier-mono">{{ path }}</div>
            <span v-if="row.paths.length > 4" class="dossier-dim">另有 {{ row.paths.length - 4 }} 条</span>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">没有警告。</span>
        </template>
      </el-table>
    </section>

    <!-- ── 执行回执 ─────────────────────────────────────────────────── -->
    <section v-if="report" class="dossier-panel">
      <h2>执行回执</h2>
      <div class="dossier-stats dossier-mb">
        <el-tag size="small" :type="report.state === 'completed' ? 'success' : 'danger'">
          {{ report.state }}
        </el-tag>
        <el-tag size="small">已写 {{ report.written }}</el-tag>
        <el-tag size="small">跳过 {{ report.skipped }}</el-tag>
        <el-tag size="small" :type="report.failed ? 'danger' : 'info'">失败 {{ report.failed }}</el-tag>
        <el-tag size="small">{{ bytes(report.totalBytes) }}</el-tag>
      </div>
      <el-alert
        v-if="report.error"
        type="error"
        :closable="false"
        show-icon
        title="这一批有失败项"
      >
        {{ report.error }}
      </el-alert>
      <el-table :data="report.partTargets" size="small" max-height="200">
        <el-table-column label="部分" width="260">
          <template #default="{ row }">{{ row[0] }}</template>
        </el-table-column>
        <el-table-column label="落点" min-width="300">
          <template #default="{ row }">
            <span class="dossier-mono">{{ row[1] }}</span>
          </template>
        </el-table-column>
      </el-table>
    </section>

    <!-- ── 骨架读回：磁盘上实际有什么 ───────────────────────────────── -->
    <section v-if="manifest" class="dossier-panel">
      <h2>骨架读回 <span class="dossier-dim">从 `.dossier-skeleton.json` 读的，不是界面里记的</span></h2>
      <div class="dossier-stats dossier-mb">
        <el-tag size="small">v{{ manifest.skeletonVersion }}</el-tag>
        <el-tag size="small">条目 {{ manifest.entries.length }}</el-tag>
        <el-tag size="small">物理副本 {{ manifest.summary.blobCount }}</el-tag>
        <el-tag size="small">{{ bytes(manifest.summary.totalBytes) }}</el-tag>
        <el-tag v-if="manifest.summary.missingCount" size="small" type="warning">
          疑似缺失 {{ manifest.summary.missingCount }}
        </el-tag>
        <el-tag v-if="manifest.summary.doubtfulCount" size="small" type="warning">
          存疑 {{ manifest.summary.doubtfulCount }}
        </el-tag>
      </div>
      <p class="dossier-hint">
        操作者：
        <span v-if="manifest.actor">{{ manifest.actor }}</span>
        <span v-else class="dossier-dim">未记录</span>
        · 时间：
        <span v-if="manifest.createdAt">{{ manifest.createdAt }}</span>
        <span v-else class="dossier-dim">未知</span>
      </p>
      <p class="dossier-hint">
        时间类型分布：
        <span v-for="(label, value) in TIME_LABELS" :key="value" class="dossier-mono">
          {{ label }} {{ manifest.summary.byTimeType[value] || 0 }}
        </span>
      </p>
      <p class="dossier-hint">
        四部分：<span v-for="part in manifest.parts" :key="part" class="dossier-mono">{{ part }} </span>
      </p>
    </section>

    <!-- ── 阶段二：派生 ─────────────────────────────────────────────── -->
    <section class="dossier-panel">
      <h2>阶段二：派生 <span class="dossier-dim">以骨架为唯一数据源，不生成第二套物理树</span></h2>
      <div class="dossier-spec-bar">
        <el-select v-model="projection" size="small" style="width: 200px">
          <el-option
            v-for="value in (dimensions ? dimensions.projections : ['by_case', 'by_stage', 'by_evidence', 'by_batch'])"
            :key="value"
            :label="value"
            :value="value"
          />
        </el-select>
        <el-button size="small" :loading="busy === 'project'" @click="runProjection">看虚拟投影</el-button>
        <el-input v-model="derivationTarget" size="small" style="width: 300px" placeholder="实体派生目标（骨架根与登记根之外）" />
        <el-button size="small" type="primary" :loading="busy === 'derive'" @click="materialize">
          导出成实体目录
        </el-button>
      </div>
      <p class="dossier-hint">
        「看虚拟投影」只算不写——界面内切换投影不生成第二套物理目录树。
        「导出成实体目录」走导出引擎，目标必须落在骨架根与所有已登记根之外，
        并在派生记录与过程事件里留痕。目标已存在即报错，不覆盖、不改名。
      </p>
      <div v-if="projected" class="dossier-stats dossier-mb">
        <el-tag size="small">{{ projected.projection }}</el-tag>
        <el-tag size="small">{{ projected.groups.length }} 组</el-tag>
        <el-tag size="small" type="info">未归组 {{ projected.ungrouped }}</el-tag>
      </div>
      <el-table v-if="projected" :data="projected.groups" size="small" max-height="240">
        <el-table-column label="键" min-width="200" prop="key" />
        <el-table-column label="份数" width="90" prop="count" />
        <el-table-column label="文件" min-width="260">
          <template #default="{ row }">
            <div v-for="id in row.fileIds.slice(0, 6)" :key="id" class="dossier-mono">{{ id.slice(0, 10) }}</div>
            <span v-if="row.fileIds.length > 6" class="dossier-dim">另有 {{ row.fileIds.length - 6 }} 条</span>
          </template>
        </el-table-column>
      </el-table>
    </section>

    <!-- ── 历史批次 ─────────────────────────────────────────────────── -->
    <section class="dossier-panel">
      <h2>构建批次</h2>
      <el-table :data="builds" size="small" max-height="240">
        <el-table-column label="时间" width="180">
          <template #default="{ row }">{{ row.createdAt || '（未知）' }}</template>
        </el-table-column>
        <el-table-column label="操作者" width="110">
          <template #default="{ row }">
            <span v-if="row.actor">{{ row.actor }}</span>
            <span v-else class="dossier-dim">未记录</span>
          </template>
        </el-table-column>
        <el-table-column label="状态" width="140">
          <template #default="{ row }">
            <el-tag :type="row.state === 'completed' ? 'success' : row.state === 'failed' ? 'danger' : 'warning'" size="small">
              {{ row.state }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="骨架根" min-width="200">
          <template #default="{ row }">
            <span class="dossier-mono">{{ row.skeletonRoot }}</span>
          </template>
        </el-table-column>
        <el-table-column label="源文件" width="90" prop="sourceFileCount" />
        <el-table-column label="条目" width="80" prop="itemCount" />
        <el-table-column label="blob" width="80" prop="blobCount" />
        <el-table-column label="字节" width="110">
          <template #default="{ row }">{{ bytes(row.totalBytes) }}</template>
        </el-table-column>
        <el-table-column label="操作" width="120">
          <template #default="{ row }">
            <el-button
              v-if="row.state !== 'completed' && row.state !== 'failed'"
              size="small"
              link
              :loading="busy === 'resume'"
              @click="resumeBuild(row)"
            >
              接着跑
            </el-button>
            <span v-else-if="row.error" class="dossier-dim">{{ row.error }}</span>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">还没有构建批次。</span>
        </template>
      </el-table>
    </section>
  </div>
</template>

<style scoped>
.dossier-header h1 {
  margin: 0;
  font-size: 20px;
}

.dossier-subtitle {
  margin: 4px 0 0;
  font-size: 13px;
  opacity: 0.8;
  line-height: 1.6;
}

.dossier-alert {
  margin-bottom: 4px;
}

.dossier-alert p {
  margin: 2px 0;
  line-height: 1.6;
}

.dossier-panel {
  margin-top: 12px;
  padding: 12px;
  border: 1px solid var(--el-border-color-light, #dcdfe6);
  border-radius: 6px;
}

.dossier-panel h2 {
  margin: 0 0 8px;
  font-size: 15px;
}

.dossier-subhead {
  margin: 12px 0 6px;
  font-size: 13px;
  opacity: 0.85;
}

.dossier-spec-bar {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
  margin-bottom: 8px;
}

.dossier-hint {
  display: block;
  margin: 4px 0 0;
  font-size: 12px;
  opacity: 0.75;
  line-height: 1.6;
}

.dossier-stats {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.dossier-mb {
  margin-bottom: 8px;
}

.dossier-dim {
  opacity: 0.6;
  font-size: 12px;
}

.dossier-mono {
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 12px;
  word-break: break-all;
}

.dossier-evidence {
  margin: 0;
  padding-left: 18px;
  font-size: 12px;
  line-height: 1.6;
}

.dossier-screens {
  margin-top: 8px;
}

.dossier-screen {
  padding: 8px 10px;
  margin-bottom: 6px;
  border: 1px solid var(--el-border-color-lighter, #e4e7ed);
  border-radius: 4px;
}

.dossier-warn {
  color: var(--el-color-warning, #e6a23c);
}
</style>
