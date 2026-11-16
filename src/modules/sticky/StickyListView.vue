<script setup>
/**
 * StickyListView —— 便签管理与搜索（V2 规格 §6.1 / §6.4）。
 *
 * 这个视图跑在**主窗口**里（路由 `/sticky`），和便签小窗是两个进程入口：
 * 小窗用 `sticky-main.js` 单独打包，不挂侧栏、tray 和 drop handler。
 * 两边都通过 `ctx.sticky` 走同一套命令，所以在这里改完，小窗那边会收到
 * `sticky:changed` 事件并重新读取。
 *
 * 三条纪律：
 *  · **打开窗口走 `openStickyWindow(noteId)`，label 由后端拼。** 前端不许
 *    自己造 `sticky-xxx` 字符串去开窗——那是"从不可信路径传任意 label"。
 *  · **"送入"类操作全部非终结。** 送进 Inbox/知识/任务/日程只建关系和快照，
 *    不改便签本身，也不级联删已交付目标（规格 §6.4 最后一条）。
 *  · **归档不是删除。** `archiveStickyNote` 带 revision，是软删除；
 *    便签删了，它送出去的收件项/知识/任务还在。
 */
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { ElMessage } from 'element-plus'
import { useRouter } from 'vue-router'
import { casyContext } from '../../core/plugin/context'
import { safeListen } from '../../core/tauriEvents'
import { newOperationId } from '../../core/services/capture'
import { isTauriRuntime } from '../../core/mockData'
import StickyDeliverDialog from './components/StickyDeliverDialog.vue'
import StickyEditor from './components/StickyEditor.vue'

const router = useRouter()

const notes = ref([])
const loading = ref(false)
const error = ref('')
const query = ref('')
const showArchived = ref(false)
const editingId = ref('')
const delivering = ref(null)

let searchTimer = null
let unlistenStickyChanged = null

const filtered = computed(() => notes.value)
const editing = computed(() => notes.value.find((note) => note.id === editingId.value) || null)

async function load() {
  loading.value = true
  error.value = ''
  try {
    const result = await casyContext.sticky.list(query.value.trim() || undefined, showArchived.value)
    if (!result.ok) {
      error.value = result.error || '便签列表读取失败'
      return
    }
    notes.value = result.data || []
  } finally {
    loading.value = false
  }
}

function onQueryInput() {
  // 搜索防抖：每敲一个字就打一次 IPC 会让列表抖动，也浪费后端一次全表 LIKE。
  if (searchTimer) clearTimeout(searchTimer)
  searchTimer = setTimeout(() => { searchTimer = null; void load() }, 250)
}

async function create() {
  // 每次"新建"都是新 operationId——但**同一个** ID 重试不会建出第二张。
  const result = await casyContext.sticky.create(newOperationId('stk'), '新便签', '')
  if (!result.ok || !result.data) {
    ElMessage.error(result.error || '新建便签失败')
    return
  }
  editingId.value = result.data.id
  await load()
}

async function openWindow(id) {
  // 浏览器预览先说清楚，别先去打一次注定失败的 IPC 再说一遍。
  if (!isTauriRuntime()) {
    ElMessage.info('浏览器预览不会真的弹出独立窗口，请在 Casy 桌面应用中打开')
    return
  }
  const result = await casyContext.sticky.openWindow(id)
  if (!result.ok) {
    ElMessage.error(result.error || '打开便签窗口失败')
    return
  }
  // 后端在这一步就已经把窗建好（或聚焦已有的那个）了：label 是它按库里真实的
  // note ID 拼的 `sticky-<uuid>`，URL 也是它拼的 `sticky.html?note=<id>`。
  // 前端不参与造 label——那是"从不可信来源传任意 label"的口子。
  await load()
}

function edit(id) {
  editingId.value = editingId.value === id ? '' : id
}

function deliver(note) {
  delivering.value = note
}

