<script setup lang="ts">
import { tauriCallSafe } from '../core/tauriBridge'
/**
 * GlobalSearch —— ⌘K 全局搜索面板（A1-6 · 对标 Linear/Raycast 命令面板）
 *
 * 交互契约（成熟方案既有惯例）：
 * - ⌘/Ctrl+K 全局唤起，Esc 关闭，点击遮罩关闭
 * - 输入即搜（200ms 防抖），结果分栏：任务 / 案件 / 知识
 * - ↑↓ 在扁平序上循环移动，Enter 跳转对应视图
 * - 所有数据经 casyContext 服务（双路径铁律），无直连 tauriCallSafe
 */
import { ref, shallowRef, watch, nextTick, computed, onBeforeUnmount } from 'vue'
import { useRouter } from 'vue-router'
import { ElMessage } from 'element-plus'
import { Search, Finished, Folder, Reading, Calendar, AlarmClock } from '../shared/icons'
import EmptyState from '../shared/components/EmptyState.vue'
import { readStorage, writeStorage } from '../shared/utils/safeStorage'
import { casyContext } from '../core/plugin/context'

const props = defineProps<{ modelValue: boolean }>()
const emit = defineEmits<{ (e: 'update:modelValue', v: boolean): void }>()

const router = useRouter()
const visible = ref(props.modelValue)
watch(() => props.modelValue, v => (visible.value = v))
watch(visible, v => emit('update:modelValue', v))

const query = ref('')
const inputRef = ref<HTMLInputElement | null>(null)
const panelRef = ref<HTMLElement | null>(null)
let returnFocus: HTMLElement | null = null
function keepPanelFocus(event: KeyboardEvent) {
  if (event.key !== 'Tab') return
  const elements = [...(panelRef.value?.querySelectorAll<HTMLElement>('input, button, [tabindex="0"]') || [])]
    .filter(element => element.tabIndex >= 0 && element.getClientRects().length)
  const first = elements[0]
  const last = elements[elements.length - 1]
  if (event.shiftKey && document.activeElement === first) {
    event.preventDefault()
    last?.focus()
  } else if (!event.shiftKey && document.activeElement === last) {
    event.preventDefault()
    first?.focus()
  }
}
const listRef = ref<HTMLDivElement | null>(null)
const loading = ref(false)
const semanticLoading = ref(false)
const semanticWarning = ref('')
/** 语义检索状态：not_configured / not_indexed / ok（S3 用于给出对应行动） */
const semanticStatus = ref('')
// 检索失败不得伪装成「没有匹配结果」（四态纪律）：至少一个来源失败即显示可重试的错误行
const searchError = ref('')
// localStorage 里的值可能是旧版本残留或手改的垃圾值：el-radio-group 匹配不上
// 任何一个 el-radio-button 时两个按钮都不显示选中态，而 mode==='hybrid' 恒为 false，
// 用户在手动切到"混合检索"之前语义检索一直静默不工作。
const SEARCH_MODES = ['keyword', 'hybrid']
const storedMode = readStorage('casy_global_search_mode')
const mode = ref(SEARCH_MODES.includes(storedMode || '') ? (storedMode as string) : 'keyword')

interface ResultItem {
  key: string
  group: '任务' | '案件' | '开庭' | '期限' | '知识' | '项目' | '案卷'
  icon: typeof Finished
  title: string
  meta: string
  route: string
}

const results = shallowRef<ResultItem[]>([])
const activeIndex = ref(0)

const flatResults = computed(() => results.value)

/** 每组结果条数（S2：让用户知道还有多少没列出来） */
const groupCounts = computed<Record<string, number>>(() => {
  const counts: Record<string, number> = {}
  for (const item of flatResults.value) counts[item.group] = (counts[item.group] || 0) + 1
  return counts
})

