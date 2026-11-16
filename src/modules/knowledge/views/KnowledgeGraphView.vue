<script setup>
import { ref, computed, onMounted, onBeforeUnmount } from 'vue'
import { useRouter } from 'vue-router'
import { casyContext } from '../../../core/plugin/context'
import EmptyState from '../../../shared/components/EmptyState.vue'

const router = useRouter()
const loading = ref(false)
const degraded = ref(false)
const nodes = ref([])
const edges = ref([])
const selectedNode = ref(null)

const colors = {
  knowledge: '#6C6A9C',
  case: '#3E5C9A',
  task: '#4C8067',
}

const labels = {
  knowledge: '知识',
  case: '案件',
  task: '任务',
}

const edgeLabels = {
  linked_case: '关联案件',
  references: '引用',
  related: '相关',
  parent: '父块',
}

const svgWidth = ref(800)
const svgHeight = 520

const nodeById = computed(() => {
  const map = {}
  for (const nd of nodes.value) map[nd.id] = nd
  return map
})

// 边端点解析为节点对象（两端都需在节点集内才画）
const edgeViews = computed(() =>
  edges.value
    .map(e => ({ source: nodeById.value[e.source], target: nodeById.value[e.target], type: e.type }))
    .filter(e => e.source && e.target)
)

function nodeRadius(nd) {
  return nd.type === 'case' ? 20 : nd.type === 'knowledge' ? 14 : 12
}

function shortName(nd) {
  const name = nd.name || ''
  return name.length > 10 ? name.slice(0, 10) + '…' : name
}

// ============================================================
// 手写力导向布局：斥力 + 边弹簧 + 向心重力，迭代 160 次
// ============================================================
let worker, generation=0
/** 图谱读取序号：与 generation（布局 worker）分开管，过期响应不许覆盖新响应 */
let loadSeq = 0
function arrange(nodeList,edgeList) {
  worker?.terminate()
  const token=++generation
  worker=new Worker(new URL('../graphLayout.worker.js',import.meta.url),{type:'module'})
  worker.onmessage=({data})=>{if(token===generation){nodes.value=data;loading.value=false}worker?.terminate();worker=undefined}
  worker.onerror=()=>{
    if(token===generation){
      // 布局失败时节点还没有 x/y，留着会渲染出 translate(undefined,undefined) 的空 SVG；
      // 清空后只留这条横幅，至少信号是唯一的、措辞也指向布局本身。
      nodes.value=[];degraded.value=true;loading.value=false
    }
    worker?.terminate();worker=undefined
  }
  worker.postMessage({nodes:nodeList,edges:edgeList,width:svgWidth.value,height:svgHeight})
}
onBeforeUnmount(()=>{generation++;loadSeq++;worker?.terminate()})

async function loadGraph() {
  const request = ++loadSeq
  loading.value = true
  degraded.value = false
  // 刷新会整体替换 nodes，不清选中项的话详情卡会继续渲染一个坐标已过期的节点
  selectedNode.value = null
  // arrange() 会自己接管 loading（等布局 worker 回消息才解除），
  // 走到那条路时 finally 不许抢着把它关掉，否则坐标还没排好就显示成加载完成。
  let arrangeOwnsLoading = false
  try {
    const result = await casyContext.knowledge.graph(100)
    if (request !== loadSeq) return
    if (result.ok && result.data) {
      nodes.value = (result.data.nodes || []).map(nd => ({ ...nd }))
      edges.value = result.data.edges || []
      // 空图谱必须自己收尾：布局 worker 在节点数为 0 时直接 return、不发消息，
      // loading 会永远停在 true，下面的"暂无图谱数据"空态（v-else-if="!loading"）永远渲染不出来。
      if (!nodes.value.length) return
      loading.value = true
      arrangeOwnsLoading = true
      arrange(JSON.parse(JSON.stringify(nodes.value)), JSON.parse(JSON.stringify(edges.value)))
    } else {
      nodes.value = []
      edges.value = []
      degraded.value = true
    }
  } catch (e) {
    // 修前这里没有 try/catch：插件系统还没初始化完时 casyContext.knowledge 是
    // undefined（Proxy 对缺失服务返回 undefined，不抛），这句抛 TypeError →
    // loading 永真，图谱区永远停在"加载中"，而 degraded 横幅要等 degraded 才渲染。
    if (request !== loadSeq) return
    nodes.value = []
    edges.value = []
    degraded.value = true
  } finally {
    if (request === loadSeq && !arrangeOwnsLoading) loading.value = false
  }
}

