<!--
  M3.4 结构快照与归档副本。

  设计依据：实施计划 §8 M3.4；设计文档 §2 不变量 9 / 16 / 19。

  这个界面最要紧的一件事：**把「同步」和「备份」拆开给人看。**

  | | 同步（另一个界面） | 这里的归档副本 |
  |---|---|---|
  | 性质 | 持续镜像 | 时间点可恢复 |
  | 对端删了 | 这边看到的也是「没有了」 | 归档里那份还在，能找回来 |
  | 频率 | 频繁、轻 | 按策略、重 |

  用户分不清这两件事，恰恰是这个功能最容易被误用的地方：以为配了同步
  就等于有了备份，于是放心删本地，然后两边一起没。所以顶部那句话不是
  宣传语，是防误用说明。

  另外两件事：

  1. **结构快照 ≠ 归档副本。** 前者是 git 式的（目录结构 + 元数据，轻、
     频繁、可 diff 可回放），后者是 append-only 式的（字节的防销毁副本，
     重、按策略）。界面分成两栏，不合成一个「备份」功能。
  2. **逻辑删除 ≠ 物理回收。** 逻辑删除只改记录状态，物理文件仍在；
     物理回收走一条权限更高的独立路径（要审批过的批次、要没有生效 pin）。
     这两个按钮故意不放在一起。
-->
<script setup>
import { ref, computed, onMounted } from 'vue'
import { useRouter } from 'vue-router'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'
import { confirmAction, promptAction } from '../../../shared/composables/useConfirmAction'

const router = useRouter()
const dossier = casyContext.dossier

const dimensions = ref(null)
const roots = ref([])
const rootId = ref('')
const actor = ref('')
const snapshotNote = ref('')
const archiveRoot = ref('')

const snapshots = ref([])
const entries = ref([])
/** 当前正在看哪一版快照的条目。 */
const viewingSnapshotId = ref('')
/** 被勾选要建归档副本的条目。 */
const selected = ref([])
const diff = ref(null)
const fromSnapshotId = ref('')
const toSnapshotId = ref('')
const archiveCopies = ref([])
const archiveReport = ref(null)

const busy = ref('')
const loadError = ref('')

const CHANGE_LABELS = {
  added: '新增',
  removed: '没了',
  modified: '改了',
  unchanged: '没变',
  moved: '挪地方了',
}

const rootById = computed(() => {
  const map = {}
  for (const root of roots.value) map[root.id] = root
  return map
})
const currentRoot = computed(() => rootById.value[rootId.value] || null)
/** 登记根的 uri 在入库时已规范成绝对路径，所以直接拼。 */
const rootUri = computed(() => (currentRoot.value ? currentRoot.value.uri : ''))
const selectedEntries = computed(() =>
  entries.value.filter((entry) => selected.value.includes(entry.path)),
)
const archiveableEntries = computed(() =>
  selectedEntries.value.filter((entry) => entry.blobSha256),
)

function reportError(res, fallback) {
  const message = (res && res.error) || fallback
  ElMessage.error(message)
  return message
}

/**
 * 三个 loader 的请求序号。
 *
 * `main.js` 不等 `initializePluginSystem()` 就 mount，而本文件顶部
 * `const dossier = casyContext.dossier` 会在窗口期内把 **undefined** 存下来——
 * context.ts 的 Proxy 对缺失服务返回 undefined 而不抛。之后这个实例每次
 * 调用都抛 TypeError。这些 loader 原来只判 `!res.ok`、不接拒绝，
 * 于是 `onMounted` 里的 `Promise.all` 一抛，整页空白且没有原因。
 *
 * 只补错误处理与请求序号：不改任何 IPC 入参出参，不改任何业务判定，
 * 快照 / 归档副本 / 逻辑删除（不变量 16、18）的语义全部保持原样。
 */
