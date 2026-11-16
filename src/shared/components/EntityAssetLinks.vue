<script setup lang="ts">
/**
 * EntityAssetLinks —— 任务/日程/案件文件/知识详情里的「附件（N）」。
 *
 * V2 规格 §5.3 的原话："只保存 inboxSourceId 或文字不算完成"——用户要能在任务详情里
 * 点开那张图。所以附件是真实的 `entity_asset_links` 行 + 真实资产字节，
 * 不是一段"见收件箱 1234"的文字。
 *
 * 与 InboxAssetPreview 同一条铁律：只认 asset ID，不认路径。
 */
import { onBeforeUnmount, ref, watch } from 'vue'
import { casyContext } from '../../core/plugin/context'
import type { EntityAssetLinkDto } from '../../types/bindings'

const props = defineProps<{
  entityType: 'task' | 'event' | 'case_file' | 'knowledge_item' | 'sticky_note'
  entityId: string
}>()

const links = ref<EntityAssetLinkDto[]>([])
const loading = ref(false)
const error = ref('')
const previewId = ref('')
const previewUrl = ref<string | null>(null)
const previewError = ref('')

/** 只把"当前图"算进附件数：original（被标注的原图）是同一个附件的另一面，
 *  算进去会让"附件（1）"显示成"附件（2）"。 */
const attachments = () => links.value.filter((link) => link.role !== 'original')
const originalOf = (assetId: string) =>
  links.value.find((link) => link.role === 'original' && link.originalAssetId !== assetId && link.assetId !== assetId)

async function load() {
  if (!props.entityId) return
  loading.value = true
  error.value = ''
  try {
    const result = await casyContext.capture.entityLinks(props.entityType, props.entityId)
    if (result.ok && Array.isArray(result.data)) links.value = result.data
    else error.value = result.error || '附件读取失败'
  } catch (e) {
    // 原来没有 try/finally：IPC 桥本身抛（服务没注册、浏览器预览）时
    // loading 永久钉在 true，而模板的 v-if 正好含着 loading——
    // 于是这一整块永远转圈，用户既看不到附件也看不到错误。
    error.value = e instanceof Error ? e.message : String(e)
  } finally {
    loading.value = false
  }
}

watch(() => [props.entityType, props.entityId], load, { immediate: true })

function revoke() {
  if (previewUrl.value) URL.revokeObjectURL(previewUrl.value)
  previewUrl.value = null
}

async function preview(link: EntityAssetLinkDto) {
  if (link.missingSince) return
  previewError.value = ''
  if (previewId.value === link.assetId) { previewId.value = ''; revoke(); return }
  const result = await casyContext.capture.read(link.assetId)
  if (!result.ok || !result.data?.data) {
    previewError.value = result.error || '资产读取失败'
    return
  }
  revoke()
  const bytes = Uint8Array.from(atob(result.data.data), (char) => char.charCodeAt(0))
  previewUrl.value = URL.createObjectURL(new Blob([bytes], { type: link.mediaType || 'image/png' }))
  previewId.value = link.assetId
}

onBeforeUnmount(revoke)
</script>

<template>
  <!-- `error` 必须自己在门闩里：原来只放 `attachments().length || loading`，
       读取失败时这一整块不渲染，"没有附件"和"读附件失败"长得一模一样
       （EmptyState.vue 禁止的"把错误态当空态"）。 -->
  <div v-if="attachments().length || loading || error" class="entity-assets" aria-label="附件">
    <div class="entity-assets__head">
      <strong>附件（{{ attachments().length }}）</strong>
      <span v-if="loading" class="muted">读取中…</span>
    </div>
    <ul>
      <li v-for="link in attachments()" :key="link.assetId">
        <button type="button" :disabled="Boolean(link.missingSince)" @click="preview(link)">
          {{ link.missingSince ? '文件缺失' : previewId === link.assetId ? '收起预览' : '预览' }}
        </button>
        <span class="name">{{ link.originalName || link.assetId }}</span>
        <span class="meta">
          {{ link.mediaType }}
          <template v-if="link.width && link.height"> · {{ link.width }}×{{ link.height }}</template>
          · {{ Math.max(1, Math.round(link.byteSize / 1024)) }} KB
        </span>
        <span v-if="originalOf(link.assetId)" class="meta">含标注原图</span>
      </li>
    </ul>
    <img v-if="previewUrl" :src="previewUrl" alt="附件预览" class="entity-assets__preview" />
    <p v-if="previewError" role="alert" class="error">{{ previewError }}</p>
    <p v-if="error" role="alert" class="error">{{ error }}</p>
  </div>
</template>

<style scoped>
.entity-assets { margin-top: 14px; padding: 12px 14px; border: 1px solid var(--c-border); border-radius: 8px; background: var(--c-bg-card); }
.entity-assets__head { display: flex; align-items: center; justify-content: space-between; gap: 8px; font-size: 12px; }
.entity-assets ul { list-style: none; margin: 8px 0 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
.entity-assets li { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; font-size: 12px; }
.entity-assets button { border: 1px solid var(--c-border); background: transparent; color: var(--c-text); border-radius: 6px; padding: 3px 8px; font-size: 12px; cursor: pointer; }
.entity-assets button:disabled { opacity: .55; cursor: not-allowed; }
.entity-assets .name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.entity-assets .meta, .entity-assets .muted { color: var(--c-text-secondary); font-size: 11px; }
.entity-assets__preview { display: block; max-width: 100%; margin-top: 10px; border-radius: 6px; border: 1px solid var(--c-border); }
.entity-assets .error { color: var(--c-danger); font-size: 12px; margin: 8px 0 0; }
</style>