onMounted(() => {
  const container = document.getElementById('graph-container')
  if (container?.clientWidth) svgWidth.value = container.clientWidth
  loadGraph()
})

// ============================================================
// 拖拽（SVG pointer 事件）
// ============================================================
const dragState = ref(null) // { node, startX, startY, moved }
let suppressClick = false

function startDrag(event, nd) {
  event.preventDefault()
  dragState.value = { node: nd, startX: event.clientX, startY: event.clientY, moved: false }
}

function onDrag(event) {
  const drag = dragState.value
  if (!drag) return
  const svg = document.getElementById('graph-svg')
  if (!svg) return
  const rect = svg.getBoundingClientRect()
  const x = event.clientX - rect.left
  const y = event.clientY - rect.top
  if (Math.abs(event.clientX - drag.startX) + Math.abs(event.clientY - drag.startY) > 4) {
    drag.moved = true
    suppressClick = true
  }
  drag.node.x = Math.max(20, Math.min(rect.width - 20, x))
  drag.node.y = Math.max(20, Math.min(rect.height - 20, y))
}

function endDrag() {
  dragState.value = null
}

function onNodeClick(nd) {
  // 拖拽后不触发点击。pointerup 先于 click 触发，那时 dragState 已被 endDrag 清空，
  // 所以守卫必须读 move 时置下的闩，而不是 dragState。
  if (suppressClick) { suppressClick = false; return }
  selectedNode.value = selectedNode.value?.id === nd.id ? null : nd
}

function goToNode(node) {
  const rawId = node.id.replace(/^(k-|c-|t-)/, '')
  if (node.type === 'case') {
    router.push({ name: 'case-detail', params: { id: rawId } })
  } else if (node.type === 'knowledge') {
    router.push({ name: 'knowledge', query: { select: rawId } })
  } else if (node.type === 'task') {
    router.push({ name: 'tasks', query: { edit: rawId } })
  }
}
</script>

<template>
  <!-- 修前 class 里有个 fade-in，全仓库 grep 没有任何 CSS 定义它
       （src/modules/persons/views/PersonsView.vue:121 同样在用）——
       类名存在但零样式，看着像有淡入其实什么都没有。 -->
  <div class="knowledge-graph">
    <div class="graph-header">
      <h3>知识图谱</h3>
      <span class="graph-sub">知识 ↔ 案件 ↔ 任务关系网络（真实关联，来自后端）</span>
      <el-button size="small" text @click="loadGraph">刷新</el-button>
    </div>

    <div class="graph-legend">
      <span v-for="(color, type) in colors" :key="type" class="legend-item">
        <span class="legend-dot" :style="{ background: color }" />
        {{ labels[type] }}
      </span>
      <span class="legend-hint">节点可拖拽；点击节点查看详情</span>
    </div>

    <div v-if="degraded" class="degrade-banner">
      图谱数据不可用，请稍后重试
    </div>

    <div id="graph-container" class="graph-container" v-loading="loading">
      <svg
        v-if="nodes.length"
        id="graph-svg"
        :width="svgWidth"
        :height="svgHeight"
        @pointermove="onDrag"
        @pointerup="endDrag"
        @pointerleave="endDrag"
      >
        <!-- 边 -->
        <line
          v-for="(e, i) in edgeViews"
          :key="i"
          :x1="e.source.x"
          :y1="e.source.y"
          :x2="e.target.x"
          :y2="e.target.y"
          stroke="var(--c-border-strong)"
          stroke-width="1.5"
          stroke-opacity="0.6"
        >
          <title>{{ edgeLabels[e.type] || e.type }}</title>
        </line>

        <!-- 节点 -->
        <g
          v-for="nd in nodes"
          :key="nd.id"
          :transform="`translate(${nd.x},${nd.y})`"
          class="graph-node"
          @pointerdown="startDrag($event, nd)"
          @click="onNodeClick(nd)"
        >
          <circle
            :r="nodeRadius(nd)"
            :fill="colors[nd.type] || '#9BA2AF'"
            fill-opacity="0.15"
            :stroke="colors[nd.type] || '#9BA2AF'"
            :stroke-width="selectedNode?.id === nd.id ? 3 : 2"
          />
          <text
            text-anchor="middle"
            :dy="nodeRadius(nd) + 12"
            class="node-label"
          >{{ shortName(nd) }}</text>
          <title>{{ labels[nd.type] || nd.type }} · {{ nd.name }}</title>
        </g>
      </svg>
      <div v-else-if="!loading && !degraded" class="graph-empty">
        <EmptyState type="custom" compact hide-action title="暂无图谱数据" description="知识条目关联案件或任务后会出现在这里" />
      </div>
    </div>

    <!-- 选中节点详情 -->
    <div v-if="selectedNode" class="selected-node-card">
      <div class="node-header">
        <span class="node-dot" :style="{ background: colors[selectedNode.type] || '#9BA2AF' }" />
        <span class="node-type">{{ labels[selectedNode.type] || selectedNode.type }}</span>
        <button class="close-btn" @click="selectedNode = null">✕</button>
      </div>
      <div class="node-name">{{ selectedNode.name }}</div>
      <div v-if="selectedNode.category" class="node-meta">分类: {{ selectedNode.category }}</div>
      <button
        class="btn btn-primary btn-sm"
        @click="goToNode(selectedNode)"
      >
        查看{{ labels[selectedNode.type] || '详情' }}
      </button>
    </div>
  </div>
