<!--
  M3.1–M3.3 远程同步。

  设计依据：实施计划 §8 M3.1–M3.3；设计文档 §2 不变量 9 / 15 / 16 / 19。

  这个界面要守住六件事：

  1. **同步 = 集合差分 + 传输 + 日志，不做冲突解决**（不变量 15）。
     没有「本地赢」或「远程赢」。同路径不同哈希 → 两侧各一条，谁也不覆盖谁，
     人的裁决走提案。界面上必须有这句话，否则用户会以为点了同步就"对齐"了。
  2. **删除不传播**（不变量 16）。本地删除不产生远程删除；远程删除进隔离区，
     可恢复。批量回收隔离区要二次确认 + 候选清单 + 一条审批过的批次。
  3. **绝不虚构修改者**（不变量 19）。远程侧观测到的项 actor 一律空，
     只有可观测证据。界面上把「远程手改」和「casy 介入」分开显示。
  4. **离线不是删除**（不变量 9）。`rootOffline` 必须是显眼的状态，
     不是一个空列表——空列表看起来像"远程空了"。
  5. **刷新时机要说清**。`dossier_remote_state` 是缓存不是事实源，刷新是
     **按路径增量**：size+mtime 没变的路径一个字节都不读。这决定 SMB 流量成本。
  6. **不干预其他同步软件**。检出 `.sync-conflict-` 等产物 → 告警 + 暂停该根
     **自动**同步，不清理、不删除、不改名。
-->
<script setup>
import { ref, computed, onMounted } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'
import { promptAction } from '../../../shared/composables/useConfirmAction'

const dossier = casyContext.dossier

const dimensions = ref(null)
const roots = ref([])
const rootId = ref('')
const actor = ref('')
const direction = ref('both')
const subPath = ref('')
const forceRehash = ref(false)

const refreshReport = ref(null)
const remoteState = ref([])
const plan = ref(null)
const runReport = ref(null)
const jobs = ref([])
const quarantine = ref([])
const recovery = ref(null)
const autoSync = ref(null)
const autoSyncError = ref('')

const busy = ref('')
/** 读取失败的原因。不静默：空列表看起来像"远程空了"。 */
const loadError = ref('')

const KIND_LABELS = {
  push_only_local: '仅本地有 → 传输到远程',
  pull_candidate: '仅远程有 → 只记录，不自动拉取',
  same_blob_two_paths: '两侧同哈希不同路径 → 两条位置记录都留',
  same_path_two_blobs: '同路径不同哈希 → 两侧各一条，不覆盖',
}
const STATE_LABELS = { present: '在', missing: '暂缺（未判定）', quarantined: '隔离区' }
const DIRECTION_LABELS = { push: '本地 → 远程', pull: '远程 → 本地（显式）', both: '双向差分' }

const localRoots = computed(() => roots.value.filter((root) => root.kind !== 'remote'))
const remoteRoots = computed(() => roots.value.filter((root) => root.kind === 'remote'))
const quarantinedCount = computed(() => quarantine.value.length)

function reportError(res, fallback) {
  const message = (res && res.error) || fallback
  ElMessage.error(message)
  return message
}

/**
 * 五个 loader 的请求序号。
 *
 * `main.js` 不等 `initializePluginSystem()` 就 mount，而本文件顶部
 * `const dossier = casyContext.dossier` 在窗口期内存下的是 **undefined**
 * （context.ts 的 Proxy 对缺失服务返回 undefined 而不抛），
 * 之后这个实例每次调用都抛 TypeError。这些 loader 原来只判 `!res.ok`，
 * 于是 `onMounted` 里的 `Promise.all` 一抛，整页空白且没有原因。
 *
 * 只补错误处理与请求序号：不改任何 IPC 入参出参，不改任何业务判定。
 * 同步四记录模型、删除不传播（不变量 16）、隔离区回收的语义全部保持原样。
 */
let rootsSeq = 0
let remoteStateSeq = 0
let jobsSeq = 0
let quarantineSeq = 0
let autoSyncSeq = 0

