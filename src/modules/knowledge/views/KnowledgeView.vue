<script setup>
import { ref, computed, onMounted, onBeforeUnmount } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { ElMessage } from 'element-plus'
import { casyContext } from '../../../core/plugin/context'
import { KNOWLEDGE_CATEGORIES, knowledgeCategoryColor, knowledgeCategoryLabel } from '../lib/knowledgeCategories'
import BacklinksPanel from '../components/BacklinksPanel.vue'
import MarkdownWysiwygEditor from '../components/MarkdownWysiwygEditor.vue'

const route = useRoute()
const router = useRouter()

const loading = ref(false)
/** 请求序号：筛选变化 / 连点刷新会并发，过期响应不许覆盖新响应 */
let listSeq = 0
let blocksSeq = 0
const knowledgeList = ref([])
const listError = ref('')
const relationError = ref('')
const blockError = ref('')
const versionError = ref('')
const selectedItem = ref(null)
const versions = ref([])
const showVersionDialog = ref(false)
const showDiffDialog = ref(false)
const diffResult = ref(null)
const selectedVersions = ref([])

// 双链索引：案件名映射 + 任务列表（知识 ↔ 案件 ↔ 任务，§8.2 知识图谱）
const caseList = ref([])
const caseNameMap = ref({})
const taskList = ref([])

// 筛选条件
const filter = ref({
  category: '',
  search: '',
  lawName: '',
})

// 6 职能分类（设计哲学 §8.2）。
// 修前这里有一张 categories 表 + 一张 categoryColorMap + 一张 categoryLabelMap，
// 而 useKnowledgeCapture.js 和 KnowledgeNotebookView.vue 又各写了一份——
// 三处的颜色互不相同（"灵感"分别是 #6C6A9C / #8B5CF6 / #7c6cae），
// 同一个分类在三个界面里是三种颜色，用户没法建立"颜色=分类"的心智。
// 统一收到 lib/knowledgeCategories.ts。
const categories = KNOWLEDGE_CATEGORIES.filter(c => c.value !== 'document_summary')
function getCategoryColor(category) { return knowledgeCategoryColor(category) }
function getCategoryLabel(category) { return knowledgeCategoryLabel(category) }

// 块级引用类型（设计哲学 §8.2）
const blockTypeLabels = {
  paragraph: '段落',
  list: '列表',
  quote: '引用',
  code: '代码',
  table: '表格',
  law_article: '法条',
  case_note: '案例笔记',
  experience: '经验总结',
}

function getBlockTypeLabel(blockType) {
  return blockTypeLabels[blockType] || blockType || '块'
}

// ============================================================
// 双链：案件名 / 任务 / 父块 / 子块
// ============================================================

function getCaseName(caseId) {
  if (!caseId) return ''
  return caseNameMap.value[caseId] || caseId
}

function goToCase(caseId) {
  if (!caseId) return
  router.push({ name: 'case-detail', params: { id: caseId } })
}

function goToTask(taskId) {
  if (!taskId) return
  router.push({ name: 'tasks', query: { edit: taskId } })
}

// 任务索引：knowledgeId → 任务（引用本知识的任务）
const tasksByKnowledge = computed(() => {
  const map = {}
  for (const t of taskList.value) {
    if (t.knowledgeId) {
      if (!map[t.knowledgeId]) map[t.knowledgeId] = []
      map[t.knowledgeId].push(t)
    }
  }
  return map
})

// 任务索引：caseId → 任务（关联案件下的任务）
const tasksByCase = computed(() => {
  const map = {}
  for (const t of taskList.value) {
    if (t.caseId) {
      if (!map[t.caseId]) map[t.caseId] = []
      map[t.caseId].push(t)
    }
  }
  return map
})

// 当前条目的关联任务（引用本知识的 + 关联案件下的，去重）
const linkedTasks = computed(() => {
  const item = selectedItem.value
  if (!item) return []
  const seen = new Set()
  const result = []
  const push = (t) => {
    if (!seen.has(t.id)) {
      seen.add(t.id)
      result.push(t)
    }
  }
  for (const t of tasksByKnowledge.value[item.id] || []) push(t)
  if (item.linkedCaseId) {
    for (const t of tasksByCase.value[item.linkedCaseId] || []) push(t)
  }
  return result
})

