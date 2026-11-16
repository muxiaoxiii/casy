<script setup>
/**
 * CaptureAnnotationOverlay —— 应用内标注（V2 规格 §7）。
 *
 * 六条硬约束，改之前先读：
 *  1. **坐标相对原图，不相对画布。** 所有形状按原图像素坐标存，渲染时统一乘
 *     `scale`。按画布坐标存的话，窗口一缩放全部箭头错位——而且错得看不出来，
 *     只是"箭头不在该在的地方"。
 *  2. **导出的是派生 PNG，不覆盖原图。** `saveAnnotation` 交出去的是 canvas
 *     导出的字节，后端另存一个新资产并记 `original_asset_id`。用户画满箭头
 *     之后照样能调出没画箭头的原版。
 *  3. **IME 合成中不接收文字输入的形状**：文字工具在 `compositionend` 之后
 *     才把文本定下来，否则半截拼音会被当成标注内容画上去。
 *  4. **undo/redo 是形状栈，不是像素栈。** 存的是 shape 列表而不是历史
 *     位图——位图历史在几undo 之后就能把内存吃光，而且放大后糊。
 *  5. **缩放只影响显示。** `scale` 永远由视图计算，不进 shape 数据。
 *  6. **导出必须包含原图像素**：canvas 以原图尺寸绘制（不是显示尺寸），
 *     所以高 DPI 下导出的标注图和原图一样清晰。
 */
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { casyContext } from '../../core/plugin/context'
import { newOperationId } from '../../core/services/capture'
import { isTauriRuntime } from '../../core/mockData'

const props = defineProps({
  /** 被标注的资产 ID。为空时整个覆盖层不渲染。 */
  assetId: { type: String, default: '' },
  /** 资产字节的 MIME，用于把 base64 塞进 Image。 */
  mediaType: { type: String, default: 'image/png' },
})
const emit = defineEmits(['saved', 'close'])

const TOOLS = [
  { value: 'arrow', label: '箭头' },
  { value: 'rect', label: '矩形' },
  { value: 'brush', label: '画笔' },
  { value: 'text', label: '文字' },
]

const COLORS = ['#e34d4d', '#f0a020', '#2f6bd8', '#1f9d55', '#1f2329']

const tool = ref('arrow')
const color = ref(COLORS[0])
const shapes = ref([])
const redoStack = ref([])
const imageBitmap = ref(null)
const imageSize = ref({ width: 0, height: 0 })
const scale = ref(1)
const loading = ref(false)
const error = ref('')
const saving = ref(false)
/** 文字工具：正在输入的那一串。IME 合成期间不进 shapes。 */
const textDraft = ref('')
const composing = ref(false)
/** 鼠标是否正按着（拖动中的形状是"预览"，松开才进 shapes）。 */
const drawing = ref(false)
const draft = ref(null)
/**
 * 文字工具的落点。点画布时就地记下原图像素坐标，`commitText` 用它定位——
 * 不记的话每段文字都堆在左上角 (24,24) 互相叠死，而工具说明写的是"就地输入"。
 */
const textAnchor = ref({ x: 24, y: 24 })

/**
 * 画布元素引用。
 *
 * **必须用模板 ref，不能在 onMounted 里 `document.querySelector('canvas')`。**
 * onMounted 时图片还没解码完，`v-else-if="imageBitmap"` 还没渲染出 canvas，
 * 那次查询只会拿到 null，于是 `canvas`/`ctx` 永远是 null：draw() 静早退、
 * 界面是一张空白画布，而 toImagePoint 在第一次 pointerdown 时抛异常。
 * 这个坑不报错、只是"什么都不画"，所以用模板 ref 把它从源头消掉。
 */
const canvasEl = ref(null)
let generation = 0

/** 2D 上下文。每次现取，不缓存：canvas 元素在 v-if 切换时会整个换掉。 */
function context2d() {
  return canvasEl.value?.getContext('2d') ?? null
}

const canUndo = computed(() => shapes.value.length > 0)
const canRedo = computed(() => redoStack.value.length > 0)
const busy = computed(() => loading.value || saving.value)

