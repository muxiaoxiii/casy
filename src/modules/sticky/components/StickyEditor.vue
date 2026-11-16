<script setup>
/**
 * StickyEditor —— 便签紧凑编辑器（V2 规格 §6.2）。
 *
 * 五条硬约束，改之前先读：
 *  1. **CAS，不是 last-write-wins。** 每次保存都带 `expectedRevision`（组件
 *     读到的那一版）。后端 `UPDATE ... WHERE id=? AND revision=?`，0 行就回
 *     `status:'conflict'` 并把服务端当前版本一起带回来。组件收到冲突
 *     **绝不自动重试**——自动重试就是把用户刚写的字静默盖掉，那正是 CAS 要防的事。
 *  2. **IME 合成中不发保存。** `compositionstart` 到 `compositionend` 之间
 *     textarea 里是半截拼音，此刻提交等于把乱码存进库。防抖定时器在这期间挂起，
 *     `compositionend` 再重启。
 *  3. **没落库不显示"已保存"。** 状态机只有收到后端 `status:'saved'` 才进
 *     `saved`；防抖倒计时期间是 `dirty`，写入期间是 `saving`。
 *  4. **失焦 flush。** 用户切窗/点别处时如果有未发送的草稿，立刻发一次；
 *     失败要把本地内容留着并显示重试（`editor_recovery` 的便签分支接着兜）。
 *  5. **附件只按 asset ID。** 删图片只删 `entity_asset_links` 行，不删资产文件——
 *     同一个资产可能还挂在 Inbox/任务/日程/案件上。
 */
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { casyContext } from '../../../core/plugin/context'
import { isTauriRuntime } from '../../../core/mockData'
import { useDraftRecovery } from '../../../composables/useDraftRecovery'
import StickyAssetStrip from './StickyAssetStrip.vue'

const props = defineProps({
  /** 便签 ID。为空表示"新建中"，此时不自动保存。 */
  noteId: { type: String, default: '' },
  /** 紧凑模式：便签小窗用更小的字号和更矮的行高。 */
  compact: { type: Boolean, default: false },
})
const emit = defineEmits(['saved', 'conflict', 'archived'])

const SAVE_DEBOUNCE_MS = 700
const COLORS = [
  { value: 'amber', label: '琥珀' },
  { value: 'sky', label: '天青' },
  { value: 'mint', label: '薄荷' },
  { value: 'lilac', label: '藕荷' },
  { value: 'slate', label: '石板' },
]

const title = ref('')
const body = ref('')
const color = ref('amber')
const assetIds = ref([])
const revision = ref(0)
const loaded = ref(false)

/** idle / dirty / saving / saved / error / conflict */
const state = ref('idle')
const error = ref('')
const conflict = ref(null)
/** 本地恢复草稿（保存失败时用户内容仍在，并可显式重试）。 */
const pendingRetry = ref(false)

let saveTimer = null
let composing = false
let inFlight = null
/**
 * 强退兜底：便签的编辑恢复草稿（`editor_recovery` 的 sticky 显式类型）。
 * 存的是 note ID + 基于的 revision + 正文，重启后**另建一张**"（恢复草稿）"
 * 便签，绝不写回原便签（规格 §6.2「重启后冲突保留双方，不自动覆盖」）。
 */
const recovery = useDraftRecovery('sticky')

const dirty = computed(() => state.value === 'dirty' || state.value === 'saving')
const statusText = computed(() => {
  switch (state.value) {
    case 'dirty':
      return '未保存'
    case 'saving':
      return '保存中…'
    case 'saved':
      return '已保存'
    case 'error':
      return '保存失败'
    case 'conflict':
      return '有冲突'
    default:
      return ''
  }
})

async function load(id) {
  if (!id) return
  const result = await casyContext.sticky.get(id)
  if (!result.ok || !result.data) {
    error.value = result.error || '便签读取失败'
    state.value = 'error'
    return
  }
  const note = result.data
  title.value = note.title || ''
  body.value = note.bodyMarkdown || ''
  color.value = note.color || 'amber'
  assetIds.value = Array.isArray(note.assetIds) ? [...note.assetIds] : []
  revision.value = note.revision || 0
  loaded.value = true
  state.value = 'idle'
  error.value = ''
  conflict.value = null
}

