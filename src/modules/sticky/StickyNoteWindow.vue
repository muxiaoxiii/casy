<script setup>
/**
 * StickyNoteWindow —— 便签独立小窗的根组件（V2 规格 §6.1 / §6.3）。
 *
 * 这个组件挂在 `sticky-main.js` 上，**不是** `main.js`：便签窗如果复用主入口，
 * 就会把侧栏、tray 监听、全局 drop handler 全部再挂一遍（规格 §6.1 明令禁止）。
 *
 * 窗口 label 由后端按 `sticky-<note id>` 造；这里只从 URL query 里读 note ID，
 * 然后自己校验它是 UUID——一个不合法的 ID 直接当"没有这条便签"处理，
 * 绝不拿它去拼路径或者开别的资源。
 *
 * 三条硬约束：
 *  · **几何单独存，不 revision。** resize/move 防抖后调 `setWindowState`；
 *     它只动 `sticky_windows` 表。绝不为挪窗口去 `updateStickyNote`——
 *     那会把正在打字的那个窗立刻顶成版本冲突。
 *  · **关窗等写入落定。** `beforeunload` 里先把编辑器未发送的草稿 flush 完，
 *     再标 `is_open=0`。反过来（先关再写）会让用户丢字。
 *  · **关窗不删便签。** 只 `closeStickyWindow(id)`，它只把 `is_open` 置 0。
 */
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { ElMessage } from 'element-plus'
import { casyContext } from '../../core/plugin/context'
import { isTauriRuntime } from '../../core/mockData'
import StickyEditor from './components/StickyEditor.vue'

const GEOMETRY_DEBOUNCE_MS = 400
const DEFAULT_WIDTH = 320
const DEFAULT_HEIGHT = 360

const noteId = ref('')
const invalid = ref(false)
const noteTitle = ref('')
const alwaysOnTop = ref(false)

const editorRef = ref(null)
let geometryTimer = null
let unlisten = null
let moveFlushPending = false

const native = computed(() => isTauriRuntime())

/** 从 `?note=<id>` 取 ID。必须是 UUID——后端也只认这个形状的 label。 */
function readNoteId() {
  let raw = ''
  try {
    raw = new URLSearchParams(window.location.search).get('note') || ''
  } catch {
    raw = ''
  }
  const value = raw.trim()
  if (!value) return ''
  // 不 import uuid 库：手写形状判断足够，而且少了便签窗的一个依赖。
  const uuidShape = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i
  return uuidShape.test(value) ? value : ''
}

async function loadNote() {
  const id = readNoteId()
  if (!id) {
    invalid.value = true
    return
  }
  noteId.value = id
  const result = await casyContext.sticky.get(id)
  if (!result.ok || !result.data) {
    invalid.value = true
    ElMessage.error(result.error || '便签不存在或已归档')
    return
  }
  noteTitle.value = result.data.title || '便签'
  // 打开即标记"窗口开着"，让主窗口的列表显示"窗口已开"、重启时能恢复。
  await persistGeometry({ isOpen: true })
}

/** 屏幕是否还在、标题栏是否可见，由 Tauri 自己判定；这里只负责把看到的坐标存下来。 */
async function persistGeometry(extra = {}) {
  if (!noteId.value) return
  const payload = { noteId: noteId.value }
  if (native.value) {
    try {
      const { getCurrentWindow } = await import('@tauri-apps/api/window')
      const win = getCurrentWindow()
      const [size, position, factor] = await Promise.all([
        win.innerSize(),
        win.outerPosition(),
        win.scaleFactor(),
      ])
      // 逻辑坐标 = 物理 / scaleFactor。多屏 Retina/非 Retina 混用时存逻辑坐标，
      // 恢复时按当时那块屏的 scale 换算回去（规格 §6.3）。
      payload.width = size.width / factor
      payload.height = size.height / factor
      payload.x = position.x / factor
      payload.y = position.y / factor
    } catch {
      // 浏览器预览拿不到窗口 API：退回默认尺寸，不让整个流程失败。
      payload.width = DEFAULT_WIDTH
      payload.height = DEFAULT_HEIGHT
    }
  } else {
    payload.width = DEFAULT_WIDTH
    payload.height = DEFAULT_HEIGHT
  }
  Object.assign(payload, extra)
  await casyContext.sticky.setWindowState(payload)
}

function scheduleGeometry() {
  // 拖动/缩放中每帧都写库会把 SQLite 打满，也会和正在进行的正文保存抢写锁。
  if (geometryTimer) clearTimeout(geometryTimer)
  moveFlushPending = true
  geometryTimer = setTimeout(() => {
    geometryTimer = null
    moveFlushPending = false
    void persistGeometry()
  }, GEOMETRY_DEBOUNCE_MS)
}