// 子块数量（列表内由 parentId 直接统计）
function childBlockCount(itemId) {
  return knowledgeList.value.filter(k => k.parentId === itemId).length
}

// 父级条目（从已加载列表解析，避免额外请求）
function getParentItem(item) {
  if (!item || !item.parentId) return null
  return knowledgeList.value.find(k => k.id === item.parentId) || null
}

// 跳转到父级条目（get_knowledge_with_blocks 返回 { item, blocks }）
async function jumpToParent(parentId) {
  try {
    const result = await casyContext.knowledge.getWithBlocks(parentId)
    if (result.ok && result.data?.item) {
      selectItem(result.data.item)
    }
  } catch (e) {
    // 服务未就绪时这里是 TypeError，点了"回到上级"什么都没发生
    ElMessage.error(e instanceof Error ? e.message : '无法跳转到上级条目')
  }
}

// 跳转到子块：把块作为当前条目展开（含其自身的下级块）
function selectBlock(block) {
  selectItem(block)
}

// 加载案件名映射 + 任务列表（双链数据源）
async function loadRelations() {
  relationError.value = ''
  try {
    const [caseRes, taskRes] = await Promise.all([
      casyContext.cases.list({}),
      casyContext.tasks.list({}),
    ])
    if (caseRes.ok && caseRes.data?.items) {
      caseList.value = caseRes.data.items
      const map = {}
      for (const c of caseRes.data.items) map[c.id] = c.caseName
      caseNameMap.value = map
    } else if (!caseRes.ok) relationError.value = caseRes.error || '关联案件读取失败'
    if (taskRes.ok && taskRes.data) {
      taskList.value = taskRes.data
    } else if (!taskRes.ok) relationError.value = relationError.value || taskRes.error || '关联任务读取失败'
  } catch (e) {
    // 修前这里没有 try/catch：服务未就绪时 casyContext.cases 是 undefined
    // （Proxy 对缺失服务返回 undefined，不抛），TypeError 会顺着 onMounted 的
    // await 冒出去，把后面的 ?select= 定位整段跳掉。
    relationError.value = e instanceof Error ? e.message : '关联案件与任务读取失败'
  }
}

async function loadKnowledge() {
  const request = ++listSeq
  loading.value = true
  listError.value = ''
  try {
    const result = await casyContext.knowledge.list({
      filter: {
        category: filter.value.category || null,
        search: filter.value.search || null,
        lawName: filter.value.lawName || null,
      },
    })
    if (request !== listSeq) return
    if (result.ok) {
      knowledgeList.value = result.data
    } else listError.value = result.error || '知识条目加载失败'
  } catch (e) {
    // 修前这里没有 try/catch：插件系统还没初始化完时 casyContext.knowledge 是
    // undefined（Proxy 对缺失服务返回 undefined，不抛），这句抛 TypeError
    // → onMounted 的 await 冒出去 → loadRelations 和 ?select= 定位整段不执行，
    // 而 loading 永真、错误条要等 listError 才渲染，用户没有任何出口。
    if (request !== listSeq) return
    knowledgeList.value = []
    listError.value = e instanceof Error ? e.message : '知识条目加载失败'
  } finally {
    if (request === listSeq) loading.value = false
  }
}

async function loadVersions(itemId) {
  try {
    const result = await casyContext.knowledge.versions(itemId)
    if (result.ok) {
      versions.value = result.data
      versionError.value = ''
    } else versionError.value = result.error || '版本历史读取失败'
  } catch (e) {
    // 服务未就绪时这里是 TypeError；版本抽屉会永远停在"加载中"
    versions.value = []
    versionError.value = e instanceof Error ? e.message : '版本历史读取失败'
  }
}

// ============================================================
// 块级结构（get_knowledge_with_blocks / create_knowledge 带 parentId+blockType）
// ============================================================
const childBlocks = ref([])       // 当前条目的子块（扁平，含 parentId）
const blocksLoading = ref(false)
const showAddBlockDialog = ref(false)
const addingBlock = ref(false)
const addBlockForm = ref({ title: '', content: '' })

// 顶层列表默认不显示块级条目
const topLevelList = computed(() => knowledgeList.value.filter(k => k.blockType !== 'block'))

// 带缩进层级的块列表（按 parentId 链计算深度，父块先于子块返回）
const blocksWithDepth = computed(() => {
  const depthMap = {}
  return childBlocks.value.map(b => {
    const depth = b.parentId && depthMap[b.parentId] !== undefined ? depthMap[b.parentId] + 1 : 0
    depthMap[b.id] = depth
    return { ...b, depth }
  })
})

