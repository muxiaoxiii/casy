<template>
  <div class="projects-page">
    <!-- 工具栏 -->
    <UiToolbar class="toolbar" label="项目工具栏">
      <div class="toolbar-left">
        <h3>项目</h3>
        <span class="shortcut-hint">非诉、顾问、研究与其他长期事项</span>
      </div>
      <template #actions>
      <div class="toolbar-right">
        <el-input
          v-model="searchQuery"
          placeholder="搜索项目…"
          clearable
          size="small"
          style="width: 200px"
          @input="onSearchInput"
          @clear="clearSearch"
        />
      </div>
      </template>
    </UiToolbar>

    <div class="projects-body">
      <DegradedBanner v-if="loadError" title="项目读取失败" :reason="loadError" :dismissible="false" @retry="load" />
      <SkeletonCard v-if="loading && !personalProjects.length" :rows="3" />
      <!-- 非案件项目 -->
      <section class="proj-section">
        <div class="section-head ui-row">
          <span class="section-title">非案件项目</span>
          <el-button size="small" type="primary" text @click="startCreate">
            <el-icon><Plus /></el-icon> 新建
          </el-button>
        </div>

        <!-- 新建行 -->
        <div v-if="creating" class="proj-create">
          <el-input
            ref="createInputRef"
            v-model="createForm.name"
            placeholder="项目名称（如：常年顾问、尽调、专利组合）"
            @keyup.enter="saveCreate"
          />
          <!-- description 字段原先只在 createForm 里躺着、没有任何输入框，
               于是它永远是 ''、`|| null` 恒成立。后端 create_personal_project
               是收 description 的，行模板也渲染 p.description，补上输入框。 -->
          <el-input
            v-model="createForm.description"
            type="textarea"
            :autosize="{ minRows: 1, maxRows: 3 }"
            placeholder="备注（可选）：这个项目要达成什么"
            class="proj-create-desc"
          />
          <div class="proj-create-actions">
            <el-button :loading="saving" type="primary" @click="saveCreate">创建</el-button>
            <el-button :disabled="saving" @click="cancelCreate">取消</el-button>
          </div>
        </div>

        <div v-if="personalProjects.length" class="proj-list">
          <div
            v-for="p in personalProjects"
            :key="p.id"
            class="proj-row"
            data-kind="personal"
            :class="{ 'is-highlighted': highlightId === p.id }" @contextmenu="$event.preventDefault(); !editingId && showContextMenu($event, p.name, [{ label: '编辑项目', disabled: mutating, run: () => startEdit(p) }, { label: '删除项目', danger: true, disabled: mutating, run: () => removeProject(p) }])">
            <template v-if="editingId === p.id">
              <el-input v-model="editName" size="small" @keyup.enter="saveEdit(p)" @keyup.esc="editingId = null" />
              <div class="row-actions">
                <el-button size="small" type="primary" text :disabled="mutating" @click="saveEdit(p)">保存</el-button>
                <el-button size="small" text @click="editingId = null">取消</el-button>
              </div>
            </template>
            <template v-else>
              <span class="proj-dot personal" />
              <UiTruncate class="proj-name" :text="p.name" />
              <span v-if="p.description" class="proj-desc ui-text--caption ui-truncate">{{ p.description }}</span>
              <UiPill>{{ statusLabel(p.status) }}</UiPill>
              <div class="row-actions">
                <el-button size="small" text :disabled="mutating" :aria-label="`编辑项目 ${p.name}`" @click="startEdit(p)"><el-icon><Edit /></el-icon></el-button>
                <el-button size="small" text type="danger" :disabled="mutating" :aria-label="`删除项目 ${p.name}`" @click="removeProject(p)">
                  <el-icon><Delete /></el-icon>
                </el-button>
              </div>
            </template>
          </div>
        </div>
        <EmptyState
          v-else-if="!loading && !creating && !loadError"
          type="custom"
          :title="searchQuery ? '没有匹配的项目' : '还没有非案件项目'"
          description="用于承载非诉、顾问、研究或个人长期事项；诉讼和争议案件仍在案件模块管理。"
          :action-text="searchQuery ? '清除搜索' : '新建项目'"
          @action="searchQuery ? clearSearch() : startCreate()"
        />
      </section>
    </div>
  </div>
  <ContextMenu v-bind="contextMenu" @close="contextMenu.open = false" />
