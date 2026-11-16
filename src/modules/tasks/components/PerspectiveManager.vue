<template>
  <div class="perspective-manager">
    <!-- 创建/编辑透视对话框 -->
    <el-dialog
      v-model="dialogVisible"
      :title="editingPerspective ? '编辑透视' : '创建透视'"
      width="500px"
      append-to-body
    >
      <el-form :model="formData" label-width="80px">
        <el-form-item label="名称" required>
          <el-input v-model="formData.name" placeholder="如：本周紧急任务" />
        </el-form-item>
        
        <el-form-item label="图标">
          <el-input v-model="formData.icon" placeholder="图标标识 (如 Files, Folder)" style="width: 200px" />
        </el-form-item>
        
        <el-form-item label="颜色">
          <el-color-picker v-model="formData.color" />
        </el-form-item>

        <el-divider content-position="left">过滤条件</el-divider>

        <el-form-item label="任务类型">
          <el-select v-model="formData.filters.taskType" clearable placeholder="不限">
            <el-option label="行动" value="action" />
            <el-option label="等待" value="waiting" />
            <el-option label="委派" value="delegated" />
            <el-option label="某天" value="someday" />
          </el-select>
        </el-form-item>

        <el-form-item label="优先级">
          <el-select v-model="formData.filters.priority" clearable placeholder="不限">
            <el-option label="重要紧急" value="urgent_important" />
            <el-option label="重要不紧急" value="important" />
            <el-option label="紧急不重要" value="urgent" />
            <el-option label="普通" value="normal" />
          </el-select>
        </el-form-item>

        <el-form-item label="上下文">
          <el-select v-model="formData.filters.context" clearable placeholder="不限">
            <el-option label="@办公室" value="office" />
            <el-option label="@电话" value="phone" />
            <el-option label="@法院" value="court" />
            <el-option label="@电脑" value="computer" />
            <el-option label="@外出" value="outside" />
          </el-select>
        </el-form-item>

        <el-form-item label="日期范围">
          <el-select v-model="formData.filters.dateRange" clearable placeholder="不限">
            <el-option label="已逾期" value="overdue" />
            <el-option label="今天" value="today" />
            <el-option label="本周" value="week" />
            <el-option label="本月" value="month" />
          </el-select>
        </el-form-item>

        <el-form-item label="旗标">
          <el-checkbox v-model="formData.filters.flagged">仅显示旗标任务</el-checkbox>
        </el-form-item>

        <el-divider content-position="left">排序</el-divider>

        <el-form-item label="排序字段">
          <el-select v-model="formData.sortBy" clearable placeholder="默认">
            <el-option label="截止日期" value="dueDate" />
            <el-option label="优先级" value="priority" />
            <el-option label="创建时间" value="createdDate" />
            <el-option label="今日排序" value="todayIndex" />
          </el-select>
        </el-form-item>

        <el-form-item v-if="formData.sortBy" label="排序方向">
          <el-radio-group v-model="formData.sortOrder">
            <el-radio value="asc">升序</el-radio>
            <el-radio value="desc">降序</el-radio>
          </el-radio-group>
        </el-form-item>
      </el-form>

      <template #footer>
        <el-button @click="dialogVisible = false">取消</el-button>
        <el-button type="primary" @click="handleSave">保存</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup>
import { ref, reactive, watch } from 'vue'
import { ElMessage } from 'element-plus'

const props = defineProps({
  visible: {
    type: Boolean,
    default: false,
  },
  perspective: {
    type: Object,
    default: null,
  },
})

const emit = defineEmits(['update:visible', 'save'])

const dialogVisible = ref(false)
const editingPerspective = ref(null)

/**
 * 必须是**工厂函数**，不能是共享常量。
 *
 * 原实现是模块级 `defaultFormData` 常量 + `reactive({ ...defaultFormData })`：
 * 展开是浅拷贝，于是 `formData.filters === defaultFormData.filters`，
 * 而模板里 8 个 `v-model="formData.filters.*"` 直接写在那个共享对象上。
 * 两个后果都验证过：
 * 1. `Object.assign(formData, defaultFormData)`（创建分支）等于把被污染的
 *    defaults 赋回自己，"重置"完全无效——用户第二次点"新建自定义清单"，
 *    看到的是上一次填留的名称/图标/过滤条件。
 * 2. `emit('save', {...formData})` 把这个引用交给 store 的
 *    `saveCustomPerspective`，后者原样存进 `customPerspectives`——
 *    于是**每一个新建的透视都共享同一个 filters 对象**，
 *    `_persistPerspectives()` 一序列化，后建的透视把先建的全部覆盖成同一份条件。
 *    用户看到的是"老透视的筛选条件自己变了"。
 */
function blankForm() {
  return {
    name: '',
    icon: '📋',
    color: '#409eff',
    filters: {
      taskType: null,
      priority: null,
      context: null,
      caseId: null,
      areaId: null,
      flagged: null,
      completed: false,
      dateRange: null,
    },
    sortBy: null,
    sortOrder: 'asc',
  }
}

const formData = reactive(blankForm())

watch(() => props.visible, (val) => {
  dialogVisible.value = val
})

watch(dialogVisible, (val) => {
  emit('update:visible', val)
})

/**
 * 重置表单。
 *
 * **必须在对话框每次打开时重置，而不是只在 props.perspective 变化时。**
 * 原实现只 watch `() => props.perspective`，而 TasksView 的
 * `openCreatePerspective()` 做的是 `editingPerspective.value = null`——
 * 它本来就已经是 null，引用没变，watcher 根本不触发，
 * 于是"新建"永远带着上一次的内容。
 */
function resetForm() {
  const val = props.perspective
  if (val) {
    editingPerspective.value = val
    Object.assign(formData, blankForm(), {
      name: val.name,
      icon: val.icon || '',
      color: val.color || '#409eff',
      // 编辑分支也要拷贝，不能把 props.perspective.filters 引用拿来直接改——
      // 那是 store 里已持久化对象，改一下就等于绕过 updateCustomPerspective 改了库。
      filters: { ...blankForm().filters, ...(val.filters || {}) },
      sortBy: val.sortBy || null,
      sortOrder: val.sortOrder || 'asc',
    })
  } else {
    editingPerspective.value = null
    Object.assign(formData, blankForm())
  }
}

watch(() => props.perspective, resetForm, { immediate: true })

// 每次打开都重置：关掉对话框再打开，或是连续新建两个透视，都必须是干净表单。
watch(dialogVisible, (val) => {
  if (val) resetForm()
})

function handleSave() {
  if (!formData.name.trim()) {
    // 原实现是裸 return：用户点"保存"什么都没发生，对话框也不关，
    // 看起来就是主按钮坏了。
    ElMessage.warning('请输入透视名称')
    return
  }
  // filters 传拷贝，别把 reactive 对象交出去让 store 存引用
  emit('save', { ...formData, filters: { ...formData.filters } })
  dialogVisible.value = false
}
</script>

<style scoped>
.perspective-manager {
  display: contents;
}
</style>