async function loadBlocks(itemId) {
  const request = ++blocksSeq
  blocksLoading.value = true
  blockError.value = ''
  try {
    const result = await casyContext.knowledge.getWithBlocks(itemId)
    if (request !== blocksSeq) return
    if (result.ok && result.data) {
      childBlocks.value = result.data.blocks || []
    } else {
      childBlocks.value = []
      blockError.value = result.error || '子块读取失败'
    }
  } catch (e) {
    if (request !== blocksSeq) return
    childBlocks.value = []
    blockError.value = e instanceof Error ? e.message : '子块读取失败'
  } finally {
    if (request === blocksSeq) blocksLoading.value = false
  }
}

function openAddBlockDialog() {
  addBlockForm.value = { title: '', content: '' }
  showAddBlockDialog.value = true
}

async function confirmAddBlock() {
  if (!addBlockForm.value.title.trim()) {
    ElMessage.warning('请填写子块标题')
    return
  }
  addingBlock.value = true
  // 修前 `addingBlock` 只有成功路径上的 false。casyContext.knowledge 在插件
  // 未就绪的窗口里是 undefined（Proxy 对缺失服务返回 undefined，不抛），
  // 这句抛的是 TypeError 且没人接 → addingBlock 永真 → 对话框里的"添加"按钮
  // 一直转圈、再点没反应，且没有任何错误提示。
  let result
  try {
    result = await casyContext.knowledge.create({
      title: addBlockForm.value.title.trim(),
      category: selectedItem.value?.category || 'reference',
      content: addBlockForm.value.content || '',
      parentId: selectedItem.value?.id || null,
      blockType: 'block',
      status: 'current',
    })
  } catch (e) {
    addingBlock.value = false
    ElMessage.error(e instanceof Error ? e.message : '子块添加失败')
    return
  }
  addingBlock.value = false
  if (result.ok) {
    ElMessage.success('子块已添加')
    showAddBlockDialog.value = false
    loadBlocks(selectedItem.value.id)
  } else {
    ElMessage.error(result.error || '添加失败')
  }
}

function selectItem(item) {
  if (!item) return
  selectedItem.value = item
  childBlocks.value = []
  loadVersions(item.id)
  loadBlocks(item.id)
}

// ============================================================
// 快速捕获（§10.2 先捕获后整理：文本 + 职能分类 + 可选关联案件）
// ============================================================
const captureText = ref('')
const captureCategory = ref('reference')
const captureCaseId = ref('')
const quickCapturing = ref(false)

const caseOptions = computed(() => caseList.value.map(c => ({ id: c.id, name: c.caseName })))

async function submitQuickCapture() {
  const text = captureText.value.trim()
  if (!text) {
    ElMessage.warning('请输入要捕获的内容')
    return
  }
  quickCapturing.value = true
  // 同上：修前 throw 时 quickCapturing 永真，"捕获"按钮永久 loading。
  let result
  try {
    result = await casyContext.knowledge.create({
      title: text.substring(0, 50),
      category: captureCategory.value || 'reference',
      content: text,
      linkedCaseId: captureCaseId.value || null,
      status: 'current',
      sourceType: 'quick-capture',
    })
  } catch (e) {
    quickCapturing.value = false
    ElMessage.error(e instanceof Error ? e.message : '捕获失败')
    return
  }
  quickCapturing.value = false
  if (result.ok) {
    ElMessage.success('已捕获到知识库')
    captureText.value = ''
    captureCaseId.value = ''
    await loadKnowledge()
    const created = knowledgeList.value.find(k => k.id === result.data)
    if (created) selectItem(created)
  } else {
    ElMessage.error(result.error || '捕获失败')
  }
}

// ============================================================
// 版本历史 / 差异对比
// ============================================================

async function showVersionHistory() {
  if (!selectedItem.value) {
    ElMessage.warning('请先选择一个知识条目')
    return
  }
  await loadVersions(selectedItem.value.id)
  showVersionDialog.value = true
}