async function loadRoots() {
  const request = ++rootsSeq
  try {
    const res = await dossier.listRoots({})
    if (request !== rootsSeq) return
    if (!res.ok) {
      loadError.value = reportError(res, '读取根列表失败')
      return
    }
    loadError.value = ''
    roots.value = res.data || []
    if (!rootId.value && localRoots.value.length > 0) {
      rootId.value = localRoots.value[0].id
    }
  } catch (e) {
    if (request !== rootsSeq) return
    loadError.value = e instanceof Error ? e.message : '读取根列表失败'
  }
}

async function loadAll() {
  if (!rootId.value) return
  await Promise.all([
    loadRemoteState().catch(() => {}),
    loadJobs().catch(() => {}),
    loadQuarantine().catch(() => {}),
    loadAutoSync().catch(() => {}),
  ])
}

async function loadRemoteState() {
  if (!rootId.value) return
  const request = ++remoteStateSeq
  try {
    const res = await dossier.listRemoteState(rootId.value, null)
    if (request !== remoteStateSeq) return
    if (!res.ok) {
      loadError.value = reportError(res, '读取远程状态失败')
      return
    }
    remoteState.value = res.data || []
  } catch (e) {
    if (request !== remoteStateSeq) return
    loadError.value = e instanceof Error ? e.message : '读取远程状态失败'
  }
}

async function loadJobs() {
  if (!rootId.value) return
  const request = ++jobsSeq
  try {
    const res = await dossier.listSyncJobs(rootId.value)
    if (request !== jobsSeq) return
    jobs.value = res.ok ? res.data || [] : []
  } catch (e) {
    if (request !== jobsSeq) return
    jobs.value = []
  }
}

async function loadQuarantine() {
  if (!rootId.value) return
  const request = ++quarantineSeq
  try {
    const res = await dossier.listQuarantine(rootId.value)
    if (request !== quarantineSeq) return
    quarantine.value = res.ok ? res.data || [] : []
  } catch (e) {
    if (request !== quarantineSeq) return
    quarantine.value = []
  }
}

async function loadAutoSync() {
  if (!rootId.value) return
  const request = ++autoSyncSeq
  try {
    const res = await dossier.getAutoSync(rootId.value)
    if (request !== autoSyncSeq) return
    // 修前 res.ok 为假时 autoSync 静默变 null，而它唯一的消费者是
    // 上面那条 `v-if="autoSync && autoSync.paused"` 的"已暂停"告警。
    // 读取失败 → 告警消失 → 用户看到的是一个"没有暂停"的根，
    // 而他真正需要知道的是"这个根可能被暂停了，只是我没读到"。
    autoSync.value = res.ok ? res.data : null
    autoSyncError.value = res.ok ? '' : (res.error || '自动同步状态读取失败')
  } catch (e) {
    if (request !== autoSyncSeq) return
    autoSync.value = null
    autoSyncError.value = e instanceof Error ? e.message : '自动同步状态读取失败'
  }
}

/** 刷新远程状态缓存。根离线时后端整体空操作并回 rootOffline。 */
async function refresh() {
  if (!rootId.value) {
    ElMessage.warning('先选一个本地根')
    return
  }
  busy.value = 'refresh'
  try {
    const res = await dossier.refreshRemoteState(rootId.value, {
      subPath: subPath.value.trim() || null,
      forceRehash: forceRehash.value,
    })
    if (!res.ok) {
      reportError(res, '刷新远程状态失败')
      return
    }
    refreshReport.value = res.data
    if (res.data.rootOffline) {
      // 这句话是重点：空观测不是"远程空了"。
      ElMessage.warning('根不可达：未观测、未改动任何远程状态（离线不是删除）')
    } else {
      ElMessage.success(
        `观测 ${res.data.observed} 条：重算哈希 ${res.data.rehashed}，复用哈希 ${res.data.reusedHash}（一个字节都没读）`,
      )
    }
    await loadAll()
  } finally {
    busy.value = ''
  }
}

async function planSync() {
  if (!rootId.value) {
    ElMessage.warning('先选一个本地根')
    return
  }
  if (!actor.value.trim()) {
    ElMessage.warning('请先填操作者——同步必须能说清是谁发起的')
    return
  }
  busy.value = 'plan'
  try {
    const res = await dossier.planSync(rootId.value, actor.value.trim(), direction.value)
    if (!res.ok) {
      reportError(res, '差分失败')
      return
    }
    plan.value = res.data
    runReport.value = null
  } finally {
    busy.value = ''
  }
}

