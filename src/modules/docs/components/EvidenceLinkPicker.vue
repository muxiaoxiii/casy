<template>
  <el-dialog
    v-model="visible"
    title="插入证据链接"
    width="560px"
    append-to-body
    destroy-on-close
    class="evidence-link-picker"
  >
    <!-- 第一步：目标类型 -->
    <div class="picker-section">
      <div class="picker-label ui-text--caption ui-text--strong">目标类型</div>
      <div class="type-cards ui-grid">
        <!-- 修前是裸 <div> 挂 @click：插入证据链接三步流程的第二步
             （选目标类型）整块 keyboard 不可达。同模块 DocWorkshopView 的
             draft-item 就规范地写了 role/tabindex/@keydown。 -->
        <div
          v-for="t in targetTypes"
          :key="t.value"
          :class="['type-card', { active: targetType === t.value }]"
          role="button"
          :tabindex="0"
          :aria-pressed="targetType === t.value ? 'true' : 'false'"
          :aria-label="`目标类型：${t.label}`"
          @click="switchType(t.value)"
          @keydown.enter.prevent="switchType(t.value)"
          @keydown.space.prevent="switchType(t.value)"
        >
          <el-icon :size="16"><component :is="t.icon" /></el-icon>
          <span>{{ t.label }}</span>
        </div>
      </div>
    </div>

    <!-- 第二步：选择具体实体 -->
    <div class="picker-section">
      <div class="picker-label ui-text--caption ui-text--strong">选择{{ currentTypeLabel }}</div>

      <!-- 卷宗文件：先选案件，再列文件 -->
      <template v-if="targetType === 'file'">
        <el-select
          v-model="fileCaseId"
          filterable
          placeholder="选择所属案件..."
          style="width: 100%; margin-bottom: 8px"
          @change="loadCaseFiles"
        >
          <el-option
            v-for="c in caseOptions"
            :key="c.id"
            :label="c.caseName || c.caseNo || '未命名案件'"
            :value="c.id"
          />
        </el-select>
        <el-input
          v-model="query"
          placeholder="输入文件名过滤..."
          clearable
          :prefix-icon="Search"
        />
      </template>

      <!-- 知识/任务：后端检索；案件：本地过滤案件列表 -->
      <template v-else>
        <div class="search-row">
          <el-input
            v-model="query"
            :placeholder="`输入关键词检索${currentTypeLabel}...`"
            clearable
            :prefix-icon="Search"
            @keyup.enter="searchEntities"
          />
          <el-button
            v-if="targetType !== 'case'"
            type="primary"
            plain
            :loading="searching"
            @click="searchEntities"
          >检索</el-button>
        </div>
      </template>

      <!-- 候选列表 -->
      <div class="entity-list" v-loading="searching || filesLoading">
        <!-- 读取失败必须与"没有候选"分开说。原来失败时列表停在旧内容
             （或空），区块里显示"未检索到匹配结果"——用户以为库里真没有。 -->
        <div v-if="listError" class="entity-empty entity-empty--error">
          <div>{{ listError }}</div>
          <el-button size="small" text type="primary" @click="retryLoad">重试</el-button>
        </div>
        <template v-else-if="displayEntities.length">
          <!-- 修前同样是裸 <div> 挂 @click：候选列表键盘不可达。 -->
          <div
            v-for="e in displayEntities"
            :key="e.id"
            :class="['entity-item', { active: selected?.id === e.id }]"
            role="button"
            :tabindex="0"
            :aria-pressed="selected?.id === e.id ? 'true' : 'false'"
            :aria-label="`选择 ${e.name}`"
            @click="selectEntity(e)"
            @keydown.enter.prevent="selectEntity(e)"
            @keydown.space.prevent="selectEntity(e)"
          >
            <span class="entity-name ui-text ui-truncate">{{ e.name }}</span>
            <span v-if="e.meta" class="entity-meta">{{ e.meta }}</span>
          </div>
        </template>
        <div v-else class="entity-empty">{{ emptyHint }}</div>
      </div>
    </div>

    <!-- 第三步：定位与展示文本 -->
    <div class="picker-section">
      <div class="picker-row ui-row">
        <div v-if="targetType === 'file'" class="picker-field">
          <div class="picker-label ui-text--caption ui-text--strong">页码（可选）</div>
          <el-input-number v-model="pageNo" :min="1" :max="9999" placeholder="页码" style="width: 140px" />
        </div>
        <div class="picker-field" style="flex: 1">
          <div class="picker-label ui-text--caption ui-text--strong">锚文本（可选，默认取目标名）</div>
          <el-input v-model="label" placeholder="正文中显示的链接文字" maxlength="60" />
        </div>
      </div>
    </div>

    <template #footer>
      <el-button @click="visible = false">取消</el-button>
      <el-button type="primary" :disabled="!selected" :loading="creating" @click="confirmInsert">
        插入链接
      </el-button>
    </template>
  </el-dialog>