let rootsSeq = 0
let snapshotsSeq = 0
let archiveSeq = 0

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
    if (!rootId.value && roots.value.length > 0) {
      rootId.value = roots.value[0].id
    }
  } catch (e) {
    if (request !== rootsSeq) return
    loadError.value = e instanceof Error ? e.message : '读取根列表失败'
  }
}

async function loadAll() {
  if (!rootId.value) return
  await Promise.all([
    loadSnapshots().catch(() => {}),
    loadArchiveCopies().catch(() => {}),
  ])
}

async function loadSnapshots() {
  if (!rootId.value) return
  const request = ++snapshotsSeq
  try {
    const res = await dossier.listSnapshots(rootId.value)
    if (request !== snapshotsSeq) return
    if (!res.ok) {
      loadError.value = reportError(res, '读取快照列表失败')
      return
    }
    snapshots.value = res.data || []
    // 默认对比「上一版 → 最新版」：这正是"这次整理改了什么"。
    if (!toSnapshotId.value && snapshots.value.length > 0) {
      toSnapshotId.value = snapshots.value[0].id
      fromSnapshotId.value = snapshots.value[1] ? snapshots.value[1].id : ''
    }
  } catch (e) {
    if (request !== snapshotsSeq) return
    loadError.value = e instanceof Error ? e.message : '读取快照列表失败'
  }
}

async function loadArchiveCopies() {
  if (!rootId.value) return
  const request = ++archiveSeq
  try {
    const res = await dossier.listArchiveCopies(rootId.value)
    if (request !== archiveSeq) return
    archiveCopies.value = res.ok ? res.data || [] : []
  } catch (e) {
    if (request !== archiveSeq) return
    archiveCopies.value = []
    loadError.value = e instanceof Error ? e.message : '读取归档副本失败'
  }
}

/** 看某一版的全部条目。 */
async function viewSnapshot(snapshot) {
  busy.value = 'entries'
  try {
    const res = await dossier.loadSnapshotEntries(snapshot.id)
    if (!res.ok) {
      reportError(res, '读取快照条目失败')
      return
    }
    entries.value = res.data || []
    viewingSnapshotId.value = snapshot.id
    selected.value = []
  } finally {
    busy.value = ''
  }
}

/** 拍一版新快照。只读 NAS：size+mtime 没变的路径一个字节都不读。 */
async function captureSnapshot() {
  if (!rootId.value) {
    ElMessage.warning('先选一个根')
    return
  }
  if (!actor.value.trim()) {
    ElMessage.warning('请先填操作者——快照要能说清是谁拍的')
    return
  }
  busy.value = 'capture'
  try {
    const res = await dossier.captureSnapshot(
      rootId.value,
      actor.value.trim(),
      snapshotNote.value.trim() || undefined,
    )
    if (!res.ok) {
      reportError(res, '拍快照失败')
      return
    }
    ElMessage.success(
      `已拍第 ${res.data.entryCount} 条：新增 ${res.data.added}、没了 ${res.data.removed}、`
        + `改了 ${res.data.modified}、挪地方 ${res.data.moved}`,
    )
    snapshotNote.value = ''
    await loadSnapshots()
  } finally {
    busy.value = ''
  }
}

/** 对比两版，回答「这次整理改了什么」。 */
async function runDiff() {
  if (!toSnapshotId.value) {
    ElMessage.warning('先选要看到哪一版')
    return
  }
  busy.value = 'diff'
  try {
    const res = await dossier.diffSnapshots(fromSnapshotId.value || null, toSnapshotId.value)
    if (!res.ok) {
      reportError(res, '对比失败')
      return
    }
    diff.value = res.data
    if (res.data.blobSetIdentical) {
      ElMessage.success('内容集合没变：只有位置或元数据变了，不必补做归档副本。')
    } else {
      ElMessage.warning('内容集合变了：归档副本需要按新集合补做。')
    }
  } finally {
    busy.value = ''
  }
}

function toggleEntry(path) {
  const index = selected.value.indexOf(path)
  if (index >= 0) {
    selected.value.splice(index, 1)
  } else {
    selected.value.push(path)
  }
}

