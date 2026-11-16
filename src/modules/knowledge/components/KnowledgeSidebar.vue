<template>
  <div class="knowledge-sidebar">
    <div class="ks-header">
      <div class="ks-title">
        <el-icon><Collection /></el-icon>
        <span>知识 & 案卷</span>
      </div>
      <el-button link @click="$emit('close')">
        <el-icon><Close /></el-icon>
      </el-button>
    </div>

    <div class="ks-search-box">
      <el-input
        v-model="searchQuery"
        placeholder="搜索全文..."
        clearable
        @input="handleSearch"
      >
        <template #prefix>
          <el-icon><Search /></el-icon>
        </template>
      </el-input>
    </div>

    <div class="ks-results" v-loading="loading">
      <el-alert v-if="searchError" :title="searchError" type="error" :closable="false" />
      <div
        v-for="item in safeResults"
        :key="`${item.itemType}-${item.id}`"
        class="ks-result-item"
        draggable="true"
        @dragstart="onDragStart($event, item)"
      >
        <div class="ks-item-header ui-row ui-row--between">
          <el-tag size="small" :type="item.itemType === 'file' ? 'success' : 'primary'">
            {{ item.itemType === 'file' ? '案卷' : '知识' }}
          </el-tag>
          <span class="ks-item-category">{{ item.category }}</span>
        </div>
        <div class="ks-item-title">{{ item.title }}</div>
        <div class="ks-item-snippet" v-html="item.safeSnippet"></div>
      </div>

      <EmptyState v-if="!loading && !searchError && hasSearched && !results.length" type="search" compact title="没有匹配的知识或案卷" />
      <EmptyState v-else-if="!loading && !searchError && !hasSearched && !results.length" type="custom" compact hide-action title="输入关键词开始检索" />
    </div>
  </div>
</template>

<script setup>
import { onBeforeUnmount, ref, computed } from 'vue'
import { Collection, Close, Search } from '../../../shared/icons'
import EmptyState from '../../../shared/components/EmptyState.vue'
import { casyContext } from '../../../core/plugin/context'
// 审查 P0-3：SQLite FTS5 的 snippet() 只插入 <b> 高亮、不转义原文，渲染前必须消毒
import { sanitizeInlineHtml } from '../../../shared/markdown/mdBridge'

// 只声明真正会用的事件：原来的 'insert' 从未 emit，'preview' 又没声明
// （未声明的 emit 会落到 $attrs 上当原生监听器，父组件永远收不到）。
const emit = defineEmits(['close'])

const searchQuery = ref('')
const results = ref([])
const loading = ref(false)
const searchError = ref('')
const hasSearched = ref(false)
let debounceTimer = null
// 检索是整库查询，先后两次的延迟不可预估；没有序号守卫时旧响应会后落地覆盖新结果。
let searchSeq = 0

// 审查 P2-1：搜索结果 snippet 来自 SQLite FTS5 的 snippet()（只插 <b>、不转义原文），
// 渲染前必须消毒（sanitizeInlineHtml）。原写法在模板 v-for 内每次渲染都调用一次，
// 属 O(结果项 × 渲染次数)。此处预先映射为 { ...item, safeSnippet }，仅在 results 变化时计算一次。
const safeResults = computed(() =>
  (results.value || []).map(item => ({
    ...item,
    safeSnippet: sanitizeInlineHtml(item.snippet ?? ''),
  }))
)

function handleSearch() {
  if (debounceTimer) clearTimeout(debounceTimer)
  debounceTimer = setTimeout(async () => {
    if (!searchQuery.value.trim()) {
      results.value = []
      searchError.value = ''
      hasSearched.value = false
      return
    }
    const request = ++searchSeq
    loading.value = true
    // 修前 loading 只有成功路径上的 false：抛错时 v-loading 遮罩永不清除，
    // 两个空态都渲染不出来，且 300ms 防抖定时器仍可再次触发同样的崩溃。
    let res
    try { res = await casyContext.knowledge.globalSearch(searchQuery.value) }
    catch (e) {
      if (request !== searchSeq) return
      loading.value = false; hasSearched.value = true
      results.value = []; searchError.value = e instanceof Error ? e.message : '检索失败'
      return
    }
    if (request !== searchSeq) return
    loading.value = false
    hasSearched.value = true
    if (res.ok) {
      results.value = res.data || []
      searchError.value = ''
    } else {
      // 失败必须清空候选：留着上一次的结果，用户会以为这就是本次检索的答案
      results.value = []
      searchError.value = res.error || '检索失败'
    }
  }, 300)
}

// 300ms 防抖定时器跨卸载存活：离开文书工坊后会向一个已卸载组件写 ref。
onBeforeUnmount(() => {
  if (debounceTimer) clearTimeout(debounceTimer)
  ++searchSeq
})

function onDragStart(event, item) {
  // 设置拖拽数据，包含特殊标记以便编辑器识别
  event.dataTransfer.setData('application/x-casy-reference', JSON.stringify({
    type: item.itemType,
    id: item.id,
    title: item.title,
    category: item.category
  }))
  event.dataTransfer.effectAllowed = 'copy'
}
</script>

<style scoped>
.knowledge-sidebar {
  width: 320px;
  height: 100%;
  background: var(--el-bg-color-overlay);
  border-left: 1px solid var(--el-border-color-light);
  display: flex;
  flex-direction: column;
  /* 修前 rgba(0,0,0,.05)：暗色主题下这个阴影等于不存在，
     侧栏和内容之间没有任何分隔。--shadow-sm / --shadow-md 已存在。 */
  box-shadow: var(--shadow-sm);
}
.ks-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding: 12px 16px;
  border-bottom: 1px solid var(--el-border-color-light);
}
.ks-title {
  display: flex;
  align-items: center;
  gap: 8px;
  font-weight: 600;
  color: var(--el-text-color-primary);
}
.ks-search-box {
  padding: 12px;
  border-bottom: 1px solid var(--el-border-color-light);
}
.ks-results {
  flex: 1;
  overflow-y: auto;
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}
.ks-result-item {
  background: var(--el-bg-color);
  border: 1px solid var(--el-border-color);
  border-radius: 6px;
  padding: 10px;
  cursor: grab;
  /* 修前 `transition: all 0.2s`——all 会插值 width/height/padding，
     而且 0.2s 既不是 --motion-fast(120ms) 也不是 --motion-base(180ms)。
     改成显式属性 + token。 */
  transition: background var(--motion-fast) var(--ease-out),
    color var(--motion-fast) var(--ease-out),
    box-shadow var(--motion-fast) var(--ease-out);
}
.ks-result-item:active {
  cursor: grabbing;
}
.ks-result-item:hover {
  border-color: var(--el-color-primary-light-5);
  transform: translateY(-1px);
  box-shadow: var(--shadow-sm);
}
.ks-item-header {
  margin-bottom: 6px;
}
.ks-item-category {
  font-size: 12px;
  color: var(--el-text-color-secondary);
}
.ks-item-title {
  font-weight: 500;
  font-size: 14px;
  margin-bottom: 4px;
  color: var(--el-text-color-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.ks-item-snippet {
  font-size: 12px;
  color: var(--el-text-color-regular);
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
}
.ks-item-snippet :deep(b) {
  color: var(--el-color-primary);
  background: var(--el-color-primary-light-9);
  padding: 0 2px;
  border-radius: 2px;
}
</style>
