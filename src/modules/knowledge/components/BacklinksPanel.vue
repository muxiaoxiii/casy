<template>
  <div class="backlinks-panel">
    <h4 class="panel-title">
      <el-icon :size="14"><Link /></el-icon>
      被引用于
      <span v-if="backlinks.length" class="panel-count">{{ backlinks.length }}</span>
    </h4>

    <div v-loading="loading" class="panel-body">
      <el-alert v-if="loadError" :title="loadError" type="error" :closable="false">
        <el-button text @click="loadBacklinks">重试</el-button>
      </el-alert>
      <template v-else-if="backlinks.length">
        <div
          v-for="link in backlinks"
          :key="link.id"
          class="backlink-item"
          :class="{ clickable: isNavigable(link) }"
          @click="goToSource(link)"
        >
          <el-icon class="bl-icon" :size="14">
            <component :is="sourceIcon(link.sourceType)" />
          </el-icon>
          <div class="bl-main">
            <div class="bl-name-row ui-row">
              <span class="bl-name">{{ sourceName(link) }}</span>
              <el-tag size="small" effect="plain" class="bl-type-tag">
                {{ sourceTypeLabel(link.sourceType) }}
              </el-tag>
            </div>
            <div class="bl-sub">
              <span v-if="link.label" class="bl-label">{{ link.label }}</span>
              <span v-if="anchorText(link)" class="bl-anchor">{{ anchorText(link) }}</span>
              <span class="bl-time">{{ formatTime(link.createdAt) }}</span>
            </div>
          </div>
          <el-button
            class="bl-delete"
            type="danger"
            text
            size="small"
            :icon="Delete"
            @click.stop="confirmRemove(link)"
          />
        </div>
      </template>
      <EmptyState v-else-if="!loading" type="custom" compact hide-action title="暂无其他模块引用此条目" />    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import { ElMessage } from 'element-plus'
import { Link, Delete, Document, Collection, Checked, Briefcase, Folder } from '../../../shared/icons'
import { confirmAction } from '../../../shared/composables/useConfirmAction'
import EmptyState from '../../../shared/components/EmptyState.vue'
import { tauriCall, tauriCallSafe } from '../../../core/tauriBridge'

// ── 本地 DTO（双链后端，commandMap 未收录，动态泛型调用） ──
interface LinkDto {
  id: string
  sourceType: string
  sourceId: string
  targetType: string
  targetId: string
  anchor: string | null
  label: string | null
  createdAt: string | null
  targetTitle: string | null
}

interface DraftLite {
  id: string
  title?: string | null
}

interface KnowledgeLite {
  id: string
  title?: string | null
}

interface KnowledgeListResultLite {
  items?: KnowledgeLite[]
}

interface TaskLite {
  id: string
  taskName?: string | null
}

interface CaseLite {
  id: string
  caseName?: string | null
  caseNo?: string | null
}

interface CaseListResultLite {
  items?: CaseLite[]
}

const props = defineProps<{
  targetType: string
  targetId: string | null | undefined
}>()

const router = useRouter()
const backlinks = ref<LinkDto[]>([])
const loading = ref(false)
const loadError = ref('')
// 来源名缓存：'<type>:<id>' → 展示名
const nameMap = ref<Record<string, string>>({})

const SOURCE_TYPE_LABELS: Record<string, string> = {
  doc: '文书',
  knowledge: '知识',
  task: '任务',
  case: '案件',
  file: '文件',
}

const SOURCE_ICONS: Record<string, unknown> = {
  doc: Document,
  knowledge: Collection,
  task: Checked,
  case: Briefcase,
  file: Folder,
}

function sourceTypeLabel(t: string) {
  return SOURCE_TYPE_LABELS[t] || t
}

function sourceIcon(t: string) {
  return SOURCE_ICONS[t] || Link
}

function sourceName(link: LinkDto): string {
  return nameMap.value[`${link.sourceType}:${link.sourceId}`]
    || link.label
    || `${sourceTypeLabel(link.sourceType)} ${link.sourceId.slice(0, 8)}`
}

function anchorText(link: LinkDto): string {
  if (!link.anchor) return ''
  const m = /^page:(\d+)$/.exec(link.anchor)
  return m ? `第 ${m[1]} 页` : link.anchor
}

function formatTime(t: string | null): string {
  if (!t) return ''
  return t.replace('T', ' ').substring(0, 16)
}

/** 按来源类型批量解析来源展示名（links 表只存 ID，名称尽力解析） */
async function resolveSourceNames(links: LinkDto[]) {
  const reqId = loadSeq
  const types = [...new Set(links.map(l => l.sourceType))]
  const map: Record<string, string> = { ...nameMap.value }

  await Promise.all(types.map(async t => {
    if (t === 'doc') {
      const drafts = await tauriCall('list_drafts', {}, { silent: true })
      for (const d of drafts || []) map[`doc:${d.id}`] = d.title || '未命名文书'
    } else if (t === 'knowledge') {
      const res = await tauriCall('list_knowledge', { filter: null }, { silent: true })
      for (const k of res || []) map[`knowledge:${k.id}`] = k.title || '未命名知识'
    } else if (t === 'task') {
      const tasks = await tauriCall('list_tasks', { filter: {} }, { silent: true })
      for (const task of tasks || []) map[`task:${task.id}`] = task.taskName || '未命名任务'
    } else if (t === 'case') {
      const res = await tauriCall('list_cases', { filter: {} }, { silent: true })
      const items = Array.isArray(res) ? res : (res?.items || [])
      for (const c of items) map[`case:${c.id}`] = c.caseName || c.caseNo || c.id
    }
    // file 来源：list_case_files 需要 caseId，反链侧无法反查，走 label 兜底
  }))
  // 期间用户可能又切了目标：旧目标的名称缓存不许覆盖新的
  if (reqId === loadSeq) nameMap.value = map
}