</template>

<script setup>
import UiToolbar from "../../../shared/ui/UiToolbar.vue"
import UiPill from "../../../shared/ui/UiPill.vue"
import UiTruncate from "../../../shared/ui/UiTruncate.vue"
import DegradedBanner from "../../../shared/components/DegradedBanner.vue"
import SkeletonCard from "../../../shared/components/SkeletonCard.vue"
import ContextMenu from "../../../shared/components/ContextMenu.vue"
import { useContextActions } from "../../../shared/composables/useContextActions"
const { contextMenu, showContextMenu } = useContextActions()

import { ref, computed, onMounted, onUnmounted, nextTick } from 'vue'
import { useRoute } from 'vue-router'
import { ElMessage, ElMessageBox } from 'element-plus'
import { Plus, Edit, Delete } from '../../../shared/icons'
import { casyContext } from '../../../core/plugin/context'
import EmptyState from '../../../shared/components/EmptyState.vue'

const projects = ref([])
const loading = ref(false)
const loadError = ref('')
const mutating = ref(false)
let loadRevision = 0
const searchQuery = ref('')

const creating = ref(false)
const createForm = ref({ name: '', description: '' })
const createInputRef = ref(null)
const saving = ref(false)

const editingId = ref(null)
const editName = ref('')

// 深链高亮：/projects?select=<id>。
// 修前 GlobalSearch 的项目结果 route 写的是 '/projects'（不带 id、不带 query），
// 而本视图一行 route 代码都没有——用户在 ⌘K 里选中一个具体项目，面板关掉，
// 落在**完整的未筛选列表**上，没有任何提示说他选的是哪一条，只能自己在列表里重新扫。
// 这是 ⌘K 七个结果类型里唯一丢掉目标身份的一类。
const route = useRoute()
const highlightId = ref('')
let highlightTimer = null

const personalProjects = computed(() => projects.value.filter(p => p.kind === 'personal'))

function statusLabel(s) {
  const map = { active: '进行中', paused: '暂停', done: '已完成', archived: '已归档' }
  return map[s] || s || ''
}

/**
 * 读取列表。原来没有 try/catch：`loading.value = true` 设在第一个 await 之前，
 * 而 main.js 是不等 `initializePluginSystem()` 就 `app.mount()` 的
 * （src/main.js:61-69）。在这个窗口里深链到 /projects 时
 * `casyContext.projects` 还是 undefined（context.ts:126-134 的 Proxy 对
 * 缺失服务返回 undefined，不抛），于是 load() 的 promise 被 TypeError 拒绝，
 * onMounted 不接 → loading 永真 → SkeletonCard 一直转，
 * 而 DegradedBanner 要等 loadError 才渲染，用户没有任何重试入口。
 * 现在：请求序号照旧（过期响应不得写状态），外加 try/catch/finally。
 */
async function load() {
  const request = ++loadRevision
  loading.value = true
  loadError.value = ''
  try {
    const result = await casyContext.projects.list(searchQuery.value.trim() || undefined)
    if (request !== loadRevision) return
    if (result.ok) {
      projects.value = result.data || []
      // 正在编辑的行可能被搜索结果滤掉。原来 editingId 会一直留着，
      // 等用户改回去之后那行又带着旧的 editName 回到编辑态。
      if (editingId.value && !projects.value.some(item => item.id === editingId.value)) editingId.value = null
      applyRouteHighlight()
    }
    else loadError.value = result.error || '加载项目失败'
  } catch (error) {
    if (request !== loadRevision) return
    loadError.value = error instanceof Error ? error.message : '加载项目失败'
  } finally {
    if (request === loadRevision) loading.value = false
  }
}

