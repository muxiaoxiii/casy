<template>
  <div class="template-browser">
    <!-- 搜索栏 -->
    <div class="search-bar">
      <el-input
        v-model="searchText"
        placeholder="搜索模板..."
        clearable
        prefix-icon="Search"
        size="small"
      />
    </div>

    <!-- 模板列表 -->
    <div class="template-list" v-loading="loading">
      <el-alert v-if="error" :title="error" type="error" :closable="false"><el-button text @click="loadTemplates">重试</el-button></el-alert>
      <!-- 按分类分组显示 -->
      <div
        v-for="(templates, category) in filteredByCategory"
        :key="category"
        class="template-category"
      >
        <div class="category-header ui-row" role="button" tabindex="0" :aria-expanded="!!expandedCategories[category]" @keydown.enter="toggleCategory(category)" @keydown.space.prevent="toggleCategory(category)" @click="toggleCategory(category)">
          <el-icon>
            <ArrowRight v-if="!expandedCategories[category]" />
            <ArrowDown v-else />
          </el-icon>
          <span class="category-name">{{ category }}</span>
          <el-badge :value="templates.length" type="info" />
        </div>

        <el-collapse-transition>
          <div v-show="expandedCategories[category]" class="category-items">
            <div
              v-for="tpl in templates"
              :key="tpl.id"
              :class="['template-card ui-row', { active: selected?.id === tpl.id }]"
              role="button" tabindex="0" :aria-label="`使用模板 ${tpl.name}`" @keydown.enter="selectTemplate(tpl)" @keydown.space.prevent="selectTemplate(tpl)" @click="selectTemplate(tpl)"
            >
              <div class="template-icon">📄</div>
              <div class="template-info">
                <div class="template-name">{{ tpl.name }}</div>
                <div class="template-meta ui-row">
                  <!-- DocsyTemplate（src-tauri/src/docsy_engine/template.rs:19）没有
     #[serde(rename_all = "camelCase")]，下行 JSON 就是 field_count。
     原来读 tpl.fieldCount 恒为 undefined，Vue 渲染成空串——
     每张模板卡上的"N 个字段"都是空白。
     契约本身该统一成 camelCase，但那要重新生成 bindings.ts（specta），
     超出本次范围，先按线上真实字段名读。 -->
<span class="field-count">{{ tpl.field_count ?? tpl.fieldCount }} 个字段</span>
                  <span class="template-desc" v-if="tpl.description">
                    {{ tpl.description }}
                  </span>
                </div>
              </div>
            </div>
          </div>
        </el-collapse-transition>
      </div>

      <!-- 空状态 -->
      <EmptyState
        v-if="!loading && !error && Object.keys(filteredByCategory).length === 0"
        type="custom"
        title="暂无模板"
        description="请将 .docx 模板文件放入 ~/Documents/Casy/templates/ 目录"
      />
    </div>
  </div>
</template>

<script setup>
import { ref, computed, onMounted, reactive, watch } from 'vue'
import { useDocsyBridge } from '../composables/useDocsyBridge.js'
import EmptyState from '../../../shared/components/EmptyState.vue'
import { ArrowRight, ArrowDown } from '../../../shared/icons'

const props = defineProps({
  modelValue: {
    type: Object,
    default: null,
  },
})

const emit = defineEmits(['update:modelValue', 'select'])

const { templates, loading, error, loadTemplates, searchTemplates, templatesByCategory } =
  useDocsyBridge()

const searchText = ref('')
const selected = ref(props.modelValue)

watch(() => props.modelValue, value => {
  selected.value = value
})

// 分类展开状态
const expandedCategories = reactive({})

// 过滤后的模板（按分类分组）
const filteredByCategory = computed(() => {
  const filtered = searchTemplates(searchText.value)
  const groups = {}

  for (const tpl of filtered) {
    const cat = tpl.category || '其他'
    if (!groups[cat]) {
      groups[cat] = []
    }
    groups[cat].push(tpl)
  }

  return groups
})

// 切换分类展开状态
function toggleCategory(category) {
  expandedCategories[category] = !expandedCategories[category]
}

// 选择模板
function selectTemplate(tpl) {
  selected.value = tpl
  emit('update:modelValue', tpl)
  emit('select', tpl)
}

// 初始化：加载模板并展开第一个分类
onMounted(async () => {
  await loadTemplates()

  // 默认展开第一个分类
  const cats = Object.keys(templatesByCategory.value)
  if (cats.length > 0) {
    expandedCategories[cats[0]] = true
  }
})
</script>

<style scoped>
.template-browser {
  display: flex;
  flex-direction: column;
  height: 100%;
  border-right: 1px solid var(--c-border);
  background: var(--c-bg-subtle);
}

.search-bar {
  padding: 12px;
  border-bottom: 1px solid var(--c-border);
}

.template-list {
  flex: 1;
  overflow-y: auto;
  padding: 8px 0;
}

.template-category {
  margin-bottom: 4px;
}

.category-header {
  gap: 8px;
  padding: 8px 16px;
  cursor: pointer;
  user-select: none;
  transition: background var(--motion-fast);
}

.category-header:hover {
  background: var(--c-primary-light);
}

.category-name {
  font-size: 13px;
  font-weight: 500;
  color: var(--c-text-secondary);
}

.category-items {
  padding: 0 8px;
}

.template-card {
  gap: 12px;
  padding: 10px 12px;
  margin: 2px 0;
  border-radius: 6px;
  cursor: pointer;
  /* 修前 transition: all：all 会把 padding/border-radius/width 一起插值，
     行卡在 hover 时边缘会"呼吸"（同排多张卡时整行抖）。改成显式属性列表。 */
  transition: background var(--motion-fast) var(--ease-out),
    border-color var(--motion-fast) var(--ease-out),
    transform var(--motion-fast) var(--ease-out);
  border: 1px solid transparent;
}

.template-card:hover {
  background: var(--c-primary-light);
  border-color: var(--c-primary-light);
}

.template-card.active {
  background: var(--c-primary-light);
  border-color: var(--c-primary);
  box-shadow: 0 0 0 1px var(--c-primary) inset;
}

.template-icon {
  font-size: 24px;
  flex-shrink: 0;
}

.template-info {
  flex: 1;
  min-width: 0;
}

.template-name {
  font-size: 14px;
  color: var(--c-text);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.template-meta {
  gap: 8px;
  margin-top: 4px;
  font-size: 12px;
  color: var(--gray-400);
}

.field-count {
  padding: 1px 6px;
  background: var(--bg-success-weak);
  color: var(--c-success);
  border-radius: 3px;
  font-size: 11px;
}

.template-desc {
  flex: 1;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.empty-hint {
  font-size: 12px;
  color: var(--gray-400);
  text-align: center;
  line-height: 1.6;
}
</style>
