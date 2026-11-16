<script setup>
import { computed, onMounted, ref } from 'vue'
import { ElMessage } from 'element-plus'
import { Document, Download, FolderOpened, Search, Refresh } from '../../../shared/icons'
import EmptyState from '../../../shared/components/EmptyState.vue'
import { casyContext } from '../../../core/plugin/context'

const emit = defineEmits(['imported', 'navigate'])
const sources = ref([])
const loading = ref(false)
const loadError = ref('')
// 在飞的沉淀任务集合：原来只存单个 fileId，第二次沉淀会把第一次的转圈收掉，
// 那一行看着空闲、其实还在跑，用户再点就重复提交。
const importingIds = ref(new Set())
const query = ref('')
let loadSeq = 0
const filtered = computed(() => {
  const q = query.value.trim().toLowerCase()
  return sources.value.filter(item => !q || `${item.fileName} ${item.caseName}`.toLowerCase().includes(q))
})

async function load() {
  const request = ++loadSeq
  loading.value = true
  // 修前 loading 只有成功路径上的 false：抛错时遮罩和刷新按钮的转圈永不清除，
  // 空态永远不出现。
  try {
    const result = await casyContext.knowledge.documentSources()
    if (request !== loadSeq) return
    loadError.value = result.ok ? '' : (result.error || '无法加载文档资料')
    sources.value = result.ok && Array.isArray(result.data) ? result.data : []
  } catch (e) {
    if (request !== loadSeq) return
    loadError.value = e instanceof Error ? e.message : '无法加载文档资料'
    sources.value = []
  } finally { if (request === loadSeq) loading.value = false }
}

async function importSource(source) {
  if (source.importedKnowledgeId) return emit('navigate', source.importedKnowledgeId)
  if (importingIds.value.has(source.fileId)) return
  importingIds.value = new Set([...importingIds.value, source.fileId])
  // 修前没有 try/finally：抛错时该 fileId 永留在 importingIds 里 → 这一行的
  // 按钮一直转圈，而且上面的重复提交守卫也永久生效，用户再也无法重试。
  let result
  try { result = await casyContext.knowledge.importPageIndex(source.fileId) }
  catch (e) {
    importingIds.value = new Set([...importingIds.value].filter(id => id !== source.fileId))
    return ElMessage.error(e instanceof Error ? e.message : '沉淀失败')
  }
  importingIds.value = new Set([...importingIds.value].filter(id => id !== source.fileId))
  if (!result.ok) return ElMessage.error(result.error || '沉淀失败')
  // 后端对结构节点有 LIMIT 500 的硬顶，达到上限时其余节点被静默丢弃，必须说明
  if ((result.data?.childCount || 0) >= 500) ElMessage.warning('结构节点较多，仅沉淀了前 500 个，请缩小卷宗范围或分次处理')
  ElMessage.success(result.data?.reused ? '已打开既有知识树' : `已沉淀全文和 ${result.data?.childCount || 0} 个结构节点`)
  await load()
  emit('imported', result.data?.knowledgeId)
}

onMounted(load)
defineExpose({ reload: load })
</script>

<template>
  <div class="import-panel">
    <div class="import-title"><Download /> 文档资料<el-button :icon="Refresh" text :loading="loading" title="刷新文档资料" aria-label="刷新文档资料" @click="load" /></div>
    <div class="source-search"><Search /><input v-model="query" placeholder="搜索文件或案件" /></div>
    <div v-loading="loading" class="source-list">
      <el-alert v-if="loadError" :title="loadError" type="error" :closable="false" />
      <div v-for="source in filtered" :key="source.fileId" class="source-item">
        <div class="source-icon"><Document /></div>
        <div class="source-main"><strong>{{ source.fileName }}</strong><span><FolderOpened /> {{ source.caseName }}</span><small>{{ source.totalPages }} {{ source.searchablePdfPath ? '页' : '段' }} · {{ source.markdownPath ? 'Markdown 已就绪' : '正文已就绪' }}</small></div>
        <el-button size="small" :type="source.importedKnowledgeId ? 'success' : 'primary'" :plain="!!source.importedKnowledgeId" :loading="importingIds.has(source.fileId)" @click="importSource(source)">{{ source.importedKnowledgeId ? '打开' : '沉淀' }}</el-button>
      </div>
      <EmptyState v-if="!loading && !loadError && !filtered.length" :type="query.trim() ? 'search' : 'custom'" compact
        :title="query.trim() ? '' : '暂无已处理的文档'"
        :action-text="query.trim() ? '清除筛选' : ''" :hide-action="!query.trim()" @action="query = ''" />
    </div>
  </div>
</template>

<style scoped>
.import-panel{height:100%;display:flex;flex-direction:column;padding:14px;box-sizing:border-box}.import-title{display:flex;align-items:center;gap:6px;font-size:12px;font-weight:700}.import-title svg{width:14px}.import-help{font-size:10px;line-height:1.55;color:var(--c-text-secondary);margin:8px 0 10px}.source-search{display:flex;align-items:center;gap:6px;border:1px solid var(--c-border);border-radius:7px;padding:6px 8px}.source-search svg{width:12px;color:var(--c-text-secondary)}.source-search input{width:100%;border:0;outline:0;background:transparent;color:inherit;font-size:11px}.source-list{flex:1;overflow:auto;margin-top:9px}.source-item{display:grid;grid-template-columns:28px 1fr auto;align-items:center;gap:8px;padding:9px 3px;border-bottom:1px solid var(--c-border)}.source-icon{width:26px;height:30px;border-radius:5px;background:rgba(180,85,79,.1);color:#b4554f;display:grid;place-items:center}.source-icon svg{width:14px}.source-main{min-width:0;display:flex;flex-direction:column;gap:2px}.source-main strong{font-size:11px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.source-main span,.source-main small{display:flex;align-items:center;gap:3px;font-size:9px;color:var(--c-text-secondary)}.source-main span svg{width:10px}.empty{padding:18px 4px;text-align:center;font-size:10px;line-height:1.55;color:var(--c-text-secondary)}
</style>