</template>

<style scoped>
.knowledge-graph {
  height: 100%;
  display: flex;
  flex-direction: column;
}

.graph-header {
  display: flex;
  align-items: center;
  gap: 12px;
  margin-bottom: 12px;
}

.graph-header h3 {
  margin: 0;
  font-size: 16px;
  font-weight: 600;
  color: var(--c-text);
}

.graph-sub {
  font-size: 12px;
  color: var(--c-text-secondary);
}

.graph-legend {
  display: flex;
  gap: 16px;
  margin-bottom: 12px;
}

.legend-item {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--c-text-regular);
}

.legend-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
}

.legend-hint {
  margin-left: auto;
  font-size: 11px;
  color: var(--c-text-secondary);
}

.degrade-banner {
  padding: 8px 12px;
  margin-bottom: 12px;
  /* 修前 #F7F1E3 / #E4D3A8 / #7A5B24 是写死的暖色三板：暗色主题下
     这块横幅是一块发黄的亮板，和周围的深底完全不咬合。 */
  background: var(--c-warning-light);
  border: 1px solid var(--c-warning);
  border-radius: 6px;
  font-size: 12px;
  color: var(--c-warning-dark, var(--c-warning));
}

.graph-container {
  flex: 1;
  min-height: 400px;
  /* 修前 #FFFFFF + #E0E3E9：docket-dark 下 --c-bg-card 是 #111c2e，
     dark / solarized-dark 也都是深色，页面其余部分是深的，这两块硬编码白板
     在暗色工作区里像两块补丁。 */
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: 8px;
  overflow: hidden;
}

.graph-node {
  cursor: grab;
}

.graph-node:active {
  cursor: grabbing;
}

.node-label {
  font-size: 10px;
  fill: var(--c-text-regular);
  pointer-events: none;
  user-select: none;
}

.graph-empty {
  display: flex;
  align-items: center;
  justify-content: center;
  height: 100%;
  min-height: 400px;
  color: var(--c-text-secondary);
  font-size: 13px;
}

.selected-node-card {
  margin-top: 12px;
  /* 修前 #FFFFFF + #E0E3E9：docket-dark 下 --c-bg-card 是 #111c2e，
     dark / solarized-dark 也都是深色，页面其余部分是深的，这两块硬编码白板
     在暗色工作区里像两块补丁。 */
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: 8px;
  padding: 12px 16px;
}

.node-header {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 8px;
}

.node-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
}

.node-type {
  font-size: 11px;
  color: var(--c-text-secondary);
  text-transform: uppercase;
}

.close-btn {
  margin-left: auto;
  background: none;
  border: none;
  color: var(--c-text-secondary);
  cursor: pointer;
  font-size: 14px;
}

.node-name {
  font-size: 14px;
  font-weight: 600;
  color: var(--c-text);
  margin-bottom: 4px;
}

.node-meta {
  font-size: 12px;
  color: var(--c-text-secondary);
  margin-bottom: 4px;
}

.btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 4px 10px;
  border-radius: 6px;
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  border: 1px solid transparent;
  margin-top: 8px;
}

.btn-primary {
  background: var(--c-primary);
  color: white;
}
</style>