function selectAllArchiveable() {
  selected.value = archiveableEntries.value.map((entry) => entry.path)
}

/**
 * 建归档副本。
 *
 * 二次确认里要把两件事说清：**这是备份，不是同步**；以及物理位置——因为
 * 归档位置写错（写进登记根）会让"备份"本身变成要被备份的新内容。
 */
async function createArchiveCopies() {
  if (!archiveableEntries.value.length) {
    ElMessage.warning('先勾选至少一条有内容指纹的条目')
    return
  }
  if (!archiveRoot.value.trim()) {
    ElMessage.warning('先填归档位置——不能落在任何登记根之内')
    return
  }
  if (!actor.value.trim()) {
    ElMessage.warning('请先填操作者')
    return
  }
  const count = archiveableEntries.value.length
  const ok = await confirmAction(
    `把 ${count} 条内容的副本建到「${archiveRoot.value.trim()}」？\n\n`
      + '**这是备份，不是同步。** 归档位置不得落在任何登记根之内。\n'
      + '已经有一份且复核实测哈希一致的会跳过，不重传。',
    '建归档副本',
    { confirmButtonText: '建', cancelButtonText: '取消', type: 'warning' },
    { failureHint: '确认框未能打开，本次未建归档副本，请重试' },
  )
  if (!ok) return
  busy.value = 'archive'
  try {
    const sources = archiveableEntries.value.map((entry) => [
      entry.blobSha256,
      `${rootUri.value}/${entry.path}`,
    ])
    const res = await dossier.createArchiveCopies(
      rootId.value,
      archiveRoot.value.trim(),
      sources,
      actor.value.trim(),
    )
    if (!res.ok) {
      reportError(res, '建归档副本失败')
      return
    }
    archiveReport.value = res.data
    ElMessage.success(
      `请求 ${res.data.requested}：真传 ${res.data.copied}、已有 ${res.data.alreadyPresent}、`
        + `重做坏副本 ${res.data.repaired}、失败 ${res.data.failed}`,
    )
    await loadArchiveCopies()
  } finally {
    busy.value = ''
  }
}

/**
 * 逻辑删除一份归档副本：**物理文件仍在**。
 *
 * 这里必须把话说清楚，否则用户会以为点了"删"字节就没了——
 * 而 append-only 的全部意义就在于"字节还在"。
 */
async function logicallyDelete(copy) {
  if (!actor.value.trim()) {
    ElMessage.warning('请先填操作者——逻辑删除也要能说清是谁做的')
    return
  }
  const reason = await promptAction(
    `逻辑删除「${copy.location}」？\n\n`
      + '只把记录标记为删，**物理文件仍在**。真要删字节走另一条权限更高的路。',
    '逻辑删除归档副本',
    {
      inputPlaceholder: '例如：该内容已在别处有两份，先减一份索引',
      confirmButtonText: '逻辑删除',
      cancelButtonText: '取消',
    },
    { failureHint: '理由输入框未能打开，本次未逻辑删除，请重试' },
  )
  if (reason === null) return
  if (!reason) {
    ElMessage.warning('逻辑删除也要写理由——「为什么不索引这份了」是要回答的问题')
    return
  }
  const res = await dossier.logicallyDeleteArchiveCopy(
    rootId.value,
    copy.location,
    actor.value.trim(),
    reason,
  )
  if (!res.ok) {
    reportError(res, '逻辑删除失败')
    return
  }
  ElMessage.success('已标记为逻辑删除；物理文件仍在。')
  await loadArchiveCopies()
}

/**
 * 物理回收一份归档副本。**权限更高的独立路径**：要审批过的批次、执行者
 * 不能是批次提出人、没有生效 pin、根不是 append_only。
 *
 * 二次确认要把后果说满：这一步删的是字节，删了就真没了。
 */