/** 读取 route.query.select，命中就高亮并滚到可见处（几秒后撤掉，不当常驻底色） */
function applyRouteHighlight() {
  const id = route.query.select
  highlightId.value = typeof id === 'string' ? id : ''
  if (!highlightId.value) return
  if (highlightTimer) clearTimeout(highlightTimer)
  void nextTick(() => {
    document.querySelector('.proj-row.is-highlighted')?.scrollIntoView({ block: 'nearest' })
  })
  highlightTimer = setTimeout(() => { highlightId.value = ''; highlightTimer = null }, 4000)
}

/** 搜索框每敲一下就是一次 IPC。原来 @input="load" 完全没有防抖，
 *  后端 list_projects 也没有 kind 过滤（WHERE 只有 name LIKE），
 *  于是每一次按键都会把 legal 镜像行也序列化过来、再在前端丢掉
 *  （personalProjects 过滤）。庭审密集的库上这是实打实的往返和载荷。 */
const SEARCH_DEBOUNCE_MS = 200
let searchTimer = null
function onSearchInput() {
  if (searchTimer) clearTimeout(searchTimer)
  searchTimer = setTimeout(() => { searchTimer = null; load() }, SEARCH_DEBOUNCE_MS)
}
function clearSearch() {
  if (searchTimer) { clearTimeout(searchTimer); searchTimer = null }
  if (!searchQuery.value) return
  searchQuery.value = ''
  load()
}

async function startCreate() {
  // 原来取消/重新打开都带着上一次输入的 name（createForm 从不重置），
  // 而 description 字段压根没有输入框——它永远是 ''，第 149 行的
  // `|| null` 因此恒成立。
  createForm.value = { name: '', description: '' }
  creating.value = true
  await nextTick()
  createInputRef.value?.focus?.()
}

function cancelCreate() {
  createForm.value = { name: '', description: '' }
  creating.value = false
}

async function saveCreate() {
  if (saving.value) return
  const name = createForm.value.name.trim()
  if (!name) {
    ElMessage.warning('请输入项目名称')
    return
  }
  saving.value = true
  const result = await casyContext.projects.createPersonal({
    name,
    description: createForm.value.description.trim() || null,
  })
  saving.value = false
  if (result.ok) {
    ElMessage.success(`已创建「${name}」`)
    createForm.value.name = ''
    creating.value = false
    await load()
  } else {
    ElMessage.error(result.error || '创建失败')
  }
}

function startEdit(p) {
  editingId.value = p.id
  editName.value = p.name
}

async function saveEdit(p) {
  if (mutating.value) return
  const name = editName.value.trim()
  if (!name) {
    ElMessage.warning('名称不能为空')
    return
  }
  mutating.value = true
  // ⚠️ 必须整组提交，不能只发 { name }。
  // 后端 update_personal_project 的 SQL 里 description = ?2 和 area_id = ?4
  // 是**直接赋值**（name/status/color 才是 COALESCE 保留语义），值取自
  // data["description"].as_str()——缺这个 key 就是 Value::Null → None →
  // 绑定成 SQL NULL。所以只发 name 会把描述和领域一起清空，
  // 且没有任何提示、没有撤销。
  // 这正是 areas.rs:47-49 记录过的同一个坑（"前端须整组提交"），
  // AreasDialog.vue 也是这么绕的。
  const current = projects.value.find(item => item.id === p.id)
  const result = await casyContext.projects.updatePersonal(p.id, {
    name,
    description: current?.description ?? null,
    status: current?.status ?? 'active',
    areaId: current?.areaId ?? null,
    color: current?.color ?? null,
  })
  mutating.value = false
  if (result.ok) {
    editingId.value = null
    await load()
  } else {
    ElMessage.error(result.error || '保存失败')
  }
}