async function loadImage() {
  const current = ++generation
  releaseImage()
  loading.value = true
  error.value = ''
  shapes.value = []
  redoStack.value = []
  try {
    const result = await casyContext.capture.read(props.assetId)
    if (current !== generation) return
    if (!result.ok || !result.data) {
      error.value = result.error || '图片读取失败'
      return
    }
    const binary = atob(result.data.data)
    const buffer = new ArrayBuffer(binary.length)
    const view = new Uint8Array(buffer)
    for (let i = 0; i < binary.length; i += 1) view[i] = binary.charCodeAt(i)
    const blob = new Blob([view], { type: props.mediaType || 'image/png' })
    const bitmap = await createImageBitmap(blob)
    if (current !== generation) {
      bitmap.close?.()
      return
    }
    imageBitmap.value = bitmap
    imageSize.value = { width: bitmap.width, height: bitmap.height }
    await nextTick()
    resizeCanvas()
    draw()
  } catch (e) {
    if (current === generation) error.value = e instanceof Error ? e.message : String(e)
  } finally {
    if (current === generation) loading.value = false
  }
}

function releaseImage() {
  if (imageBitmap.value?.close) {
    imageBitmap.value.close()
    imageBitmap.value = null
  }
}

function resizeCanvas() {
  if (!canvasEl.value) return
  // 画布的**物理**尺寸跟随原图：导出时拿到的就是原图分辨率的标注图，
  // 不会被显示缩放拖成一张糊图。CSS 尺寸另设，负责显示。
  canvasEl.value.width = imageSize.value.width
  canvasEl.value.height = imageSize.value.height
}

function toImagePoint(event) {
  const rect = canvasEl.value?.getBoundingClientRect()
  if (!rect || !rect.width || !rect.height) return { x: 0, y: 0 }
  // 屏幕坐标 → 原图像素坐标。这就是"缩放只影响显示"的落点。
  return {
    x: ((event.clientX - rect.left) / rect.width) * imageSize.value.width,
    y: ((event.clientY - rect.top) / rect.height) * imageSize.value.height,
  }
}

function onPointerDown(event) {
  if (busy.value || !imageBitmap.value) return
  if (tool.value === 'text') {
    // 文字工具：点一下就地输入，不进入拖动流程。落点必须在这里记下来——
    // pointerdown 之后用户还要在下面的输入框里打字，那时事件对象早就没了。
    textDraft.value = ''
    textAnchor.value = toImagePoint(event)
    return
  }
  drawing.value = true
  const point = toImagePoint(event)
  draft.value = { tool: tool.value, color: color.value, from: point, to: point, points: [point] }
  canvasEl.value?.setPointerCapture?.(event.pointerId)
}

function onPointerMove(event) {
  if (!drawing.value || !draft.value) return
  draft.value = { ...draft.value, to: toImagePoint(event), points: [...draft.value.points, toImagePoint(event)] }
  draw()
}

/**
 * 松手/离开画布：把拖动中的预览形状定下来。
 *
 * `event` 里的最终坐标必须并进去。pointermove 可能被浏览器合并（coalesced），
 * 尤其是快速一划之后，最后一帧的位置只在 pointerup 里给——不并的话箭头终点
 * 停在倒数第二帧上，差几个像素，看出来的结果是"箭头没指到我松手的地方"。
 * 触屏/触控板尤其明显。
 */
function onPointerUp(event) {
  if (!drawing.value || !draft.value) return
  drawing.value = false
  if (event && typeof event.clientX === 'number') {
    const point = toImagePoint(event)
    draft.value = { ...draft.value, to: point, points: [...draft.value.points, point] }
  }
  const shape = draft.value
  draft.value = null
  // 太小的形状（误触）不进栈：一个 1px 的矩形只会让 undo 多一步却没有意义。
  const moved = Math.abs(shape.to.x - shape.from.x) + Math.abs(shape.to.y - shape.from.y)
  if (shape.tool !== 'brush' && moved < 4) return
  if (shape.tool === 'brush' && shape.points.length < 2) return
  shapes.value = [...shapes.value, shape]
  // 新形状一落，重做栈就作废——那是另一条时间线的东西。
  redoStack.value = []
  draw()
}