async function reclaimCopy(copy) {
  if (!actor.value.trim()) {
    ElMessage.warning('请先填操作者——物理回收是权限更高的一条路，更要能说清是谁')
    return
  }
  const operationId = await promptAction(
    `**物理回收「${copy.location}」？**\n\n`
      + '这一步删的是字节本身，删了就真没了。批次必须已计划好（planned），'
      + '当事人不能是执行者本人，且该内容不能有生效 pin。',
    '物理回收归档副本',
    { inputPlaceholder: 'operation id', confirmButtonText: '回收', cancelButtonText: '取消' },
    { failureHint: '批次号输入框未能打开，本次未回收，请重试' },
  )
  if (operationId === null) return
  if (!operationId) {
    ElMessage.warning('物理回收必须关联一条审批过的批次')
    return
  }
  const res = await dossier.reclaimArchiveCopy(
    rootId.value,
    copy.location,
    actor.value.trim(),
    operationId,
  )
  if (!res.ok) {
    reportError(res, '物理回收失败')
    return
  }
  ElMessage.success('已回收。审计里留了痕。')
  await loadArchiveCopies()
}

onMounted(async () => {
  // snapshotDimensions 与三个 loader 互不依赖。原来一个 Promise.all 全串在一起：
  // dossier 在插件系统就绪前是 undefined 时，`dossier.snapshotDimensions()`
  // 同步抛出 → 整个 onMounted 拒绝 → loadAll 永远不跑，页面只剩骨架。
  // 现在四个都各自兜底，任一失败其它照常出数据，失败的走 loadError / 缺维度说明。
  const [dimensionsResult] = await Promise.all([
    dossier.snapshotDimensions().catch(() => ({ ok: false, error: '维度说明读取失败' })),
    loadRoots(),
  ])
  dimensions.value = dimensionsResult.ok ? dimensionsResult.data : null
  await loadAll()
})
</script>

