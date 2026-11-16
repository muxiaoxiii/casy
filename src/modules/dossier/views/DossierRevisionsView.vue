<!--
  版本与定稿保护（M2.2 / M2.3）

  设计依据：设计文档 §3.3；实施计划 §7 M2.2 / M2.3。

  这个界面要守住四件**必须分开**的事（合在一起就会出错）：
  1. **原地保存 vs 打快照**。默认原地保存**不升文件版本号**；只有显式
     「存为新版本」才打快照，且 major/minor 由人选。
  2. **元数据双计数器**。只改个案号 → `metadata_version` 递增、文件版本号不变。
     界面上两个数必须分开显示，混在一起看就等于没有。
  3. **回滚是新 revision**，不是把 v5 改回 v3。回滚事件永远可查，
     且再次回滚不会抹掉第一次的记录。
  4. **不可篡改与不可删除是两个独立开关**（不变量 17）。三档保护的差别
     就在这两个开关的组合上。

  界面还要说清一件事：Word 的「标记为最终版」不是安全特性
  （微软官方原话 "is not a security feature"）——它只改一个标志位，
  任何人打开文件都能取消。这里的 `regulatory` 档是数据库层的约束。
-->
<script setup>
import { ref, computed, onMounted } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'
import { confirmAction, promptAction } from '../../../shared/composables/useConfirmAction'

const dossier = casyContext.dossier

// 修前这里还有一行 `const dimensions = ref(null)`，唯一的写入点是文件末尾那个
// onMounted（`dimensions.value = res.ok ? res.data : null`），而模板从来不读它
// ——一次每进页面必发的废 IPC，且那个 onMounted 是全仓 12 个视图里唯一裸 await 的
// （没有 try/catch 也没有 .catch()），一抛就把后面的 await load() 一起拖掉。
// 整块删掉。
const fileId = ref('')
const revisions = ref([])
const chain = ref(null)
const loading = ref(false)
const showSuperseded = ref(false)
/** 读取失败的原因。不静默：空列表看起来像"查过了，没有版本"。 */
const loadError = ref('')

const PROTECTION_LABELS = {
  none: '无保护',
  final: '定稿（不可删）',
  regulatory: '监管（不可改、不可删、不可改名）',
}
const SOURCE_LABELS = {
  manual: '人工',
  auto: '系统',
  export: '导出',
  revert: '回滚',
}
const protectionLabel = (value) => PROTECTION_LABELS[value] || value || '未登记'
const sourceLabel = (value) => SOURCE_LABELS[value] || value || '未登记'
const versionOf = (revision) => `v${revision.versionMajor}.${revision.versionMinor}`

const head = computed(() => revisions.value[0] || null)

function reportError(res, fallback) {
  const message = (res && res.error) || fallback
  ElMessage.error(message)
  return message
}

async function load() {
  if (!fileId.value.trim()) {
    ElMessage.warning('请输入文件实例 id')
    return
  }
  loading.value = true
  try {
    const [list, chainResult] = await Promise.all([
      dossier.revisions({
        fileId: fileId.value.trim(),
        includeSuperseded: showSuperseded.value,
        limit: 500,
      }),
      dossier.revisionChain(fileId.value.trim()),
    ])
    if (!list.ok) {
      revisions.value = []
      chain.value = null
      loadError.value = reportError(list, '读取版本链失败')
      return
    }
    loadError.value = ''
    revisions.value = list.data || []
    chain.value = chainResult.ok ? chainResult.data : null
    if (chain.value && (chain.value.danglingPointers.length || chain.value.cyclicPointers.length)) {
      ElMessage.error(
        `版本链不完整：悬空指针 ${chain.value.danglingPointers.length} 处、环 ${chain.value.cyclicPointers.length} 处。`,
      )
    }
  } finally {
    loading.value = false
  }
}

