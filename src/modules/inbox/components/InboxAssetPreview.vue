<script setup lang="ts">
/**
 * InboxAssetPreview —— 收件项上半部的图像/文件预览（V2 规格 §3.1）。
 *
 * 三条硬约束：
 *  · **只认 asset ID，不认路径。** 数据库里的 `source_path` 是后端私有布局，
 *    前端拿它当 `<img src>` 会把内部目录结构暴露给 WebView，也会在备份换根目录后
 *    全部变成裂图。这里一律走 `ctx.capture.read(assetId)` 受控读取。
 *  · **没有 asset ID 的旧行要明说**，不显示空占位、也不伪造"无预览"。
 *  · 缩放只影响显示，坐标映射留给标注层按原图坐标算（规格 §7）。
 */
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { casyContext } from "../../../core/plugin/context";

const props = defineProps<{
  /** 收件项 ID（用于取关联资产） */
  inboxItemId: string;
  /** 资产 ID；空表示这条收件项没有持久资产（旧文本/旧附件） */
  assetId?: string | null;
  /** 收件项标题，作为预览区的无障碍标签 */
  title?: string;
  /** 是否显示操作按钮（复制/贴屏/标注/识别文字由调用方注入） */
  showActions?: boolean;
  /** 是否显示"贴屏"和"暂存"（便签/暂存架等场景不需要） */
  showDesktopActions?: boolean;
}>();

const ZOOM_STEPS = [0.5, 0.75, 1, 1.5, 2, 3] as const;

const loading = ref(false);
const error = ref("");
const objectUrl = ref<string | null>(null);
const zoomIndex = ref(2);
const zoom = computed(() => ZOOM_STEPS[zoomIndex.value] ?? 1);

/** 同一收件项可能先后加载多个资产；用代数防止慢响应覆盖新结果。 */
let generation = 0;

async function load(assetId: string | null | undefined) {
  const current = ++generation;
  releaseUrl();
  loading.value = false;
  error.value = "";
  if (!assetId) return;
  loading.value = true;
  try {
    const result = await casyContext.capture.read(assetId);
    if (current !== generation) return;
    if (!result.ok || !result.data) {
      error.value = result.error || "图片加载失败";
      return;
    }
    const bytes = base64ToBytes(result.data.data);
    objectUrl.value = URL.createObjectURL(
      new Blob([bytes], { type: result.data.mediaType || "image/png" }),
    );
  } catch (e) {
    if (current !== generation) return;
    error.value = e instanceof Error ? e.message : String(e);
  } finally {
    if (current === generation) loading.value = false;
  }
}

function releaseUrl() {
  if (objectUrl.value) {
    URL.revokeObjectURL(objectUrl.value);
    objectUrl.value = null;
  }
}

function base64ToBytes(base64: string): Uint8Array<ArrayBuffer> {
  const binary = atob(base64);
  // 显式落到 ArrayBuffer：`new Uint8Array(n)` 的字面量类型是
  // Uint8Array<ArrayBufferLike>，在 SharedArrayBuffer 也满足该约束的 TS 版本里
  // 不能被赋给 BlobPart，会把"能跑"的代码判成类型错误。
  const buffer = new ArrayBuffer(binary.length);
  const out = new Uint8Array(buffer);
  for (let i = 0; i < binary.length; i += 1) out[i] = binary.charCodeAt(i);
  return out;
}

watch(
  () => props.assetId,
  (assetId) => {
    void load(assetId);
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  generation += 1;
  releaseUrl();
});

function zoomIn() {
  zoomIndex.value = Math.min(zoomIndex.value + 1, ZOOM_STEPS.length - 1);
}

function zoomOut() {
  zoomIndex.value = Math.max(zoomIndex.value - 1, 0);
}

function resetZoom() {
  zoomIndex.value = 2;
}

async function copyToClipboard() {
  if (!props.assetId) return;
  try {
    const result = await casyContext.capture.read(props.assetId);
    if (!result.ok || !result.data) throw new Error(result.error || "读取失败");
    const bytes = base64ToBytes(result.data.data);
    await navigator.clipboard.write([
      new ClipboardItem({
        [result.data.mediaType || "image/png"]: new Blob([bytes], {
          type: result.data.mediaType || "image/png",
        }),
      }),
    ]);
  } catch (e) {
    // 剪贴板写图片在部分浏览器/WebView 不可用：明说，不静默失败。
    error.value = `复制到剪贴板失败：${e instanceof Error ? e.message : String(e)}`;
  }
}

const hasAsset = computed(() => Boolean(props.assetId));

