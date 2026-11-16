<script setup>
import { ref, onMounted, computed } from 'vue'
import { useFormBaseline } from '../../../composables/useFormBaseline'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'
import { confirmAction } from '../../../shared/composables/useConfirmAction'
import { Plus, Lock, Edit, Delete, Top, Bottom } from '../../../shared/icons'
import EmptyState from '../../../shared/components/EmptyState.vue'

const templates = ref([])
const loading = ref(false)
const selectedTemplate = ref(null)
const editingTemplate = ref(null)
const showEditor = ref(false)
const isNewTemplate = ref(false)

// 文件命名设置
// 键名必须是 camelCase：FolderNamingSettingsInput 带 rename_all="camelCase"，
// 而 Rust 字段本身是 snake_case，所以线上名字是 folderNamingDateFormat 这种。
// 原来照字段名写成了 folder_naming_date_format，serde 一个都匹配不上，
// 三个 Option 全是 None → 保存循环逐个跳过 → 命令返回 Ok(())，
// 界面照样弹"命名设置已保存"，而库里一个字都没改；读回来也永远是 undefined，
// 输入框里显示的只是硬编码的默认值。整个"文件命名规则"表单是个死控件。
const namingSettings = ref({
  folderNamingDateFormat: 'YYYY-MM-DD',
  folderNamingCaseNoFormat: '{case_no}_{short_id}',
  folderNamingFileFormat: '{date}_{category}_{case_no}_{hash}.{ext}',
})
const namingSaving = ref(false)
const templateSaving = ref(false)
const loadError = ref('')
// 读失败必须单独占一个状态。修前 loadNamingSettings() 失败时什么都不说：
// 三个输入框里显示的是 ref 里的硬编码默认值（YYYY-MM-DD / {case_no}_{short_id} /
// {date}_{category}_{case_no}_{hash}.{ext}），用户改一个字段点保存，
// saveFolderNamingSettings 就把另外两个**默认值**一起写进库——
// 真实配置是 YYYY/MM/DD 的话，它被静默改成 YYYY-MM-DD，且没有任何提示。
// 与 DocumentEngineSettings 的 ocrLoadError 同一个坑、同一套解法。
const namingLoadError = ref('')
const namingDraft = useFormBaseline('文件命名设置', () => namingSettings.value, () => namingSaving.value)
const templateDraft = useFormBaseline('文件夹模板', () => showEditor.value ? editingTemplate.value : null, () => templateSaving.value)
async function closeTemplate() { if (await templateDraft.canLeave()) { showEditor.value = false; templateDraft.markSaved() } }


const caseTypeOptions = [
  { value: 'litigation', label: '诉讼案件' },
  { value: 'patent', label: '专利案件' },
  { value: 'trademark', label: '商标案件' },
  { value: 'consultation', label: '咨询/其他' },
]

async function loadTemplates() {
  loading.value = true
  loadError.value = ''
  try {
    const result = await casyContext.settings.folderTemplates()
    if (result.ok) {
      templates.value = result.data || []
    } else {
    // 失败不能静默：自定义模板列表空着时，页面看起来就是"你没有自定义模板"，
    // 而用户的模板还在库里。loading 也从来没被模板读过，所以连转圈都没有。
      templates.value = []
      loadError.value = result.error || '模板加载失败'
    }
  } catch (error) {
    templates.value = []
    loadError.value = String(error) || '模板加载失败'
  } finally {
    loading.value = false
  }
}