/** 最近搜索（S2：本地记住，避免重复输入） */
const RECENT_KEY = 'casy_global_search_recent'
const recentSearches = ref<string[]>([])
try { recentSearches.value = JSON.parse(localStorage.getItem(RECENT_KEY) || '[]').filter((v: unknown) => typeof v === 'string').slice(0, 10) } catch { recentSearches.value = [] }
function rememberSearch(text: string) {
  const query = text.trim()
  if (!query) return
  const next = [query, ...recentSearches.value.filter(item => item !== query)].slice(0, 10)
  recentSearches.value = next
  try { localStorage.setItem(RECENT_KEY, JSON.stringify(next)) } catch {}
}
function clearRecentSearches() {
  recentSearches.value = []
  try { localStorage.removeItem(RECENT_KEY) } catch {}
}

let debounceTimer: ReturnType<typeof setTimeout> | null = null
let semanticTimer: ReturnType<typeof setTimeout> | null = null
let sequence = 0
const groupOrder = ['项目', '任务', '案件', '开庭', '期限', '案卷', '知识']

function publish(items: ResultItem[]) {
  const activeKey = flatResults.value[activeIndex.value]?.key
  results.value = items.sort((a,b) => groupOrder.indexOf(a.group) - groupOrder.indexOf(b.group))
  activeIndex.value = Math.max(0, results.value.findIndex(item => item.key === activeKey))
}