// ── 贴屏 / 暂存 / 识别（V2 规格 §7）────────────────────────
//
// 三个动作都由后端建窗或跑引擎，前端只传 asset ID：
//  · 贴屏：后端按 `pin-<asset id>` 建窗（或聚焦已有的）。前端不造 label。
//  · 暂存：后端写 `capture_shelf_items`，有 MAX_SHELF_ITEMS 上限。
//  · 识别：engine 必填。`local` 不联网；`api` 联网，所以要先拿到 endpoint
//    给用户看过再执行——不能默认走联网那条。

const pinning = ref(false);
const shelving = ref(false);
const recognizing = ref(false);
const recognized = ref<{ text: string; engine: string; networked: boolean; endpoint: string | null } | null>(null);

const emit = defineEmits<{
  /** 用户点了"标注"：把当前资产 ID 交出去 */
  annotate: [assetId: string];
  /** 用户点了"暂存"：告诉调用方去打开暂存架窗 */
  shelf: [];
}>();

async function pinToScreen() {
  if (!props.assetId) return;
  pinning.value = true;
  try {
    const result = await casyContext.capture.openPinWindow(props.assetId);
    if (!result.ok) error.value = result.error || "贴屏失败";
  } finally {
    pinning.value = false;
  }
}

async function addToShelf() {
  if (!props.assetId) return;
  shelving.value = true;
  try {
    const result = await casyContext.capture.addToShelf(props.assetId);
    if (!result.ok) {
      error.value = result.error || "加入暂存架失败";
      return;
    }
    emit("shelf");
  } finally {
    shelving.value = false;
  }
}

/**
 * 读取已配置的外部 OCR 地址（只读设置，**不联网**）。
 *
 * 原来这里是"先跑一次 recognizeText 当探针，再把返回的 endpoint 拿去问用户"——
 * 那是把图先发出去、再征求同意，正好和规格 §7「用户选外部 provider 时
 * **在执行前**明确显示发送的图片与服务」相反。探针没有任何"只探测不上传"的
 * 后端分支（recognize_capture_text 一进来就发请求），所以只能换成读设置。
 */
async function externalOcrEndpoint(): Promise<string> {
  const settings = await casyContext.settings.get();
  if (!settings.ok || !settings.data) return "";
  const value = settings.data["ocr.api_base_url"] ?? settings.data["ocr.myna_url"];
  return typeof value === "string" ? value.trim() : "";
}

async function recognize(engine: "local" | "api") {
  if (!props.assetId) return;
  if (engine === "api") {
    // 执行前说清楚图会发到哪里；没配地址就根本不要发。
    const endpoint = await externalOcrEndpoint();
    if (!endpoint) {
      error.value = "尚未配置外部 OCR 服务。请到设置 → 文档引擎填写地址，或改用本机识别";
      return;
    }
    const confirmed = window.confirm(
      `将把这张截图发送到外部 OCR 服务进行识别：\n\n${endpoint}\n\n确定继续？`,
    );
    if (!confirmed) return;
  }
  recognizing.value = true;
  error.value = "";
  try {
    const result = await casyContext.capture.recognizeText(props.assetId, engine);
    if (!result.ok || !result.data) {
      error.value = result.error || "识别失败";
      return;
    }
    recognized.value = {
      text: result.data.text,
      engine: result.data.engine,
      networked: result.data.networked,
      endpoint: result.data.endpoint ?? null,
    };
  } finally {
    recognizing.value = false;
  }
}
</script>