/** 标记为待保存并重启防抖。合成中调用只改状态，不起定时器。 */
function markDirty() {
  if (composing) {
    if (state.value !== 'saving') state.value = 'dirty'
    return
  }
  if (state.value !== 'saving') state.value = 'dirty'
  scheduleSave()
}

function scheduleSave() {
  if (saveTimer) clearTimeout(saveTimer)
  saveTimer = setTimeout(() => {
    saveTimer = null
    void flush()
  }, SAVE_DEBOUNCE_MS)
}

function onCompositionStart() {
  composing = true
  // 合成一开始就把挂起的定时器撤掉：宁可晚 700ms 存，不能存半截拼音。
  if (saveTimer) {
    clearTimeout(saveTimer)
    saveTimer = null
  }
}

function onCompositionEnd() {
  composing = false
  if (state.value === 'dirty') scheduleSave()
}

/**
 * 真正发一次保存。返回是否成功——失焦/关窗时调用方要据此决定能不能放行。
 */
async function flush() {
  if (!props.noteId || !loaded.value) return true
  if (state.value !== 'dirty') return true
  if (composing) return false
  state.value = 'saving'
  error.value = ''
  const basedOn = revision.value
  // 先把当前草稿落到恢复账本里，再去发 CAS 写入。顺序反了的话，
  // 进程在两次 IPC 之间被 kill，用户看到的最后一次成功保存是旧的。
  recovery.checkpoint({ id: props.noteId, title: title.value, content: body.value, baseRevision: basedOn })
  const promise = casyContext.sticky.update({
    id: props.noteId,
    expectedRevision: basedOn,
    title: title.value,
    bodyMarkdown: body.value,
    color: color.value,
    assetIds: assetIds.value,
  })
  inFlight = promise
  const result = await promise
  if (inFlight === promise) inFlight = null
  if (!result.ok) {
    state.value = 'error'
    error.value = result.error || '保存失败'
    pendingRetry.value = true
    return false
  }
  const data = result.data || {}
  if (data.status === 'saved' && data.note) {
    revision.value = data.note.revision
    assetIds.value = Array.isArray(data.note.assetIds) ? [...data.note.assetIds] : []
    state.value = 'saved'
    pendingRetry.value = false
    recovery.clear()
    emit('saved', data.note)
    return true
  }
  // 冲突：把服务端当前版本交出去，让用户自己决定。**不覆盖本地内容。**
  state.value = 'conflict'
  conflict.value = data.currentNote || null
  error.value = data.message || '此便签已在别处修改'
  emit('conflict', data)
  return false
}

/** 失焦 flush。切窗、点侧栏、最小化都会走到这里。 */
async function onBlur() {
  if (state.value === 'dirty') await flush()
}

/**
 * 保存失败后由用户显式重试。**不自动重试**——见文件头第 1 条。
 *
 * 先把状态拨回 dirty：`flush()` 的早退条件是 `state !== 'dirty'`，失败后停在
 * error 态，直接调 flush 会一声不响地返回 true，用户点了"重试保存"却什么都没发生。
 */
async function retry() {
  pendingRetry.value = false
  state.value = 'dirty'
  await flush()
}

/**
 * 用户选择"用我的版本覆盖"时才覆盖。这是**明确的第二次用户意图**，
 * 不是组件自作主张：要用服务端最新版本作 baseRevision 再写一次。
 */
async function overwriteWithMine() {
  if (!conflict.value) return
  revision.value = conflict.value.revision
  conflict.value = null
  state.value = 'dirty'
  await flush()
}