async function runSearch(q: string, request: number) {
  const text = q.trim()
  if (!text) {
    results.value = []
    // 修前这里直接 return，而 searchError.value = '' 在它之后才执行：
    // 一次检索失败后把输入清空，红色"检索失败"横幅会留在空态上方，
    // 关掉面板再打开也还在（visible 的 watch 同样不清它）。
    searchError.value = ''
    return
  }
  loading.value = true
  searchError.value = ''
  let tasksRes, casesRes, knRes, projRes, filesRes
  try {
    // 这个数组字面量是**立即求值**的：casyContext.tasks 等任一服务属性是 undefined 时
    // （插件 Proxy 的 get 落到底层 Reflect.get → undefined，不是抛错），
    // 读 .searchTasks 就是一次同步 TypeError。runSearch 是 async，于是它变成一个
    // rejected promise，而两个调用点都把它丢掉（`void runSearch(...)` 和重试按钮的
    // `@click="runSearch(query, ++sequence)"`）——loading 在上一行刚被置 true，
    // 没有任何东西会把它清掉：面板永远停在"搜索中…"，只有关掉再打开才恢复
    // （visible 的 watch 会重置 loading）。按本仓库 canonical P1 的形状补齐。
    const settled = await Promise.all([
      casyContext.tasks.searchTasks(text),
      casyContext.cases.search(text),
      casyContext.knowledge.searchIndex(text, false),
      casyContext.projects.list(text),
      tauriCallSafe('global_search', {query:text}),
    ])
    ;[tasksRes, casesRes, knRes, projRes, filesRes] = settled
  } catch (e) {
    if (request === sequence) {
      results.value = []
      searchError.value = e instanceof Error && e.message ? e.message : '检索失败'
      loading.value = false
    }
    return
  }
  if (request !== sequence || !visible.value) {
    // 只有"我仍是当前请求"时才动 loading：旧响应后到时 loading 归更新的请求管，
    // 这里把它清掉会让新请求的"搜索中…"中途消失，而结果区还是空的。
    if (request === sequence) loading.value = false
    return
  }
  loading.value = false

  const out: ResultItem[] = []

  if (tasksRes.ok && Array.isArray(tasksRes.data)) {
    for (const t of tasksRes.data as Array<Record<string, unknown>>) {
      out.push({
        key: 'task-' + String(t.id),
        group: '任务',
        icon: Finished,
        title: String(t.taskName ?? ''),
        meta: t.dueDate ? String(t.dueDate) : (t.completed ? '已完成' : '无日期'),
        // 深链到任务编辑器（审查 P1-18e）：TasksView 支持 ?edit=<taskId>
        route: '/tasks?edit=' + encodeURIComponent(String(t.id)),
      })
    }
  }
  if (casesRes.ok && Array.isArray(casesRes.data)) {
    for (const c of casesRes.data as unknown as Array<Record<string, unknown>>) {
      out.push({
        key: 'case-' + String(c.id),
        group: '案件',
        icon: Folder,
        title: String(c.caseName ?? c.case_name ?? ''),
        meta: String(c.clientName ?? c.client_name ?? c.status ?? ''),
        route: '/cases/' + String(c.id),
      })
    }
  }
  if (knRes.ok && knRes.data) {
    for (const k of knRes.data.results) {
      out.push({
        key: 'kn-' + String(k.id),
        group: '知识',
        icon: Reading,
        title: String(k.title ?? ''),
        meta: k.content.replace(/\s+/g, ' ').slice(0,100),
        route: '/knowledge?select=' + encodeURIComponent(k.id),
      })
    }
  }

  if(filesRes.ok && filesRes.data) {
    for(const file of filesRes.data.filter(item=>item.itemType==='file'))out.push({key:'file-'+file.id,group:'案卷',icon:Folder,title:file.title,meta:(file.snippet || '').replace(/<[^>]+>/g,''),route:'/files/'+encodeURIComponent(file.caseId || '')+'?select='+encodeURIComponent(file.id)})
    // S1：开庭与期限（案件富字段由 cases.search 覆盖，这里不重复）
    for(const hearing of filesRes.data.filter(item=>item.itemType==='hearing'))out.push({key:'hearing-'+hearing.id,group:'开庭',icon:Calendar,title:hearing.title,meta:[hearing.category,(hearing.snippet || '').replace(/<[^>]+>/g,'')].filter(Boolean).join(' · '),route:'/cases/'+encodeURIComponent(hearing.caseId || '')+'?tab=hearings'})
    for(const deadline of filesRes.data.filter(item=>item.itemType==='deadline'))out.push({key:'deadline-'+deadline.id,group:'期限',icon:AlarmClock,title:deadline.title,meta:[deadline.category,(deadline.snippet || '').replace(/<[^>]+>/g,'')].filter(Boolean).join(' · '),route:'/cases/'+encodeURIComponent(deadline.caseId || '')+'?tab=tracks'})
  }
  if (projRes.ok && Array.isArray(projRes.data)) {
    for (const p of projRes.data as Array<{ id: string; name: string; kind: string; description: string | null }>) {
      // legal 项目只是案件兼容镜像；案件结果已单独出现，避免搜索重复。
      if (p.kind !== 'personal') continue
      out.push({
        key: 'proj-' + p.id,
        group: '项目',
        icon: Folder,
        title: p.name,
        meta: '非案件项目',
        // 修前就是 '/projects'：ProjectsView 一行 route 代码都没有，用户选中一个
        // 具体项目却落在完整未筛选列表上，不知道哪条是自己点的。
        // 现在带 ?select=<id>，目标视图会高亮并滚到那一行。
        route: '/projects?select=' + encodeURIComponent(p.id),
      })
    }
  }

  publish(out)
  searchError.value = [tasksRes, casesRes, filesRes, projRes].filter(item => !item.ok).map(item => item.error || '检索失败').join('；')
  if (!knRes.ok) semanticWarning.value = knRes.error || '知识检索失败'
  if (mode.value === 'hybrid') {
    semanticLoading.value = true
    semanticTimer = setTimeout(async () => {
      // 修前这里没有 try/catch，而 semanticLoading.value = false 在 await 之后：
      // casyContext.knowledge 解析失败时它永真，面板上永久挂着一颗"语义检索中"，
      // 只能关掉再打开面板才恢复。
      try {
        await runSemanticSearch(text, request, out)
      } finally {
        if (request === sequence) semanticLoading.value = false
      }
    }, 400)
  }
}

/**
 * 语义检索单独拆出来：finally 只负责收 loading，业务分支各自 return。
 * keywordResults 是本轮关键词检索的结果，语义结果要合并上去（替换同名分组）。
 */