/** 显式「存为新版本」：major/minor 必须由人给。 */
async function checkIn() {
  // 两段 prompt 原来各自 try/catch{ return }：把"用户取消"和
  // "输入框根本没打开"混成一码，后者让按钮看起来是死的。
  const versionInput = await promptAction(
    '选一个版本号。系统不替你决定这是大改还是小改——那只有你知道。',
    '存为新版本',
    {
      inputPlaceholder: '例如 2.0（大改）或 1.1（小改）',
      confirmButtonText: '下一步',
      cancelButtonText: '取消',
      failureHint: '版本号输入框未能打开，请重试',
    },
  )
  if (versionInput === null) return
  const parsed = versionInput.match(/^\s*(\d+)\s*[.,]\s*(\d+)\s*$/)
  if (!parsed) {
    ElMessage.warning('版本号格式应为 major.minor，例如 2.0 或 1.1')
    return
  }
  const major = parsed[1]
  const minor = parsed[2]
  // 只区分"用户取消"和"输入框没打开"。用户真提交了空说明时照原样把空串
  // 交给后端——它自己有 placeholder 判定，前端不额外加门槛。
  const note = await promptAction('这一版改了什么？', '修改说明', {
    inputPlaceholder: '必填；「无」「测试」这类占位文本不算',
    confirmButtonText: '提交',
    cancelButtonText: '取消',
    failureHint: '修改说明输入框未能打开，请重试',
  })
  if (note === null) return
  const res = await dossier.checkInRevision(
    {
      fileId: fileId.value.trim(),
      versionMajor: Number(major),
      versionMinor: Number(minor),
      changeNote: note,
      blobSha256: null,
      documentId: null,
      versionLabelRaw: null,
      orderBasis: null,
      scopeHash: null,
      author: null,
      source: null,
      protection: null,
    },
    '界面操作',
  )
  if (!res.ok) {
    reportError(res, 'check-in 失败')
    return
  }
  ElMessage.success(`已存为新版本 v${major}.${minor}。`)
  await load()
}

/** 原地保存：不升版本号。界面上要能看出两个数哪个动了、哪个没动。 */
async function saveInPlace() {
  if (!head.value) {
    ElMessage.warning('还没有任何版本。第一次入库请用「存为新版本」。')
    return
  }
  // 原来 try/catch{ return }：输入框没能打开时"原地保存"按钮看着没反应。
  const note = await promptAction(
    `原地保存会更新 ${versionOf(head.value)} 的内容指针，并把 metadata_version 加到 ${head.value.metadataVersion + 1}。文件版本号不变。改了什么？`,
    '原地保存',
    { inputPlaceholder: '例如：改了正文第三段', confirmButtonText: '保存', cancelButtonText: '取消',
      failureHint: '修改说明输入框未能打开，请重试' },
  )
  if (note === null) return
  const res = await dossier.saveRevisionInPlace(
    { fileId: fileId.value.trim(), blobSha256: null, author: null, changeNote: note },
    '界面操作',
  )
  if (!res.ok) {
    reportError(res, '原地保存失败')
    return
  }
  ElMessage.success('已原地保存。文件版本号没有变，metadata_version 加了 1。')
  await load()
}

/** 只改元数据。 */
async function patchMetadata(revision) {
  // 同上：输入框没能打开必须让用户知道
  const note = await promptAction(
    '改元数据：metadata_version 会 +1，文件版本号不变，也不产生新版本。改了什么？',
    '改元数据',
    { inputPlaceholder: '例如：补个案号', confirmButtonText: '记下', cancelButtonText: '取消',
      failureHint: '修改说明输入框未能打开，请重试' },
  )
  if (note === null) return
  const res = await dossier.patchRevisionMetadata(
    revision.id,
    { documentId: null, scopeHash: null, versionLabelRaw: null, metadataStatus: null, author: null, changeNote: note },
    '界面操作',
  )
  if (!res.ok) {
    reportError(res, '改元数据失败')
    return
  }
  ElMessage.success('已记下元数据变更。')
  await load()
}

/** 回滚：产生新 revision。 */
async function revert(revision) {
  // 同上：回滚要产生新版本，理由必填；输入框没能打开要点出来
  const note = await promptAction(
    `回滚到 ${versionOf(revision)}？这会**产生一个新版本**（内容取自 ${versionOf(revision)}），原来的版本一条不删，回滚这件事本身也会留在链上。为什么退回去？`,
    '回滚',
    { inputPlaceholder: '必填：例如「发现后面两版引错了专利号」', confirmButtonText: '回滚', cancelButtonText: '取消',
      failureHint: '回滚理由输入框未能打开，请重试' },
  )
  if (note === null) return
  const res = await dossier.revertRevision(
    { targetRevisionId: revision.id, author: null, changeNote: note, protection: null },
    '界面操作',
  )
  if (!res.ok) {
    reportError(res, '回滚失败')
    return
  }
  ElMessage.success('已回滚：新版本已入链，回滚事件可查。')
  await load()
}

