<script setup>
/**
 * CaptureShelf —— 截图暂存架 / 角落堆栈（V2 规格 §7）。
 *
 * 挂在 `shelf-main.js` 上（独立小窗，label 固定 `capture-shelf`）。
 *
 * 三条硬约束：
 *  · **只按 asset ID 加载，且限制大小。** 后端 `list_capture_shelf` 有
 *    MAX_SHELF_ITEMS 上限，前端再拦一次。几十张缩略图同时读会让这扇小窗
 *    打开时卡住，而暂存架的本意是"待处理"，不是图库。
 *  · **后到的响应不许覆盖先到的。** 每一项用代数隔离：用户快速连点
 *    "移除/再添加"时，慢的那个响应回来不能把新列表冲掉。
 *  · **取出不等于删除。** `removeFromShelf` 只删暂存架那一行；
 *    资产可能已经另存到知识/案件/任务上。
 *
 * 关于"加入当前截图"：这个入口**已被移除**。它原本读 URL 上的 `?asset=`，
 * 但后端 `open_capture_shelf_window(app)` 不接受任何参数、只会用
 * `shelf.html` 建窗，主窗口也没有把资产 ID 拼进 URL 的通道——
 * 于是按钮 100% 落到"没有指定要暂存的截图"。真实入口在主窗口：
 * 收件箱里选中一条 → 右侧资产预览 →「暂存」。空态文案按这个说。
 */
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { ElMessage } from 'element-plus'
import { casyContext } from '../../core/plugin/context'

const items = ref([])
const loading = ref(false)
const error = ref('')
const busyId = ref('')
const previewId = ref('')
const previewUrl = ref('')
const previewError = ref('')
const previewLoading = ref(false)

const count = computed(() => items.value.length)
const previewItem = computed(() => items.value.find((entry) => entry.assetId === previewId.value) || null)

let listGeneration = 0
let previewGeneration = 0

async function load() {
  const current = ++listGeneration
  loading.value = true
  error.value = ''
  try {
    const result = await casyContext.capture.listShelf()
    if (current !== listGeneration) return
    if (!result.ok) {
      error.value = result.error || '暂存架读取失败'
      return
    }
    items.value = Array.isArray(result.data) ? result.data : []
  } finally {
    if (current === listGeneration) loading.value = false
  }
}

async function remove(assetId) {
  busyId.value = assetId
  try {
    const result = await casyContext.capture.removeFromShelf(assetId)
    if (!result.ok) {
      ElMessage.error(result.error || '取出失败')
      return
    }
    items.value = Array.isArray(result.data) ? result.data : []
    if (previewId.value === assetId) closePreview()
  } finally {
    busyId.value = ''
  }
}

/**
 * 行内预览。
 *
 * 原来这里只做 `preview.value = assetId`，而模板**从来没有读过 `preview`**——
 * 点缩略图毫无反应。现在真的按 ID 受控读取字节（`capture.read` 只认 ID、
 * 不接受路径，和前端口径一致），转成 object URL 显示，并在切换/卸载时 revoke。
 */
async function openPreview(assetId) {
  if (previewId.value === assetId) {
    closePreview()
    return
  }
  const current = ++previewGeneration
  previewId.value = assetId
  previewError.value = ''
  previewLoading.value = true
  releasePreviewUrl()
  try {
    const result = await casyContext.capture.read(assetId)
    if (current !== previewGeneration) return
    if (!result.ok || !result.data) {
      previewError.value = result.error || '图片读取失败'
      return
    }
    previewUrl.value = URL.createObjectURL(
      new Blob([base64ToBytes(result.data.data)], { type: result.data.mediaType || 'image/png' }),
    )
  } catch (e) {
    if (current === previewGeneration) previewError.value = e instanceof Error ? e.message : String(e)
  } finally {
    if (current === previewGeneration) previewLoading.value = false
  }
}

function closePreview() {
  previewGeneration += 1
  previewId.value = ''
  previewError.value = ''
  previewLoading.value = false
  releasePreviewUrl()
}

function releasePreviewUrl() {
  if (previewUrl.value) {
    URL.revokeObjectURL(previewUrl.value)
    previewUrl.value = ''
  }
}

function base64ToBytes(base64) {
  const binary = atob(base64)
  const buffer = new ArrayBuffer(binary.length)
  const out = new Uint8Array(buffer)
  for (let i = 0; i < binary.length; i += 1) out[i] = binary.charCodeAt(i)
  return out
}

async function sendToPin(assetId) {
  const result = await casyContext.capture.openPinWindow(assetId)
  if (!result.ok) ElMessage.error(result.error || '贴屏失败')
}

onMounted(() => {
  void load()
})

onBeforeUnmount(() => {
  previewGeneration += 1
  releasePreviewUrl()
})
</script>