async function onBeforeUnload() {
  if (geometryTimer) {
    clearTimeout(geometryTimer)
    geometryTimer = null
  }
  // 顺序要紧：先把正文写完，再关窗标记。反了就会丢最后一次输入。
  const instance = editorRef.value
  if (instance && typeof instance.flush === 'function') {
    try {
      await instance.flush()
    } catch {
      /* flush 失败时本地草稿仍在编辑器里，且 editor_recovery 已兜住 */
    }
  }
  if (moveFlushPending) await persistGeometry()
  if (noteId.value) {
    await casyContext.sticky.setWindowState({ noteId: noteId.value, isOpen: false })
  }
}

/**
 * 切换置顶。
 *
 * **必须同时做两件事**：把 flag 存进 `sticky_windows`，并且对**当前这个窗口**
 * 调 `setAlwaysOnTop`。原来只做了前者——后端 `sticky.rs:445/503` 只在建窗和
 * 启动恢复时读这个 flag 并 apply，运行中改它没有任何人去看。于是勾选"置顶"
 * 之后窗口纹丝不动，直到关掉重开才生效：一个看着有反应、实际什么都没做的开关。
 */
async function toggleTop() {
  const next = alwaysOnTop.value
  await persistGeometry({ alwaysOnTop: next })
  if (!native.value) return
  try {
    const { getCurrentWindow } = await import('@tauri-apps/api/window')
    await getCurrentWindow().setAlwaysOnTop(next)
  } catch {
    /* 浏览器预览没有窗口 API */
  }
}

onMounted(async () => {
  await loadNote()
  if (native.value && noteId.value) {
    try {
      const { getCurrentWindow } = await import('@tauri-apps/api/window')
      const win = getCurrentWindow()
      // 用 onResized/onMoved 而不是 requestAnimationFrame 轮询：
      // 轮询会在拖动时每帧打一次 IPC。
      await win.onResized(() => scheduleGeometry())
      await win.onMoved(() => scheduleGeometry())
      await win.onCloseRequested(async (event) => {
        // 拦住这次关闭，等写入落定后再真的关。直接放行会丢掉最后几百毫秒的输入。
        event.preventDefault()
        await onBeforeUnload()
        await win.close()
      })
    } catch {
      /* 浏览器预览没有窗口事件，忽略 */
    }
    try {
      const { listen } = await import('@tauri-apps/api/event')
      // 只带 {id, revision}，不带正文。所以这里必须自己回去取，不能靠事件内容还原。
      unlisten = await listen('sticky:changed', (event) => {
        void (async () => {
          const payload = event.payload || {}
          if (!payload.id || payload.id !== noteId.value) return
          await nextTick()
          const instance = editorRef.value
          if (!instance || typeof instance.reload !== 'function') return
          ElMessage.info('此便签已在别处修改，正在重新读取')
          const result = await casyContext.sticky.get(noteId.value)
          if (result.ok && result.data) instance.reload(result.data)
        })().catch(() => {
          /* 重读失败不弹第二次错误：编辑器里还留着本地内容 */
        })
      })
    } catch {
      /* 事件不可用时刷新就靠用户手动 */
    }
  }
  window.addEventListener('beforeunload', onBeforeUnload)
})

onBeforeUnmount(() => {
  window.removeEventListener('beforeunload', onBeforeUnload)
  if (geometryTimer) clearTimeout(geometryTimer)
  if (typeof unlisten === 'function') unlisten()
})
</script>

<template>
  <main class="sticky-window-root">
    <header class="window-bar">
      <span class="window-title">{{ noteTitle || '便签' }}</span>
      <label class="pin-toggle">
        <input v-model="alwaysOnTop" type="checkbox" aria-label="置顶" @change="toggleTop" />
        置顶
      </label>
    </header>
    <p v-if="invalid" class="invalid-hint" role="alert">没有找到这条便签（可能已归档）。可以在主窗口的"便签"页重新打开。</p>
    <StickyEditor v-else ref="editorRef" :note-id="noteId" compact />
  </main>
</template>

<style scoped>
html, body, #app { height: 100%; margin: 0; }
.sticky-window-root { display: flex; flex-direction: column; height: 100vh; overflow: hidden; }
.window-bar { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 6px 10px; background: color-mix(in srgb, var(--c-bg-card) 82%, transparent); border-bottom: 1px solid var(--c-border); -webkit-app-region: drag; transition: border-color var(--motion-fast) var(--ease-out); }
.window-title { font-size: 12px; font-weight: 600; color: var(--c-text); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.pin-toggle { display: inline-flex; align-items: center; gap: 4px; font-size: 11px; color: var(--c-text-secondary); -webkit-app-region: no-drag; cursor: pointer; transition: color var(--motion-fast) var(--ease-out); }
.pin-toggle:hover { color: var(--c-primary); }
.invalid-hint { margin: 16px; font-size: 12px; color: var(--c-danger); line-height: 1.7; }
</style>