let loadSeq = 0

async function loadBacklinks() {
  // 递增序号：切换 target 时在飞的旧响应既不许落地，也不许把 loading 留在 true。
  const reqId = ++loadSeq
  if (!props.targetId) {
    backlinks.value = []
    loading.value = false
    return
  }
  // 竞态防护：快速切换 targetId 时旧响应不得覆盖新数据。
  // 同时先清空：否则新目标还在加载时，面板显示的是上一个目标的反链和计数。
  backlinks.value = []
  loading.value = true
  const data = await tauriCall('get_backlinks', {
    targetType: props.targetType,
    targetId: props.targetId,
  }, { silent: true })
  if (reqId !== loadSeq) return
  loading.value = false
  // get_backlinks 失败时 tauriCall 返回 null。这里必须和"没有反链"区分开，
  // 否则一次读取失败会被渲染成"暂无其他模块引用此条目"——用户以为自己的双链是坏的。
  if (data === null) {
    backlinks.value = []
    loadError.value = '反链读取失败，请重试'
    return
  }
  loadError.value = ''
  backlinks.value = data || []
  if (backlinks.value.length) resolveSourceNames(backlinks.value)
}

function isNavigable(link: LinkDto): boolean {
  // file 来源缺少 caseId 无法定位案卷库，其余类型均可跳转
  return link.sourceType !== 'file'
}

function goToSource(link: LinkDto) {
  switch (link.sourceType) {
    case 'doc':
      // 文书工坊无按草稿定位的路由参数，落地到工坊首页
      router.push({ name: 'docs' })
      break
    case 'knowledge':
      router.push({ name: 'knowledge', query: { select: link.sourceId } })
      break
    case 'task':
      router.push({ name: 'tasks', query: { edit: link.sourceId } })
      break
    case 'case':
      router.push({ name: 'case-detail', params: { id: link.sourceId } })
      break
    default:
      break
  }
}

async function confirmRemove(link: LinkDto) {
  // 注释写着"用户取消"，但裸 catch 也吃掉确认框没能打开的情况。
  if (!await confirmAction(
    `确定删除来自「${sourceName(link)}」的这条引用吗？仅解除链接关系，不影响双方实体。`,
    '删除反链',
    { confirmButtonText: '删除', cancelButtonText: '取消', type: 'warning',
      failureHint: '删除确认未能打开，请重试' }
  )) return
  const result = await tauriCallSafe('remove_link', { id: link.id })
  if (result.ok) {
    backlinks.value = backlinks.value.filter(l => l.id !== link.id)
    ElMessage.success('反链已删除')
  } else {
    ElMessage.error(result.error || '删除反链失败')
  }
}

watch(() => [props.targetType, props.targetId], loadBacklinks, { immediate: true })

defineExpose({ reload: loadBacklinks })
</script>

<style scoped>
.backlinks-panel {
  margin-top: 16px;
}

.panel-title {
  display: flex;
  align-items: center;
  gap: 6px;
  margin: 0 0 8px;
  font-size: 13px;
  font-weight: 700;
  color: var(--c-text-heading);
}

.panel-count {
  min-width: 18px;
  height: 16px;
  padding: 0 5px;
  border-radius: 8px;
  background: var(--c-primary-light);
  color: var(--c-primary);
  font-size: 10.5px;
  font-weight: 700;
  display: inline-flex;
  align-items: center;
  justify-content: center;
}

.panel-body {
  min-height: 40px;
  border: 1px solid var(--c-border-light);
  border-radius: var(--c-radius-lg);
  background: var(--c-bg-subtle);
  overflow: hidden;
}

.backlink-item {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 8px 12px;
  border-bottom: 1px solid var(--c-border-light);
  transition: background var(--motion-fast) var(--ease-out);
}

.backlink-item:last-child {
  border-bottom: none;
}

.backlink-item.clickable {
  cursor: pointer;
}

.backlink-item.clickable:hover {
  background: var(--c-bg-hover);
}

.bl-icon {
  flex-shrink: 0;
  color: var(--c-text-secondary);
}

.bl-main {
  flex: 1;
  min-width: 0;
}

.bl-name {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--c-text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.backlink-item.clickable:hover .bl-name {
  color: var(--c-primary);
}

.bl-type-tag {
  flex-shrink: 0;
}

.bl-sub {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 2px;
  font-size: 11px;
  color: var(--c-text-secondary);
}

.bl-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 160px;
}

.bl-anchor {
  flex-shrink: 0;
  padding: 0 6px;
  border-radius: 4px;
  background: var(--c-primary-light);
  color: var(--c-primary);
  font-weight: 600;
}

.bl-time {
  flex-shrink: 0;
  color: var(--c-text-placeholder);
}

/* 修前只有 :hover 显现，没有 :focus-within，而 .bl-delete 与 .backlink-item
   都不在 workspace.css 的两条全局兜底名单里——这枚"取消关联"按钮
   对键盘用户和所有触屏设备永久不可见。
   这正是 workspace.css:108-111 的注释说它为 NotificationBell 修掉的那件事；
   机器枚举全仓 9 条 `X:hover Y { opacity: 1 }` 之后，这是唯一漏掉的一条。 */
.bl-delete {
  flex-shrink: 0;
  opacity: 0;
  transition: opacity var(--motion-fast);
}

.backlink-item:hover .bl-delete {
  opacity: 1;
}

.panel-empty {
  padding: 18px 0;
  text-align: center;
  font-size: 12px;
  color: var(--c-text-placeholder);
}
</style>