function onWindowResize() {
  draw()
}

function onTextCompositionStart() {
  composing.value = true
}
function onTextCompositionEnd() {
  composing.value = false
}

/**
 * 文字输入框上的回车。
 *
 * **不能**用 `@keydown.enter.prevent`：`.prevent` 在 keydown 阶段就无条件
 * preventDefault，而中文/日文输入法正是用回车确认候选字的——那样用户在这个
 * 框里永远选不了字。所以 composing 时原样放行，让输入法自己吃掉。
 */
function onTextEnter(event) {
  if (composing.value) return
  event.preventDefault()
  commitText()
}

function commitText() {
  // IME 合成中不提交：此刻输入框里是半截拼音，画上去就是乱码。
  if (composing.value) return
  const value = textDraft.value.trim()
  textDraft.value = ''
  if (!value) return
  const fontSize = Math.max(14, Math.round(imageSize.value.width / 40))
  // 落点用点击处；同一个落点上的多段文字依次下移一个行高，避免两段叠成一片。
  // 只数文字形状：混着箭头一起数会把第二段文字推到老远。
  const index = shapes.value.filter((shape) => shape.tool === 'text').length
  const lineHeight = Math.round(fontSize * 1.4)
  const anchor = textAnchor.value
  shapes.value = [
    ...shapes.value,
    {
      tool: 'text',
      color: color.value,
      from: anchor,
      to: { x: anchor.x, y: anchor.y + index * lineHeight },
      points: [],
      text: value,
      fontSize,
    },
  ]
  redoStack.value = []
  draw()
}

function draw() {
  const ctx = context2d()
  if (!ctx || !imageBitmap.value) return
  const { width, height } = imageSize.value
  ctx.setTransform(1, 0, 0, 1, 0, 0)
  ctx.clearRect(0, 0, width, height)
  ctx.drawImage(imageBitmap.value, 0, 0, width, height)
  for (const shape of shapes.value) renderShape(ctx, shape)
  if (draft.value) renderShape(ctx, draft.value)
}

function renderShape(target, shape) {
  target.save()
  target.strokeStyle = shape.color
  target.fillStyle = shape.color
  target.lineWidth = Math.max(2, imageSize.value.width / 300)
  target.lineJoin = 'round'
  target.lineCap = 'round'
  if (shape.tool === 'arrow') {
    const { from, to } = shape
    const angle = Math.atan2(to.y - from.y, to.x - from.x)
    const head = Math.max(10, imageSize.value.width / 40)
    target.beginPath()
    target.moveTo(from.x, from.y)
    target.lineTo(to.x, to.y)
    target.stroke()
    target.beginPath()
    target.moveTo(to.x, to.y)
    target.lineTo(to.x - head * Math.cos(angle - Math.PI / 7), to.y - head * Math.sin(angle - Math.PI / 7))
    target.lineTo(to.x - head * Math.cos(angle + Math.PI / 7), to.y - head * Math.sin(angle + Math.PI / 7))
    target.closePath()
    target.fill()
  } else if (shape.tool === 'rect') {
    const x = Math.min(shape.from.x, shape.to.x)
    const y = Math.min(shape.from.y, shape.to.y)
    target.strokeRect(x, y, Math.abs(shape.to.x - shape.from.x), Math.abs(shape.to.y - shape.from.y))
  } else if (shape.tool === 'brush') {
    target.beginPath()
    shape.points.forEach((point, index) => (index === 0 ? target.moveTo(point.x, point.y) : target.lineTo(point.x, point.y)))
    target.stroke()
  } else if (shape.tool === 'text') {
    target.font = `600 ${shape.fontSize || 16}px system-ui, sans-serif`
    target.fillText(shape.text || '', shape.to.x, shape.to.y)
  }
  target.restore()
}

function undo() {
  if (!canUndo.value) return
  const last = shapes.value[shapes.value.length - 1]
  redoStack.value = [...redoStack.value, last]
  shapes.value = shapes.value.slice(0, -1)
  draw()
}

function redo() {
  if (!canRedo.value) return
  const last = redoStack.value[redoStack.value.length - 1]
  shapes.value = [...shapes.value, last]
  redoStack.value = redoStack.value.slice(0, -1)
  draw()
}