<template>
  <div class="dossier-snapshot">
    <header class="dossier-header">
      <div>
        <h1>快照与备份</h1>
        <p class="dossier-subtitle">
          <strong>同步是持续镜像，镜像被删就是没了；备份是时间点可恢复，不会。</strong>
          这两个是不同能力，<router-link to="/dossier/sync">远程同步</router-link>在另一个界面。
        </p>
      </div>
      <div class="dossier-spec-bar">
        <el-button size="small" @click="router.push('/dossier/sync')">去看远程同步</el-button>
      </div>
    </header>

    <!-- 这句话是防误用说明，不是宣传语。 -->
    <el-alert type="warning" :closable="false" show-icon title="别把同步当备份" class="dossier-alert">
      <p v-if="dimensions">{{ dimensions.syncIsMirror }}</p>
      <p v-if="dimensions">{{ dimensions.backupIsPointInTime }}</p>
      <p v-if="!dimensions" class="dossier-dim">
        同步是持续镜像：对端被删，这边看到的也是「没有了」。备份是时间点可恢复：删了能从归档副本找回来。
      </p>
    </el-alert>

    <el-alert
      v-if="loadError"
      type="error"
      :closable="false"
      show-icon
      title="读取失败——下面的列表是空的，不是「没有快照」"
      class="dossier-alert"
    >
      {{ loadError }}
    </el-alert>

    <section class="dossier-panel">
      <h2>根与操作者</h2>
      <div class="dossier-spec-bar">
        <el-select v-model="rootId" size="small" style="width: 320px" placeholder="根" @change="loadAll">
          <el-option
            v-for="root in roots"
            :key="root.id"
            :label="`${root.uri}（${root.kind}）`"
            :value="root.id"
          />
        </el-select>
        <el-input v-model="actor" size="small" style="width: 140px" placeholder="操作者（你）" />
      </div>
      <p class="dossier-hint">
        拍快照只读 NAS：size+mtime 没变的路径直接复用库里那份哈希，一个字节都不读。
      </p>
    </section>

    <!-- ── 能力一：结构快照（git 式） ──────────────────────────────────── -->
    <section class="dossier-panel">
      <h2>结构快照 <span class="dossier-dim">git 式：轻、频繁、可 diff、可回放</span></h2>
      <div class="dossier-spec-bar">
        <el-input v-model="snapshotNote" size="small" style="width: 260px" placeholder="这一版的备注（可空）" />
        <el-button size="small" type="primary" :loading="busy === 'capture'" @click="captureSnapshot">
          拍一版
        </el-button>
      </div>

      <el-table :data="snapshots" size="small" max-height="240">
        <el-table-column label="时间" width="180">
          <template #default="{ row }">{{ row.createdAt || '（未知）' }}</template>
        </el-table-column>
        <el-table-column label="操作者" width="110">
          <template #default="{ row }">
            <!-- 未知留空：没有证据就不猜是谁。 -->
            <span v-if="row.actor">{{ row.actor }}</span>
            <span v-else class="dossier-dim">未知</span>
          </template>
        </el-table-column>
        <el-table-column label="备注" min-width="140">
          <template #default="{ row }">
            <span v-if="row.note">{{ row.note }}</span>
            <span v-else class="dossier-dim">—</span>
          </template>
        </el-table-column>
        <el-table-column label="条目" width="80" prop="entryCount" />
        <el-table-column label="新增" width="70" prop="added" />
        <el-table-column label="没了" width="70" prop="removed" />
        <el-table-column label="改了" width="70" prop="modified" />
        <el-table-column label="挪地方" width="80" prop="moved" />
        <el-table-column label="内容指纹" width="120">
          <template #default="{ row }">
            <span v-if="row.blobSetFingerprint" class="dossier-mono">{{ row.blobSetFingerprint.slice(0, 10) }}</span>
            <span v-else class="dossier-dim">（未算）</span>
          </template>
        </el-table-column>
        <el-table-column label="看条目" width="90">
          <template #default="{ row }">
            <el-button size="small" link :loading="busy === 'entries'" @click="viewSnapshot(row)">
              {{ viewingSnapshotId === row.id ? '正在看' : '看' }}
            </el-button>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">还没有快照。拍一版，之后每次整理都能对比出改了什么。</span>
        </template>
      </el-table>

      <h3 class="dossier-subhead">回放：这次整理改了什么</h3>
      <div class="dossier-spec-bar">
        <el-select v-model="fromSnapshotId" size="small" style="width: 220px" placeholder="从这一版（留空 = 与「空」比）" clearable>
          <el-option
            v-for="snapshot in snapshots"
            :key="snapshot.id"
            :label="`${snapshot.createdAt || snapshot.id}（${snapshot.note || '无备注'}）`"
            :value="snapshot.id"
          />
        </el-select>
        <el-select v-model="toSnapshotId" size="small" style="width: 220px" placeholder="看到这一版">
          <el-option
            v-for="snapshot in snapshots"
            :key="snapshot.id"
            :label="`${snapshot.createdAt || snapshot.id}（${snapshot.note || '无备注'}）`"
            :value="snapshot.id"
          />
        </el-select>
        <el-button size="small" type="primary" :loading="busy === 'diff'" @click="runDiff">对比</el-button>
      </div>

      <div v-if="diff" class="dossier-stats dossier-mb">
        <el-tag size="small" type="success">新增 {{ diff.added.length }}</el-tag>
        <el-tag size="small" type="danger">没了 {{ diff.removed.length }}</el-tag>
        <el-tag size="small" type="warning">改了 {{ diff.modified.length }}</el-tag>
        <el-tag size="small" type="info">挪地方 {{ diff.moved.length }}</el-tag>
        <el-tag size="small">没变 {{ diff.unchangedCount }}</el-tag>
        <el-tag size="small" :type="diff.blobSetIdentical ? 'info' : 'warning'">
          {{ diff.blobSetIdentical ? '内容集合一致：不必补做归档副本' : '内容集合变了：归档副本要补做' }}
        </el-tag>
      </div>
      <p v-if="diff" class="dossier-hint">{{ diff.note }}</p>

      <el-table v-if="diff" :data="[...diff.added, ...diff.removed, ...diff.modified, ...diff.moved]" size="small" max-height="260">
        <el-table-column label="路径" min-width="260">
          <template #default="{ row }">
            <span class="dossier-mono">{{ row.path }}</span>
            <span v-if="row.fromPath" class="dossier-dim"> ← 从 {{ row.fromPath }} 挪来</span>
          </template>
        </el-table-column>
        <el-table-column label="变更" width="110">
          <template #default="{ row }">
            <el-tag size="small" :type="row.change === 'removed' ? 'danger' : row.change === 'modified' ? 'warning' : 'success'">
              {{ CHANGE_LABELS[row.change] || row.change }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="内容指纹" width="130">
          <template #default="{ row }">
            <span v-if="row.blobSha256" class="dossier-mono">{{ row.blobSha256.slice(0, 10) }}</span>
            <span v-else class="dossier-dim">（未知）</span>
          </template>
        </el-table-column>
      </el-table>
    </section>

    <!-- ── 能力二：归档副本（append-only 式） ──────────────────────────── -->
    <section class="dossier-panel">
      <h2>归档副本 <span class="dossier-dim">append-only 式：重、按策略、时间点可恢复</span></h2>

      <div class="dossier-spec-bar">
        <el-input v-model="archiveRoot" size="small" style="width: 320px" placeholder="归档位置（绝对路径，不得落在登记根内）" />
        <el-button size="small" :disabled="!archiveableEntries.length" @click="selectAllArchiveable">
          全选可归档的（{{ archiveableEntries.length }}）
        </el-button>
        <el-button
          size="small"
          type="primary"
          :loading="busy === 'archive'"
          :disabled="!archiveableEntries.length"
          @click="createArchiveCopies"
        >
          建归档副本（{{ selectedEntries.length }}）
        </el-button>
      </div>
      <p class="dossier-hint">
        归档位置不能落在任何登记根之内——否则这个根下一次快照会把归档件当成正主扫一遍，
        「给内容做备份」这个动作本身又制造了要被备份的新内容。
      </p>

      <el-table :data="entries" size="small" max-height="260">
        <el-table-column width="44">
          <template #default="{ row }">
            <el-checkbox
              :model-value="selected.includes(row.path)"
              :disabled="!row.blobSha256"
              @change="toggleEntry(row.path)"
            />
          </template>
        </el-table-column>
        <el-table-column label="路径" min-width="240">
          <template #default="{ row }"><span class="dossier-mono">{{ row.path }}</span></template>
        </el-table-column>
        <el-table-column label="变更" width="100">
          <template #default="{ row }">
            <el-tag size="small">{{ CHANGE_LABELS[row.change] || row.change }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="大小" width="100">
          <template #default="{ row }">
            <span v-if="row.size !== null && row.size !== undefined">{{ row.size }}</span>
            <span v-else class="dossier-dim">（未知）</span>
          </template>
        </el-table-column>
        <el-table-column label="内容指纹" width="130">
          <template #default="{ row }">
            <span v-if="row.blobSha256" class="dossier-mono">{{ row.blobSha256.slice(0, 10) }}</span>
            <span v-else class="dossier-dim">（没有指纹：不可归档）</span>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">先在上面「看」一版快照，再勾选要归档的条目。</span>
        </template>
      </el-table>

      <div v-if="archiveReport" class="dossier-stats dossier-mb">
        <el-tag size="small">请求 {{ archiveReport.requested }}</el-tag>
        <el-tag size="small" type="success">真传 {{ archiveReport.copied }}</el-tag>
        <el-tag size="small" type="info">已有 {{ archiveReport.alreadyPresent }}</el-tag>
        <el-tag size="small" type="warning">重做坏副本 {{ archiveReport.repaired }}</el-tag>
        <el-tag size="small" :type="archiveReport.failed ? 'danger' : 'info'">失败 {{ archiveReport.failed }}</el-tag>
        <el-tag size="small">{{ archiveReport.transferredBytes }} 字节</el-tag>
      </div>
      <p v-if="archiveReport && archiveReport.failureReasons.length" class="dossier-warn-text">
        {{ archiveReport.failureReasons.join('；') }}
      </p>

      <h3 class="dossier-subhead">已有的归档副本</h3>
      <el-table :data="archiveCopies" size="small" max-height="280">
        <el-table-column label="位置" min-width="280">
          <template #default="{ row }"><span class="dossier-mono">{{ row.location }}</span></template>
        </el-table-column>
        <el-table-column label="传输方式" width="110" prop="transport" />
        <el-table-column label="大小" width="90">
          <template #default="{ row }">
            <span v-if="row.size !== null && row.size !== undefined">{{ row.size }}</span>
            <span v-else class="dossier-dim">（未知）</span>
          </template>
        </el-table-column>
        <el-table-column label="复核哈希" width="130">
          <template #default="{ row }">
            <span v-if="row.verifiedSha256" class="dossier-mono">{{ row.verifiedSha256.slice(0, 10) }}</span>
            <span v-else class="dossier-dim">（未复核）</span>
          </template>
        </el-table-column>
        <el-table-column label="建的人" width="110">
          <template #default="{ row }">
            <span v-if="row.copiedBy">{{ row.copiedBy }}</span>
            <span v-else class="dossier-dim">未知</span>
          </template>
        </el-table-column>
        <el-table-column label="状态" width="150">
          <template #default="{ row }">
            <el-tag v-if="row.state === 'present'" size="small" type="success">在</el-tag>
            <el-tag v-else-if="row.state === 'logically_deleted'" size="small" type="warning">
              逻辑删除（字节仍在）
            </el-tag>
            <!-- 传完复核算不过 → damaged。绝不能显示成「在」：一个坏副本装成
                 可用备份，比没有备份更难发现。 -->
            <el-tag v-else-if="row.state === 'damaged'" size="small" type="danger">
              复核实测哈希不符，不可用
            </el-tag>
            <el-tag v-else size="small" type="info">{{ row.state }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="操作" width="200">
          <template #default="{ row }">
            <el-button
              v-if="row.state === 'present'"
              size="small"
              link
              type="warning"
              @click="logicallyDelete(row)"
            >
              逻辑删除
            </el-button>
            <el-button size="small" link type="danger" @click="reclaimCopy(row)">
              物理回收
            </el-button>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">还没有归档副本。</span>
        </template>
      </el-table>

      <p class="dossier-hint">
        <strong>逻辑删除</strong>只改记录状态，物理文件仍在；<strong>物理回收</strong>删的是字节本身，
        走一条权限更高的独立路径（要审批过的批次、执行者不能是批次提出人、没有生效 pin、
        根不是 append_only）。这两个按钮故意不放在一起。
      </p>
    </section>
  </div>
</template>

<style scoped>
.dossier-snapshot {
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

.dossier-subhead {
  margin: 14px 0 6px;
  font-size: 13px;
}

.dossier-dim {
  opacity: 0.65;
  font-size: 12px;
}

.dossier-warn-text {
  color: var(--el-color-warning);
  font-size: 12px;
}

/* 修前只有 font-family。这一格渲染的是内容寻址哈希 / 指纹（sha256:…，64 位十六进制），
   一个不间断的 71 字符字符串。CSS 的默认 overflow-wrap:normal 不在 ASCII 里找断点，
   而 monospace 又比同字号的比例字体宽——哈希会把窄容器直接顶宽，
   或者被 el-descriptions 的固定列宽裁成半截。快照页是"逐字节核对"的地方，
   看不见完整哈希等于这一页的核心信息不可用。 */
.dossier-mono {
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  word-break: break-all;
}

.dossier-alert {
  margin-bottom: 4px;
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
