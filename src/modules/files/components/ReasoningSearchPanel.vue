<script setup lang="ts">
import { ref, onMounted, onUnmounted, watch } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { tauriCallSafe } from '../../../core/tauriBridge'
import { isTauriRuntime } from '../../../core/mockData'
import { Search, Close, Document, FolderOpened } from '../../../shared/icons'
import EmptyState from '../../../shared/components/EmptyState.vue'
import type { DocumentPassage } from '../../../types/documentRetrieval'
import DocumentSourceViewer from './DocumentSourceViewer.vue'

const props = defineProps<{ modelValue: boolean; caseId: string; files: Array<{id:string;fileName:string}> }>()
const emit = defineEmits<{ (e:'update:modelValue', value:boolean):void }>()
const query = ref(''), mode = ref('source'), busy = ref(false), error = ref(''), searched = ref(false)
const passages = ref<DocumentPassage[]>([])
const source = ref<DocumentPassage|null>(null)
const sourceOpen = ref(false)
const selectedFileIds = ref<string[]>([])
const logs = ref<string[]>([])
const answer = ref<{answer:string; excerpts:Array<{source:string;quote:string}>} | null>(null)
let unlisten: UnlistenFn | null = null
let disposed = false, revision = 0

onMounted(async () => {
  if (!isTauriRuntime()) return
  try {
    const stop = await listen<{message:string}>('reasoning_progress', event => {
      if (busy.value && mode.value === 'answer') logs.value = [...logs.value.slice(-19),event.payload.message]
    })
    if (disposed) stop(); else unlisten = stop
  } catch { /* Progress events are optional; command errors are shown below. */ }
})
onUnmounted(() => { disposed = true; revision++; unlisten?.() })
// `immediate: true` 是必须的：原来这个 watch 不是 immediate，于是抽屉在
// **已经打开**的状态下被挂载（父级用 v-if 包着、或初始就把 modelValue 设成
// true）时，selectedFileIds 停在 []——检索范围一个都没选上，
// 一按检索就是"请选择需要检索的卷宗文件"，而选择框看起来是全选的。
watch(() => [props.modelValue,props.caseId], () => {
  revision++; busy.value = false; passages.value = []; answer.value = null; error.value = ''; searched.value = false; logs.value = []
  selectedFileIds.value = props.files.map(file => file.id)
}, { immediate: true })
watch([mode,selectedFileIds], () => {
  revision++; busy.value = false; passages.value = []; answer.value = null; error.value = ''; searched.value = false; logs.value = []
})

async function search() {
  if (busy.value || !query.value.trim()) return
  if (!selectedFileIds.value.length) { error.value = '请选择需要检索的卷宗文件'; return }
  if (selectedFileIds.value.length > 200) { error.value = '单次最多选择 200 份文档，请缩小范围'; return }
  const current = ++revision
  busy.value = true; error.value = ''; answer.value = null; passages.value = []; logs.value = []; searched.value = false
  try {
    if (mode.value === 'source') {
      const result = await tauriCallSafe('search_document_passages',{query:query.value,scope:selectedFileIds.value})
      if (current !== revision) return
      if (!result.ok) throw new Error(result.error || '原文检索失败')
      passages.value = result.data || []
    } else {
      const result = await tauriCallSafe('reasoning_search',{query:query.value,scope:selectedFileIds.value})
      if (current !== revision) return
      if (!result.ok || !result.data) throw new Error(result.error || '问答失败')
      // AI 网关回的不一定是 JSON（模型把结论包在散文里、上游返回一段错误
      // 文本、网关超时占位符）。原来裸 JSON.parse，抛出的
      // `SyntaxError: Unexpected token '答' ...` 会原样显示在错误条上——
      // 一句原始的解析器报错摆给律师看。这里换成用户能懂的话，
      // 并把原始响应留在 console 里供排查。
      let parsed
      try {
        parsed = JSON.parse(result.data)
      } catch (e) {
        console.error('[Casy] reasoning_search returned non-JSON:', e, result.data)
        throw new Error('模型返回的内容无法解析，请重试或改用原文检索')
      }
      if (parsed.status !== 'success' || !parsed.data?.[0]?.answer) throw new Error('没有收到有效回答')
      answer.value = parsed.data[0]
    }
    searched.value = true
  } catch (e) { if (current === revision) error.value = e instanceof Error ? e.message : String(e) }
  finally { if (current === revision) busy.value = false }
}
async function openSource(passage:DocumentPassage) {
  source.value=passage; sourceOpen.value=true
}
</script>