/**
 * 打开投递结果。参数名必须是**目标视图真的会读**的那一个（与
 * `InboxExportDialog.openReceipt` 同一口径，那边刚修过同一类死链）：
 *  · 知识 → `/knowledge?select=<id>`
 *  · 任务 → `/tasks?edit=<id>`（TasksView.openTaskFromRoute）
 *  · 日程 → `/calendar?event=<id>`（CalendarView 的深链消费点）
 *  · 收件箱 → `/inbox`
 *
 * 曾经这里对任务和日程都推 `?focus=`——全仓 grep 只有生产者、零消费点，
 * 四个目标里两个点完只留下一个空的查询参数。
 */
function openTarget(kind, targetId) {
  // 收件箱没有 targetId（后端不返回），但恰恰是最该跳过去看一眼的目标——
  // 放在 `!targetId` 那道闸前面，否则送入 Inbox 之后哪儿都不去。
  if (kind === 'inbox') { router.push({ path: '/inbox' }); return }
  if (!targetId) return
  if (kind === 'knowledge') router.push({ path: '/knowledge', query: { select: targetId } })
  else if (kind === 'task') router.push({ path: '/tasks', query: { edit: targetId } })
  else if (kind === 'event') router.push({ path: '/calendar', query: { event: targetId } })
}

function onArchived() {
  editingId.value = ''
  void load()
}

onMounted(() => {
  void load()
  // 便签小窗保存之后，主窗口重读（规格 §6.2「其他窗口重新读取」）。
  //
  // **必须用 `safeListen`，不能用 `casyContext.on`。** 后端
  // `sticky.rs:653` 是 `tauri::Emitter::emit(handle, "sticky:changed", …)`——
  // 一个 Tauri 事件；而 `casyContext.on` 是插件 fiber 的总线，只收
  // `casyContext.emit()` 在进程内派发的东西。两者名字像，接的是两套系统：
  // 原来那行监听**永远不会有任何一次触发**，用户在便签小窗里改完，
  // 主窗口这一页的标题/预览/版本号全是旧的。
  //
  // 事件只带 {id, revision}，不带正文，所以这里整页重读而不是就地拼字段——
  // 卡片上的预览、图片数、"窗口已开"标记都要一起更新。
  unlistenStickyChanged = safeListen('sticky:changed', () => {
    void load()
  })
})

onBeforeUnmount(() => {
  if (searchTimer) clearTimeout(searchTimer)
  if (typeof unlistenStickyChanged === 'function') unlistenStickyChanged()
})
</script>

<template>
  <section class="sticky-view">
    <header class="sticky-head">
      <div>
        <h1>便签</h1>
        <p class="subtitle">桌面便签可以单独开窗摆在屏幕上；内容与 Inbox、任务、日程互通，但互不覆盖。</p>
      </div>
      <div class="head-actions">
        <el-input
          v-model="query"
          class="search"
          placeholder="搜索标题或正文"
          clearable
          aria-label="搜索便签"
          @input="onQueryInput"
        />
        <el-checkbox v-model="showArchived" aria-label="包含已归档" @change="load">含归档</el-checkbox>
        <el-button type="primary" @click="create">新建便签</el-button>
      </div>
    </header>

    <p v-if="error" class="view-error" role="alert">{{ error }}</p>
    <!-- 有错误时不许再显示"还没有便签"：那正是 EmptyState.vue 自己写明禁止的
         "把错误态当空态"——用户会以为库里真的没有便签。 -->
    <p v-if="loading" class="view-hint">读取中…</p>
    <p v-else-if="!error && !filtered.length" class="view-hint">还没有便签。点"新建便签"开始。</p>

    <TransitionGroup v-else tag="ul" name="vfade" class="note-grid" aria-label="便签列表">
      <li v-for="note in filtered" :key="note.id" class="note-card" :class="`is-${note.color}`">
        <button type="button" class="card-main" @click="edit(note.id)">
          <span class="card-title" :title="note.title || '未命名便签'">{{ note.title || '未命名便签' }}</span>
          <span class="card-preview">{{ note.preview || '（空）' }}</span>
          <span class="card-meta">
            <span v-if="note.assetCount" class="card-assets">图片 {{ note.assetCount }}</span>
            <span v-if="note.isOpen" class="card-open">窗口已开</span>
            <span class="card-rev">r{{ note.revision }}</span>
          </span>
        </button>
        <div class="card-actions">
          <el-button text type="primary" @click="openWindow(note.id)">开窗</el-button>
          <el-button text type="primary" @click="deliver(note)">送入…</el-button>
        </div>
      </li>
    </TransitionGroup>

    <section v-if="editing" class="inline-editor">
      <StickyEditor :note-id="editing.id" @archived="onArchived" />
    </section>

    <StickyDeliverDialog
      v-if="delivering"
      :note="delivering"
      @close="delivering = null"
      @delivered="(kind, id) => { delivering = null; openTarget(kind, id) }"
    />
  </section>