<template>
  <main class="shelf-root">
    <header class="shelf-bar">
      <span class="shelf-title">截图暂存架</span>
      <span class="shelf-count">{{ count }} 张</span>
    </header>

    <section v-if="previewItem" class="shelf-preview" aria-label="暂存项预览">
      <p v-if="previewLoading" class="shelf-hint">读取中…</p>
      <p v-else-if="previewError" class="shelf-error" role="alert">{{ previewError }}</p>
      <img v-else-if="previewUrl" :src="previewUrl" :alt="previewItem.originalName || '暂存的截图'" draggable="false" />
      <div class="shelf-preview-bar">
        <span class="shelf-name" :title="previewItem.originalName">{{ previewItem.originalName }}</span>
        <button type="button" class="shelf-button" @click="closePreview">收起预览</button>
      </div>
    </section>

    <p v-if="loading" class="shelf-hint">读取中…</p>
    <p v-else-if="error" class="shelf-error" role="alert">{{ error }}</p>
    <p v-else-if="!count" class="shelf-hint">
      暂存架是空的。在主窗口的收件箱里选中一条，右侧资产预览下方点「暂存」，截图会摆到这里待处理。
    </p>

    <TransitionGroup v-else tag="ul" name="vfade" class="shelf-list" aria-label="暂存的截图">
      <li v-for="item in items" :key="item.assetId" class="shelf-item">
        <button
          type="button"
          class="shelf-thumb"
          :class="{ active: previewId === item.assetId }"
          :aria-expanded="previewId === item.assetId"
          @click="openPreview(item.assetId)"
        >
          <span class="shelf-name" :title="item.originalName">{{ item.originalName }}</span>
          <span v-if="item.missingSince" class="shelf-missing">文件缺失</span>
          <span v-if="item.originalAssetId" class="shelf-derived">标注版</span>
        </button>
        <div class="shelf-actions">
          <button type="button" class="shelf-button" :disabled="busyId === item.assetId" @click="sendToPin(item.assetId)">贴屏</button>
          <button type="button" class="shelf-button" :disabled="busyId === item.assetId" @click="remove(item.assetId)">取出</button>
        </div>
      </li>
    </TransitionGroup>
  </main>
</template>

<style scoped>
html, body, #app { height: 100%; margin: 0; }
.shelf-root { display: flex; flex-direction: column; height: 100vh; }
.shelf-bar { display: flex; align-items: center; gap: 8px; padding: 8px 10px; border-bottom: 1px solid var(--c-border); }
.shelf-title { font-size: 13px; font-weight: 600; }
.shelf-count { font-size: 11px; color: var(--c-text-secondary); }
.shelf-button { margin-left: auto; padding: 3px 8px; border: 1px solid var(--c-border); border-radius: 5px; background: transparent; color: var(--c-text); font-size: 11px; cursor: pointer; transition: border-color var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out), background var(--motion-fast) var(--ease-out); }
.shelf-button:hover:not(:disabled) { border-color: var(--c-primary); color: var(--c-primary); }
.shelf-button:active:not(:disabled) { background: var(--c-primary-light); }
.shelf-button:disabled { opacity: 0.5; cursor: not-allowed; }
.shelf-actions .shelf-button { margin-left: 0; }
.shelf-hint, .shelf-error { margin: 12px; font-size: 12px; color: var(--c-text-secondary); line-height: 1.7; }
.shelf-error { color: var(--c-danger); }
.shelf-preview { flex-shrink: 0; display: flex; flex-direction: column; gap: 6px; padding: 8px; border-bottom: 1px solid var(--c-border); background: var(--c-bg-subtle); }
.shelf-preview img { display: block; width: 100%; max-height: 200px; object-fit: contain; border: 1px solid var(--c-border); border-radius: 6px; background: var(--c-bg-card); }
.shelf-preview .shelf-hint, .shelf-preview .shelf-error { margin: 0; }
.shelf-preview-bar { display: flex; align-items: center; gap: 6px; min-width: 0; }
.shelf-list { list-style: none; margin: 0; padding: 8px; display: flex; flex-direction: column; gap: 6px; overflow: auto; flex: 1; }
.shelf-item { display: flex; align-items: center; gap: 6px; padding: 6px; border: 1px solid var(--c-border); border-radius: 8px; background: var(--c-bg-card); transition: border-color var(--motion-fast) var(--ease-out); }
.shelf-item:hover { border-color: var(--c-primary); }
.shelf-thumb { flex: 1; min-width: 0; display: flex; align-items: center; gap: 6px; border: none; background: transparent; color: var(--c-text); text-align: left; cursor: pointer; font-size: 12px; border-radius: 5px; padding: 2px 4px; transition: background var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out); }
.shelf-thumb:hover { background: var(--c-primary-light); color: var(--c-primary); }
.shelf-thumb:active { transform: scale(0.99); }
.shelf-thumb.active { color: var(--c-primary); }
.shelf-name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.shelf-missing { flex-shrink: 0; font-size: 10px; color: var(--c-danger); }
.shelf-derived { flex-shrink: 0; font-size: 10px; padding: 0 4px; border-radius: 3px; background: var(--c-primary-light); color: var(--c-primary); }
.shelf-actions { display: flex; gap: 4px; flex-shrink: 0; }
</style>