</template>

<script setup lang="ts">
import { ref, computed, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { Search, Folder, Collection, Checked, Briefcase } from '../../../shared/icons'
import { tauriCall } from '../../../core/tauriBridge'
import type { EvidenceLinkAttrs, EvidenceTargetType } from '../extensions/EvidenceLink'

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

interface CaseFileDto {
  id: string
  caseId: string
  fileName: string
  category: string
  fileType: string | null
  fileSize: number | null
  createdAt: string | null
}

interface SearchKnowledgeDto {
  id: string
  title: string
  category: string
  tags: string | null
  lawName: string | null
}

interface SearchTaskDto {
  id: string
  taskName: string
  dueDate: string | null
  completed: number
}

interface CaseLite {
  id: string
  caseName?: string | null
  caseNo?: string | null
}

interface EntityOption {
  id: string
  name: string
  meta?: string
  caseId?: string
}

const props = defineProps<{
  modelValue: boolean
  /** 当前文书草稿 id（双链 source） */
  sourceId: string | null
  /** 当前文书关联案件 id（卷宗文件默认案件） */
  caseId: string | null
  /** 已加载案件列表（避免重复请求；案件选择走本地过滤） */
  allCases: CaseLite[]
}>()

const emit = defineEmits<{
  'update:modelValue': [val: boolean]
  insert: [attrs: EvidenceLinkAttrs]
}>()

const visible = computed({
  get: () => props.modelValue,
  set: v => emit('update:modelValue', v),
})

const targetTypes = [
  { value: 'file' as const, label: '卷宗文件', icon: Folder },
  { value: 'knowledge' as const, label: '知识条目', icon: Collection },
  { value: 'task' as const, label: '任务', icon: Checked },
  { value: 'case' as const, label: '案件', icon: Briefcase },
]

const targetType = ref<EvidenceTargetType>('file')
const query = ref('')
const searching = ref(false)
const creating = ref(false)
const selected = ref<EntityOption | null>(null)
const label = ref('')
const prevAutoLabel = ref('')
const pageNo = ref<number | undefined>(undefined)

// ── 卷宗文件流 ──
const fileCaseId = ref<string | null>(null)
const caseFiles = ref<CaseFileDto[]>([])
const filesLoading = ref(false)

// ── 检索结果（知识 / 任务） ──
const searchResults = ref<EntityOption[]>([])

// 候选列表的读取失败原因。空串表示没有失败。
// 原来没有这个字段：IPC 失败时 caseFiles / searchResults 停在旧值（或空），
// 区块里显示"未检索到匹配结果"，用户以为库里真的没有这些内容。
const listError = ref('')

// 请求序号：连续回车/连续切换案件时，慢响应不许覆盖新响应。
let filesSeq = 0
let searchEntitiesSeq = 0

const caseOptions = computed(() => props.allCases || [])

const currentTypeLabel = computed(
  () => targetTypes.find(t => t.value === targetType.value)?.label || '目标'
)

// 候选实体统一视图
const displayEntities = computed<EntityOption[]>(() => {
  const q = query.value.trim().toLowerCase()
  if (targetType.value === 'file') {
    const list = caseFiles.value.map(f => ({
      id: f.id,
      name: f.fileName,
      meta: f.category || undefined,
      caseId: f.caseId,
    }))
    return q ? list.filter(e => e.name.toLowerCase().includes(q)) : list
  }
  if (targetType.value === 'case') {
    const list = caseOptions.value.map(c => ({
      id: c.id,
      name: c.caseName || c.caseNo || '未命名案件',
      meta: c.caseNo || undefined,
    }))
    return q ? list.filter(e => e.name.toLowerCase().includes(q)) : list
  }
  return searchResults.value
})

const emptyHint = computed(() => {
  if (listError.value) return ''
  if (targetType.value === 'file') {
    return fileCaseId.value ? '该案件下暂无登记文件' : '请先选择所属案件'
  }
  if (targetType.value === 'case') {
    return caseOptions.value.length ? '无匹配案件' : '暂无案件数据'
  }
  return query.value.trim() ? '未检索到匹配结果' : '输入关键词后点击检索'
})

function switchType(t: EvidenceTargetType) {
  targetType.value = t
  selected.value = null
  query.value = ''
  searchResults.value = []
  listError.value = ''
  if (t === 'file' && fileCaseId.value) loadCaseFiles()
}

async function loadCaseFiles() {
  if (!fileCaseId.value) {
    caseFiles.value = []
    listError.value = ''
    return
  }
  const seq = ++filesSeq
  filesLoading.value = true
  try {
    const data = await tauriCall('list_case_files', {
      caseId: fileCaseId.value,
      category: null,
    })
    if (seq !== filesSeq) return
    caseFiles.value = data || []
    // data 为 null 说明 IPC 失败（tauriCall 已弹过一次错误）。
    // 原来这时 caseFiles 停在旧值：切到另一个案件失败后，
    // 区块里仍列着上一个案件的文件，点"插入链接"会把链接指到别的案子上。
    listError.value = data ? '' : '案件文件读取失败'
  } catch (e) {
    if (seq !== filesSeq) return
    listError.value = e instanceof Error && e.message ? e.message : '案件文件读取失败'
  } finally {
    if (seq === filesSeq) filesLoading.value = false
  }
}

async function searchEntities() {
  const q = query.value.trim()
  if (!q) {
    ElMessage.warning('请输入检索关键词')
    return
  }
  // 案件走本地过滤（displayEntities 的 case 分支读 caseOptions），
  // 从来没有后端检索分支——原来这里写的 search_cases 结果写进
  // searchResults，而 case 类型下 displayEntities 根本不读它，
  // 于是在案件搜索框按回车是一次看不见的 IPC 往返。
  if (targetType.value === 'case') return

  const seq = ++searchEntitiesSeq
  searching.value = true
  listError.value = ''
  try {
    if (targetType.value === 'knowledge') {
      const data = await tauriCall('search_knowledge', { query: q })
      if (seq !== searchEntitiesSeq) return
      searchResults.value = (data || []).map(k => ({
        id: k.id,
        name: k.title,
        meta: k.lawName || k.tags || undefined,
      }))
      listError.value = data ? '' : '知识检索失败'
    } else if (targetType.value === 'task') {
      const data = await tauriCall('search_tasks', { query: q })
      if (seq !== searchEntitiesSeq) return
      searchResults.value = (data || []).map(t => ({
        id: t.id,
        name: t.taskName,
        meta: t.dueDate ? `截止 ${t.dueDate}` : undefined,
      }))
      listError.value = data ? '' : '任务检索失败'
    }
  } catch (e) {
    if (seq !== searchEntitiesSeq) return
    searchResults.value = []
    listError.value = e instanceof Error && e.message ? e.message : '检索失败'
  } finally {
    if (seq === searchEntitiesSeq) searching.value = false
  }
}

/** 候选列表读取失败时的重试入口 */
function retryLoad() {
  if (targetType.value === 'file') loadCaseFiles()
  else searchEntities()
}

function selectEntity(e: EntityOption) {
  selected.value = e
  // 换选实体时重置锚文本为新实体名（避免残留上一个实体名）；用户已手改的保留
  if (!label.value || label.value === prevAutoLabel.value) label.value = e.name
  prevAutoLabel.value = e.name
}

async function confirmInsert() {
  if (!selected.value) return
  if (!props.sourceId) {
    ElMessage.warning('当前文书尚未保存为草稿，无法建立链接')
    return
  }
  creating.value = true
  const anchor =
    targetType.value === 'file' && pageNo.value ? `page:${pageNo.value}` : null
  const finalLabel = label.value.trim() || selected.value.name

  const link = await tauriCall('create_link', {
    sourceType: 'doc',
    sourceId: props.sourceId,
    targetType: targetType.value,
    targetId: selected.value.id,
    anchor,
    label: finalLabel,
  })
  creating.value = false

  if (!link) return // tauriCall 已弹出错误提示

  emit('insert', {
    linkId: link.id,
    targetType: targetType.value,
    targetId: selected.value.id,
    anchor,
    label: finalLabel,
    caseId: targetType.value === 'file' ? fileCaseId.value : null,
  })
  ElMessage.success('证据链接已插入')
  visible.value = false
}

// 打开时：初始化默认案件 / 重置状态
//
// `immediate: true` 是必须的：原来这个 watch 不是 immediate，于是组件在
// **已经可见** 的状态下被挂载（父级用 v-if 包着它、或者初始就把
// modelValue 设成 true）时，初始化整段都不会跑——案件没选上、
// 文件列表空着，用户看到的是一个"请先选择所属案件"的空对话框。
watch(
  visible,
  v => {
    if (!v) return
    selected.value = null
    label.value = ''
    pageNo.value = undefined
    query.value = ''
    searchResults.value = []
    listError.value = ''
    fileCaseId.value = props.caseId || fileCaseId.value
    if (targetType.value === 'file' && fileCaseId.value) loadCaseFiles()
  },
  { immediate: true },
)
</script>

<style scoped>
.picker-section {
  margin-bottom: 16px;
}

.picker-label {
  margin-bottom: 6px;
}

.type-cards {
  grid-template-columns: repeat(4, 1fr);
  gap: 8px;
}

.type-card {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 6px;
  padding: 10px 4px;
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  background: var(--c-bg-card);
  color: var(--c-text-regular);
  font-size: 12.5px;
  cursor: pointer;
  /* 修前 transition: all：all 会把 padding/border-radius/width 一起插值，
     行卡在 hover 时边缘会"呼吸"（同排多张卡时整行抖）。改成显式属性列表。 */
  transition: background var(--motion-fast) var(--ease-out),
    border-color var(--motion-fast) var(--ease-out),
    color var(--motion-fast) var(--ease-out),
    transform var(--motion-fast) var(--ease-out);
}

.type-card:hover {
  border-color: var(--c-primary);
  background: var(--c-bg-hover);
}

.type-card.active {
  border-color: var(--c-primary);
  background: var(--c-primary-light);
  color: var(--c-primary);
  font-weight: 600;
}

.search-row {
  display: flex;
  gap: 8px;
}

.entity-list {
  margin-top: 8px;
  max-height: 220px;
  overflow-y: auto;
  border: 1px solid var(--c-border-light);
  border-radius: var(--c-radius-lg);
  background: var(--c-bg-subtle);
}

.entity-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 8px 12px;
  cursor: pointer;
  border-bottom: 1px solid var(--c-border-light);
  transition: background var(--motion-fast);
}

.entity-item:last-child {
  border-bottom: none;
}

.entity-item:hover {
  background: var(--c-bg-hover);
}

.entity-item.active {
  background: var(--c-bg-selected);
}

.entity-item.active .entity-name {
  color: var(--c-primary);
  font-weight: 600;
}

.entity-meta {
  flex-shrink: 0;
  font-size: 11px;
  color: var(--c-text-secondary);
}

.entity-empty {
  padding: 24px 0;
  text-align: center;
  font-size: 12px;
  color: var(--c-text-placeholder);
}

.entity-empty--error {
  color: var(--el-color-danger);
  padding: 16px 0;
}

.picker-row {
  gap: 16px;
  align-items: flex-end;
}

.picker-field {
  display: flex;
  flex-direction: column;
}
</style>