async function compareWithCurrent(versionId) {
  if (!selectedItem.value) return

  // 修前没有 try/catch：抛错时 ElMessage.error 不会执行（对话框根本不打开），
  // 只剩一条 unhandled rejection——"对比"按钮点了没反应。
  let result
  try { result = await casyContext.knowledge.diffWithCurrent(versionId, selectedItem.value.id) }
  catch (e) { ElMessage.error(e instanceof Error ? e.message : '对比失败'); return }
  if (result.ok) {
    diffResult.value = result.data
    showDiffDialog.value = true
  } else {
    ElMessage.error(result.error || '对比失败')
  }
}

async function compareVersions() {
  if (selectedVersions.value.length !== 2) {
    ElMessage.warning('请选择两个版本进行对比')
    return
  }

  let result
  try {
    result = await casyContext.knowledge.diffVersions(
      selectedVersions.value[0],
      selectedVersions.value[1]
    )
  } catch (e) { ElMessage.error(e instanceof Error ? e.message : '对比失败'); return }
  if (result.ok) {
    diffResult.value = result.data
    showDiffDialog.value = true
  } else {
    ElMessage.error(result.error || '对比失败')
  }
}

function toggleVersionSelect(versionId) {
  const idx = selectedVersions.value.indexOf(versionId)
  if (idx >= 0) {
    selectedVersions.value.splice(idx, 1)
  } else {
    if (selectedVersions.value.length >= 2) {
      selectedVersions.value.shift()
    }
    selectedVersions.value.push(versionId)
  }
}

function formatDate(dateStr) {
  if (!dateStr) return '-'
  return dateStr.replace('T', ' ').substring(0, 19)
}

onMounted(async () => {
  await loadKnowledge()
  await loadRelations()
  // 支持从知识图谱跳转定位：/knowledge?select=<id>
  const selectId = route.query.select
  if (selectId) {
    const target = knowledgeList.value.find(k => k.id === selectId)
    if (target) selectItem(target)
  }
})
onBeforeUnmount(() => { listSeq++; blocksSeq++ })
</script>

