<template>
  <div class="copilot-sidebar">
    <!-- 顶部搜索框 -->
    <div class="sidebar-search">
      <el-input
        :model-value="searchQuery"
        placeholder="🔍 搜索我的知识库..."
        clearable
        @input="onSearchInput"
        @clear="onSearchClear"
        class="search-input"
      >
        <template #prefix>
          <el-icon v-if="searching" class="is-loading"><Loading /></el-icon>
          <el-icon v-else><Search /></el-icon>
        </template>
      </el-input>
    </div>

    <!-- 内容区域 -->
    <div class="sidebar-content">
      <!-- 检索失败必须与"没有检索结果"区分开。
           没有这个横幅时，IPC 一失败三个区块就一律显示"未找到相关法条"
           ——把故障说成事实，用户会以为知识库里真的没有这些内容。 -->
      <el-alert
        v-if="searchError && !searching"
        :title="`检索失败：${searchError}`"
        type="error"
        :closable="false"
        show-icon
        class="sidebar-search-error"
      />

      <!-- 相关段落 -->
      <div class="sidebar-section">
        <!-- 修前是裸 <div> 挂 @click：Tab 永远聚焦不到分区折叠头，
             只能鼠标点。同模块 TemplateBrowser / DocWorkshopView 都规范地写了
             role/tabindex/@keydown，这里漏了。 -->
        <div
          class="section-header"
          role="button"
          tabindex="0"
          :aria-expanded="expandedSections.paragraphs ? 'true' : 'false'"
          @click="toggleSection('paragraphs')"
          @keydown.enter.prevent="toggleSection('paragraphs')"
          @keydown.space.prevent="toggleSection('paragraphs')"
        >
          <span class="section-icon">📋</span>
          <span class="section-title">相关段落</span>
          <span class="section-count">{{ paragraphItems.length }}</span>
          <el-icon class="section-arrow" :class="{ expanded: expandedSections.paragraphs }">
            <ArrowDown />
          </el-icon>
        </div>
        <div v-show="expandedSections.paragraphs" class="section-body">
          <div v-if="!searchQuery" class="section-empty">
            输入关键词或在编辑器中移动光标自动检索
          </div>
          <div v-else-if="searching" class="section-empty">
            检索中...
          </div>
          <div v-else-if="paragraphItems.length === 0" class="section-empty">
            未找到相关段落
          </div>
          <div
            v-for="item in paragraphItems"
            :key="item.id"
            class="knowledge-card"
            :class="{ expanded: expandedItemId === item.id }"
          >
            <!-- 修前裸 <div> 挂 @click：知识卡片展开/折叠 keyboard 不可达。 -->
            <div
              class="card-header"
              role="button"
              tabindex="0"
              :aria-expanded="expandedItemId === item.id ? 'true' : 'false'"
              @click="emit('toggle-expand', item.id)"
              @keydown.enter.prevent="emit('toggle-expand', item.id)"
              @keydown.space.prevent="emit('toggle-expand', item.id)"
            >
              <div class="card-title-row ui-row">
                <span class="card-icon">{{ getCategoryIcon(item.category) }}</span>
                <span class="card-title">{{ item.title }}</span>
              </div>
              <div class="card-meta ui-row">
                <el-tag size="small" type="info">{{ getCategoryLabel(item.category) }}</el-tag>
                <span v-if="formatScore(item.score)" class="card-score">{{ formatScore(item.score) }}</span>
                <span v-if="item.source" class="card-source">{{ item.source }}</span>
              </div>
            </div>
            <div v-if="expandedItemId === item.id" class="card-body">
              <div class="card-content">{{ item.content }}</div>
            </div>
            <div class="card-actions">
              <el-button size="small" type="primary" text @click.stop="emitInsert(item)">
                插入
              </el-button>
              <el-button size="small" text @click.stop="emitCitation(item)">
                引用
              </el-button>
              <el-button size="small" text @click.stop="emitCopy(item)">
                复制
              </el-button>
            </div>
          </div>
        </div>
      </div>

      <!-- 相关法条 -->
      <div class="sidebar-section">
        <div
          class="section-header"
          @click="toggleSection('laws')"
        >
          <span class="section-icon">📜</span>
          <span class="section-title">相关法条</span>
          <span class="section-count">{{ lawItems.length }}</span>
          <el-icon class="section-arrow" :class="{ expanded: expandedSections.laws }">
            <ArrowDown />
          </el-icon>
        </div>
        <div v-show="expandedSections.laws" class="section-body">
          <div v-if="!searchQuery" class="section-empty">
            输入关键词检索相关法条
          </div>
          <div v-else-if="lawItems.length === 0" class="section-empty">
            未找到相关法条
          </div>
          <div
            v-for="item in lawItems"
            :key="item.id"
            class="knowledge-card law-card"
            :class="{ expanded: expandedItemId === item.id }"
          >
            <!-- 修前裸 <div> 挂 @click：知识卡片展开/折叠 keyboard 不可达。 -->
            <div
              class="card-header"
              role="button"
              tabindex="0"
              :aria-expanded="expandedItemId === item.id ? 'true' : 'false'"
              @click="emit('toggle-expand', item.id)"
              @keydown.enter.prevent="emit('toggle-expand', item.id)"
              @keydown.space.prevent="emit('toggle-expand', item.id)"
            >
              <div class="card-title-row ui-row">
                <span class="card-icon">📖</span>
                <span class="card-title">
                  {{ item.lawName ? `《${item.lawName}》` : '' }}{{ item.articleNo || '' }}
                </span>
              </div>
              <div class="card-meta ui-row">
                <el-tag size="small" type="warning">法条</el-tag>
                <span v-if="formatScore(item.score)" class="card-score">{{ formatScore(item.score) }}</span>
              </div>
            </div>
            <div class="card-subtitle">{{ item.title }}</div>
            <div v-if="expandedItemId === item.id" class="card-body">
              <div class="card-content">{{ item.content }}</div>
            </div>
            <div class="card-actions">
              <el-button size="small" type="primary" text @click.stop="emitInsert(item)">
                插入
              </el-button>
              <el-button size="small" text @click.stop="emitCopy(item)">
                复制引用
              </el-button>
            </div>
          </div>
        </div>
      </div>

      <!-- 相关判例 -->
      <div class="sidebar-section">
        <div
          class="section-header"
          @click="toggleSection('cases')"
        >
          <span class="section-icon">⚖️</span>
          <span class="section-title">相关判例</span>
          <span class="section-count">{{ caseItems.length }}</span>
          <el-icon class="section-arrow" :class="{ expanded: expandedSections.cases }">
            <ArrowDown />
          </el-icon>
        </div>
        <div v-show="expandedSections.cases" class="section-body">
          <div v-if="!searchQuery" class="section-empty">
            输入关键词检索相关判例
          </div>
          <div v-else-if="caseItems.length === 0" class="section-empty">
            未找到相关判例
          </div>
          <div
            v-for="item in caseItems"
            :key="item.id"
            class="knowledge-card case-card"
            :class="{ expanded: expandedItemId === item.id }"
          >
            <!-- 修前裸 <div> 挂 @click：知识卡片展开/折叠 keyboard 不可达。 -->
            <div
              class="card-header"
              role="button"
              tabindex="0"
              :aria-expanded="expandedItemId === item.id ? 'true' : 'false'"
              @click="emit('toggle-expand', item.id)"
              @keydown.enter.prevent="emit('toggle-expand', item.id)"
              @keydown.space.prevent="emit('toggle-expand', item.id)"
            >
              <div class="card-title-row ui-row">
                <span class="card-icon">⚖️</span>
                <span class="card-title">{{ item.title }}</span>
              </div>
              <div class="card-meta ui-row">
                <el-tag size="small" type="success">判例</el-tag>
                <span v-if="formatScore(item.score)" class="card-score">{{ formatScore(item.score) }}</span>
              </div>
            </div>
            <div v-if="expandedItemId === item.id" class="card-body">
              <div class="card-content">{{ item.content }}</div>
            </div>
            <div class="card-actions">
              <el-button size="small" type="primary" text @click.stop="emitInsert(item)">
                插入
              </el-button>
              <el-button size="small" text @click.stop="emitCitation(item)">
                引用
              </el-button>
              <el-button size="small" text @click.stop="emitCopy(item)">
                复制
              </el-button>
            </div>
          </div>
        </div>
      </div>

      <!-- AI 写作辅助 -->
      <div class="sidebar-section ai-section">
        <div
          class="section-header"
          @click="toggleSection('ai')"
        >
          <span class="section-icon">✨</span>
          <span class="section-title">AI 写作辅助</span>
          <el-tag size="small" type="primary" class="ai-badge">Ctrl+K</el-tag>
          <el-icon class="section-arrow" :class="{ expanded: expandedSections.ai }">
            <ArrowDown />
          </el-icon>
        </div>
        <div v-show="expandedSections.ai" class="section-body">
          <div class="ai-quick-actions">
            <el-button size="small" @click="emitAiAction('生成损害赔偿计算的事实与理由')">
              💰 损害赔偿
            </el-button>
            <el-button size="small" @click="emitAiAction('生成专利侵权的技术比对分析')">
              🔍 技术比对
            </el-button>
            <el-button size="small" @click="emitAiAction('生成诉讼请求')">
              📝 诉讼请求
            </el-button>
            <el-button size="small" @click="emitAiAction('总结案件事实')">
              📋 案件事实
            </el-button>
          </div>
          <div class="ai-custom">
            <el-input
              v-model="aiIntent"
              type="textarea"
              :rows="2"
              placeholder="描述你的写作意图..."
              resize="none"
            />
            <el-button
              type="primary"
              size="small"
              :loading="generating"
              :disabled="!aiIntent.trim()"
              @click="emitAiAction(aiIntent)"
              style="margin-top: 8px; width: 100%"
            >
              {{ generating ? '生成中...' : '✨ 生成建议' }}
            </el-button>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup>
