<!--
  案卷资料库（M0.6 · 只读）

  设计依据：docs/DOSSIER_PLUGIN_DESIGN_2026-11-13.md §12.1 资料库首页；
  实施计划 §5 M0.6。

  M0 边界：
  - **全程无写命令可用**。界面不提供任何移动/改名/删除入口；仅有的两个动作是
    「跑确定性 triage 规则」与「用户裁决归属」，两者都只写数据库内的逻辑记录，
    不触碰文件系统（Rust 侧同样没有暴露任何 dossier 文件写命令）。
  - 未知留空：没有证据的字段直接显示「未知」，不用 mtime / 当前路径 / 模型常识补齐。
  - 多候选必须全部并列展示，不得自动挑一个（实施计划 M0.5）。
-->
<script setup>
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { useRouter } from 'vue-router'
import { casyContext } from '../../../core/plugin/context'
import EmptyState from '../../../shared/components/EmptyState.vue'
import { safeListen } from '../../../core/tauriEvents'

const router = useRouter()

/** 五个 M0 内置视图（实施计划 M0.6）。 */
const VIEW_KEYS = ['intake', 'unregistered', 'hash_mismatch', 'roots_offline', 'pending_recovery']

const roots = ref([])
const views = ref([])
const activeView = ref('intake')
const collections = ref([])
const collectionLinks = ref([])
const selectedFileId = ref('')
const fileDetail = ref(null)
const loading = ref(false)
const detailLoading = ref(false)
const error = ref('')
/** 正在处理的 intake id（裁决中禁用重复点击）。 */
const resolvingId = ref('')
const triageRunning = ref(false)
const triageReport = ref(null)
const scanRootId = ref('')
const scanMode = ref('quick')
const scanRunning = ref(false)
const scanReport = ref(null)

let disposeChanged = null

/**
 * 四个 loader 的请求序号。
 *
 * 为什么需要：`main.js` 是不等 `initializePluginSystem()` 就 `app.mount()` 的，
 * 而 `context.ts` 的 Proxy 对缺失服务**返回 undefined 而不抛**，于是
 * `casyContext.dossier.listRoots()` 在窗口期内变成 `undefined.listRoots()`
 * → TypeError。这四个 loader 原来一个 try 都没有，`onMounted` 又是
 * `Promise.all([...])`：一个抛，整页空白，而且**排在 await 后面的
 * `safeListen('dossier:changed')` 永远不会注册**——插件系统就绪之后
 * 这一页也不再刷新，用户看到的是一块永远静止的空资料库。
 *
 * 这里只补错误处理与请求序号，不改任何 IPC 的入参出参，
 * 也不改任何业务判定（不变量 5「未知就是未知」、13「待归类是合法终态」
 * 的呈现逻辑全部保持原样）。
 */
let rootsSeq = 0
let librarySeq = 0
let collectionsSeq = 0
let detailSeq = 0

const activeItems = computed(() => {
  const view = views.value.find((item) => item.key === activeView.value)
  return view ? view.items : []
})

const activeViewMeta = computed(
  () => views.value.find((item) => item.key === activeView.value) || null,
)

/** 后端 items 有 200 条硬上限而 total 是真计数，两者不一致就要说 */
const activeItemsTruncated = computed(() => {
  const meta = activeViewMeta.value
  return !!meta && typeof meta.total === 'number' && activeItems.value.length < meta.total
})

const viewLabel = (key) => {
  const view = views.value.find((item) => item.key === key)
  return view ? view.label : key
}

function asRecord(value) {
  return value && typeof value === 'object' ? value : {}
}