function clearAll() {
  if (!shapes.value.length) return
  // 清空会把 shapes 和 redoStack 一起倒掉，没有第二次确认就找不回来了。
  const confirmed =
    typeof window === 'undefined' ||
    window.confirm(`确定清空全部 ${shapes.value.length} 个标注？此操作无法撤销。`)
  if (!confirmed) return
  shapes.value = []
  redoStack.value = []
  draw()
}

/**
 * 导出派生 PNG。canvas 里画的就是原图尺寸，所以 `toBlob('image/png')`
 * 得到的是原图分辨率的标注图——高 DPI 下不会糊。
 *
 * 必须经 `arrayBuffer()` 转字节：`new Uint8Array(blob)` 不报错但会得到一个
 * **空数组**（Blob 既没有 length 也不是 iterable），于是保存成功、后端收下
 * 一个 0 字节的"PNG"——而这条路径直到用户在暂存架里点开标注版才暴露。
 */
async function exportPng() {
  if (!canvasEl.value) return null
  const blob = await new Promise((resolve) => {
    canvasEl.value.toBlob((result) => resolve(result), 'image/png')
  })
  if (!blob) return null
  return new Uint8Array(await blob.arrayBuffer())
}

async function saveAnnotation() {
  if (!props.assetId) return
  saving.value = true
  error.value = ''
  try {
    const png = await exportPng()
    if (!png) throw new Error('无法导出标注图片')
    if (!isTauriRuntime()) {
      ElMessage.info('浏览器预览不会真的写入，请在 Casy 桌面应用中保存标注')
      return
    }
    // 每次"保存标注"是一个新 operationId——但同一个 ID 重试回到同一个资产，
    // 不会因为连点两下就得到两张一模一样的标注图。
    const result = await casyContext.capture.saveAnnotation({
      operationId: newOperationId('ann'),
      originalAssetId: props.assetId,
      png,
    })
    if (!result.ok) throw new Error(result.error || '保存标注失败')
    ElMessage.success('已保存标注（原图未改动）')
    emit('saved', result.data)
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e)
  } finally {
    saving.value = false
  }
}

watch(
  () => props.assetId,
  (id) => {
    if (id) void loadImage()
  },
)

onMounted(() => {
  // 不在这里取 canvas：此刻图片还没解码，canvas 还没渲染（见 canvasEl 的注释）。
  if (props.assetId) void loadImage()
  window.addEventListener('resize', onWindowResize)
})

onBeforeUnmount(() => {
  releaseImage()
  // 必须是**同一个函数引用**：匿名箭头注册、再拿一个新的匿名箭头去 remove，
  // 监听器会一直挂着，卸载后每次 resize 都往一个已销毁组件的 canvas 上画。
  window.removeEventListener('resize', onWindowResize)
})
</script>