async function loadNamingSettings() {
  // casyContext.settings 解析成 undefined 时（插件 Proxy 的 get 落到
  // Reflect.get -> undefined，不抛错），读 .folderNamingSettings 就是一次同步
  // TypeError -> rejected promise 没人接。两个 loader 都在 onMounted 的
  // Promise.all 里被调用，那个数组自身也没有兜底，整页加载路径一起死。
  try {
    const snapshot = JSON.stringify(namingSettings.value)
    const result = await casyContext.settings.folderNamingSettings()
    if (result.ok && result.data && JSON.stringify(namingSettings.value) === snapshot) {
      namingSettings.value = {
        folderNamingDateFormat: result.data.folderNamingDateFormat || 'YYYY-MM-DD',
        folderNamingCaseNoFormat: result.data.folderNamingCaseNoFormat || '{case_no}_{short_id}',
        folderNamingFileFormat: result.data.folderNamingFileFormat || '{date}_{category}_{case_no}_{hash}.{ext}',
      }
      namingLoadError.value = ''
      namingDraft.markSaved()
    } else if (!result.ok) {
      namingLoadError.value = result.error || '命名设置读取失败'
    }
    // result.ok 但 data 为空：不报错也不覆盖（用户可能已经在输入框里打字，
    // snapshot 比较就是为这个存在的）。
  } catch (error) {
    namingLoadError.value = String(error) || '命名设置读取失败'
  }
}

onMounted(async () => {
  await Promise.all([loadTemplates(), loadNamingSettings()])
})

function selectTemplate(tpl) {
  selectedTemplate.value = tpl
}

async function startNewTemplate() {
  if (!(await templateDraft.canLeave())) return
  editingTemplate.value = {
    id: '',
    name: '',
    caseType: 'litigation',
    isBuiltin: 0,
    directories: [
      { id: '01', name: '材料一', desc: '描述' },
    ],
  }
  isNewTemplate.value = true
  showEditor.value = true
  templateDraft.markSaved()
}

async function startEditTemplate(tpl) {
  if (!(await templateDraft.canLeave())) return
  editingTemplate.value = JSON.parse(JSON.stringify(tpl))
  isNewTemplate.value = false
  showEditor.value = true
  templateDraft.markSaved()
}

function addDirectory() {
  if (!editingTemplate.value) return
  const dirs = editingTemplate.value.directories
  const nextNum = String(dirs.length + 1).padStart(2, '0')
  dirs.push({ id: nextNum, name: '新目录', desc: '' })
}

function removeDirectory(index) {
  if (!editingTemplate.value) return
  editingTemplate.value.directories.splice(index, 1)
  // 重新编号
  editingTemplate.value.directories.forEach((d, i) => {
    d.id = String(i + 1).padStart(2, '0')
  })
}

function moveDirectory(index, direction) {
  const dirs = editingTemplate.value.directories
  const target = index + direction
  if (target < 0 || target >= dirs.length) return
  const temp = dirs[index]
  dirs[index] = dirs[target]
  dirs[target] = temp
  // 重新编号
  dirs.forEach((d, i) => {
    d.id = String(i + 1).padStart(2, '0')
  })
}

async function saveTemplate() {
  if (templateSaving.value) return
  if (!editingTemplate.value) return
  if (!editingTemplate.value.name.trim()) {
    ElMessage.warning('请输入模板名称')
    return
  }
  templateSaving.value = true
  try {
  // 新建时必须把 id 送成 null，不能送 ''。后端是 `data.id.unwrap_or_else(|| 生成 UUID)`，
  // Some("") 会让 unwrap_or_else 不执行，行以空主键落库；第二个新模板再保存就命中
  // ON CONFLICT(id) DO UPDATE，把第一个模板静默覆盖掉——用户建两个模板，
  // 库里只剩一个，而且两个模板的 :key 还撞在一起。
  const payload = JSON.parse(JSON.stringify(editingTemplate.value))
  if (isNewTemplate.value) payload.id = null
  const result = await casyContext.settings.saveFolderTemplate(payload)
  if (result.ok) {
    ElMessage.success(isNewTemplate.value ? '模板已创建' : '模板已保存')
    showEditor.value = false
    templateDraft.markSaved()
    await loadTemplates()
  } else {
    ElMessage.error(result.error || '保存失败')
  }
  } catch (error) { ElMessage.error(String(error)) } finally { templateSaving.value = false }
}