/** 用户选择"采用别处的版本"：把服务端内容读进来，本地草稿丢弃（用户点的）。 */
function adoptRemote() {
  if (!conflict.value) return
  const remote = conflict.value
  title.value = remote.title || ''
  body.value = remote.bodyMarkdown || ''
  color.value = remote.color || 'amber'
  assetIds.value = Array.isArray(remote.assetIds) ? [...remote.assetIds] : []
  revision.value = remote.revision
  conflict.value = null
  state.value = 'idle'
  error.value = ''
}

async function archive() {
  if (!props.noteId) return
  const result = await casyContext.sticky.archive(props.noteId, revision.value)
  if (!result.ok) {
    ElMessage.error(result.error || '归档失败')
    return
  }
  if (result.data?.status !== 'saved') {
    // 归档也走 CAS：版本过期就告诉用户，不静默删。
    ElMessage.warning(result.data?.message || '便签已被别处修改，未归档')
    if (result.data?.currentNote) {
      revision.value = result.data.currentNote.revision
    }
    return
  }
  ElMessage.success('已归档')
  emit('archived', props.noteId)
}

/**
 * 别的窗口改完之后重新装载。**只在本地不脏时调用**——本地有未保存内容时
 * 直接覆盖就是把用户正在打的字丢掉，那正是 CAS 要防的事。便签小窗收到
 * `sticky:changed` 后会先问一句再走这里（见 StickyNoteWindow）。
 */
function reload(note) {
  if (state.value === 'dirty' || state.value === 'saving') {
    ElMessage.warning('本地有未保存的修改，请先保存或显式选择保留哪一边')
    return false
  }
  title.value = note.title || ''
  body.value = note.bodyMarkdown || ''
  color.value = note.color || 'amber'
  assetIds.value = Array.isArray(note.assetIds) ? [...note.assetIds] : []
  revision.value = note.revision || 0
  state.value = 'idle'
  error.value = ''
  conflict.value = null
  return true
}

function onAssetsChanged(next) {
  assetIds.value = Array.isArray(next) ? [...next] : []
  markDirty()
}

watch(
  () => props.noteId,
  async (id) => {
    loaded.value = false
    await load(id)
  },
)

onMounted(() => {
  if (props.noteId) void load(props.noteId)
  // 便签小窗里 window 的 blur 才会触发；主窗口里用不上这个兜底也不碍事。
  window.addEventListener('blur', onBlur)
})

onBeforeUnmount(() => {
  window.removeEventListener('blur', onBlur)
  if (saveTimer) clearTimeout(saveTimer)
  // 组件卸载时如果有正在飞的写入，等它落定。直接丢掉的后果是用户看到
  // "已保存"其实没存——禁止在尚未持久提交时显示成功。
  if (inFlight) inFlight.catch(() => {})
})

defineExpose({ flush, retry, archive, reload })
</script>

<template>
  <section class="sticky-editor" :class="[`is-${color}`, { 'is-compact': compact }]">
    <header class="editor-head">
      <input
        v-model="title"
        class="title-input"
        aria-label="便签标题"
        placeholder="标题"
        @input="markDirty"
      />
      <span v-if="statusText" class="save-state" :class="`is-${state}`" role="status">{{ statusText }}</span>
    </header>

    <textarea
      v-model="body"
      class="body-input"
      aria-label="便签正文"
      placeholder="写点什么…（支持 Markdown）"
      @input="markDirty"
      @compositionstart="onCompositionStart"
      @compositionend="onCompositionEnd"
      @blur="onBlur"
    />

    <StickyAssetStrip :asset-ids="assetIds" @changed="onAssetsChanged" />

    <p v-if="error" class="editor-error" role="alert">{{ error }}</p>

    <div v-if="conflict" class="conflict-box" role="alert">
      <p class="conflict-title">此便签已在别处修改（你基于第 {{ conflict.revision }} 版）</p>
      <p class="conflict-body">本地仍保留着你写的版本。可以选择保留哪一边，我们不会替你覆盖。</p>
      <div class="conflict-actions">
        <el-button size="small" @click="adoptRemote">采用别处的版本</el-button>
        <el-button size="small" type="primary" @click="overwriteWithMine">用我的版本覆盖</el-button>
      </div>
    </div>

    <footer class="editor-foot">
      <div class="color-picker" role="group" aria-label="便签颜色">
        <button
          v-for="entry in COLORS"
          :key="entry.value"
          type="button"
          class="color-dot"
          :class="`is-${entry.value}`"
          :aria-label="entry.label"
          :aria-pressed="color === entry.value"
          @click="color = entry.value; markDirty()"
        />
      </div>
      <div class="foot-actions">
        <el-button v-if="pendingRetry" size="small" type="warning" @click="retry">重试保存</el-button>
        <el-button size="small" :disabled="!props.noteId" @click="archive">归档</el-button>
      </div>
    </footer>

    <p v-if="!isTauriRuntime()" class="preview-hint">浏览器预览不会真的写入，请在 Casy 桌面应用中编辑便签。</p>
  </section>