import { computed, reactive, ref } from 'vue'
import { Search, ArrowDown, Loading } from '../../../shared/icons'

const props = defineProps({
  /** 搜索查询 */
  searchQuery: { type: String, default: '' },
  /** 检索结果 { paragraphs: [], laws: [], cases: [] } */
  searchResults: {
    type: Object,
    default: () => ({ paragraphs: [], laws: [], cases: [] }),
  },
  /** 是否正在检索 */
  searching: { type: Boolean, default: false },
  /** 检索失败原因；空串表示没有失败 */
  searchError: { type: String, default: '' },
  /** 是否正在生成 AI 建议 */
  generating: { type: Boolean, default: false },
  /** 当前展开的知识条目 ID */
  expandedItemId: { type: String, default: null },
  /** 知识条目分类标签映射 */
  getCategoryLabel: { type: Function, default: () => '' },
  /** 知识条目分类图标映射 */
  getCategoryIcon: { type: Function, default: () => '📝' },
})

const emit = defineEmits([
  'update:searchQuery',
  'search',
  'insert',
  'citation',
  'copy',
  'toggle-expand',
  'ai-action',
])

// 区域展开状态
const expandedSections = reactive({
  paragraphs: true,
  laws: true,
  cases: true,
  ai: true,
})

// AI 自定义意图
const aiIntent = ref('')