async function deleteTemplate(tpl) {
  if (tpl.isBuiltin) {
    ElMessage.warning('不能删除内置模板')
    return
  }
  // 注释写着"用户取消：属预期"，但裸 catch 把确认框没能打开也一并吞了。
  if (!await confirmAction(`确定删除模板「${tpl.name}」？`, '删除确认', {
    type: 'warning', failureHint: '删除确认未能打开，请重试',
  })) return
  const result = await casyContext.settings.deleteFolderTemplate(tpl.id)
  if (result.ok) {
    ElMessage.success('模板已删除')
    if (selectedTemplate.value?.id === tpl.id) {
      selectedTemplate.value = null
    }
    await loadTemplates()
  } else {
    ElMessage.error(result.error || '删除失败')
  }
}

async function saveNamingSettings() {
  if (namingSaving.value) return
  if (namingLoadError.value) {
    // 读失败时表单里是默认值，保存等于拿默认值覆盖真实配置
    ElMessage.error('命名设置尚未读取成功，不能保存')
    return
  }
  const snapshot = { ...namingSettings.value }
  namingSaving.value = true
  try {
    const result = await casyContext.settings.saveFolderNamingSettings(snapshot)
    if (!result.ok) throw new Error(result.error || '保存失败')
    namingDraft.markSaved(snapshot)
    ElMessage.success('命名设置已保存')
  } catch (error) { ElMessage.error(String(error)) }
  finally { namingSaving.value = false }
}

const builtinTemplates = computed(() => templates.value.filter(t => t.isBuiltin))
const customTemplates = computed(() => templates.value.filter(t => !t.isBuiltin))
</script>