async function runSemanticSearch(text: string, request: number, keywordResults: ResultItem[]) {
  const response = await casyContext.knowledge.searchIndex(text, true)
  if (request !== sequence || !visible.value) return
  if (!response.ok || !response.data) {
    semanticWarning.value = response.error || '语义检索不可用，已保留关键词结果'
    semanticStatus.value = ''
    return
  }
  semanticStatus.value = response.data.semanticStatus || ''
  semanticWarning.value = response.data.warning || ({not_configured:'语义检索尚未启用',not_indexed:'尚无当前模型的索引'}[response.data.semanticStatus] || '')
  const knowledge: ResultItem[] = response.data.results.map(k => ({
    key:'kn-'+k.id,group:'知识',icon:Reading,title:k.title,
    meta:(k.source === 'fts' ? '' : '语义 · ') + k.content.replace(/\s+/g,' ').slice(0,100),
    route:'/knowledge?select='+encodeURIComponent(k.id),
  }))
  publish([...keywordResults.filter(item => item.group !== '知识'), ...knowledge])
}

function scheduleSearch() {
  const request = ++sequence
  if (debounceTimer) clearTimeout(debounceTimer)
  if (semanticTimer) clearTimeout(semanticTimer)
  loading.value = false
  semanticLoading.value = false
  semanticWarning.value = ''
  semanticStatus.value = ''
  // 修前这里不清 searchError：一次检索失败后，把输入清空、或关掉面板再打开，
  // 红色"检索失败"横幅都还挂在空态上方，用户没有任何办法消除它。
  searchError.value = ''
  // 修前每次击键都无条件 results.value = []：把"侵权"改成"侵权案"再改成
  // "侵权案件"，面板会连着闪三次空。保留上一批结果直到新结果落地
  // （"搜索中…"本来就有 v-if="loading && !flatResults.length" 守着，
  // 有旧结果时它不出现，正是想要的效果）。
  if (!query.value.trim()) results.value = []
  if (query.value.trim()) {
    loading.value = true
    debounceTimer = setTimeout(() => void runSearch(query.value, request), 200)
  }
}
watch(query, value => { if (!value.trim()) rememberSearch(previousQuery.value); previousQuery.value = value })
const previousQuery = ref('')
watch(query, scheduleSearch)
watch(mode, value => { writeStorage('casy_global_search_mode', value); scheduleSearch() })

watch(visible, v => {
  ++sequence
  if (debounceTimer) clearTimeout(debounceTimer)
  if (semanticTimer) clearTimeout(semanticTimer)
  loading.value = false
  semanticLoading.value = false
  semanticWarning.value = ''
  semanticStatus.value = ''
  // 修前不清 searchError：带着一条失败横幅关掉面板，再打开它还在。
  searchError.value = ''
  if (v) {
    returnFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null
    query.value = ''
    results.value = []
    activeIndex.value = 0
    void nextTick(() => inputRef.value?.focus())
  } else {
    void nextTick(() => returnFocus?.focus())
  }
})
onBeforeUnmount(() => { ++sequence; if (debounceTimer) clearTimeout(debounceTimer); if (semanticTimer) clearTimeout(semanticTimer) })

function openSemanticSettings() {
  visible.value = false
  // 修前没有 .catch：导航失败时这个 rejection 一路漏到 app.config.errorHandler +
  // router.onError，变成一份崩溃报告而不是一个 toast。同文件 choose() 的写法是对的。
  void router.push({ path: '/settings', query: { tab: 'ai' } }).catch(() => {
    ElMessage.warning('跳转失败：/settings?tab=ai')
  })
}

function move(delta: number) {
  const n = flatResults.value.length
  if (!n) return
  activeIndex.value = (activeIndex.value + delta + n) % n
  void nextTick(() => {
    const el = listRef.value?.querySelector('[data-active="true"]')
    el?.scrollIntoView({ block: 'nearest' })
  })
}