async function setProtection(revision, protection) {
  // 同上：改保护档位是不变量 17 的界面入口，理由必填
  const reason = await promptAction(
    protection === 'none'
      ? `把 ${versionOf(revision)} 降到无保护？这会让它可以被删除。`
      : `把 ${versionOf(revision)} 设为${protectionLabel(protection)}？`,
    '改保护档位',
    { inputPlaceholder: '必填：定档总要有个说法', confirmButtonText: '记下', cancelButtonText: '取消',
      failureHint: '保护档位输入框未能打开，请重试' },
  )
  if (reason === null) return
  const res = await dossier.setRevisionProtection(revision.id, protection, reason, '界面操作')
  if (!res.ok) {
    reportError(res, '改保护档位失败')
    return
  }
  ElMessage.success('档位已改。')
  await load()
}

async function remove(revision) {
  // 原来 try/catch{ return }：确认框没能打开时删除按钮看着完全没反应，
  // 而这个动作要进审计（不变量 18）。
  if (!await confirmAction(
    `删除 ${versionOf(revision)}？定稿两档会被拒——那是最后的防线，不是建议。`,
    '确认删除',
    { type: 'warning', failureHint: '删除确认未能打开，请重试' },
  )) return
  const res = await dossier.deleteRevision(revision.id)
  if (!res.ok) {
    reportError(res, '删除失败')
    return
  }
  ElMessage.success('已删除。')
  await load()
}

function protectionTagType(protection) {
  if (protection === 'regulatory') return 'danger'
  if (protection === 'final') return 'warning'
  return 'info'
}

</script>