<template>
  <div class="folder-template-settings">
    <h3>文件夹模板管理</h3>
    <p class="desc">配置案件文件夹的子目录结构模板。内置模板不可编辑，可创建自定义模板。</p>

    <el-row :gutter="20">
      <!-- 模板列表 -->
      <!-- 修前只有 :span="10" / :span="14"。设置页在窄窗（<768px）下左栏只剩
           约 190px：模板名 + "N 目录" tag + 两个图标按钮挤在一行，
           而右栏约 270px 里躺着 .dir-row（150px 定宽输入 + flex 输入 + 3 个按钮）
           —— 必然横向溢出，整块设置页出现滚动条。
           与 DocumentGenView 同一套断点。 -->
      <el-col :xs="24" :sm="24" :md="10">
        <div class="template-list">
          <div class="list-header ui-row ui-row--between">
            <span>模板列表</span>
            <el-button type="primary" size="small" @click="startNewTemplate">
              <el-icon><Plus /></el-icon> 新建
            </el-button>
          </div>

          <el-alert
            v-if="loadError"
            :title="loadError"
            type="error"
            :closable="false"
            show-icon
            class="list-error"
          >
            <el-button size="small" text type="primary" @click="loadTemplates">重新加载</el-button>
          </el-alert>

          <div v-loading="loading" class="list-section">
            <div class="section-label">内置模板</div>
            <div
              v-for="tpl in builtinTemplates"
              :key="tpl.id"
              class="template-item ui-row"
              :class="{ active: selectedTemplate?.id === tpl.id }"
              role="button"
              tabindex="0"
              :aria-label="`选择模板 ${tpl.name}`"
              :aria-pressed="selectedTemplate?.id === tpl.id"
              @click="selectTemplate(tpl)"
              @keydown.enter.prevent="selectTemplate(tpl)"
              @keydown.space.prevent="selectTemplate(tpl)"
            >
              <el-icon><Lock /></el-icon>
              <span class="tpl-name">{{ tpl.name }}</span>
              <el-tag size="small" type="info">{{ tpl.directories?.length || 0 }} 目录</el-tag>
            </div>
          </div>

          <div class="list-section" v-if="customTemplates.length">
            <div class="section-label">自定义模板</div>
            <div
              v-for="tpl in customTemplates"
              :key="tpl.id"
              class="template-item ui-row"
              :class="{ active: selectedTemplate?.id === tpl.id }"
              role="button"
              tabindex="0"
              :aria-label="`选择模板 ${tpl.name}`"
              :aria-pressed="selectedTemplate?.id === tpl.id"
              @click="selectTemplate(tpl)"
              @keydown.enter.prevent="selectTemplate(tpl)"
              @keydown.space.prevent="selectTemplate(tpl)"
            >
              <span class="tpl-name">{{ tpl.name }}</span>
              <el-tag size="small" type="success">{{ tpl.directories?.length || 0 }} 目录</el-tag>
              <div class="tpl-actions">
                <el-button link size="small" @click.stop="startEditTemplate(tpl)">
                  <el-icon><Edit /></el-icon>
                </el-button>
                <el-button link size="small" type="danger" @click.stop="deleteTemplate(tpl)">
                  <el-icon><Delete /></el-icon>
                </el-button>
              </div>
            </div>
          </div>
        </div>
      </el-col>

      <!-- 预览 / 编辑 -->
      <el-col :xs="24" :sm="24" :md="14">
        <!-- 编辑器 -->
        <div v-if="showEditor && editingTemplate" class="template-editor" :inert="templateSaving || undefined">
          <div class="editor-header ui-row ui-row--between">
            <h4>{{ isNewTemplate ? '新建模板' : '编辑模板' }}</h4>
            <div>
              <el-button size="small" @click="closeTemplate" :disabled="templateSaving">取消</el-button>
              <el-button type="primary" size="small" :loading="templateSaving" @click="saveTemplate">保存</el-button>
            </div>
          </div>

          <el-form label-width="80px" size="small">
            <el-form-item label="名称">
              <el-input v-model="editingTemplate.name" placeholder="模板名称" />
            </el-form-item>
            <el-form-item label="类型">
              <el-select v-model="editingTemplate.caseType">
                <el-option
                  v-for="opt in caseTypeOptions"
                  :key="opt.value"
                  :label="opt.label"
                  :value="opt.value"
                />
              </el-select>
            </el-form-item>
          </el-form>

          <div class="dir-editor">
            <div class="dir-header">
              <span>目录列表</span>
              <div class="ui-row" style="gap:8px">
                <!-- X6：即时预览（对标 OA 流水号规则的实时预览）——不保存就能看到新案件的卷宗长什么样 -->
                <span v-if="editingTemplate.directories.length" class="dir-count">{{ editingTemplate.directories.length }} 个目录</span>
                <el-button size="small" @click="addDirectory">添加目录</el-button>
              </div>
            </div>
            <div
              v-for="(dir, index) in editingTemplate.directories"
              :key="index"
              class="dir-row"
            >
              <span class="dir-id">{{ dir.id }}</span>
              <el-input
                v-model="dir.name"
                size="small"
                class="dir-name-input"
                placeholder="目录名"
              />
              <el-input
                v-model="dir.desc"
                size="small"
                class="dir-desc-input"
                placeholder="描述（可选）"
              />
              <div class="dir-btns">
                <el-button link size="small" :disabled="index === 0" @click="moveDirectory(index, -1)">
                  <el-icon><Top /></el-icon>
                </el-button>
                <el-button link size="small" :disabled="index === editingTemplate.directories.length - 1" @click="moveDirectory(index, 1)">
                  <el-icon><Bottom /></el-icon>
                </el-button>
                <el-button link size="small" type="danger" @click="removeDirectory(index)">
                  <el-icon><Delete /></el-icon>
                </el-button>
              </div>
            </div>
          </div>

          <!-- X6：卷宗结构即时预览（随编辑实时更新，无需保存） -->
          <div class="dir-preview">
            <span class="preview-label">新案件卷宗预览</span>
            <ol v-if="editingTemplate.directories.length" class="preview-tree">
              <li v-for="(dir, index) in editingTemplate.directories" :key="index">
                <span class="preview-dir">{{ dir.id }}_{{ dir.name || '未命名' }}</span>
                <span v-if="dir.desc" class="preview-desc">{{ dir.desc }}</span>
              </li>
            </ol>
            <p v-else class="preview-empty">还没有目录，新建案件时只会建卷宗根目录。</p>
            <p class="preview-note">目录描述会显示在卷宗的文件夹选择器里（见卷宗页的目录用途说明）。</p>
          </div>
        </div>

        <!-- 预览 -->
        <div v-else-if="selectedTemplate" class="template-preview">
          <div class="preview-header ui-row ui-row--between">
            <h4>{{ selectedTemplate.name }}</h4>
            <el-tag v-if="selectedTemplate.isBuiltin" size="small" type="info">内置</el-tag>
            <el-button
              v-else
              size="small"
              type="primary"
              @click="startEditTemplate(selectedTemplate)"
            >编辑</el-button>
          </div>
          <p class="preview-type">类型: {{ caseTypeOptions.find(o => o.value === selectedTemplate.caseType)?.label || selectedTemplate.caseType }}</p>
          <div class="dir-list ui-col ui-col--tight">
            <div
              v-for="dir in selectedTemplate.directories"
              :key="dir.id"
              class="dir-item"
            >
              <span class="dir-id">{{ dir.id }}</span>
              <span class="dir-name">{{ dir.name }}</span>
              <span class="dir-desc" v-if="dir.desc">{{ dir.desc }}</span>
            </div>
          </div>
        </div>

        <!-- 空状态 -->
        <div v-else class="empty-preview">
          <EmptyState type="custom" compact hide-action title="选择模板查看或点击新建" />
        </div>
      </el-col>
    </el-row>

    <!-- 文件命名设置 -->
    <el-divider />
    <h3>文件命名规则</h3>
    <p class="desc">配置文件归档时的命名格式。支持变量: {date}, {category}, {case_no}, {hash}, {ext}</p>

    <el-alert
      v-if="namingLoadError"
      :title="namingLoadError"
      type="error"
      :closable="false"
      show-icon
      class="list-error"
    >
      <el-button size="small" text type="primary" @click="loadNamingSettings">重新读取</el-button>
    </el-alert>

    <el-form label-width="100px" size="small" class="naming-form">
      <el-form-item label="日期格式">
        <el-input v-model="namingSettings.folderNamingDateFormat" placeholder="YYYY-MM-DD" />
      </el-form-item>
      <el-form-item label="案号格式">
        <el-input v-model="namingSettings.folderNamingCaseNoFormat" placeholder="{case_no}_{short_id}" />
      </el-form-item>
      <el-form-item label="文件名格式">
        <el-input v-model="namingSettings.folderNamingFileFormat" placeholder="{date}_{category}_{case_no}_{hash}.{ext}" />
      </el-form-item>
      <el-form-item>
        <el-button type="primary" :loading="namingSaving" :disabled="!!namingLoadError" @click="saveNamingSettings">
          保存命名设置
        </el-button>
      </el-form-item>
    </el-form>
  </div>