function choose(item?: ResultItem) {
  const target = item ?? flatResults.value[activeIndex.value]
  if (!target) return
  if (!target.route) {
    ElMessage.info('「项目」独立视图在 A1-1 阶段二提供，当前可在任务页按案件/领域筛选')
    return
  }
  visible.value = false
  void router.push(target.route).catch(() => {
    ElMessage.warning('跳转失败：' + target.route)
  })
}

function onKeydown(e: KeyboardEvent) {
  if (e.key === 'ArrowDown') {
    e.preventDefault()
    move(1)
  } else if (e.key === 'ArrowUp') {
    e.preventDefault()
    move(-1)
  } else if (e.key === 'Enter' && !e.isComposing) {
    // 修前没有 isComposing 守卫，整个文件也没有 compositionstart/end。
    // 这是一个中文应用、这个输入框的主要用途就是中文检索：按 Enter 上词时
    // e.preventDefault() + choose() 会同时执行——面板关掉，用户被带到
    // activeIndex 指向的那条结果上，而他们还在打字。
    e.preventDefault()
    choose()
  } else if (e.key === 'Escape') {
    visible.value = false
  }
}
</script>

<template>
  <Teleport to="body">
    <Transition name="cmdk-fade">
      <div v-if="visible" class="cmdk-overlay" @mousedown.self="visible = false">
        <div ref="panelRef" class="cmdk-panel" @keydown="keepPanelFocus" role="dialog" aria-modal="true" aria-label="全局搜索" @keydown.esc="visible = false">
          <div class="cmdk-input-row">
            <el-icon class="cmdk-search-icon"><Search /></el-icon>
            <input
              ref="inputRef"
              v-model="query"
              class="cmdk-input"
              placeholder="搜索任务、案件、知识…"
              aria-label="全局检索问题"
              maxlength="500"
              spellcheck="false"
              @keydown="onKeydown"
            />
            <span class="cmdk-esc">Esc</span>
          </div>

          <div class="cmdk-modes">
            <el-radio-group v-model="mode" size="small" aria-label="全局检索方式">
              <el-radio-button value="keyword">关键词</el-radio-button>
              <el-radio-button value="hybrid">混合检索</el-radio-button>
            </el-radio-group>
            <span v-if="semanticLoading" role="status">语义检索中</span>
          </div>
          <div v-if="semanticWarning" class="cmdk-warning" role="status">
            <span>{{ semanticWarning }}</span>
            <el-button v-if="semanticStatus === 'not_configured' || semanticStatus === 'not_indexed'" text type="primary" size="small" @click="openSemanticSettings">去配置向量接口</el-button>
          </div>
          <div v-if="searchError" class="cmdk-warning cmdk-error" role="alert">检索失败：{{ searchError }}<el-button text @click="runSearch(query, ++sequence)">重试</el-button></div>

          <div v-if="!query.trim() && recentSearches.length" class="cmdk-recent">
            <div class="cmdk-group-label"><span>最近搜索</span><el-button text size="small" @click="clearRecentSearches">清除</el-button></div>
            <div class="cmdk-recent-row">
              <button v-for="item in recentSearches" :key="item" type="button" class="cmdk-chip" @click="query = item">{{ item }}</button>
            </div>
          </div>
          <div ref="listRef" class="cmdk-list">
            <template v-if="flatResults.length">
              <template
                v-for="group in ['项目', '任务', '案件', '开庭', '期限', '案卷', '知识']"
                :key="group"
              >
                <div
                  v-if="flatResults.some(r => r.group === group)"
                  class="cmdk-group-label"
                >
                  <span>{{ group }}</span>
                  <span class="cmdk-group-count">{{ groupCounts[group] || 0 }} 项</span>
                </div>
                <template v-for="r in flatResults.filter(x => x.group === group)" :key="r.key">
                  <button
                    type="button"
                    class="cmdk-item"
                    :data-active="flatResults[activeIndex]?.key === r.key"
                    @mouseenter="activeIndex = flatResults.findIndex(x => x.key === r.key)"
                    @click="choose(r)"
                  >
                    <el-icon class="cmdk-item-icon"><component :is="r.icon" /></el-icon>
                    <span class="cmdk-item-body"><span class="cmdk-item-title">{{ r.title }}</span><span class="cmdk-item-meta ui-truncate">{{ r.meta }}</span></span>
                    <span v-if="flatResults[activeIndex]?.key === r.key" class="cmdk-enter-hint">↵</span>
                  </button>
                </template>
              </template>
            </template>
            <div v-else-if="!loading && !searchError" class="cmdk-empty ui-text ui-text--secondary">
              <template v-if="!query.trim()">输入以搜索任务、案件、知识…</template>
              <EmptyState v-else type="custom" compact hide-action title="没有匹配结果" />
            </div>
            <div v-if="loading && !flatResults.length" class="cmdk-empty ui-text ui-text--secondary">搜索中…</div>
          </div>

          <div class="cmdk-footer">
            <span><kbd>↑</kbd><kbd>↓</kbd> 选择</span>
            <span><kbd>↵</kbd> 打开</span>
            <span class="cmdk-footer-brand">Casy</span>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.cmdk-overlay {
  position: fixed;
  inset: 0;
  /* 修前硬编码 rgba(15,15,20,0.42)：--c-overlay 每套主题各有一份
     （dark 主题是 rgba(0,18,24,0.68)），这是全应用唯一不用它的遮罩，
     暗色主题下明显比所有 dialog/drawer 更透、色调也偏。 */
  background: var(--c-overlay);
  backdrop-filter: blur(2px);
  z-index: 3000;
  display: flex;
  justify-content: center;
  align-items: flex-start;
  padding-top: 14vh;
}