// 三个分区的安全取值。`searchResults` 的 prop 默认值虽然给了三个键，
// 但调用方完全可以只传 `{ paragraphs: [...] }`（类型是 Object，没有校验），
// 模板里直接 `searchResults.laws.length` 会抛
// "Cannot read properties of undefined (reading 'length')"，把整个侧栏白屏。
const paragraphItems = computed(() =>
  Array.isArray(props.searchResults?.paragraphs) ? props.searchResults.paragraphs : []
)
const lawItems = computed(() =>
  Array.isArray(props.searchResults?.laws) ? props.searchResults.laws : []
)
const caseItems = computed(() =>
  Array.isArray(props.searchResults?.cases) ? props.searchResults.cases : []
)

function toggleSection(key) {
  expandedSections[key] = !expandedSections[key]
}

function onSearchInput(val) {
  emit('update:searchQuery', val)
  emit('search', val)
}

function onSearchClear() {
  emit('update:searchQuery', '')
  emit('search', '')
}

function emitInsert(item) {
  emit('insert', item)
}

function emitCitation(item) {
  emit('citation', item)
}

function emitCopy(item) {
  emit('copy', item)
}

function emitAiAction(intent) {
  if (intent && intent.trim()) {
    emit('ai-action', intent.trim())
  }
}

/** 格式化相关度分数为百分比 */
function formatScore(score) {
  // 只接受有限数字。原来只查 typeof === 'number'，于是 NaN 会走到
  // `NaN < 1`（false）→ `NaN.toFixed(2)` → 卡片上印一个 "NaN"；
  // 后端偶发把分数序列化成字符串时也会走到这里变成 "NaN"。
  if (typeof score !== 'number' || !Number.isFinite(score)) return ''
  if (score < 0) return '0%'
  // RRF score 通常很小，映射为百分比显示
  if (score < 1) {
    return `${Math.round(score * 100)}%`
  }
  return score.toFixed(2)
}
</script>

<style scoped>
.copilot-sidebar {
  display: flex;
  flex-direction: column;
  height: 100%;
  /* 修前 #fafbfc：暗色主题下整个 Copilot 侧栏是一块亮板。 */
  background: var(--c-bg-soft);
  border-left: 1px solid var(--c-border);
  overflow: hidden;
}

.sidebar-search {
  padding: 12px;
  border-bottom: 1px solid var(--c-border);
  background: var(--c-bg-card);
}

.search-input :deep(.el-input__inner) {
  font-size: 13px;
}