async function removeProject(p) {
  if (mutating.value) return
  // 原来 `catch { return }` 把"用户取消"和"对话框本身失败了"混成一码——
  // 后者同样静默，用户点了删除什么都没发生，也没有任何提示。
  let confirmed = false
  try {
    await ElMessageBox.confirm(`删除项目「${p.name}」？删除后不可恢复。`, '删除项目', { type: 'warning', confirmButtonText: '删除项目', cancelButtonText: '取消' })
    confirmed = true
  } catch (error) {
    // Element Plus 的取消/关闭走 reject('cancel' | 'close')，那才是用户主动放弃
    if (error === 'cancel' || error === 'close') return
    ElMessage.error('删除确认未能打开，请重试')
    return
  }
  if (!confirmed) return
  if (mutating.value) return
  mutating.value = true
  const result = await casyContext.projects.remove(p.id)
  mutating.value = false
  if (result.ok) {
    ElMessage.success(`已删除「${p.name}」`)
    await load()
  } else {
    // 后端确实有一道"仍有未完成任务"的保护（projects.rs:198-208），
    // 但它数的是 tasks.case_id = 项目 id，而 tasks 只有 case_id、
    // 没有 project_id 列（schema.rs:217），本阶段没有任何任务能挂到
    // 个人项目上——所以这道保护目前不可达。文案不再承诺它，
    // 但错误照旧透出：哪天真挂上了，用户看到的还是后端那句话。
    ElMessage.warning(result.error || '删除失败')
  }
}

onMounted(() => {
  load()
})
// 防抖定时器不能跨卸载存活
onUnmounted(() => { if (searchTimer) clearTimeout(searchTimer); if (highlightTimer) clearTimeout(highlightTimer) })
</script>

<style scoped>
.projects-page {
  padding: 20px 24px;
  max-width: 860px;
  margin: 0 auto;
}
.toolbar {
  margin-bottom: 18px;
}
.toolbar-left h3 {
  margin: 0;
  font-size: 17px;
}
.shortcut-hint {
  font-size: 12px;
  color: var(--c-text-secondary);
  margin-left: 10px;
}

.proj-section { margin-bottom: 28px; }
.section-head {
  gap: 10px;
  align-items: baseline;
  margin-bottom: 8px;
}
.section-title { font-size: 14px; font-weight: 600; color: var(--c-text); }
.section-note { font-size: 12px; color: var(--c-text-secondary); }

.proj-create {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 8px 0;
}
.proj-create-desc { width: 100%; }
.proj-create-actions { display: flex; gap: 8px; }

.proj-list {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: 8px;
  overflow: hidden;
}
.proj-row {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 14px;
  border-bottom: 1px solid var(--c-border-lighter);
  transition: background var(--motion-fast) var(--ease-out);
}
.proj-row:last-child { border-bottom: none; }
.proj-row:hover { background: var(--c-bg-subtle); }
/* 深链高亮（/projects?select=<id>）：4 秒后自动撤掉，不当常驻底色 */
.proj-row.is-highlighted { background: var(--c-primary-light); box-shadow: inset 3px 0 0 var(--c-primary); }
.proj-row { transition: background var(--motion-fast) var(--ease-out); }
.proj-row:hover .row-actions { opacity: 1; }

.proj-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  flex-shrink: 0;
}
.proj-dot.personal { background: var(--c-success); }
.proj-dot.legal { background: var(--c-info); }
.proj-name { font-size: 14px; color: var(--c-text); }

.row-actions {
  display: flex;
  gap: 2px;
  opacity: 1;
  transition: opacity var(--motion-fast) var(--ease-out);
}

.proj-empty {
  padding: 22px 14px;
  border: 1px dashed var(--c-border);
  border-radius: 8px;
  font-size: 13px;
  color: var(--c-text-secondary);
  line-height: 1.7;
  background: var(--c-bg-subtle);
}
@media(max-width: 900px){.toolbar{align-items:flex-start;flex-direction:column;gap:12px}.proj-row{flex-wrap:wrap}.proj-create{flex-wrap:wrap}.shortcut-hint{margin-left:0}.toolbar-right,.toolbar-right .el-input{width:100%!important}}
</style>
