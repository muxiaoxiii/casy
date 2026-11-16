<script setup>
import { ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { Edit, Check, Close } from '../../../shared/icons'
import { casyContext } from '../../../core/plugin/context'
import { intakeSections, routeOptions, statusGroups, setIntakeRoute } from './caseIntake'
import { normalizeCaseAttorneys } from '../../../core/caseNormalize'
import ThirdPartiesEditor from './ThirdPartiesEditor.vue'
const props = defineProps({ caseData: { type:Object, required:true }, initiallyEditing:Boolean })
const emit = defineEmits(['saved'])
const editing = ref(props.initiallyEditing), saving = ref(false), error = ref(''), form = ref({}), thirdParties = ref([])
/** thirdParties 原值解析失败时留存的原文 + 失败原因。有它就不能保存——
 *  见 reset() 里的说明。 */
const thirdPartiesRaw = ref(''), thirdPartiesParseError = ref('')

/** 第三人行的规范形状（ThirdPartiesEditor 直接 v-model 到 party.xxx，
 *  元素不是对象时 Vue 会往原始值上写属性，严格模式下直接 TypeError） */
function sanitizeThirdParties(value) {
  if (!Array.isArray(value)) return []
  return value.map((p) => {
    const row = p && typeof p === 'object' ? p : {}
    const s = (v, fallback = '') => (typeof v === 'string' ? v : fallback)
    return {
      name: s(row.name),
      role: s(row.role, '第三人'),
      agent: s(row.agent),
      firm: s(row.firm),
      contact: s(row.contact),
    }
  })
}

function reset() {
  form.value = {...props.caseData, attorneys:normalizeCaseAttorneys(props.caseData.attorneys)}
  thirdPartiesParseError.value = ''
  thirdPartiesRaw.value = ''
  const raw = props.caseData.thirdParties
  if (raw == null || raw === '') { thirdParties.value = []; return }
  let parsed
  try { parsed = JSON.parse(raw) } catch (e) {
    thirdPartiesParseError.value = e instanceof Error ? e.message : String(e)
    thirdPartiesRaw.value = raw
    thirdParties.value = []
    return
  }
  if (!Array.isArray(parsed)) {
    thirdPartiesParseError.value = 'thirdParties 不是 JSON 数组'
    thirdPartiesRaw.value = raw
    thirdParties.value = []
    return
  }
  thirdParties.value = sanitizeThirdParties(parsed)
}

// 只有切换到另一个案件才强制 reset。同一个案件的数据刷新（例如别处保存后
// 重新 loadCase）原来也会触发 reset，把用户正在编辑的内容静默冲掉——
// 输入到一半发现表单空了，且没有任何提示。
watch(() => props.caseData, (next, prev) => {
  if (next?.id !== prev?.id) return reset()
  if (!editing.value) reset()
}, {immediate:true})

/** 展示值：0 是合法内容，不能被 `|| '未填写'` 吞成"未填写" */
function displayValue(v) {
  if (Array.isArray(v)) return v.length ? v.join('、') : '未填写'
  if (v === null || v === undefined || v === '') return '未填写'
  return String(v)
}

async function save() {
  if (saving.value) return
  error.value = ''
  // 原值解析不出来时拒绝保存：save() 无条件写回
  // `thirdParties: JSON.stringify(thirdParties.value)`，而解析失败时
  // thirdParties 是 []——于是库里那段 Legacy/损坏的第三人数据被一行
  // "[]" 静默覆盖，且界面不报任何错。这是纯粹的数据丢失。
  if (thirdPartiesParseError.value) {
    error.value = `案件的"第三人"字段原值无法解析（${thirdPartiesParseError.value}），已阻止保存以免把它覆盖成空列表。请先复制下方原值备份，再手工修正。`
    return
  }
  if (!form.value.caseName?.trim() || thirdParties.value.some(p=>!p.name?.trim())) { error.value = '案件名称和第三人名称不能为空'; return }
  saving.value = true
  try {
    const payload = {...form.value, thirdParties:JSON.stringify(thirdParties.value)}
    payload.caseLevel ||= null
    payload.procedureType ||= null
    for (const group of statusGroups) if (!(payload.caseRoute === '三轨并行' || payload.caseRoute?.includes(group.route))) payload[group.key] = null
    const result = await casyContext.cases.update(props.caseData.id,payload)
    if (result.ok) { editing.value = false; emit('saved') } else error.value = result.error || '保存失败，请重试'
  } catch (error) {
    // 修前只有 finally 没有 catch：casyContext.cases 未就绪时抛 TypeError，
    // 没人接这个拒绝、error.value 保持 ''（那个 alert 根本不渲染）、
    // 表单留在编辑态——用户点了"保存"，屏幕上零反馈，也不知道存没存。
    error.value = error instanceof Error ? error.message : '保存失败，请重试'
  } finally { saving.value = false }
}

async function copyThirdPartiesRaw() {
  try {
    await navigator.clipboard.writeText(thirdPartiesRaw.value)
    ElMessage.success('原值已复制到剪贴板')
  } catch { ElMessage.error('复制失败，请手动选中下方文本复制') }
}
</script>
<template>
  <section class="attributes">
    <div class="ui-row ui-row--between heading"><h3>案件属性</h3><el-button v-if="!editing" :icon="Edit" @click="reset(); editing = true">编辑</el-button><div v-else><el-button :icon="Close" :disabled="saving" @click="editing = false; reset()">取消</el-button><el-button type="primary" :icon="Check" :loading="saving" @click="save">保存</el-button></div></div>
    <el-alert v-if="error" :title="error" type="error" :closable="false" />
    <el-alert v-if="thirdPartiesParseError" type="warning" :closable="false" show-icon>
      <template #title>第三人字段原值无法解析，已禁止保存（保存会把它覆盖成空列表）</template>
      <pre class="tp-raw">{{ thirdPartiesRaw }}</pre>
      <el-button size="small" @click="copyThirdPartiesRaw">复制原值备份</el-button>
    </el-alert>
    <el-form label-position="top" :disabled="saving">
      <el-form-item label="案件程序"><el-select v-if="editing" :model-value="form.caseRoute" @update:model-value="setIntakeRoute(form,$event)"><el-option v-for="[value,label] in routeOptions" :key="value" :value="value" :label="label" /></el-select><div v-else>{{ caseData.caseRoute }}</div></el-form-item>
      <div class="ui-grid fields"><el-form-item v-for="group in statusGroups.filter(g => form.caseRoute === '三轨并行' || form.caseRoute?.includes(g.route))" :key="group.key" :label="group.label"><el-select v-if="editing" v-model="form[group.key]" clearable><el-option v-for="[value,label] in group.options" :key="value" :value="value" :label="label" /></el-select><span v-else>{{ group.options.find(([v]) => v === form[group.key])?.[1] || '未填写' }}</span></el-form-item></div>
      <section v-for="section in intakeSections" :key="section.key" class="field-section">
        <h4>{{ section.label }}</h4>
        <div class="ui-grid fields">
          <el-form-item v-for="field in section.fields" :key="field.key" :label="field.label" :class="{wide:field.type === 'textarea'}">
            <template v-if="editing">
              <el-date-picker v-if="['date','datetime'].includes(field.type)" v-model="form[field.key]" :type="field.type" :value-format="field.type === 'datetime' ? 'YYYY-MM-DD HH:mm:ss' : 'YYYY-MM-DD'" />
              <el-select v-else-if="['select','enum','tags'].includes(field.type)" v-model="form[field.key]" filterable :allow-create="field.type !== 'enum'" :multiple="field.type === 'tags'" clearable><el-option v-for="option in field.options" :key="option" :value="option" /></el-select>
              <el-input v-else v-model="form[field.key]" :type="field.type === 'textarea' ? 'textarea' : 'text'" :rows="3" />
            </template>
            <div v-else class="value">{{ displayValue(form[field.key]) }}</div>
          </el-form-item>
        </div>
        <template v-if="section.key === 'parties'">
          <ThirdPartiesEditor v-if="editing" v-model="thirdParties" />
          <div v-else><h4>第三人</h4><p v-if="!thirdParties.length">未填写</p><div v-for="(party,index) in thirdParties" :key="index" class="ui-col third-party"><strong>{{ party.name }}</strong><span>{{ [party.role,party.agent,party.firm,party.contact].filter(Boolean).join(' · ') }}</span></div></div>
        </template>
      </section>
    </el-form>
  </section>
</template>
<style scoped>
.heading { gap:16px; }
h3 { font-size:17px; } h4 { font-size:14px; margin:0 0 20px; }
.field-section { border-top:1px solid var(--c-border); padding:24px 0; }
.fields { grid-template-columns:repeat(2,minmax(0,1fr)); gap:0 24px; }
.wide { grid-column:1 / -1; }
.value { white-space:pre-wrap; overflow-wrap:anywhere; min-height:24px; }
/* 修前 var(--c-fill-2, rgba(0,0,0,.04))：--c-fill-2 在整个仓库里定义零次，
   所以永远走兜底值——一层黑色薄纱。在暗色三主题下这个"第三人原始值"框
   几乎和背景糊在一起，而它是用来核对 JSON 的地方。 */
.tp-raw { margin:8px 0; padding:8px 10px; max-height:160px; overflow:auto; background:var(--c-bg-subtle); border-radius:6px; font-size:12px; white-space:pre-wrap; overflow-wrap:anywhere; }
.third-party { margin:12px 0; }
:deep(.el-date-editor) { width:100%; }


</style>