<template>
  <el-drawer :model-value="modelValue" @update:model-value="emit('update:modelValue',false)" size="min(680px, 100vw)" class="reasoning-drawer" :with-header="false">
    <section class="document-search">
      <header><h2>卷宗检索</h2><el-button :icon="Close" title="关闭" aria-label="关闭" @click="emit('update:modelValue',false)" /></header>
      <el-radio-group v-model="mode" :disabled="busy"><el-radio-button value="source">原文检索</el-radio-button><el-radio-button value="answer">AI 问答</el-radio-button></el-radio-group>
      <el-select v-model="selectedFileIds" multiple filterable collapse-tags collapse-tags-tooltip :disabled="busy" placeholder="选择卷宗文件" aria-label="检索范围">
        <el-option v-for="file in files" :key="file.id" :label="file.fileName" :value="file.id" />
      </el-select>
      <form class="query-row" @submit.prevent="search"><el-input v-model="query" :disabled="busy" placeholder="关键词或案情问题" maxlength="500" clearable /><el-button :icon="Search" :loading="busy" :disabled="!query.trim()" type="primary" native-type="submit" aria-label="检索" title="检索" /></form>
      <el-alert v-if="error" :title="error" type="error" :closable="false" show-icon />
      <p v-if="busy" role="status" class="progress ui-text ui-text--secondary">{{ logs[logs.length-1] || (mode === 'source' ? '正在查找原文…' : '正在读取文档证据…') }}</p>
      <div class="results">
        <p v-if="searched && !answer" class="result-count ui-text ui-text--secondary">{{ passages.length }} 处命中</p>
        <article v-for="(passage,index) in passages" :key="`${passage.citation}#${index}`" class="passage">
          <div class="passage-heading"><Document /><strong>{{ passage.fileName }}</strong><span>第 {{ [...new Set([passage.number,...(passage.locations||[]).map(l=>l.pageNumber)])].join('、') }} {{ passage.locationKind === 'segment' ? '段' : '页' }}</span><el-button :icon="FolderOpened" title="定位原文" aria-label="定位原文" @click="openSource(passage)" /></div>
          <pre>{{ passage.content.slice(0,800) }}</pre>
          <details v-if="passage.content.length > 800"><summary>展开原文片段</summary><pre>{{ passage.content }}</pre></details>
        </article>
        <template v-if="answer"><h3>回答</h3><p class="answer">{{ answer.answer }}</p><h3>原文依据</h3><blockquote v-for="(citation,index) in answer.excerpts" :key="index"><p>{{ citation.quote }}</p><cite>{{ citation.source }}</cite></blockquote></template>
        <EmptyState v-if="searched && !passages.length && !answer" type="search" compact title="没有找到相关原文" />
      </div>
    </section>
  </el-drawer>
  <DocumentSourceViewer v-if="source" v-model="sourceOpen" :file-id="source.fileId" :job-id="source.jobId" :initial-page="source.number" :locations="source.locations" />
</template>

<style scoped>
.document-search {height:100%;display:flex;flex-direction:column;gap:16px;min-width:0;color:var(--c-text)}
header {display:flex;align-items:center;justify-content:space-between;gap:12px}
h2 {font-size:20px;margin:0} h3 {font-size:15px;margin:16px 0 10px}
.query-row {display:flex;gap:8px}.query-row .el-input {min-width:0}
.results {flex:1;min-height:0;overflow:auto}.result-count,.progress {margin:0}
.passage {padding:18px 0;border-bottom:1px solid var(--c-border)}
.passage-heading {display:flex;align-items:center;gap:8px;font-size:13px}.passage-heading>svg {width:16px;flex-shrink:0}
.passage-heading strong {flex:1;min-width:0;overflow-wrap:anywhere}.passage-heading>span {white-space:nowrap;color:var(--c-text-secondary)}
pre,.answer,blockquote p {white-space:pre-wrap;overflow-wrap:anywhere;font:inherit;font-size:14px;line-height:1.7}
pre {margin:12px 0}.answer {margin:0} summary {font-size:12px;color:var(--c-primary);cursor:pointer}
blockquote {margin:12px 0;padding:4px 14px;border-left:3px solid var(--c-border)}
cite {font-size:11px;color:var(--c-text-secondary);overflow-wrap:anywhere}


</style>