<template>
  <div class="knowledge-page">
    <div class="knowledge-header ui-row ui-row--between">
      <h2>知识库</h2>
      <div class="header-actions">
        <!-- 修前 Element Plus 默认 trigger="hover"：键盘聚焦到这个按钮时
             提示完全不展示，键盘用户看不到它是干什么的。 -->
        <el-tooltip content="前往案卷库，选中文件内容右键即可沉淀到知识库" placement="bottom" trigger="hover focus">
          <el-button type="success" plain @click="router.push({ name: 'cases' })">从案卷提取知识</el-button>
        </el-tooltip>
        <el-button @click="router.push({ name: 'knowledge-graph' })">知识图谱</el-button>
        <el-input
          v-model="filter.search"
          placeholder="搜索知识条目..."
          clearable
          style="width: 200px"
          @keyup.enter="loadKnowledge"
        />
        <el-button type="primary" @click="loadKnowledge">搜索</el-button>
      </div>
    </div>

    <!-- 快速捕获（§10.2）：文本 + 职能分类 + 可选关联案件，回车入库 -->
    <div class="quick-capture">
      <el-input
        v-model="captureText"
        placeholder="快速捕获：输入任意片段，回车存入知识库"
        clearable
        @keyup.enter="submitQuickCapture"
      />
      <el-select v-model="captureCategory" style="width: 110px" placeholder="职能">
        <el-option v-for="cat in categories" :key="cat.value" :label="cat.label" :value="cat.value" />
      </el-select>
      <el-select
        v-model="captureCaseId"
        placeholder="关联案件（可选）"
        clearable
        filterable
        style="width: 200px"
      >
        <el-option v-for="c in caseOptions" :key="c.id" :label="c.name" :value="c.id" />
      </el-select>
      <el-button type="primary" :loading="quickCapturing" @click="submitQuickCapture">捕获</el-button>
    </div>

    <!-- 职能标签页 -->
    <div class="category-tabs">
      <div
        v-for="cat in categories"
        :key="cat.value"
        :class="['category-tab', { active: filter.category === cat.value }]"
        :style="{ '--tab-color': cat.color }"
        @click="filter.category = filter.category === cat.value ? '' : cat.value; loadKnowledge()"
      >
        <span class="tab-dot" :style="{ backgroundColor: cat.color }"></span>
        <span class="tab-label">{{ cat.label }}</span>
      </div>
    </div>

    <div class="knowledge-content">
      <!-- 左侧列表 -->
      <div class="knowledge-list">
        <el-alert v-if="listError" :title="`知识条目读取失败：${listError}`" type="error" :closable="false"><el-button text @click="loadKnowledge">重试</el-button></el-alert>
        <el-alert v-if="relationError" :title="`双链数据读取失败：${relationError}`" type="error" :closable="false"><el-button text @click="loadRelations">重试</el-button></el-alert>
        <el-table
          :data="topLevelList"
          v-loading="loading"
          stripe
          highlight-current-row
          @current-change="selectItem"
          style="width: 100%"
        >
          <el-table-column prop="title" label="标题" min-width="180" />
          <el-table-column prop="category" label="职能" width="90">
            <template #default="{ row }">
              <el-tag
                size="small"
                :color="getCategoryColor(row.category)"
                style="color: #fff; border: none;"
              >
                {{ getCategoryLabel(row.category) }}
              </el-tag>
            </template>
          </el-table-column>
          <el-table-column label="关联" width="190">
            <template #default="{ row }">
              <div class="rel-cell">
                <el-link
                  v-if="row.linkedCaseId"
                  type="primary"
                  :underline="false"
                  @click.stop="goToCase(row.linkedCaseId)"
                >
                  {{ getCaseName(row.linkedCaseId) }}
                </el-link>
                <span v-else class="rel-empty">-</span>
                <span class="rel-counts">
                  <span v-if="childBlockCount(row.id) > 0">子块 {{ childBlockCount(row.id) }}</span>
                  <span v-if="(tasksByKnowledge[row.id] || []).length > 0">任务 {{ tasksByKnowledge[row.id].length }}</span>
                </span>
              </div>
            </template>
          </el-table-column>
          <el-table-column prop="lawName" label="法律名称" width="140" />
          <el-table-column prop="updatedAt" label="更新时间" width="140">
            <template #default="{ row }">
              {{ formatDate(row.updatedAt) }}
            </template>
          </el-table-column>
        </el-table>
      </div>

      <!-- 右侧详情 -->
      <div class="knowledge-detail" v-if="selectedItem">
        <el-card>
          <template #header>
            <div class="detail-header ui-row ui-row--between">
              <h3>{{ selectedItem.title }}</h3>
              <div class="detail-actions">
                <el-button size="small" @click="openAddBlockDialog">添加子块</el-button>
                <el-button type="primary" size="small" @click="showVersionHistory">
                  版本历史
                </el-button>
              </div>
            </div>
          </template>

          <el-descriptions :column="2" border size="small">
            <el-descriptions-item label="职能">
              <el-tag
                size="small"
                :color="getCategoryColor(selectedItem.category)"
                style="color: #fff; border: none;"
              >
                {{ getCategoryLabel(selectedItem.category) }}
              </el-tag>
            </el-descriptions-item>
            <el-descriptions-item label="状态">{{ selectedItem.status }}</el-descriptions-item>
            <el-descriptions-item label="法律名称">{{ selectedItem.lawName || '-' }}</el-descriptions-item>
            <el-descriptions-item label="条款号">{{ selectedItem.articleNo || '-' }}</el-descriptions-item>
            <el-descriptions-item label="生效日期">{{ selectedItem.effectiveDate || '-' }}</el-descriptions-item>
            <el-descriptions-item label="块类型" v-if="selectedItem.blockType">
              <el-tag size="small" type="info">{{ blockTypeLabels[selectedItem.blockType] || selectedItem.blockType }}</el-tag>
            </el-descriptions-item>
          </el-descriptions>

          <!-- 双链展示：知识 ↔ 案件 ↔ 任务（§8.2 知识图谱） -->
          <div class="links-section">
            <h4>关联</h4>
            <div class="links-grid">
              <div class="link-item">
                <span class="link-label">关联案件</span>
                <el-link
                  v-if="selectedItem.linkedCaseId"
                  type="primary"
                  :underline="false"
                  @click="goToCase(selectedItem.linkedCaseId)"
                >
                  {{ getCaseName(selectedItem.linkedCaseId) }}
                </el-link>
                <span v-else class="rel-empty">无</span>
              </div>
              <div class="link-item">
                <span class="link-label">关联任务</span>
                <span v-if="linkedTasks.length" class="task-links">
                  <el-link
                    v-for="t in linkedTasks"
                    :key="t.id"
                    type="success"
                    :underline="false"
                    @click="goToTask(t.id)"
                  >
                    {{ t.taskName }}
                  </el-link>
                </span>
                <span v-else class="rel-empty">无</span>
              </div>
              <div class="link-item" v-if="getParentItem(selectedItem)">
                <span class="link-label">父块</span>
                <el-link type="primary" :underline="false" @click="jumpToParent(selectedItem.parentId)">
                  {{ getParentItem(selectedItem).title }}
                </el-link>
              </div>
              <div class="link-item">
                <span class="link-label">子块</span>
                <el-link
                  v-if="childBlockCount(selectedItem.id) > 0"
                  type="info"
                  :underline="false"
                  @click="selectBlock(knowledgeList.find(k => k.parentId === selectedItem.id))"
                >
                  {{ childBlockCount(selectedItem.id) }} 个
                </el-link>
                <span v-else class="rel-empty">无</span>
              </div>
            </div>
          </div>

          <div class="content-section">
            <h4>内容</h4>
            <div class="content-text">{{ selectedItem.content }}</div>
          </div>

          <div v-if="selectedItem.tags" class="tags-section">
            <h4>标签</h4>
            <div class="tags-list">
              <el-tag v-for="tag in selectedItem.tags.split(',')" :key="tag" size="small" style="margin-right: 4px">
                {{ tag.trim() }}
              </el-tag>
            </div>
          </div>

          <!-- 反链面板（W4 双链：谁引用了本条目） -->
          <BacklinksPanel target-type="knowledge" :target-id="selectedItem.id" />

          <!-- 子块树（点击子块可跳转展开） -->
          <div v-if="blocksLoading || childBlocks.length > 0" class="blocks-section" v-loading="blocksLoading">
            <h4>子块</h4>
            <el-alert v-if="blockError" :title="`子块读取失败：${blockError}`" type="error" :closable="false"><el-button text @click="loadBlocks(selectedItem.id)">重试</el-button></el-alert>
            <!-- 修前是裸 <div> 挂 @click：选中一个子块只能靠鼠标。 -->
            <div
              v-for="block in blocksWithDepth"
              :key="block.id"
              class="block-item"
              :style="{ paddingLeft: (block.depth * 16) + 'px' }"
              role="button"
              :tabindex="0"
              :aria-label="`查看子块 ${block.title || '（无标题）'}`"
              @click="selectBlock(block)"
              @keydown.enter.prevent="selectBlock(block)"
              @keydown.space.prevent="selectBlock(block)"
            >
              <div class="block-head">
                <el-tag size="small" type="info">{{ getBlockTypeLabel(block.blockType) }}</el-tag>
                <span class="block-title ui-text ui-text--strong">{{ block.title || '（无标题）' }}</span>
              </div>
              <div class="block-content">{{ block.content }}</div>
            </div>
          </div>
        </el-card>
      </div>
    </div>

    <!-- 添加子块对话框 -->
    <el-dialog v-model="showAddBlockDialog" title="添加子块" width="520px">
      <el-form label-width="80px">
        <el-form-item label="标题">
          <el-input v-model="addBlockForm.title" placeholder="子块标题" maxlength="100" />
        </el-form-item>
        <el-form-item label="内容">
          <MarkdownWysiwygEditor
            v-model="addBlockForm.content"
            compact
            placeholder="子块内容（支持加粗、列表、链接等富文本）"
          />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="showAddBlockDialog = false">取消</el-button>
        <el-button type="primary" :loading="addingBlock" @click="confirmAddBlock">添加</el-button>
      </template>
    </el-dialog>

    <!-- 版本历史对话框 -->
    <el-dialog v-model="showVersionDialog" title="版本历史" width="800px">
      <div class="version-header">
        <p>知识条目: <strong>{{ selectedItem?.title }}</strong></p>
        <p class="tip">选择两个版本进行对比，或点击"对比当前"查看与当前内容的差异</p>
      </div>

      <el-alert v-if="versionError" :title="`版本历史读取失败：${versionError}`" type="error" :closable="false"><el-button text @click="loadVersions(selectedItem.id)">重试</el-button></el-alert>
      <el-table :data="versions" stripe size="small" @selection-change="(rows) => selectedVersions = rows.map(r => r.id)">
        <el-table-column type="selection" width="55" />
        <el-table-column prop="changedAt" label="修改时间" width="180">
          <template #default="{ row }">
            {{ formatDate(row.changedAt) }}
          </template>
        </el-table-column>
        <el-table-column prop="changeReason" label="修改原因" width="120" />
        <el-table-column prop="content" label="内容预览" min-width="200">
          <template #default="{ row }">
            <span class="content-preview">{{ row.content.substring(0, 100) }}...</span>
          </template>
        </el-table-column>
        <el-table-column label="操作" width="120">
          <template #default="{ row }">
            <el-button type="primary" link size="small" @click="compareWithCurrent(row.id)">
              对比当前
            </el-button>
          </template>
        </el-table-column>
      </el-table>

      <template #footer>
        <el-button @click="showVersionDialog = false">关闭</el-button>
        <el-button type="primary" @click="compareVersions" :disabled="selectedVersions.length !== 2">
          对比选中版本
        </el-button>
      </template>
    </el-dialog>

    <!-- 差异对比对话框 -->
    <el-dialog v-model="showDiffDialog" title="版本差异对比" width="900px">
      <div v-if="diffResult" class="diff-view">
        <div class="diff-header">
          <div v-if="diffResult.version1" class="diff-version-info">
            <h4>版本 1</h4>
            <p class="ui-text--caption">时间: {{ formatDate(diffResult.version1.changedAt) }}</p>
            <p class="ui-text--caption">原因: {{ diffResult.version1.changeReason || '-' }}</p>
          </div>
          <div v-if="diffResult.version" class="diff-version-info">
            <h4>历史版本</h4>
            <p class="ui-text--caption">时间: {{ formatDate(diffResult.version.changedAt) }}</p>
            <p class="ui-text--caption">原因: {{ diffResult.version.changeReason || '-' }}</p>
          </div>
          <div v-if="diffResult.version2" class="diff-version-info">
            <h4>版本 2</h4>
            <p class="ui-text--caption">时间: {{ formatDate(diffResult.version2.changedAt) }}</p>
            <p class="ui-text--caption">原因: {{ diffResult.version2.changeReason || '-' }}</p>
          </div>
        </div>

        <el-divider />

        <div class="diff-content">
          <div v-for="(line, idx) in diffResult.diffs" :key="idx" :class="['diff-line', line.type]">
            <span class="line-number">{{ line.line }}</span>
            <span class="line-text">{{ line.text }}</span>
          </div>
        </div>
      </div>

      <template #footer>
        <el-button @click="showDiffDialog = false">关闭</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<style scoped>