.sidebar-content {
  flex: 1;
  overflow-y: auto;
  padding: 4px 0;
}

.sidebar-search-error {
  margin: 8px;
}

.sidebar-search-error :deep(.el-alert__title) {
  font-size: 12px;
}

/* 区域样式 */
.sidebar-section {
  border-bottom: 1px solid var(--c-border);
}

.section-header {
  display: flex;
  align-items: center;
  padding: 10px 12px;
  cursor: pointer;
  user-select: none;
  /* 修前 transition 缺 ease 函数；补 :active / :focus-visible——
     现在它是 role="button"，必须有按压反馈和键盘焦点环。 */
  transition: background var(--motion-fast) var(--ease-out);
  gap: 6px;
}

.section-header:hover {
  background: var(--c-bg-hover);
}
.section-header:active {
  background: var(--c-bg-selected);
}
.section-header:focus-visible {
  outline: 2px solid var(--c-primary);
  outline-offset: -2px;
}

.section-icon {
  font-size: 14px;
}

.section-title {
  font-size: 13px;
  font-weight: 600;
  /* 修前 #303133 是 EP 亮色标题字色，暗色主题下几乎读不了。 */
  color: var(--c-text-heading);
  flex: 1;
}

.section-count {
  font-size: 11px;
  color: var(--gray-400);
  background: var(--c-bg-hover);
  padding: 1px 6px;
  border-radius: 10px;
  min-width: 18px;
  text-align: center;
}

.section-arrow {
  font-size: 12px;
  color: var(--gray-400);
  transition: transform var(--motion-base);
}

.section-arrow.expanded {
  transform: rotate(180deg);
}

.section-body {
  padding: 0 8px 8px;
}

.section-empty {
  padding: 12px 8px;
  font-size: 12px;
  color: var(--gray-400);
  text-align: center;
}

/* 知识卡片 */
.knowledge-card {
  /* 修前 #fff：暗色主题下知识卡片是一块白板。 */
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: 6px;
  margin-bottom: 6px;
  transition: box-shadow var(--motion-fast);
  overflow: hidden;
}

.knowledge-card:hover {
  box-shadow: 0 2px 8px rgba(0, 0, 0, 0.08);
}

.card-header {
  padding: 8px 10px;
  cursor: pointer;
  /* 修前完全没有 transition，也没有 :active / :focus-visible——
     现在是 role="button"，键盘焦点环不能少。 */
  transition: background var(--motion-fast) var(--ease-out);
  border-radius: 4px;
}
.card-header:hover {
  background: var(--c-bg-hover);
}
.card-header:focus-visible {
  outline: 2px solid var(--c-primary);
  outline-offset: -2px;
}

.card-title-row {
  gap: 6px;
}

.card-icon {
  font-size: 13px;
  flex-shrink: 0;
}

.card-title {
  font-size: 13px;
  font-weight: 500;
  color: var(--c-text-heading);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.card-subtitle {
  padding: 0 10px 6px;
  font-size: 12px;
  color: #606266;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.card-meta {
  gap: 6px;
  margin-top: 4px;
}

.card-score {
  font-size: 11px;
  /* 修前 #67c23a 是 EP 默认绿，不跟主题走。 */
  color: var(--c-success);
  font-weight: 500;
}

.card-source {
  font-size: 11px;
  color: var(--gray-400);
}

.card-body {
  padding: 0 10px 8px;
}

.card-content {
  font-size: 12px;
  line-height: 1.6;
  /* 修前 #606266 是 EP 亮色正文灰。 */
  color: var(--c-text-regular);
  max-height: 200px;
  overflow-y: auto;
  white-space: pre-wrap;
  word-break: break-all;
  background: var(--gray-50);
  padding: 8px;
  border-radius: 4px;
}

.card-actions {
  display: flex;
  padding: 0 6px 6px;
  gap: 2px;
}

/* AI 区域 */
.ai-section .section-header {
  /* 修前 linear-gradient(90deg, #ecf5ff, #fafbfc) 是写死的亮色渐变。
     color-mix 让它在任何主题下都是"主色淡一层 → 卡面"的过渡。 */
  background: linear-gradient(90deg,
    color-mix(in srgb, var(--c-primary) 12%, var(--c-bg-card)) 0%,
    var(--c-bg-card) 100%);
}

.ai-badge {
  font-size: 10px;
}

.ai-quick-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  margin-bottom: 8px;
}

.ai-quick-actions .el-button {
  font-size: 12px;
}

.ai-custom {
  padding: 0 2px;
}

.ai-custom :deep(.el-textarea__inner) {
  font-size: 12px;
  padding: 8px;
}
</style>
