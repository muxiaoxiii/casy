<script setup>
/**
 * StickyAssetStrip —— 便签里的图片条（V2 规格 §4「便签图片用 asset ID」）。
 *
 * 两条硬约束：
 *  · **只认 asset ID，不认路径。** 图片一律走 `ctx.capture.read(assetId)` 受控
 *    读取；前端拼路径会把内部目录结构暴露给 WebView，备份换根目录后还会全裂。
 *  · **删图片只删链接，不删文件。** `capture_assets` 里的同一个资产可能还挂在
 *    Inbox、任务、日程、案件或知识上（规格 §4 明确写了这个坑）。这里删完之后
 *    往上 emit 一个新数组，由 StickyEditor 在下次保存时整体替换链接行。
 */
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { casyContext } from '../../../core/plugin/context'

const props = defineProps({
  assetIds: { type: Array, default: () => [] },
})
const emit = defineEmits(['changed'])

const items = ref([])
const previewId = ref('')
const previewUrl = ref('')
const loading = ref(false)
const error = ref('')

/** 同一批 ID 可能先后解析多次；用代数防止慢响应覆盖新结果。 */
let generation = 0
/** 预览读取的代数：连点两个芯片时，慢的那个不许把新的顶掉。 */
let previewGeneration = 0

async function resolve(ids) {
  const current = ++generation
  items.value = []
  if (!ids || ids.length === 0) return
  const resolved = []
  for (const id of ids) {
    const result = await casyContext.capture.info(id)
    if (current !== generation) return
    resolved.push({
      id,
      mediaType: result.ok ? result.data?.mediaType || '' : '',
      originalName: result.ok ? result.data?.originalName || id : id,
      missing: result.ok ? result.data?.present === false : true,
    })
  }
  if (current !== generation) return
  items.value = resolved
}

async function openPreview(id) {
  if (previewId.value === id) {
    closePreview()
    return
  }
  const current = ++previewGeneration
  previewId.value = id
  error.value = ''
  loading.value = true
  releasePreviewUrl()
  try {
    const result = await casyContext.capture.read(id)
    if (current !== previewGeneration) return
    if (!result.ok || !result.data) {
      error.value = result.error || '图片读取失败'
      return
    }
    const binary = atob(result.data.data)
    const buffer = new ArrayBuffer(binary.length)
    const view = new Uint8Array(buffer)
    for (let i = 0; i < binary.length; i += 1) view[i] = binary.charCodeAt(i)
    previewUrl.value = URL.createObjectURL(new Blob([view], { type: result.data.mediaType || 'image/png' }))
  } catch (e) {
    if (current !== previewGeneration) return
    error.value = e instanceof Error ? e.message : String(e)
  } finally {
    if (current === previewGeneration) loading.value = false
  }
}

function closePreview() {
  previewGeneration += 1
  previewId.value = ''
  loading.value = false
  error.value = ''
  releasePreviewUrl()
}

function releasePreviewUrl() {
  if (previewUrl.value) {
    URL.revokeObjectURL(previewUrl.value)
    previewUrl.value = ''
  }
}

function remove(id) {
  // 只从列表里摘掉这一项；真正的断链发生在保存时（整体替换 entity_asset_links 行）。
  emit('changed', props.assetIds.filter((entry) => entry !== id))
  if (previewId.value === id) closePreview()
}

const count = computed(() => (props.assetIds || []).length)

watch(() => [...(props.assetIds || [])], (next) => { void resolve(next) }, { immediate: true })

onBeforeUnmount(() => {
  previewGeneration += 1
  releasePreviewUrl()
})
</script>

<template>
  <div v-if="count" class="asset-strip" aria-label="便签图片">
    <!-- 预览与移除分成两个并列的 button：原来是 button 里嵌一个 role="button" 的
         span，移除动作只能靠鼠标点、键盘到不了。 -->
    <span v-for="entry in items" :key="entry.id" class="asset-chip" :class="{ 'is-missing': entry.missing }">
      <button
        type="button"
        class="chip-open"
        :class="{ active: previewId === entry.id }"
        :title="entry.missing ? '文件缺失，可重新捕获' : entry.originalName"
        :aria-expanded="previewId === entry.id"
        @click="openPreview(entry.id)"
      >
        <span class="chip-name">{{ entry.originalName }}</span>
      </button>
      <button type="button" class="chip-remove" aria-label="移除图片" @click.stop="remove(entry.id)">×</button>
    </span>
  </div>

  <Transition name="vfade">
    <div v-if="previewId" class="asset-preview" role="dialog" aria-label="图片预览">
      <p v-if="loading" class="preview-hint">读取中…</p>
      <img v-else-if="previewUrl" :src="previewUrl" alt="便签图片预览" />
      <p v-else-if="error" class="preview-error" role="alert">{{ error }}</p>
      <button type="button" class="preview-close" @click="closePreview">关闭</button>
    </div>
  </Transition>
</template>

<style scoped>
.asset-strip { display: flex; flex-wrap: wrap; gap: 6px; }
/* 芯片是浮在便签纸上的一块小面板：底色必须自成一套（`--c-bg-card` + `--c-text`）。
   原来写死 `rgba(255,255,255,0.7)`，而暗色主题的墨色是浅的，浅墨压白芯片同样看不见。 */
.asset-chip { display: inline-flex; align-items: center; gap: 2px; padding: 2px 2px 2px 8px; border: 1px solid var(--c-border); border-radius: 12px; background: var(--c-bg-card); font-size: 11px; }
.asset-chip.is-missing { border-style: dashed; }
.chip-open { display: inline-flex; align-items: center; border: none; background: transparent; color: var(--c-text); font-size: 11px; cursor: pointer; padding: 1px 2px; border-radius: 10px; transition: color var(--motion-fast) var(--ease-out), background var(--motion-fast) var(--ease-out); }
.chip-open:hover { color: var(--c-primary); }
.chip-open.active { color: var(--c-primary); }
.chip-name { max-width: 120px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.chip-remove { border: none; background: transparent; color: var(--c-text-secondary); font-size: 13px; line-height: 1; cursor: pointer; padding: 2px 5px; border-radius: 50%; transition: color var(--motion-fast) var(--ease-out), background var(--motion-fast) var(--ease-out); }
.chip-remove:hover { color: var(--c-danger); background: var(--c-danger-light); }
.asset-chip.is-missing .chip-open { color: var(--c-danger); }
.asset-preview { position: relative; padding: 8px; border: 1px solid var(--c-border); border-radius: 8px; background: var(--c-bg-card); }
.asset-preview img { max-width: 100%; max-height: 240px; display: block; }
.preview-hint { margin: 0; font-size: 12px; color: var(--c-text-secondary); }
.preview-error { margin: 0; font-size: 12px; color: var(--c-danger); }
.preview-close { margin-top: 6px; font-size: 12px; color: var(--c-primary); background: transparent; border: none; cursor: pointer; padding: 0; }
.preview-close:hover { text-decoration: underline; }
</style>