.knowledge-page {
  max-width: 1400px;
  margin: 0 auto;
  padding: 24px 28px 48px;
  height: 100%;
  display: flex;
  flex-direction: column;
  color: var(--c-text);
}

.knowledge-header {
  margin-bottom: 16px;
}

.knowledge-header h2 {
  margin: 0;
  font-size: 22px;
  font-weight: 700;
  color: var(--c-text-heading);
}

.header-actions {
  display: flex;
  gap: 12px;
}

/* 快速捕获条 */
.quick-capture {
  display: flex;
  gap: 10px;
  margin-bottom: 16px;
  padding: 12px 16px;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  box-shadow: var(--shadow-sm);
}

.quick-capture .el-input {
  flex: 1;
}

/* 职能标签页 */
.category-tabs {
  display: flex;
  gap: 10px;
  margin-bottom: 18px;
  padding: 8px 12px;
  background: var(--c-bg-subtle);
  border-radius: var(--c-radius-xl);
  border: 1px solid var(--c-border);
  overflow-x: auto;
}

.category-tab {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 14px;
  border-radius: var(--c-radius-lg);
  cursor: pointer;
  /* 修前 transition: all：这一条挂在行卡上，hover 时 padding/border-radius
     会被一起插值，行项边缘会抖。改成显式属性列表。 */
  transition: background var(--motion-fast) var(--ease-out),
    color var(--motion-fast) var(--ease-out),
    border-color var(--motion-fast) var(--ease-out),
    transform var(--motion-fast) var(--ease-out);
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
}