</template>

<style scoped>
.folder-template-settings {
  max-width: 900px;
}

.folder-template-settings h3 {
  margin: 0 0 4px;
  font-size: 16px;
  font-weight: 600;
}

.desc {
  color: var(--gray-400);
  font-size: 13px;
  margin: 0 0 16px;
}

.list-error {
  margin: 0 0 12px;
}
.template-list {
  border: 1px solid var(--c-border);
  border-radius: 8px;
  overflow: hidden;
}

.list-header {
  padding: 10px 12px;
  background: var(--gray-50);
  font-weight: 600;
  font-size: 14px;
}

/* 修前 background: #fafafa + border-top: 1px solid #ebeef5。
   列表底色是 var(--c-bg-card)，三套暗色主题下这一条是横贯列表的纯白带，
   #ebeef5 则是一道亮灰发丝线。 */
.section-label {
  padding: 6px 12px;
  font-size: 12px;
  color: var(--c-text-secondary);
  background: var(--c-bg-subtle);
  border-top: 1px solid var(--c-border);
}

/* 修前 border-top: 1px solid #f0f0f0、active 背景 #ecf5ff。
   #ecf5ff 是三套暗色主题里的一块近白底板：选中一行模板时，
   整行亮得盖过 --c-text，条目名直接读不出来。 */