function fmtSize(size) {
  if (size === null || size === undefined) return '未知'
  if (size < 1024) return `${size} B`
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`
  if (size < 1024 * 1024 * 1024) return `${(size / 1024 / 1024).toFixed(1)} MB`
  return `${(size / 1024 / 1024 / 1024).toFixed(2)} GB`
}

/** path_state 中文说明。未知就是未知，不猜。 */
const PATH_STATE_LABEL = {
  unknown: '未核验',
  stable: '已核验',
  unstable: '观察中（未稳定）',
  missing: '磁盘上缺失',
  moved: '已移动',
  hash_mismatch: '哈希不一致',
  offline: '根离线',
}

const CONFIDENCE_LABEL = {
  certain: '确定',
  likely: '较可能',
  multiple_candidates: '多个候选',
  no_evidence: '无证据',
}

async function loadRoots() {
  const request = ++rootsSeq
  try {
    const result = await casyContext.dossier.listRoots()
    if (request !== rootsSeq) return
    if (result.ok && result.data) roots.value = result.data
  } catch (e) {
    if (request !== rootsSeq) return
    // 根列表读失败不能让整页消失：下面的视图分区照样要显示
    error.value = e instanceof Error ? e.message : '根登记读取失败'
  }
}

async function loadLibrary() {
  const request = ++librarySeq
  loading.value = true
  error.value = ''
  try {
    const result = await casyContext.dossier.library()
    if (request !== librarySeq) return
    if (!result.ok) {
      error.value = result.error || '资料库读取失败'
      return
    }
    views.value = result.data || []
    if (!VIEW_KEYS.includes(activeView.value)) activeView.value = 'intake'
  } catch (e) {
    if (request !== librarySeq) return
    error.value = e instanceof Error ? e.message : '资料库读取失败'
  } finally {
    if (request === librarySeq) loading.value = false
  }
}

async function loadCollections() {
  const request = ++collectionsSeq
  try {
    const [collectionsResult, linksResult] = await Promise.all([
      casyContext.dossier.collections(),
      casyContext.dossier.collectionLinks(),
    ])
    if (request !== collectionsSeq) return
    if (collectionsResult.ok && collectionsResult.data) collections.value = collectionsResult.data
    if (linksResult.ok && linksResult.data) collectionLinks.value = linksResult.data
  } catch (e) {
    if (request !== collectionsSeq) return
    error.value = e instanceof Error ? e.message : '集合读取失败'
  }
}

async function openDetail(fileId) {
  if (!fileId) return
  const request = ++detailSeq
  selectedFileId.value = fileId
  detailLoading.value = true
  try {
    const result = await casyContext.dossier.fileDetail(fileId)
    if (request !== detailSeq) return
    fileDetail.value = result.ok ? asRecord(result.data) : null
    if (!result.ok) error.value = result.error || '材料详情读取失败'
  } catch (e) {
    if (request !== detailSeq) return
    fileDetail.value = null
    error.value = e instanceof Error ? e.message : '材料详情读取失败'
  } finally {
    if (request === detailSeq) detailLoading.value = false
  }
}

/** 跑确定性规则。不调用 AI；多候选与无证据一律留在待归类里由人裁决。 */
async function runTriage() {
  triageRunning.value = true
  triageReport.value = null
  error.value = ''
  // try/finally：这个按钮挂着 `:loading`，await 一旦抛（插件系统就绪前
  // `casyContext.dossier` 还是 undefined 时就是同步 TypeError），没有 finally
  // 的话 triageRunning 永远停在 true——按钮转圈、禁用，整页再也跑不了 triage。
  try {
    const result = await casyContext.dossier.triageIntake(scanRootId.value || null, null)
    if (!result.ok) {
      error.value = result.error || 'triage 规则执行失败'
      return
    }
    triageReport.value = result.data
  } catch (e) {
    error.value = e instanceof Error ? e.message : 'triage 规则执行失败'
    return
  } finally {
    triageRunning.value = false
  }
  await loadLibrary()
}

/**
 * 用户裁决归属。只改逻辑归属，文件原地不动、路径不变。
 * candidateIndex 必须由用户点选——界面绝不自动挑一个。
 */
async function resolveItem(item, resolution, candidateIndex = null) {
  if (!item || resolvingId.value) return
  resolvingId.value = item.id
  error.value = ''
  const result = await casyContext.dossier.resolveIntake(
    item.id,
    resolution,
    'user',
    candidateIndex,
  )
  resolvingId.value = ''
  if (!result.ok) {
    error.value = result.error || '裁决失败'
    return
  }
  await loadLibrary()
  if (selectedFileId.value === item.fileId) await openDetail(item.fileId)
}

async function deferItem(item) {
  if (!item || resolvingId.value) return
  resolvingId.value = item.id
  const result = await casyContext.dossier.deferIntake(item.id)
  resolvingId.value = ''
  if (!result.ok) {
    error.value = result.error || '操作失败'
    return
  }
  await loadLibrary()
}

async function runScan() {
  if (!scanRootId.value) {
    error.value = '请先选择一个根再扫描'
    return
  }
  scanRunning.value = true
  scanReport.value = null
  error.value = ''
  // 与 runTriage 同一个理由：`扫描` 按钮挂着 `:loading`，
  // 没有 finally 的话一次抛出就让这个按钮永久转圈、永久禁用。
  try {
    const result = await casyContext.dossier.scanRoot(scanRootId.value, scanMode.value, null, null)
    if (!result.ok) {
      error.value = result.error || '扫描失败'
      return
    }
    scanReport.value = result.data
  } catch (e) {
    error.value = e instanceof Error ? e.message : '扫描失败'
    return
  } finally {
    scanRunning.value = false
  }
  await Promise.all([loadLibrary(), loadRoots(), loadCollections()])
}

onMounted(async () => {
  // 三个 loader 互不依赖，其中一个抛不该拖掉另外两个，更不能拖掉后面的
  // safeListen——那会让这一页在插件系统就绪之后仍然永不刷新。
  await Promise.all([
    loadRoots().catch(() => {}),
    loadLibrary().catch(() => {}),
    loadCollections().catch(() => {}),
  ])
  // Rust 侧扫描/导入完成后发 dossier:changed，这里刷新而不是自己轮询。
  // safeListen 返回注销函数（附带 ready promise，用于测试等待监听就绪）。
  disposeChanged = safeListen('dossier:changed', () => {
    void loadLibrary()
  })
})

onUnmounted(() => {
  // 让所有在飞请求的收尾全部作废，卸载后的迟到响应不许写 ref
  ++rootsSeq
  ++librarySeq
  ++collectionsSeq
  ++detailSeq
  if (disposeChanged) disposeChanged()
})
</script>

<template>
  <div class="dossier-library">
    <header class="dossier-header">
      <div>
        <h1>案卷资料库</h1>
        <p class="dossier-subtitle">
          只读资料库（M0）。界面不提供任何文件写操作；归属裁决只改逻辑记录，文件原地不动。
        </p>
      </div>
      <div class="dossier-header-actions">
        <el-select v-model="scanRootId" placeholder="选择根" size="small" style="width: 220px">
          <el-option
            v-for="root in roots"
            :key="root.id"
            :label="`${root.uri}（${root.kind}）`"
            :value="root.id"
          />
        </el-select>
        <el-radio-group v-model="scanMode" size="small">
          <el-radio-button label="quick">quick</el-radio-button>
          <el-radio-button label="full">full</el-radio-button>
        </el-radio-group>
        <el-button size="small" :loading="scanRunning" @click="runScan">扫描</el-button>
        <el-button size="small" :loading="triageRunning" @click="runTriage">跑 triage 规则</el-button>
      </div>
    </header>

    <el-alert
      v-if="error"
      :title="error"
      type="error"
      show-icon
      closable
      class="dossier-alert"
      @close="error = ''"
    />

    <div v-if="scanReport" class="dossier-report">
      <span>扫描 {{ scanReport.mode }}：{{ scanReport.scannedFiles }} 个文件</span>
      <span>新登记 {{ scanReport.newlyRegistered }}</span>
      <span>已稳定 {{ scanReport.stabilized }}</span>
      <span>缺失 {{ scanReport.markedMissing }}</span>
      <span>待重哈希 {{ scanReport.needsRehash }}</span>
      <span>内容变化 {{ scanReport.contentChanged }}</span>
      <span>移动已解 {{ scanReport.movesResolved }} / 候选 {{ scanReport.moveCandidates }}</span>
      <span>inode {{ scanReport.inodeReliability }}</span>
      <span class="dossier-report-hard">NAS 写入 {{ scanReport.nasWrites }}</span>
    </div>

    <div v-if="triageReport" class="dossier-report">
      <span>已检查 {{ triageReport.scanned }}</span>
      <span>自动落定 {{ triageReport.resolved }}（仅 duplicate）</span>
      <span>仍待归类 {{ triageReport.leftUnclassified }}</span>
      <span>多候选 {{ triageReport.multipleCandidates }}</span>
      <span>无证据 {{ triageReport.noEvidence }}</span>
      <span class="dossier-report-hard">AI 调用 {{ triageReport.aiCalls }}</span>
    </div>

    <div class="dossier-body">
      <!-- 左栏：根 + 内置视图 + 集合 -->
      <aside class="dossier-left">
        <section class="dossier-panel">
          <h2>存储根</h2>
          <!-- 修前文案是"尚未登记任何根。"——它告知了一个状态却没给下一步，
               而下一步在 M0 根本不存在：registerRoot 定义在
               src/core/services/dossier.ts:107，grep src/modules/ 零命中。
               一句死路空态比没有空态更糟，它让用户去找一个不存在的按钮。 -->
          <p v-if="!roots.length" class="dossier-hint">尚未登记任何根。M0 未开放根登记入口，已登记的根会出现在这里。</p>
          <ul v-else class="dossier-root-list">
            <li v-for="root in roots" :key="root.id">
              <div class="dossier-root-uri" :title="root.uri">{{ root.uri }}</div>
              <div class="dossier-root-meta">
                <el-tag size="small" :type="root.onlineState === 'online' ? 'success' : 'info'">
                  {{ root.onlineState }}
                </el-tag>
                <el-tag size="small" :type="root.kind === 'protected' ? 'warning' : 'info'">
                  {{ root.kind }}
                </el-tag>
                <el-tag size="small" type="info">{{ root.protectionPolicy }}</el-tag>
              </div>
            </li>
          </ul>
        </section>

        <section class="dossier-panel">
          <h2>内置视图</h2>
          <ul class="dossier-view-list">
            <li v-for="key in VIEW_KEYS" :key="key">
              <button
                type="button"
                class="dossier-view-btn"
                :class="{ active: activeView === key }"
                :aria-current="activeView === key ? 'page' : undefined"
                @click="activeView = key"
              >
                <span>{{ viewLabel(key) }}</span>
                <span class="dossier-view-count">
                  {{ (views.find((v) => v.key === key) || { total: 0 }).total }}
                </span>
              </button>
            </li>
          </ul>
          <p v-if="activeViewMeta" class="dossier-hint">{{ activeViewMeta.description }}</p>
        </section>

        <section class="dossier-panel">
          <h2>集合（{{ collections.length }}）</h2>
          <p v-if="!collections.length" class="dossier-hint">先在上面选定一个根，再执行扫描，这里会出现目录集合。</p>
          <ul v-else class="dossier-collection-list">
            <li v-for="item in collections" :key="item.collectionId">
              <span class="dossier-collection-path" :title="item.sourcePath || ''">
                {{ item.sourcePath || item.collectionId }}
              </span>
              <span class="dossier-collection-meta">
                {{ item.memberCount }} 成员 · {{ item.distinctBlobCount }} 字节身份
              </span>
            </li>
          </ul>
          <p v-if="collectionLinks.length" class="dossier-hint">
            集合关系候选 {{ collectionLinks.length }} 条：高覆盖率只是候选，不等于可删除。
          </p>
        </section>
      </aside>

      <!-- 中栏：材料族列表 -->
      <main class="dossier-middle">
        <!-- 修前这里直接渲染 activeItems，而 Rust 侧的 total 是真
             COUNT(*)、items 是硬上限 200（commands/dossier.rs:184 的
             list_intake(conn, None, Some(200))，未登记/哈希不一致两路同样
             LIMIT 200）。于是「待归类 11385」旁边只出现 200 行，
             界面没有任何截断提示——用户会认为这就是全部并开始逐条裁决，
             而排在第 201 位之后的材料永远看不到、也永远不会被 triage 到。
             这里只补提示，不动 Rust（M0 只读边界）。 -->
        <p v-if="activeItemsTruncated" class="dossier-hint dossier-truncated" role="status">
          仅显示前 {{ activeItems.length }} 条，此视图共 {{ activeViewMeta.total }} 条；后续条目的分页在 M1.3/M1.7 提供。
        </p>
        <div v-if="loading" class="dossier-loading" aria-busy="true">载入中…</div>
        <EmptyState
          v-else-if="!activeItems.length"
          type="files"
          title="这个视图现在没有条目"
          description="换一个内置视图，或先对一个根执行扫描。"
          hide-action
        />
        <ul v-else class="dossier-item-list">
          <li v-for="item in activeItems" :key="item.id || item.fileId">
            <button
              type="button"
              class="dossier-item-btn"
              :class="{ active: selectedFileId === item.fileId }"
              @click="openDetail(item.fileId)"
            >
              <span class="dossier-item-name">{{ item.fileName || item.relativePath || '未命名' }}</span>
              <span class="dossier-item-path" :title="item.relativePath || item.filePath || ''">
                {{ item.relativePath || item.filePath || '路径未知' }}
              </span>
              <span class="dossier-item-meta">
                <el-tag size="small" :type="item.pathState === 'stable' ? 'success' : 'warning'">
                  {{ PATH_STATE_LABEL[item.pathState] || item.pathState }}
                </el-tag>
                <span>{{ fmtSize(item.fileSize) }}</span>
                <span v-if="item.sameBlobInstances > 1">
                  同字节 {{ item.sameBlobInstances }} 处
                </span>
              </span>
            </button>

            <!-- 候选并列展示：绝不自动挑一个 -->
            <div v-if="item.candidates && item.candidates.length" class="dossier-candidates">
              <p class="dossier-candidates-title">
                候选 {{ item.candidates.length }} 个（{{
                  CONFIDENCE_LABEL[item.confidence] || item.confidence || '未知'
                }}）——请选择一个：
              </p>
              <ul>
                <li v-for="(candidate, index) in item.candidates" :key="index">
                  <button
                    type="button"
                    class="dossier-candidate-btn"
                    :disabled="resolvingId === item.id"
                    @click="resolveItem(item, candidate.kind === 'duplicate' ? 'duplicate' : 'case_stage', index)"
                  >
                    {{ candidate.label || candidate.targetId || '未命名候选' }}
                  </button>
                  <span class="dossier-candidate-evidence">{{ candidate.evidence }}</span>
                </li>
              </ul>
            </div>

            <div v-if="item.resolution === null || item.resolution === undefined || item.resolution === 'unclassified'" class="dossier-item-actions">
              <el-button
                size="small"
                :loading="resolvingId === item.id"
                @click="resolveItem(item, 'new_document')"
              >
                定为新材料
              </el-button>
              <el-button
                size="small"
                :loading="resolvingId === item.id"
                @click="deferItem(item)"
              >
                先放着
              </el-button>
            </div>
          </li>
        </ul>
      </main>

      <!-- 右栏：材料详情 -->
      <aside class="dossier-right">
        <div v-if="detailLoading" class="dossier-loading">载入中…</div>
        <template v-else-if="fileDetail && fileDetail.file">
          <section class="dossier-panel">
            <h2>{{ fileDetail.file.fileName }}</h2>
            <dl class="dossier-detail">
              <dt>路径状态</dt>
              <dd>
                {{ PATH_STATE_LABEL[fileDetail.file.pathState] || fileDetail.file.pathState }}
              </dd>
              <dt>大小</dt>
              <dd>{{ fmtSize(fileDetail.file.fileSize) }}</dd>
              <dt>字节身份（SHA-256）</dt>
              <dd class="dossier-mono">{{ fileDetail.file.blobSha256 || '未知（尚未算哈希）' }}</dd>
              <dt>原名</dt>
              <dd>{{ fileDetail.file.originalName || '未知' }}</dd>
              <dt>原路径</dt>
              <dd>{{ fileDetail.file.originalPath || '未知' }}</dd>
              <dt>上次观察</dt>
              <dd>
                {{ fileDetail.file.scan && fileDetail.file.scan.checkedAt
                  ? fileDetail.file.scan.checkedAt : '未知' }}
              </dd>
            </dl>
          </section>

          <section class="dossier-panel">
            <h2>全部位置（{{ (fileDetail.instances || []).length }}）</h2>
            <ul v-if="(fileDetail.instances || []).length" class="dossier-location-list">
              <li v-for="loc in fileDetail.instances" :key="loc.fileId">
                <span :title="loc.filePath">{{ loc.relativePath || loc.filePath }}</span>
                <el-tag size="small" :type="loc.pathState === 'stable' ? 'success' : 'warning'">
                  {{ PATH_STATE_LABEL[loc.pathState] || loc.pathState }}
                </el-tag>
              </li>
            </ul>
            <p v-else class="dossier-hint">同字节实例：未知（尚未算哈希）。</p>
          </section>

          <section class="dossier-panel">
            <h2>字段观察（{{ (fileDetail.observations || []).length }}）</h2>
            <p v-if="!(fileDetail.observations || []).length" class="dossier-hint">
              暂无字段观察。冲突不会被打包成单一"事实"，三项冲突会并列显示。
            </p>
            <ul v-else class="dossier-observation-list">
              <li v-for="obs in fileDetail.observations" :key="obs.observationId">
                <div class="dossier-observation-head">
                  <strong>{{ obs.field }}</strong>
                  <el-tag size="small" :type="obs.status === 'conflicted' ? 'danger' : 'info'">
                    {{ obs.status }}
                  </el-tag>
                </div>
                <div class="dossier-observation-value">
                  {{ obs.rawValue || '（空）' }}
                  <span class="dossier-observation-source">来源：{{ obs.sourceType }}</span>
                </div>
              </li>
            </ul>
          </section>

          <section class="dossier-panel">
            <h2>证据编号分配（{{ (fileDetail.evidenceAssignments || []).length }}）</h2>
            <p v-if="!(fileDetail.evidenceAssignments || []).length" class="dossier-hint">
              尚未分配证据编号。编号是分配关系，不是文件固有属性。
            </p>
            <ul v-else class="dossier-evidence-list">
              <li v-for="ev in fileDetail.evidenceAssignments" :key="ev.assignmentId">
                {{ ev.evidenceLabel || '未命名编号' }}
                <span class="dossier-hint">{{ ev.caseId || '无案件' }}</span>
              </li>
            </ul>
          </section>
        </template>
        <EmptyState
          v-else
          type="files"
          title="尚未选择材料"
          description="在中间列表点一项，即可看到它的全部位置、同字节实例与字段观察。"
          hide-action
        />
      </aside>
    </div>

    <footer class="dossier-footer">
      <el-button size="small" @click="router.push({ name: 'files' })">
        前往单案文件视图（CaseFilesView）
      </el-button>
    </footer>
  </div>
</template>

<style scoped>
.dossier-library {
  display: flex;
  flex-direction: column;
  gap: 12px;
  padding: 16px;
  height: 100%;
  overflow: hidden;
}

.dossier-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
  flex-wrap: wrap;
}

.dossier-header h1 {
  margin: 0;
  font-size: 18px;
}

.dossier-subtitle {
  margin: 4px 0 0;
  font-size: 12px;
  opacity: 0.7;
}

.dossier-header-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.dossier-alert {
  flex: none;
}

.dossier-report {
  display: flex;
  gap: 14px;
  flex-wrap: wrap;
  font-size: 12px;
  padding: 8px 12px;
  border-radius: 6px;
  background: var(--el-fill-color-light, #f5f7fa);
}

.dossier-report-hard {
  font-weight: 600;
}

.dossier-body {
  display: grid;
  grid-template-columns: 260px minmax(0, 1fr) 340px;
  gap: 12px;
  flex: 1;
  min-height: 0;
}

.dossier-left,
.dossier-middle,
.dossier-right {
  min-height: 0;
  overflow: auto;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.dossier-panel {
  border: 1px solid var(--el-border-color-lighter, #e4e7ed);
  border-radius: 8px;
  padding: 10px 12px;
  background: var(--el-bg-color, #fff);
}

.dossier-panel h2 {
  margin: 0 0 8px;
  font-size: 13px;
}

.dossier-hint {
  margin: 6px 0 0;
  font-size: 12px;
  opacity: 0.65;
}

/* P1-3 的截断提示：用 warning 语义而不是普通 hint，
   因为它说的是一件用户必须知道的事 */
.dossier-truncated {
  margin: 0 0 12px;
  padding: 8px 12px;
  border: 1px solid var(--c-warning);
  border-radius: var(--c-radius-md, 6px);
  background: var(--c-warning-light);
  color: var(--c-text-regular);
  font-size: 12px;
  line-height: 1.6;
}

.dossier-loading {
  padding: 12px;
  font-size: 13px;
  opacity: 0.7;
}

.dossier-root-list,
.dossier-view-list,
.dossier-collection-list,
.dossier-item-list,
.dossier-location-list,
.dossier-observation-list,
.dossier-evidence-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.dossier-root-uri,
.dossier-collection-path,
.dossier-item-path {
  font-size: 12px;
  word-break: break-all;
  opacity: 0.8;
}

.dossier-root-meta,
.dossier-item-meta {
  display: flex;
  gap: 6px;
  align-items: center;
  font-size: 11px;
  margin-top: 4px;
}

.dossier-view-btn {
  width: 100%;
  display: flex;
  justify-content: space-between;
  align-items: center;
  border: 1px solid transparent;
  background: none;
  padding: 6px 8px;
  border-radius: 6px;
  cursor: pointer;
  font-size: 13px;
}

.dossier-view-btn:hover {
  background: var(--el-fill-color-light, #f5f7fa);
}

.dossier-view-btn.active {
  border-color: var(--el-color-primary, #409eff);
  color: var(--el-color-primary, #409eff);
}

.dossier-view-count {
  font-variant-numeric: tabular-nums;
  opacity: 0.7;
}

.dossier-item-btn {
  width: 100%;
  text-align: left;
  border: 1px solid var(--el-border-color-lighter, #e4e7ed);
  border-radius: 8px;
  padding: 8px 10px;
  background: var(--el-bg-color, #fff);
  cursor: pointer;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.dossier-item-btn.active {
  border-color: var(--el-color-primary, #409eff);
}

.dossier-item-name {
  font-size: 13px;
  font-weight: 600;
}

.dossier-candidates {
  margin-top: 6px;
  padding: 8px 10px;
  border-radius: 6px;
  background: var(--el-fill-color-light, #f5f7fa);
  font-size: 12px;
}

.dossier-candidates-title {
  margin: 0 0 6px;
  font-weight: 600;
}

.dossier-candidates ul {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.dossier-candidate-btn {
  border: 1px solid var(--el-border-color, #dcdfe6);
  border-radius: 6px;
  background: var(--el-bg-color, #fff);
  padding: 4px 8px;
  cursor: pointer;
  font-size: 12px;
}

.dossier-candidate-btn:disabled {
  cursor: not-allowed;
  opacity: 0.6;
}

.dossier-candidate-evidence {
  display: block;
  margin-top: 2px;
  font-size: 11px;
  opacity: 0.65;
}

.dossier-item-actions {
  display: flex;
  gap: 6px;
  margin-top: 6px;
}

.dossier-detail {
  display: grid;
  grid-template-columns: auto 1fr;
  gap: 4px 10px;
  margin: 0;
  font-size: 12px;
}

.dossier-detail dt {
  opacity: 0.65;
}

.dossier-detail dd {
  margin: 0;
  word-break: break-all;
}

.dossier-mono {
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 11px;
}

.dossier-location-list li,
.dossier-evidence-list li {
  display: flex;
  justify-content: space-between;
  gap: 8px;
  font-size: 12px;
  word-break: break-all;
}

.dossier-observation-head {
  display: flex;
  justify-content: space-between;
  gap: 8px;
  font-size: 12px;
}

.dossier-observation-value {
  font-size: 12px;
  opacity: 0.85;
}

.dossier-observation-source {
  margin-left: 6px;
  font-size: 11px;
  opacity: 0.6;
}

.dossier-footer {
  flex: none;
}

/* 修前窄窗下把 .dossier-right 整列 display:none。而那一列装着
   「全部位置」「字段观察（含冲突）」「证据编号分配」三个 section——
   正是这个视图最核心的只读证据呈现。1280x800 的笔记本窗口（常见默认值）
   左右分屏，或任何 <=1200px 的视口，用户点中一条材料后右栏直接没了，
   只剩中间列表，且没有任何替代路径：没有抽屉、没有"查看详情"按钮。
   文件头 :11-15 承诺的"全部位置、同字节实例、字段观察"在窄窗下不可达。
   改成堆叠到下方：信息不丢，代价是滚一屏。 */
@media (max-width: 1200px) {
  .dossier-body {
    grid-template-columns: 220px minmax(0, 1fr);
  }

  .dossier-right {
    grid-column: 1 / -1;
    border-left: 0;
    border-top: 1px solid var(--c-border);
  }
}
</style>