.category-tab:hover {
  border-color: var(--tab-color);
  box-shadow: var(--shadow-sm);
}

.category-tab.active {
  background: var(--tab-color);
  border-color: var(--tab-color);
  color: #fff;
}

.category-tab.active .tab-label {
  color: #fff;
}

.tab-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
}

.tab-label {
  font-size: 13px;
  font-weight: 500;
  color: var(--c-text-regular);
}

.knowledge-content {
  flex: 1;
  display: flex;
  gap: 20px;
  overflow: hidden;
}

.knowledge-list {
  flex: 1;
  overflow: auto;
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  background: var(--c-bg-card);
  box-shadow: var(--shadow-sm);
}

.knowledge-detail {
  width: 440px;
  overflow: auto;
  border-radius: var(--c-radius-xl);
}

.detail-header h3 {
  margin: 0;
  font-size: 16px;
  font-weight: 700;
  color: var(--c-text-heading);
}

.detail-actions {
  display: flex;
  gap: 8px;
}

/* 列表关联单元格 */
.rel-cell {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 2px;
  font-size: 12px;
}

.rel-counts {
  display: flex;
  gap: 8px;
  color: var(--c-text-secondary);
  font-size: 11px;
}

.rel-empty {
  color: var(--c-text-placeholder);
}

