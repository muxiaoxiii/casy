<script setup>
/**
 * PinWindow —— 贴屏小窗（V2 规格 §7）。
 *
 * 挂在 `pin-main.js` 上，**不是** `main.js`：贴屏窗复用主入口会重复挂侧栏、
 * tray 监听和 drop handler。与便签窗同理（见 StickyNoteWindow 的注释）。
 *
 * 三条硬约束：
 *  · **只从 URL query 拿 asset ID，且必须是 UUID。** 后端只认
 *    `pin-<asset id>` 这种 label；这里再不信任一次前端传来的形状，
 *    一个畸形 ID 直接当"没有这张图"处理。
 *  · **贴的是资产引用，不是字节快照。** 每次显示都按 ID 重新读，
 *    所以原图被标注（产生新资产）不会影响已经贴出去的窗口，
 *    而关掉这个窗口也只是关掉一个视图。
 *  · **原图和标注图独立引用。** 一个资产只能贴一次（label 唯一），
 *    想同时看原图和标注图就贴两个不同的 asset ID。
 */
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { ElMessage } from 'element-plus'
import { casyContext } from '../../core/plugin/context'
import { isTauriRuntime } from '../../core/mockData'

const assetId = ref('')
const invalid = ref('')
const objectUrl = ref('')
const mediaType = ref('image/png')
const loading = ref(false)
const error = ref('')
const zoom = ref(1)
const alwaysOnTop = ref(true)

const ZOOM_STEPS = [0.5, 0.75, 1, 1.5, 2, 3, 4]
const native = computed(() => isTauriRuntime())

function readAssetId() {
  let raw = ''
  try {
    raw = new URLSearchParams(window.location.search).get('asset') || ''
  } catch {
    raw = ''
  }
  const value = raw.trim()
  const uuidShape = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i
  return uuidShape.test(value) ? value : ''
}

async function load() {
  const id = readAssetId()
  if (!id) {
    invalid.value = '没有可贴的资产 ID'
    return
  }
  assetId.value = id
  loading.value = true
  error.value = ''
  try {
    const [info, bytes] = await Promise.all([
      casyContext.capture.info(id),
      casyContext.capture.read(id),
    ])
    if (!info.ok || !bytes.ok || !bytes.data) {
      error.value = info.error || bytes.error || '图片读取失败'
      return
    }
    // 文件被移走时后端会明确说（`present:false`）。这时该提示"可重新捕获"，
    // 而不是把一次注定失败的读取说成"读取失败"。
    if (info.data && info.data.present === false) {
      error.value = '这张截图已不在磁盘上，可以到收件箱里重新捕获一张'
      return
    }
    mediaType.value = info.data?.mediaType || 'image/png'
    const binary = atob(bytes.data.data)
    const buffer = new ArrayBuffer(binary.length)
    const view = new Uint8Array(buffer)
    for (let i = 0; i < binary.length; i += 1) view[i] = binary.charCodeAt(i)
    objectUrl.value = URL.createObjectURL(new Blob([view], { type: mediaType.value }))
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e)
  } finally {
    loading.value = false
  }
}

function zoomIn() {
  const index = ZOOM_STEPS.findIndex((value) => value > zoom.value)
  if (index >= 0) zoom.value = ZOOM_STEPS[index]
}
function zoomOut() {
  const index = ZOOM_STEPS.findLastIndex((value) => value < zoom.value)
  if (index >= 0) zoom.value = ZOOM_STEPS[index]
}

async function toggleTop() {
  alwaysOnTop.value = !alwaysOnTop.value
  if (!native.value) return
  try {
    const { getCurrentWindow } = await import('@tauri-apps/api/window')
    await getCurrentWindow().setAlwaysOnTop(alwaysOnTop.value)
  } catch {
    /* 浏览器预览没有窗口 API */
  }
}

onMounted(() => {
  void load()
})

onBeforeUnmount(() => {
  if (objectUrl.value) URL.revokeObjectURL(objectUrl.value)
})

/** 重读：贴屏窗可能在原图被替换/修复之后还开着，给一次自己恢复的机会。 */
function reload() {
  releaseUrl()
  void load()
}

function releaseUrl() {
  if (objectUrl.value) {
    URL.revokeObjectURL(objectUrl.value)
    objectUrl.value = ''
  }
}
</script>

<template>
  <main class="pin-root">
    <header class="pin-bar">
      <span class="pin-title">贴图</span>
      <div class="pin-actions">
        <button type="button" class="pin-button" :disabled="zoom <= ZOOM_STEPS[0]" @click="zoomOut">−</button>
        <span class="pin-zoom">{{ Math.round(zoom * 100) }}%</span>
        <button type="button" class="pin-button" :disabled="zoom >= ZOOM_STEPS[ZOOM_STEPS.length - 1]" @click="zoomIn">+</button>
        <button type="button" class="pin-button" :aria-pressed="alwaysOnTop" @click="toggleTop">置顶</button>
      </div>
    </header>
    <p v-if="invalid" class="pin-error" role="alert">{{ invalid }}</p>
    <p v-else-if="loading" class="pin-hint">读取中…</p>
    <template v-else-if="error">
      <p class="pin-error" role="alert">{{ error }}</p>
      <p class="pin-retry-row">
        <button type="button" class="pin-button" @click="reload">重试</button>
      </p>
    </template>
    <div v-else-if="objectUrl" class="pin-canvas">
      <img :src="objectUrl" :style="{ width: `${zoom * 100}%` }" alt="贴图内容" draggable="false" />
    </div>
  </main>
</template>

<style scoped>
html, body, #app { height: 100%; margin: 0; }
.pin-root { display: flex; flex-direction: column; height: 100vh; overflow: hidden; }
/* 半透明条要用 token 配出来：写死 rgba(255,255,255,.7) 的话，三个暗色主题下
   整条工具栏会是一道亮带，压着上面的深色图片边界。 */
.pin-bar { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 4px 8px; background: color-mix(in srgb, var(--c-bg-card) 82%, transparent); border-bottom: 1px solid var(--c-border); -webkit-app-region: drag; }
.pin-title { font-size: 11px; font-weight: 600; }
.pin-actions { display: flex; align-items: center; gap: 4px; -webkit-app-region: no-drag; }
.pin-button { padding: 2px 6px; border: 1px solid var(--c-border); border-radius: 4px; background: transparent; color: var(--c-text); font-size: 11px; cursor: pointer; transition: border-color var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out), background var(--motion-fast) var(--ease-out); }
.pin-button:hover:not(:disabled) { border-color: var(--c-primary); color: var(--c-primary); }
.pin-button:active:not(:disabled) { background: var(--c-primary-light); }
.pin-button:disabled { opacity: 0.5; cursor: not-allowed; }
.pin-button[aria-pressed="true"] { border-color: var(--c-primary); color: var(--c-primary); background: var(--c-primary-light); }
.pin-zoom { font-size: 11px; min-width: 38px; text-align: center; color: var(--c-text-secondary); }
.pin-canvas { flex: 1; min-height: 0; overflow: auto; display: flex; align-items: flex-start; justify-content: center; padding: 8px; }
.pin-canvas img { display: block; height: auto; user-select: none; transition: width var(--motion-fast) var(--ease-out); }
.pin-hint, .pin-error { margin: 12px; font-size: 12px; color: var(--c-text-secondary); }
.pin-error { color: var(--c-danger); }
.pin-retry-row { margin: 0 12px 12px; }
</style>