<template>
  <div class="dossier-revisions">
    <header class="dossier-header">
      <div>
        <h1>版本与定稿保护</h1>
        <p class="dossier-subtitle">
          四件事必须分开：<strong>原地保存不打快照</strong>、<strong>major/minor 由你选</strong>、
          <strong>元数据版本号与文件版本号是两个计数器</strong>、
          <strong>回滚是新版本而不是改回旧版</strong>。
        </p>
      </div>
      <el-button size="small" :loading="loading" @click="load">刷新</el-button>
    </header>

    <el-alert
      v-if="loadError"
      type="error"
      :closable="false"
      show-icon
      title="读取失败——下面的版本列表是空的，不是「查过了，没有版本」"
      class="dossier-alert"
    >
      {{ loadError }}
    </el-alert>

    <el-alert
      type="warning"
      :closable="false"
      show-icon
      title="Word 的「标记为最终版」不是安全特性"
      class="dossier-alert"
    >
      微软官方原话 "is not a security feature"——它只改一个标志位，任何人打开文件都能取消。
      这里的 <code>regulatory</code> 档是数据库层的约束：连改名都被拒，而且不是界面上的一个开关。
    </el-alert>

    <el-alert type="info" :closable="false" show-icon title="不可篡改与不可删除是两个独立开关" class="dossier-alert">
      <ul class="dossier-rules">
        <li><code>none</code>：可改可删（软删除）。</li>
        <li><code>final</code>：内容可继续编辑（产生新版本），<strong>该版本不可删除</strong>。</li>
        <li><code>regulatory</code>：内容与元数据均不可改，不可删除，<strong>不可改名</strong>。</li>
      </ul>
    </el-alert>

    <section class="dossier-panel">
      <h2>文件实例</h2>
      <div class="dossier-spec-bar">
        <el-input
          v-model="fileId"
          size="small"
          style="width: 360px"
          placeholder="file id"
          @keyup.enter="load"
        />
        <el-button size="small" type="primary" :loading="loading" @click="load">看版本链</el-button>
        <el-button size="small" :disabled="!fileId" @click="checkIn">存为新版本</el-button>
        <el-button size="small" :disabled="!head" @click="saveInPlace">原地保存</el-button>
        <el-checkbox v-model="showSuperseded" @change="load">含被取代的旧版</el-checkbox>
      </div>
      <p class="dossier-hint">
        「存为新版本」会让你选 major/minor；「原地保存」不问版本号，也不产生新版本——
        这就是默认行为与显式行为的区别。
      </p>
    </section>

    <section v-if="chain" class="dossier-panel">
      <h2>链完整性</h2>
      <div class="dossier-stats">
        <el-tag size="small" type="info">版本 {{ chain.revisionCount }} 条</el-tag>
        <el-tag size="small" :type="chain.revertCount ? 'success' : 'info'">
          回滚事件 {{ chain.revertCount }} 条
        </el-tag>
        <el-tag size="small" type="info">当前 {{ chain.headVersion || '未登记' }}</el-tag>
        <el-tag
          size="small"
          :type="chain.danglingPointers.length || chain.cyclicPointers.length ? 'danger' : 'success'"
        >
          {{ chain.danglingPointers.length || chain.cyclicPointers.length ? '链不完整' : '链完整' }}
        </el-tag>
      </div>
      <p class="dossier-hint">
        回滚事件数<strong>不会因为再次回滚而变小</strong>——每一次回滚都是链上独立的一行。
      </p>
    </section>

    <section class="dossier-panel">
      <h2>版本（{{ revisions.length }}）</h2>
      <el-table :data="revisions" size="small" max-height="420">
        <el-table-column label="版本" width="110">
          <template #default="{ row }">
            <strong>{{ versionOf(row) }}</strong>
          </template>
        </el-table-column>
        <el-table-column label="来源" width="90">
          <template #default="{ row }">
            <el-tag size="small" :type="row.source === 'revert' ? 'warning' : 'info'">
              {{ sourceLabel(row.source) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="保护" width="180">
          <template #default="{ row }">
            <el-tag size="small" :type="protectionTagType(row.protection)">
              {{ protectionLabel(row.protection) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="文件版本号 / 元数据版本号" width="190">
          <template #default="{ row }">
            <span>{{ versionOf(row) }}</span>
            <span class="dossier-sep">/</span>
            <span class="dossier-meta-count">metadata {{ row.metadataVersion }}</span>
          </template>
        </el-table-column>
        <el-table-column label="内容（blob）" width="200">
          <template #default="{ row }">
            <span v-if="row.blobSha256" class="dossier-mono" :title="row.blobSha256">
              {{ row.blobSha256.slice(0, 16) }}…
            </span>
            <span v-else class="dossier-dim">未登记</span>
          </template>
        </el-table-column>
        <el-table-column label="作者 / 说明" min-width="240" show-overflow-tooltip>
          <template #default="{ row }">
            <div>{{ row.author || '作者未登记' }}</div>
            <div class="dossier-dim">{{ row.changeNote || '无说明' }}</div>
          </template>
        </el-table-column>
        <el-table-column label="取代 / 回滚指向" width="190">
          <template #default="{ row }">
            <div v-if="row.supersedesId" class="dossier-mono dossier-dim">取代 {{ row.supersedesId.slice(0, 8) }}…</div>
            <div v-if="row.revertedFromId" class="dossier-mono dossier-warn-text">
              自 {{ row.revertedFromId.slice(0, 8) }}… 退回
            </div>
            <span v-if="!row.supersedesId && !row.revertedFromId" class="dossier-dim">—</span>
          </template>
        </el-table-column>
        <el-table-column label="时间" width="170">
          <template #default="{ row }">{{ row.createdAt || '未登记' }}</template>
        </el-table-column>
        <el-table-column label="操作" width="240">
          <template #default="{ row }">
            <el-button size="small" link @click="patchMetadata(row)">改元数据</el-button>
            <el-button size="small" link :disabled="row.source === 'revert'" @click="revert(row)">回滚到此</el-button>
            <el-button
              size="small"
              link
              :disabled="row.protection === 'regulatory'"
              @click="setProtection(row, row.protection === 'none' ? 'final' : 'none')"
            >
              {{ row.protection === 'none' ? '定稿' : '解除定稿' }}
            </el-button>
            <el-button
              size="small"
              link
              :disabled="row.protection === 'regulatory'"
              @click="setProtection(row, 'regulatory')"
            >
              监管
            </el-button>
            <el-button size="small" link type="danger" @click="remove(row)">删除</el-button>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">还没有版本。第一次入库请用「存为新版本」。</span>
        </template>
      </el-table>
    </section>
  </div>
</template>

<style scoped>
.dossier-revisions {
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
  font-size: 12px;
}

.dossier-sep {
  margin: 0 6px;
  opacity: 0.5;
}

.dossier-meta-count {
  color: var(--el-color-primary);
  font-size: 12px;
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
  gap: 8px;
  align-items: center;
  margin-bottom: 8px;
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