.template-item {
  gap: 8px;
  padding: 8px 12px;
  cursor: pointer;
  transition:
    background var(--motion-fast) var(--ease-out),
    border-color var(--motion-fast) var(--ease-out);
  border-top: 1px solid var(--c-border-light);
}

.template-item:hover {
  background: var(--c-bg-hover);
}

.template-item.active {
  background: var(--c-primary-light);
}

/* <button> 化之后的焦点环：暗色主题下浏览器默认 outline 几乎看不见 */
.template-item:focus-visible {
  outline: 2px solid var(--c-primary);
  outline-offset: -2px;
}

.template-item:active {
  background: var(--c-primary-soft);
}

.tpl-name {
  flex: 1;
  font-size: 13px;
}

.tpl-actions {
  display: flex;
  gap: 2px;
}

.template-preview,
.template-editor {
  border: 1px solid var(--c-border);
  border-radius: 8px;
  padding: 16px;
}

.preview-header,
.editor-header {
  margin-bottom: 12px;
}

.preview-header h4,
.editor-header h4 {
  margin: 0;
  font-size: 15px;
}

.preview-type {
  color: var(--gray-400);
  font-size: 13px;
  margin: 0 0 12px;
}

.dir-list {
  gap: 4px;
}

.dir-item {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 6px 10px;
  background: var(--c-bg-subtle);
  border-radius: 4px;
  font-size: 13px;
}

.dir-id {
  color: var(--c-text-secondary);
  /* 修前 font-family: monospace：绕过了全站统一的 --font-mono，
     中文字形在 monospace 回退链上会掉进系统默认字体 */
  font-family: var(--font-mono);
  min-width: 24px;
}

.dir-name {
  font-weight: 500;
}

.dir-desc {
  color: var(--gray-400);
  font-size: 12px;
}

.dir-editor {
  margin-top: 12px;
}

.dir-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  margin-bottom: 8px;
  font-size: 13px;
  font-weight: 600;
}

/* 修前三个控件一条直线：定宽 150px 的名称输入 + flex 描述输入 + 3 个按钮。
   右栏在窄窗下只有约 270px，必溢出。 */
.dir-row {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  margin-bottom: 6px;
}

.dir-name-input {
  width: 150px;
}

.dir-desc-input {
  flex: 1;
  min-width: 140px;
}

@media (max-width: 768px) {
  .dir-name-input { width: 100%; }
  .dir-desc-input { flex: none; width: 100%; }
}

.dir-btns {
  display: flex;
  gap: 0;
}

.empty-preview {
  display: flex;
  align-items: center;
  justify-content: center;
  min-height: 200px;
  border: 1px solid var(--c-border);
  border-radius: 8px;
}

.naming-form {
  max-width: 500px;
}
.dir-count { font-size: 12px; color: var(--c-text-secondary); }
.dir-preview { margin-top: 12px; padding: 10px 12px; border: 1px solid var(--c-border-light); border-radius: 6px; background: var(--c-bg-subtle); }
.dir-preview .preview-label { display: block; margin-bottom: 6px; font-size: 11px; color: var(--c-text-secondary); }
.preview-tree { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 3px; }
.preview-tree li { display: flex; align-items: baseline; gap: 8px; font-size: 12px; }
.preview-tree .preview-dir { font-family: var(--font-mono, monospace); color: var(--c-text); }
.preview-tree .preview-desc { font-size: 11px; color: var(--c-text-secondary); }
.preview-empty, .preview-note { margin: 0; font-size: 11px; color: var(--c-text-secondary); line-height: 1.6; }
.preview-note { margin-top: 6px; }
</style>