</template>

<style scoped>
.sticky-view { display: flex; flex-direction: column; gap: 16px; padding: 20px; }
.sticky-head { display: flex; flex-wrap: wrap; gap: 12px; align-items: flex-start; justify-content: space-between; }
.sticky-head h1 { margin: 0; font-size: var(--text-2xl); }
.subtitle { margin: 4px 0 0; font-size: 12px; color: var(--c-text-secondary); max-width: 520px; line-height: 1.7; }
.head-actions { display: flex; align-items: center; gap: 10px; }
.search { width: 220px; }
.view-error { margin: 0; font-size: 12px; color: var(--c-danger); }
.view-hint { margin: 0; font-size: 13px; color: var(--c-text-secondary); }
.note-grid { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: repeat(auto-fill, minmax(220px, 1fr)); gap: 12px; }
/* 纸面 + 墨色成对（theme.css 的 `--sticky-*`）。曾经是 `#fdf6e3` 配 `--c-text`：
   暗色主题下近白压浅纸 ≈ 1.05:1，整张便签卡一个字都看不见。 */
.note-card { display: flex; flex-direction: column; border: 1px solid var(--c-border); border-radius: 10px; overflow: hidden; background: var(--c-bg-card); color: var(--c-text); transition: border-color var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out); }
.note-card:hover { border-color: var(--c-primary); }
.note-card.is-amber { background: var(--sticky-paper-amber); }
.note-card.is-sky { background: var(--sticky-paper-sky); }
.note-card.is-mint { background: var(--sticky-paper-mint); }
.note-card.is-lilac { background: var(--sticky-paper-lilac); }
.note-card.is-slate { background: var(--sticky-paper-slate); }
.card-main { display: flex; flex-direction: column; gap: 6px; padding: 12px; border: none; background: transparent; color: inherit; text-align: left; cursor: pointer; transition: background var(--motion-fast) var(--ease-out); }
.card-main:hover { background: color-mix(in srgb, var(--sticky-ink) 5%, transparent); }
.card-main:active { transform: scale(0.995); }
.card-title { font-size: 14px; font-weight: 600; color: var(--sticky-ink); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.card-preview { font-size: 12px; color: var(--sticky-ink-secondary); line-height: 1.6; max-height: 3.2em; overflow: hidden; }
.card-meta { display: flex; gap: 8px; font-size: 11px; color: var(--sticky-ink-secondary); }
.card-actions { display: flex; justify-content: flex-end; gap: 4px; padding: 0 8px 8px; }
.inline-editor { min-height: 320px; border: 1px solid var(--c-border); border-radius: 10px; overflow: hidden; }
/* 窄窗：搜索框撑满一行，卡片网格退回单列（不换成钻取式，与全仓 master-detail 堆叠口径一致）。 */
@media (max-width: 640px) {
  .sticky-view { padding: 14px; }
  .sticky-head { flex-direction: column; }
  .head-actions { width: 100%; flex-wrap: wrap; }
  .search { flex: 1; min-width: 0; width: auto; }
  .note-grid { grid-template-columns: 1fr; }
  .inline-editor { min-height: 260px; }
}
</style>