</template>

<style scoped>
.sticky-editor { display: flex; flex-direction: column; gap: 10px; height: 100%; padding: 12px; box-sizing: border-box; }
.sticky-editor.is-compact { gap: 8px; padding: 10px; }
.sticky-editor.is-amber { background: var(--sticky-paper-amber); }
.sticky-editor.is-sky { background: var(--sticky-paper-sky); }
.sticky-editor.is-mint { background: var(--sticky-paper-mint); }
.sticky-editor.is-lilac { background: var(--sticky-paper-lilac); }
.sticky-editor.is-slate { background: var(--sticky-paper-slate); }
.editor-head { display: flex; align-items: center; gap: 8px; }
/* 墨色跟着纸走（theme.css 的 `--sticky-ink*`）：不能再用 `--c-text`，
   那个变量在暗色主题里是近白，压在浅纸上整块编辑器不可见。 */
.title-input { flex: 1; min-width: 0; border: none; background: transparent; font-size: 15px; font-weight: 600; color: var(--sticky-ink); outline: none; }
.is-compact .title-input { font-size: 14px; }
.save-state { flex-shrink: 0; font-size: 11px; color: var(--sticky-ink-secondary); transition: color var(--motion-fast) var(--ease-out); }
.save-state.is-dirty, .save-state.is-saving { color: var(--c-warning); }
.save-state.is-error { color: var(--c-danger); }
.save-state.is-conflict { color: var(--c-danger); }
.body-input { flex: 1; min-height: 120px; border: none; background: transparent; resize: none; font-size: 14px; line-height: 1.7; color: var(--sticky-ink); outline: none; font-family: inherit; }
.is-compact .body-input { min-height: 80px; font-size: 13px; }
.editor-error { margin: 0; font-size: 12px; color: var(--c-danger); white-space: pre-wrap; }
.conflict-box { padding: 10px; border: 1px solid var(--c-danger); border-radius: 8px; background: var(--c-danger-light); }
.conflict-title { margin: 0 0 4px; font-size: 12px; font-weight: 600; color: var(--sticky-ink); }
.conflict-body { margin: 0 0 8px; font-size: 12px; color: var(--sticky-ink-secondary); line-height: 1.6; }
.conflict-actions { display: flex; gap: 8px; }
.editor-foot { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.color-picker { display: flex; gap: 6px; }
.color-dot { width: 16px; height: 16px; border-radius: 50%; border: 2px solid transparent; cursor: pointer; padding: 0; transition: transform var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out); }
.color-dot:hover { transform: scale(1.14); }
.color-dot:active { transform: scale(0.94); }
.color-dot[aria-pressed="true"] { border-color: var(--c-primary); }
.color-dot.is-amber { background: var(--sticky-paper-amber); }
.color-dot.is-sky { background: var(--sticky-paper-sky); }
.color-dot.is-mint { background: var(--sticky-paper-mint); }
.color-dot.is-lilac { background: var(--sticky-paper-lilac); }
.color-dot.is-slate { background: var(--sticky-paper-slate); }
.preview-hint { margin: 0; font-size: 11px; color: var(--sticky-ink-secondary); }
</style>