<template>
  <Transition name="vfade">
    <section v-if="assetId" class="annotation-overlay" role="dialog" aria-label="截图标注">
    <header class="tool-bar">
      <div class="tool-group" role="group" aria-label="标注工具">
        <button
          v-for="entry in TOOLS"
          :key="entry.value"
          type="button"
          class="tool-button"
          :class="{ active: tool === entry.value }"
          :aria-pressed="tool === entry.value"
          @click="tool = entry.value"
        >
          {{ entry.label }}
        </button>
      </div>
      <div class="tool-group" role="group" aria-label="标注颜色">
        <button
          v-for="value in COLORS"
          :key="value"
          type="button"
          class="color-button"
          :class="{ active: color === value }"
          :style="{ background: value }"
          :aria-label="`颜色 ${value}`"
          :aria-pressed="color === value"
          @click="color = value"
        />
      </div>
      <div class="tool-group">
        <button type="button" class="tool-button" :disabled="!canUndo" @click="undo">撤销</button>
        <button type="button" class="tool-button" :disabled="!canRedo" @click="redo">重做</button>
        <button type="button" class="tool-button" @click="clearAll">清空</button>
      </div>
      <div class="tool-group right">
        <button v-if="tool === 'text'" type="button" class="tool-button primary" :disabled="!textDraft.trim()" @click="commitText">放入文字</button>
        <button type="button" class="tool-button primary" :disabled="busy || !imageBitmap" @click="saveAnnotation">
          {{ saving ? '保存中…' : '保存标注' }}
        </button>
        <button type="button" class="tool-button" @click="emit('close')">关闭</button>
      </div>
    </header>

    <div class="canvas-wrap">
      <p v-if="loading" class="canvas-hint">读取中…</p>
      <p v-else-if="error" class="canvas-error" role="alert">{{ error }}</p>
      <template v-else-if="imageBitmap">
        <canvas
          ref="canvasEl"
          :style="{ aspectRatio: `${imageSize.width} / ${imageSize.height}` }"
          @pointerdown="onPointerDown"
          @pointermove="onPointerMove"
          @pointerup="onPointerUp"
          @pointerleave="onPointerUp"
        />
        <p class="canvas-meta">
          原图 {{ imageSize.width }}×{{ imageSize.height }}，共 {{ shapes.length }} 个标注。导出按原图分辨率，缩放只影响显示。
        </p>
      </template>
    </div>

    <div v-if="tool === 'text'" class="text-row">
      <input
        v-model="textDraft"
        class="text-input"
        aria-label="标注文字"
        placeholder="先点图上要写字的位置，再在这里输入，回车放入"
        @compositionstart="onTextCompositionStart"
        @compositionend="onTextCompositionEnd"
        @keydown.enter="onTextEnter"
      />
    </div>
    </section>
  </Transition>
</template>

<style scoped>
.annotation-overlay { display: flex; flex-direction: column; gap: 8px; height: 100%; border: 1px solid var(--c-border); border-radius: 10px; overflow: hidden; background: var(--c-bg-card); }
.tool-bar { display: flex; flex-wrap: wrap; gap: 8px; padding: 8px; border-bottom: 1px solid var(--c-border); }
.tool-group { display: flex; align-items: center; gap: 4px; }
.tool-group.right { margin-left: auto; }
.tool-button { padding: 4px 10px; border: 1px solid var(--c-border); border-radius: 6px; background: transparent; font-size: 12px; cursor: pointer; transition: border-color var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out), background var(--motion-fast) var(--ease-out); }
.tool-button:hover:not(:disabled) { border-color: var(--c-primary); color: var(--c-primary); }
.tool-button:active:not(:disabled) { transform: scale(0.97); }
.tool-button.active { border-color: var(--c-primary); color: var(--c-primary); background: var(--c-primary-light); }
.tool-button.primary { border-color: var(--c-primary); background: var(--c-primary); color: var(--c-primary-contrast); }
.tool-button.primary:hover:not(:disabled) { color: var(--c-primary-contrast); filter: brightness(1.08); }
.tool-button:disabled { opacity: 0.5; cursor: not-allowed; }
.color-button { width: 18px; height: 18px; border-radius: 50%; border: 2px solid transparent; cursor: pointer; padding: 0; transition: transform var(--motion-fast) var(--ease-out), border-color var(--motion-fast) var(--ease-out); }
.color-button:hover { transform: scale(1.12); }
.color-button:active { transform: scale(0.94); }
.color-button.active { border-color: var(--c-primary); }
.canvas-wrap { position: relative; flex: 1; min-height: 0; overflow: auto; display: flex; flex-direction: column; align-items: center; padding: 8px; }
.canvas-hint, .canvas-error { margin: 0; font-size: 12px; color: var(--c-text-secondary); }
.canvas-error { color: var(--c-danger); }
.canvas-wrap canvas { max-width: 100%; max-height: 100%; border: 1px solid var(--c-border); touch-action: none; cursor: crosshair; }
.canvas-meta { margin: 8px 0 0; font-size: 11px; color: var(--c-text-secondary); }
.text-row { padding: 0 8px 8px; }
.text-input { width: 100%; padding: 6px 8px; border: 1px solid var(--c-border); border-radius: 6px; font-size: 13px; background: var(--c-bg-card); color: var(--c-text); transition: border-color var(--motion-fast) var(--ease-out); }
.text-input:focus { border-color: var(--c-primary); }
</style>