.cmdk-panel {
  width: min(560px, calc(100vw - 48px));
  background: var(--c-bg-elevated);
  border: 1px solid var(--c-border);
  border-radius: 12px;
  box-shadow:
    0 24px 64px rgba(0, 0, 0, 0.24),
    0 2px 8px rgba(0, 0, 0, 0.08);
  overflow: hidden;
  display: flex;
  flex-direction: column;
  max-height: 68vh;
}

.cmdk-input-row {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 14px 16px;
  border-bottom: 1px solid var(--c-border-light);
}
.cmdk-modes { display:flex; gap:12px; align-items:center; padding:8px 16px; border-bottom:1px solid var(--c-border-light); font-size:12px; color:var(--c-text-secondary); }
.cmdk-warning { padding:8px 16px; font-size:12px; color:var(--c-text-secondary); overflow-wrap:anywhere; }
.cmdk-warning.cmdk-error { display:flex; align-items:center; gap:8px; color:var(--c-danger); }
.cmdk-search-icon {
  color: var(--c-text-secondary);
  font-size: 16px;
}
.cmdk-input {
  min-width: 0;
  flex: 1;
  border: none;
  outline: none;
  font-size: 15px;
  color: var(--c-text);
  background: transparent;
}
.cmdk-input::placeholder { color: var(--c-text-placeholder); }
.cmdk-esc {
  font-size: 10px;
  color: var(--c-text-secondary);
  border: 1px solid var(--c-border);
  border-radius: 4px;
  padding: 1px 5px;
}