async function runSync() {
  if (!plan.value) return
  busy.value = 'run'
  try {
    const res = await dossier.runSync(plan.value.jobId, actor.value.trim())
    if (!res.ok) {
      reportError(res, '执行失败')
      return
    }
    runReport.value = res.data
    ElMessage.success(
      `传输 ${res.data.transferredFiles} 个文件；没有删除任何远程文件。`,
    )
    await loadAll()
  } finally {
    busy.value = ''
  }
}

async function recover() {
  if (!rootId.value) return
  busy.value = 'recover'
  try {
    const res = await dossier.recoverSync(rootId.value)
    if (!res.ok) {
      reportError(res, '恢复失败')
      return
    }
    recovery.value = res.data
    if (res.data.interruptedJobs.length === 0) {
      ElMessage.success('没有被打断的批次。')
    } else {
      ElMessage.success(
        `${res.data.interruptedJobs.length} 个被打断的批次已核验：${res.data.reverified} 项通过、${res.data.requeued} 项重排。`,
      )
    }
    await loadAll()
  } finally {
    busy.value = ''
  }
}

async function restoreQuarantined(item) {
  const reason = await promptAction(
    `恢复「${item.path}」的远程跟踪记录？`,
    '从隔离区恢复',
    { inputPlaceholder: '例如：文件只是被临时移走，现已放回', confirmButtonText: '恢复', cancelButtonText: '取消' },
    { failureHint: '恢复理由输入框未能打开，本次未恢复，请重试' },
  )
  if (reason === null) return
  if (!reason) {
    ElMessage.warning('恢复也要写理由——「这个文件回来了」是要回答的问题')
    return
  }
  const res = await dossier.restoreQuarantined(rootId.value, item.path, actor.value.trim())
  if (!res.ok) {
    reportError(res, '恢复失败')
    return
  }
  ElMessage.success('已恢复，审计里留了痕。')
  await loadAll()
}

/**
 * 回收隔离区记录。**二次确认 + 候选清单 + 一条审批过的批次 + 执行者不是提出人**。
 * 这四件事在这里就要齐：批量删除没有第二次确认，就一定会发生"想删一个、删了一片"。
 */
async function reclaimQuarantined() {
  if (!quarantinedCount.value) {
    ElMessage.warning('隔离区是空的')
    return
  }
  const paths = quarantine.value.map((item) => item.path)
  const confirmed = await promptAction(
    `回收 ${paths.length} 条隔离区记录？\n\n`
      + '回收的是**我们不再跟踪这条远程路径**；远程根上的物理字节不由 casy 拥有。\n'
      + '请把候选清单原样贴进来确认：',
    '回收隔离区记录',
    { inputPlaceholder: `原样输入：${paths.join(', ')}`, confirmButtonText: '下一步', cancelButtonText: '取消' },
    { failureHint: '候选清单确认框未能打开，本次未回收，请重试' },
  )
  if (confirmed === null) return
  if (confirmed !== paths.join(', ')) {
    ElMessage.warning('候选清单不匹配：取消。宁可多问一次，不要删错。')
    return
  }
  const operationId = await promptAction(
    '关联哪一条操作批次？批次必须已计划好（planned），且当事人不能是执行者本人。',
    '操作批次',
    { inputPlaceholder: 'operation id', confirmButtonText: '回收', cancelButtonText: '取消' },
    { failureHint: '操作批次输入框未能打开，本次未回收，请重试' },
  )
  if (operationId === null) return
  if (!operationId) {
    ElMessage.warning('回收必须关联一条审批过的批次')
    return
  }
  const res = await dossier.reclaimQuarantined(
    rootId.value,
    paths,
    actor.value.trim(),
    operationId,
  )
  if (!res.ok) {
    reportError(res, '回收失败')
    return
  }
  ElMessage.success(`回收了 ${res.data ?? 0} 条记录。`)
  await loadAll()
}