<template>
  <section class="asset-preview" :aria-label="`预览：${title || '收件项'}`">
    <div v-if="!hasAsset" class="asset-preview__empty">
      <p class="asset-preview__empty-title">这条收件项没有可预览的图片</p>
      <p class="asset-preview__empty-hint">
        文本类收件项在下方澄清表单处理；旧版文件附件可能只有路径记录，需要重新导入。
      </p>
    </div>

    <template v-else>
      <div class="asset-preview__stage" :class="{ 'is-loading': loading }">
        <div v-if="loading" class="asset-preview__loading" role="status">正在读取图片…</div>
        <div v-else-if="error" class="asset-preview__error" role="alert">
          <p>{{ error }}</p>
          <button type="button" class="asset-preview__retry" @click="load(assetId)">
            重试
          </button>
        </div>
        <img
          v-else-if="objectUrl"
          :src="objectUrl"
          :alt="title || '收件项图片'"
          class="asset-preview__image"
          :style="{ transform: `scale(${zoom})` }"
          draggable="false"
        />
      </div>

      <div class="asset-preview__toolbar">
        <span class="asset-preview__zoom-label">{{ Math.round(zoom * 100) }}%</span>
        <button
          type="button"
          class="asset-preview__button"
          aria-label="缩小"
          :disabled="zoomIndex === 0"
          @click="zoomOut"
        >
          −
        </button>
        <button
          type="button"
          class="asset-preview__button"
          aria-label="放大"
          :disabled="zoomIndex === ZOOM_STEPS.length - 1"
          @click="zoomIn"
        >
          ＋
        </button>
        <button type="button" class="asset-preview__button" @click="resetZoom">重置</button>
        <span class="asset-preview__spacer" />
        <button type="button" class="asset-preview__button" @click="copyToClipboard">
          复制
        </button>
        <button
          v-if="showActions"
          type="button"
          class="asset-preview__button"
          @click="emit('annotate', assetId!)"
        >
          标注
        </button>
        <template v-if="showDesktopActions">
          <button
            type="button"
            class="asset-preview__button"
            :disabled="pinning"
            @click="pinToScreen"
          >
            {{ pinning ? "贴屏中…" : "贴屏" }}
          </button>
          <button
            type="button"
            class="asset-preview__button"
            :disabled="shelving"
            @click="addToShelf"
          >
            {{ shelving ? "暂存中…" : "暂存" }}
          </button>
          <button
            type="button"
            class="asset-preview__button"
            :disabled="recognizing"
            @click="recognize('local')"
          >
            识别文字
          </button>
          <button
            type="button"
            class="asset-preview__button"
            :disabled="recognizing"
            title="发送到外部 OCR 服务（会联网）"
            @click="recognize('api')"
          >
            联网识别
          </button>
        </template>
      </div>
    </template>

    <div v-if="recognized" class="asset-preview__ocr" role="region" aria-label="识别结果">
      <p class="asset-preview__ocr-meta">
        引擎 {{ recognized.engine }} · {{ recognized.networked ? "已联网" : "本机" }}
        <span v-if="recognized.endpoint"> · {{ recognized.endpoint }}</span>
      </p>
      <pre class="asset-preview__ocr-text">{{ recognized.text }}</pre>
      <p class="asset-preview__ocr-hint">识别结果只是文字副本，不替代原图。</p>
    </div>
  </section>
</template>

<style scoped>
.asset-preview {
  display: flex;
  flex-direction: column;
  gap: 8px;
  min-height: 0;
}

.asset-preview__stage {
  position: relative;
  flex: 1 1 auto;
  min-height: 220px;
  max-height: 46vh;
  overflow: auto;
  display: grid;
  place-items: center;
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  background: var(--c-bg-subtle);
}

.asset-preview__stage.is-loading {
  opacity: 0.7;
}

.asset-preview__image {
  max-width: 100%;
  transform-origin: center;
  transition: transform var(--motion-base) var(--ease-out);
  display: block;
}

.asset-preview__loading,
.asset-preview__error {
  padding: 16px;
  text-align: center;
  font-size: 13px;
  color: var(--c-text-secondary);
}

.asset-preview__error {
  color: var(--c-danger);
}

.asset-preview__retry {
  margin-top: 8px;
  padding: 4px 12px;
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-sm);
  background: var(--c-bg-card);
  color: var(--c-text-regular);
  cursor: pointer;
  transition: border-color var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out);
}

.asset-preview__retry:hover {
  border-color: var(--c-primary);
  color: var(--c-primary);
}

.asset-preview__empty {
  padding: 20px 16px;
  border: 1px dashed var(--c-border-strong);
  border-radius: var(--c-radius-lg);
  background: var(--c-bg-subtle);
}

.asset-preview__empty-title {
  margin: 0 0 6px;
  font-size: 13px;
  font-weight: 600;
  color: var(--c-text-regular);
}

.asset-preview__empty-hint {
  margin: 0;
  font-size: 12px;
  line-height: 1.6;
  color: var(--c-text-secondary);
}

.asset-preview__toolbar {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.asset-preview__zoom-label {
  min-width: 44px;
  font-size: 12px;
  font-variant-numeric: tabular-nums;
  color: var(--c-text-secondary);
}

.asset-preview__spacer {
  flex: 1 1 auto;
}

.asset-preview__button {
  padding: 3px 10px;
  font-size: 12px;
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-sm);
  background: var(--c-bg-card);
  color: var(--c-text-regular);
  cursor: pointer;
  transition: border-color var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out), background var(--motion-fast) var(--ease-out);
}

.asset-preview__button:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.asset-preview__button:hover:not(:disabled) {
  border-color: var(--c-primary);
  color: var(--c-primary);
}

.asset-preview__button:active:not(:disabled) {
  background: var(--c-primary-light);
}

.asset-preview__ocr {
  border-top: 1px solid var(--c-border-light);
  padding-top: 8px;
}

.asset-preview__ocr-meta {
  margin: 0 0 6px;
  font-size: 11px;
  color: var(--c-text-secondary);
}

.asset-preview__ocr-text {
  margin: 0;
  max-height: 180px;
  overflow: auto;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  font-family: var(--font-mono, monospace);
  font-size: 12px;
  line-height: 1.7;
  color: var(--c-text-regular);
}

.asset-preview__ocr-hint {
  margin: 6px 0 0;
  font-size: 11px;
  color: var(--c-text-secondary);
}
</style>