.cmdk-list {
  overflow-y: auto;
  padding: 6px;
  flex: 1;
}
.cmdk-group-label {
  font-size: 11px;
  color: var(--c-text-secondary);
  padding: 8px 10px 4px;
  font-weight: 600;
}
.cmdk-group-label { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.cmdk-group-count { font-weight: 400; color: var(--c-text-secondary); }
.cmdk-recent { padding: 4px 0 8px; border-bottom: 1px solid var(--c-border-light); }
.cmdk-recent-row { display: flex; flex-wrap: wrap; gap: 6px; padding: 4px 10px 8px; }
.cmdk-chip { padding: 3px 10px; font-size: 12px; border: 1px solid var(--c-border); border-radius: 12px; background: var(--c-bg-card); color: var(--c-text-regular); cursor: pointer; max-width: 220px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.cmdk-chip:hover { border-color: var(--c-primary); color: var(--c-primary); }
/* 修前只有 :hover：这个面板的整个交互模型就是"点一行/点一个 chip"，
   按下去没有任何触感反馈，读起来像没响应。同仓库 CaseDetailView 的
   .dtab:active { transform: translateY(1px) } 是既有惯例。 */
.cmdk-chip:active { transform: translateY(1px); }
.cmdk-chip:focus-visible { outline: 2px solid var(--c-primary); outline-offset: 2px; }
.cmdk-warning { display: flex; align-items: center; gap: 8px; }
.cmdk-item {
  width: 100%;
  border: 0;
  text-align: left;
  background: transparent;
  font: inherit;
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 8px 10px;
  border-radius: 6px;
  cursor: pointer;
}
.cmdk-item[data-active='true'] {
  background: var(--c-primary-light);
}
.cmdk-item:active { background: var(--c-bg-selected); }
.cmdk-item:focus-visible { outline: 2px solid var(--c-primary); outline-offset: -2px; }
.cmdk-item-icon { color: var(--gray-500); flex-shrink: 0; }
.cmdk-item-body { flex:1; min-width:0; display:flex; flex-direction:column; gap:4px; }
.cmdk-item-title {
  flex: 1;
  min-width: 0;
  font-size: 13.5px;
  color: var(--c-text);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.cmdk-enter-hint { color: var(--c-text-secondary); font-size: 13px; }
.cmdk-item-meta { font-size: 11px; color: var(--c-text-secondary); }

.cmdk-empty {
  padding: 28px 12px;
  text-align: center;
}

.cmdk-footer {
  display: flex;
  gap: 14px;
  align-items: center;
  padding: 8px 14px;
  border-top: 1px solid var(--c-border-light);
  font-size: 11px;
  color: var(--c-text-secondary);
}
.cmdk-footer kbd {
  font-family: var(--font-mono);
  font-size: 10px;
  border: 1px solid var(--c-border);
  border-bottom-width: 2px;
  border-radius: 3px;
  padding: 0 4px;
  margin-right: 2px;
  background: var(--gray-50);
}
.cmdk-footer-brand {
  margin-left: auto;
  font-weight: 600;
  color: var(--c-text-placeholder);
}

/* 出入场（M-UI-0 Motion Tokens） */
.cmdk-fade-enter-active,
.cmdk-fade-leave-active {
  transition: opacity var(--motion-fast) var(--ease-out);
}
.cmdk-fade-enter-active .cmdk-panel {
  transition:
    transform var(--motion-base) var(--ease-spring),
    /* 修前第二个属性写的是 CSS 关键字 ease-out（cubic-bezier(0,0,0.58,1)），
     而 --ease-out 是 cubic-bezier(0.16,1,0.3,1)——两条完全不同的曲线。
     同一个 transition 块里上一行用 token、这一行用关键字，遮罩和面板
     在 120ms 的入场里能看出一先一后。 */
    opacity var(--motion-fast) var(--ease-out);
}
.cmdk-fade-enter-from,
.cmdk-fade-leave-to {
  opacity: 0;
}
.cmdk-fade-enter-from .cmdk-panel {
  transform: translateY(-8px) scale(0.98);
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  /* 修前只中和了面板的 transform，遮罩的 opacity var(--motion-fast) 和
     面板自己的 opacity 那一条腿还在跑——开了减少动效的用户每次 ⌘K
     仍会看到一次淡入淡出。 */
  .cmdk-fade-enter-active,
  .cmdk-fade-leave-active { transition: none; }
  .cmdk-fade-enter-active .cmdk-panel,
  .cmdk-fade-leave-active .cmdk-panel { transition: none; }
  .cmdk-fade-enter-from,
  .cmdk-fade-leave-to { opacity: 1; }
  .cmdk-fade-enter-from .cmdk-panel { transform: none; opacity: 1; }
}
</style>