async function pauseAutoSync() {
  const reason = await promptAction(
    '暂停这个根的**自动**同步？显式的人发起的同步不受影响。',
    '暂停自动同步',
    { inputPlaceholder: '例如：检出其他同步软件的冲突副本，先停自动同步', confirmButtonText: '暂停', cancelButtonText: '取消' },
    { failureHint: '暂停理由输入框未能打开，本次未暂停，请重试' },
  )
  if (reason === null) return
  if (!reason) {
    ElMessage.warning('暂停必须写理由')
    return
  }
  const res = await dossier.pauseAutoSync(rootId.value, reason)
  if (!res.ok) {
    reportError(res, '暂停失败')
    return
  }
  autoSync.value = res.data
  ElMessage.success('已暂停自动同步。别人的冲突件一个都没动。')
}

async function resumeAutoSync() {
  const reason = await promptAction(
    '恢复自动同步？也要写理由——「为什么不暂停了」一样是要回答的问题。',
    '恢复自动同步',
    { inputPlaceholder: '例如：已与同步软件负责人确认', confirmButtonText: '恢复', cancelButtonText: '取消' },
    { failureHint: '恢复理由输入框未能打开，本次未恢复，请重试' },
  )
  if (reason === null) return
  if (!reason) {
    ElMessage.warning('恢复必须写理由')
    return
  }
  const res = await dossier.resumeAutoSync(rootId.value, reason)
  if (!res.ok) {
    reportError(res, '恢复失败')
    return
  }
  autoSync.value = res.data
  ElMessage.success('已恢复自动同步。')
}

onMounted(async () => {
  // syncDimensions 与五个 loader 互不依赖。原来一个 Promise.all 全串在一起：
  // dossier 在插件系统就绪前是 undefined 时，`dossier.syncDimensions()`
  // 同步抛出 → 整个 onMounted 拒绝 → loadAll 永远不跑，页面只剩骨架。
  const [dimensionsResult] = await Promise.all([
    dossier.syncDimensions().catch(() => ({ ok: false, error: '维度说明读取失败' })),
    loadRoots(),
  ])
  dimensions.value = dimensionsResult.ok ? dimensionsResult.data : null
  await loadAll()
})
</script>