/* 双链展示区 */
.links-section {
  margin-top: 16px;
}

.links-section h4 {
  margin: 0 0 8px;
  font-size: 13px;
  font-weight: 700;
  color: var(--c-text-heading);
}

.links-grid {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 10px 12px;
  background: var(--c-bg-subtle);
  border-radius: var(--c-radius-lg);
}

.link-item {
  display: flex;
  align-items: center;
  gap: 12px;
  font-size: 12.5px;
}

.link-label {
  flex-shrink: 0;
  width: 64px;
  color: var(--c-text-secondary);
}

.task-links {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 12px;
}

/* 子块树 */
.blocks-section {
  margin-top: 16px;
}

.blocks-section h4 {
  margin: 0 0 8px;
  font-size: 13px;
  font-weight: 700;
  color: var(--c-text-heading);
}

.block-item {
  padding: 8px 10px;
  border-bottom: 1px solid var(--c-border-light);
  cursor: pointer;
  border-radius: 6px;
  transition: background var(--motion-fast);
}

.block-item:hover {
  background: var(--c-bg-hover);
}

.block-item:last-child {
  border-bottom: none;
}

.block-head {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 4px;
}

.block-content {
  font-size: 12.5px;
  color: var(--c-text-regular);
  white-space: pre-wrap;
  line-height: 1.55;
}

.content-section {
  margin-top: 16px;
}

.content-section h4 {
  margin: 0 0 8px;
  font-size: 13px;
  font-weight: 700;
  color: var(--c-text-heading);
}

.content-text {
  padding: 14px;
  background: var(--c-bg-subtle);
  border-radius: var(--c-radius-lg);
  white-space: pre-wrap;
  font-size: 13.5px;
  line-height: 1.6;
  color: var(--c-text);
  border-left: 3px solid var(--c-primary);
}

.tags-section {
  margin-top: 16px;
}

.tags-section h4 {
  margin: 0 0 8px;
  font-size: 13px;
  font-weight: 700;
  color: var(--c-text-heading);
}

.tags-list {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
}

.version-header {
  margin-bottom: 16px;
}

.version-header p {
  margin: 4px 0;
}

.tip {
  color: var(--c-text-secondary);
  font-size: 12px;
}

.content-preview {
  font-size: 12px;
  color: var(--c-text-regular);
}

.diff-view {
  max-height: 600px;
  overflow: auto;
}

.diff-header {
  display: flex;
  gap: 24px;
  margin-bottom: 16px;
}

.diff-version-info {
  flex: 1;
  padding: 12px;
  background: var(--c-bg-subtle);
  border-radius: var(--c-radius-lg);
}

.diff-version-info h4 {
  margin: 0 0 8px;
  font-size: 14px;
  color: var(--c-text-heading);
}

.diff-version-info p {
  margin: 4px 0;
}

.diff-content {
  font-family: var(--font-mono);
  font-size: 12px;
  line-height: 1.6;
}

.diff-line {
  display: flex;
  padding: 2px 8px;
}

.diff-line.equal {
  background: var(--c-bg-card);
}

.diff-line.added {
  background: var(--bg-success-weak);
  color: var(--status-success);
}

.diff-line.removed {
  background: var(--bg-risk-weak);
  color: var(--status-risk);
}

.line-number {
  width: 40px;
  color: var(--c-text-secondary);
  text-align: right;
  margin-right: 12px;
  user-select: none;
}

.line-text {
  flex: 1;
  white-space: pre-wrap;
}
</style>