<template>
  <div class="dossier-sync">
    <header class="dossier-header">
      <div>
        <h1>远程同步</h1>
        <p class="dossier-subtitle">
          <strong>同步 = 集合差分 + 传输 + 日志，不做冲突解决</strong>（不变量 15）。
          没有「本地赢」或「远程赢」：同路径不同哈希时两侧各记一条，谁也不覆盖谁，人的裁决走提案。
          <strong>删除不传播</strong>（不变量 16）：本地删除不产生远程删除；远程删除进隔离区，可恢复。
        </p>
      </div>
      <div class="dossier-spec-bar">
        <el-button size="small" :loading="busy === 'recover'" @click="recover">崩溃恢复</el-button>
        <el-button size="small" :loading="busy === 'refresh'" @click="refresh">刷新远程状态</el-button>
      </div>
    </header>

    <el-alert
      v-if="loadError"
      type="error"
      :closable="false"
      show-icon
      title="读取失败——下面的列表是空的，不是「远程空了」"
      class="dossier-alert"
    >
      {{ loadError }}
    </el-alert>

    <!-- 不变量 9：离线不是删除。这个横幅必须能和"零个文件"区分开。 -->
    <el-alert
      v-if="refreshReport && refreshReport.rootOffline"
      type="warning"
      :closable="false"
      show-icon
      title="根不可达：未观测、未改动任何远程状态"
      class="dossier-alert"
    >
      一次 SMB 瞬断不该让一百个文件进隔离区。离线<strong>不是</strong>删除——
      什么都没学到的时候，什么都不改。
    </el-alert>

    <section class="dossier-panel">
      <h2>根与操作者</h2>
      <div class="dossier-spec-bar">
        <el-select v-model="rootId" size="small" style="width: 260px" placeholder="本地根" @change="loadAll">
          <el-option
            v-for="root in localRoots"
            :key="root.id"
            :label="`${root.uri}（${root.kind}）`"
            :value="root.id"
          />
        </el-select>
        <el-input v-model="actor" size="small" style="width: 140px" placeholder="操作者（你）" />
        <el-select v-model="direction" size="small" style="width: 160px">
          <el-option
            v-for="(label, value) in DIRECTION_LABELS"
            :key="value"
            :label="label"
            :value="value"
          />
        </el-select>
        <el-input v-model="subPath" size="small" style="width: 180px" placeholder="只同步这个子目录（可空）" />
        <el-checkbox v-model="forceRehash">重算所有哈希（流量更贵）</el-checkbox>
        <el-button size="small" type="primary" :loading="busy === 'plan'" @click="planSync">
          差分
        </el-button>
      </div>

      <el-alert
        v-if="autoSync && autoSync.paused"
        type="warning"
        :closable="false"
        show-icon
        title="这个根的自动同步已暂停"
        class="dossier-alert"
      >
        {{ autoSync.reason || '未记理由' }}
        <div class="dossier-hint">暂停的是「自动」；你现在发起的同步是显式的，不受影响。</div>
      </el-alert>
      <!-- 读不到自动同步状态 ≠ 没暂停。这里必须把两种情况分开说。 -->
      <el-alert
        v-else-if="autoSyncError"
        type="error"
        :closable="false"
        show-icon
        title="自动同步状态读取失败"
        class="dossier-alert"
      >
        {{ autoSyncError }}
        <div class="dossier-hint">
          这个根可能已被暂停而这里看不出来。恢复/暂停按钮仍然可用，发起的同步是显式的。
        </div>
      </el-alert>
      <div class="dossier-spec-bar">
        <el-button size="small" :disabled="!rootId || !actor" @click="pauseAutoSync">暂停自动同步</el-button>
        <el-button size="small" :disabled="!rootId || !actor" @click="resumeAutoSync">恢复自动同步</el-button>
        <span v-if="remoteRoots.length === 0" class="dossier-dim">
          还没有登记 remote 根。同步需要人显式指定镜像到哪，不按 kind 猜。
        </span>
      </div>
    </section>

    <!-- 刷新时机：这个界面要把流量成本说清，否则用户会以为"同步"是免费的。 -->
    <section class="dossier-panel">
      <h2>远程状态缓存怎么刷新</h2>
      <p class="dossier-hint">
        <code>dossier_remote_state</code> 是<strong>上次观测的缓存</strong>，不是事实源；远程根本身才是。
        刷新是<strong>按路径增量</strong>的：
      </p>
      <ol class="dossier-rules">
        <li>走一次目录遍历（只 <code>stat</code>，不读字节）——这一步躲不掉，不列目录就发现不了远程新增。</li>
        <li><code>size</code> + <code>mtime</code> 与库里相同 → <strong>直接复用库里那份哈希，一个字节都不读</strong>。</li>
        <li>只有 stat 变了、或这条路径库里没有，才真算哈希。</li>
        <li>可以用上面的「只同步这个子目录」收窄范围；<strong>范围外的记录一条都不动</strong>。</li>
        <li>连续 {{ dimensions?.remoteMissConfirmations ?? 2 }} 次观测都缺，才判定远程删除并进隔离区。</li>
      </ol>
      <p class="dossier-hint">
        代价：<code>size</code>+<code>mtime</code> 没变但内容变了（有人原地改回同样大小）会被漏掉。
        这是刻意的取舍——mtime 不变的原地改写极少，而全量重哈希的流量成本是实的。
        真要核准时勾「重算所有哈希」。
      </p>
      <div v-if="refreshReport && !refreshReport.rootOffline" class="dossier-stats">
        <el-tag size="small" type="info">观测 {{ refreshReport.observed }}</el-tag>
        <el-tag size="small" type="success">复用哈希 {{ refreshReport.reusedHash }}（未读字节）</el-tag>
        <el-tag size="small" type="warning">重算哈希 {{ refreshReport.rehashed }}</el-tag>
        <el-tag size="small" type="danger">进隔离区 {{ refreshReport.quarantined }}</el-tag>
        <el-tag v-if="refreshReport.missing" size="small">暂缺未判定 {{ refreshReport.missing }}</el-tag>
        <el-tag v-if="refreshReport.restored" size="small" type="success">又出现了 {{ refreshReport.restored }}</el-tag>
        <el-tag v-if="refreshReport.outOfScopeUntouched" size="small">
          范围外未动 {{ refreshReport.outOfScopeUntouched }}
        </el-tag>
      </div>
    </section>

    <section v-if="plan" class="dossier-panel">
      <h2>差分结果</h2>
      <div class="dossier-stats">
        <el-tag size="small" type="warning">待推送 {{ plan.pushCount }}</el-tag>
        <el-tag size="small" type="info">仅远程有 {{ plan.pullCandidateCount }}</el-tag>
        <el-tag size="small">同哈希不同路径 {{ plan.sameBlobTwoPathsCount }}</el-tag>
        <el-tag size="small" type="danger">同路径不同哈希 {{ plan.samePathTwoBlobsCount }}</el-tag>
        <el-tag size="small" type="success">已一致 {{ plan.inSyncCount }}</el-tag>
        <el-tag v-if="plan.localDeletedRemotePresentCount" size="small">
          本地已删、远程仍在 {{ plan.localDeletedRemotePresentCount }}
        </el-tag>
      </div>
      <p class="dossier-hint">
        「本地已删、远程仍在」<strong>不</strong>被列成待拉取——那是请人把刚删掉的东西再下一遍。
        它报出来只是为了让你看见远程还有什么。
      </p>

      <el-table :data="plan.items" size="small" max-height="320">
        <el-table-column label="差分结果" min-width="240">
          <template #default="{ row }">
            <el-tag size="small" :type="row.kind === 'same_path_two_blobs' ? 'danger' : 'info'">
              {{ KIND_LABELS[row.kind] || row.kind }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="侧" width="80">
          <template #default="{ row }">
            <el-tag size="small" :type="row.side === 'local' ? 'primary' : 'warning'">
              {{ row.side === 'local' ? '本地' : '远程' }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="路径" min-width="260" show-overflow-tooltip>
          <template #default="{ row }">
            <div>{{ row.path }}</div>
            <div v-if="row.otherPath" class="dossier-dim dossier-mono">对面：{{ row.otherPath }}</div>
          </template>
        </el-table-column>
        <el-table-column label="归属" width="180">
          <template #default="{ row }">
            <span v-if="row.attribution === 'casy'">casy 介入（{{ row.actor || '未记' }}）</span>
            <span v-else-if="row.attribution === 'remote_unknown'" class="dossier-warn-text">
              远程手改，修改者<strong>未知</strong>
            </span>
            <span v-else class="dossier-dim">—</span>
          </template>
        </el-table-column>
        <el-table-column label="内容" width="150">
          <template #default="{ row }">
            <span class="dossier-mono dossier-dim">{{ (row.blobSha256 || '').slice(0, 12) || '—' }}</span>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">两侧完全一致，没有任何待处理项。</span>
        </template>
      </el-table>

      <div class="dossier-spec-bar">
        <el-button size="small" type="primary" :loading="busy === 'run'" @click="runSync">
          执行这个批次
        </el-button>
        <span class="dossier-dim">
          只处理 phase='planned' 的项，所以中途被打断后重跑同一个批次就是续传。
        </span>
      </div>
    </section>

    <section v-if="runReport" class="dossier-panel">
      <h2>执行结果</h2>
      <el-alert
        v-if="runReport.failed > 0"
        type="error"
        :closable="false"
        show-icon
        :title="`${runReport.failed} 项失败，批次停在 ${runReport.state}`"
        class="dossier-alert"
      >
        <div v-for="reason in runReport.failureReasons" :key="reason" class="dossier-mono">{{ reason }}</div>
      </el-alert>
      <div class="dossier-stats">
        <el-tag size="small" type="success">已传输 {{ runReport.transferredFiles }} 个 / {{ runReport.transferredBytes }} 字节</el-tag>
        <el-tag size="small" type="info">仅记录未拉取 {{ runReport.recordedOnly }}</el-tag>
        <el-tag size="small">两条位置记录都留 {{ runReport.twoLocationsKept }}</el-tag>
        <el-tag size="small" type="danger">同路径不同哈希（未覆盖）{{ runReport.diverged }}</el-tag>
        <el-tag size="small" type="warning">本地删除未传播 {{ runReport.localDeletionsNotPropagated }}</el-tag>
      </div>
      <p class="dossier-hint">{{ runReport.note }}</p>
    </section>

    <section class="dossier-panel">
      <h2>隔离区（{{ quarantinedCount }}）</h2>
      <p class="dossier-hint">
        判定为<strong>远程删除</strong>的路径。原路径与 blob 映射都留着，所以<strong>可恢复</strong>。
        「远程删除」的判定门槛是连续 {{ dimensions?.remoteMissConfirmations ?? 2 }} 次观测都缺——
        缺一次只记 <code>missing</code>，什么都不做。
      </p>
      <div class="dossier-spec-bar">
        <el-button
          size="small"
          type="danger"
          :disabled="!quarantinedCount || !actor"
          @click="reclaimQuarantined"
        >
          回收隔离区记录（更高权限）
        </el-button>
        <span class="dossier-dim">要原样确认候选清单 + 一条审批过的批次 + 执行者不是批次提出人。</span>
      </div>
      <el-table :data="quarantine" size="small" max-height="280">
        <el-table-column label="路径" min-width="280" show-overflow-tooltip>
          <template #default="{ row }">{{ row.path }}</template>
        </el-table-column>
        <el-table-column label="内容身份" width="170">
          <template #default="{ row }">
            <span v-if="row.recoverable" class="dossier-mono dossier-dim">{{ (row.blobSha256 || '').slice(0, 12) }}</span>
            <el-tag v-else size="small" type="danger">无 blob 映射，内容找不回</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="从何时开始缺" width="170">
          <template #default="{ row }">{{ row.missingSince || '未登记' }}</template>
        </el-table-column>
        <el-table-column label="进隔离区" width="170">
          <template #default="{ row }">{{ row.quarantinedAt || '未登记' }}</template>
        </el-table-column>
        <el-table-column label="理由" min-width="200" show-overflow-tooltip>
          <template #default="{ row }">{{ row.quarantineReason || '未登记' }}</template>
        </el-table-column>
        <el-table-column label="操作" width="120">
          <template #default="{ row }">
            <el-button size="small" link :disabled="!actor" @click="restoreQuarantined(row)">恢复</el-button>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">隔离区是空的。</span>
        </template>
      </el-table>
    </section>

    <section class="dossier-panel">
      <h2>远程观测到的路径（{{ remoteState.length }}）</h2>
      <div class="dossier-stats dossier-mb">
        <el-tag size="small" type="success">
          在 {{ remoteState.filter((entry) => entry.state === 'present').length }}
        </el-tag>
        <el-tag size="small">
          暂缺 {{ remoteState.filter((entry) => entry.state === 'missing').length }}
        </el-tag>
        <el-tag size="small" type="danger">
          隔离区 {{ remoteState.filter((entry) => entry.state === 'quarantined').length }}
        </el-tag>
      </div>
      <el-table :data="remoteState" size="small" max-height="320">
        <el-table-column label="路径" min-width="320" show-overflow-tooltip>
          <template #default="{ row }">
            <span class="dossier-mono">{{ row.path }}</span>
          </template>
        </el-table-column>
        <el-table-column label="状态" width="130">
          <template #default="{ row }">
            <el-tag
              size="small"
              :type="row.state === 'present' ? 'success' : row.state === 'quarantined' ? 'danger' : 'warning'"
            >
              {{ STATE_LABELS[row.state] || row.state }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="内容身份" width="170">
          <template #default="{ row }">
            <span class="dossier-mono dossier-dim">{{ (row.blobSha256 || '').slice(0, 12) || '未算哈希' }}</span>
          </template>
        </el-table-column>
        <el-table-column label="大小" width="110">
          <template #default="{ row }">{{ row.size ?? '—' }}</template>
        </el-table-column>
        <el-table-column label="远程 mtime" width="150">
          <template #default="{ row }">
            <span class="dossier-dim">{{ row.mtimeMs ?? '未登记' }}</span>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">还没有观测记录。点「刷新远程状态」开始。</span>
        </template>
      </el-table>
    </section>

    <section v-if="recovery" class="dossier-panel">
      <h2>崩溃恢复</h2>
      <p class="dossier-hint">{{ recovery.note }}</p>
      <div class="dossier-stats">
        <el-tag size="small" :type="recovery.interruptedJobs.length ? 'warning' : 'success'">
          被打断的批次 {{ recovery.interruptedJobs.length }}
        </el-tag>
        <el-tag size="small" type="success">核验通过 {{ recovery.reverified }}</el-tag>
        <el-tag size="small" type="warning">重排重传 {{ recovery.requeued }}</el-tag>
        <el-tag size="small">孤儿临时文件 {{ recovery.orphanTempsRemoved }}/{{ recovery.orphanTemps.length }}</el-tag>
      </div>
      <p class="dossier-hint">
        只清我们自己前缀（<code>.casy-sync-*.tmp</code>）的临时文件。别人的冲突件一概不碰。
      </p>
    </section>

    <section class="dossier-panel">
      <h2>同步批次（{{ jobs.length }}）</h2>
      <el-table :data="jobs" size="small" max-height="240">
        <el-table-column label="批次" min-width="220">
          <template #default="{ row }">
            <span class="dossier-mono">{{ row.id }}</span>
          </template>
        </el-table-column>
        <el-table-column label="方向" width="150">
          <template #default="{ row }">{{ DIRECTION_LABELS[row.direction] || row.direction }}</template>
        </el-table-column>
        <el-table-column label="状态" width="150">
          <template #default="{ row }">
            <el-tag
              size="small"
              :type="row.state === 'completed' ? 'success' : row.state === 'needs_recovery' ? 'danger' : 'warning'"
            >
              {{ row.state }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="操作者" width="110">
          <template #default="{ row }">{{ row.actor || '未记' }}</template>
        </el-table-column>
        <el-table-column label="开始" width="170">
          <template #default="{ row }">{{ row.createdAt || '未登记' }}</template>
        </el-table-column>
        <el-table-column label="结束" width="170">
          <template #default="{ row }">
            <span v-if="row.finishedAt">{{ row.finishedAt }}</span>
            <el-tag v-else size="small" type="warning">未结束（可恢复）</el-tag>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">还没有同步批次。</span>
        </template>
      </el-table>
    </section>

    <!-- 同步 ≠ 备份。这句话必须出现在同步界面上，因为"以为配了同步就有了备份"
         这个误解正是在这里发生的。 -->
    <el-alert type="warning" :closable="false" show-icon title="同步不是备份" class="dossier-alert">
      <p>
        <strong>同步是持续镜像，镜像被删就是没了；备份是时间点可恢复，不会。</strong>
        对端把文件删掉，这边看到的也是「没有了」——本地那份也没了的话，同步救不回来。
        要时间点可恢复，去
        <router-link to="/dossier/snapshot">快照与备份</router-link>
        建归档副本。
      </p>
    </el-alert>

    <el-alert type="info" :closable="false" show-icon title="其他同步软件的产物" class="dossier-alert">
      <p>
        检出 <code>.sync-conflict-</code> 等<strong>确定无疑</strong>的标记时：告警并暂停该根的
        <strong>自动</strong>同步，<strong>不干预、不清理、不删除、不改名</strong>——那是别人的文件。
      </p>
      <div v-if="dimensions" class="dossier-stats">
        <el-tag v-for="marker in dimensions.foreignSyncMarkers" :key="marker.marker" size="small">
          {{ marker.marker }}：{{ marker.meaning }}
        </el-tag>
      </div>
      <p class="dossier-hint">
        Dropbox 的「冲突副本」在中文系统里叫「（冲突的副本）」、英文里叫「(conflicted copy)」，
        按名字匹配会漏，所以不列。漏报的代价是「没暂停自动同步」；误报的代价是
        「把用户文件当成冲突件并在界面上报警」——后者更难看。
      </p>
    </el-alert>
  </div>
</template>

<style scoped>
.dossier-sync {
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

.dossier-warn-text {
  color: var(--el-color-warning);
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
  font-size: 13px;
}

.dossier-panel h2 {
  margin: 0 0 8px;
  font-size: 15px;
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
</style>
