<script setup>
import { ref, computed, onMounted } from 'vue'
import { useUnsavedForm } from '../../../composables/useUnsavedForm'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'
import { Plus, Delete, Edit, VideoPlay, RefreshRight, Bell, Warning } from '../../../shared/icons'
import { confirmAction } from '../../../shared/composables/useConfirmAction'

const saving = ref(false)
const loadError = ref('')
const rules = ref([])
const logs = ref([])
const engineRunning = ref(false)
const engineCheckError = ref('')
const dialogVisible = ref(false)
const editingRule = ref(null)
const form = ref({ name: '', triggerType: 'deadline_before', triggerValue: 7, channels: ['local'], messageTemplate: '', caseTypes: [], enabled: true })
// R1：适用案件类型（后端 case_types 一直是 JSON 列，此前无入口，规则只能全局生效）
const CASE_TYPE_OPTIONS = ['专利无效', '行政诉讼', '民事侵权']

const initialForm = ref('')
const formDirty = computed(() => dialogVisible.value && JSON.stringify(form.value) !== initialForm.value)
const { canLeave } = useUnsavedForm('提醒规则', () => formDirty.value, () => saving.value)
async function closeEditor(done) {
  if (!(await canLeave())) return
  if (typeof done === 'function') done()
  else dialogVisible.value = false
}
function parseCaseTypes(value) {
  try { const result = JSON.parse(value || '[]'); return Array.isArray(result) ? result.filter(item => typeof item === 'string') : [] }
  catch { return [] }
}
function parseChannels(value) {
  try { const result = JSON.parse(value || '[]'); return Array.isArray(result) ? result.filter(item => typeof item === 'string') : [] }
  catch { return [] }
}

const triggerTypeLabels = {
  deadline_before: '期限前 N 天',
  deadline_on: '期限当天',
  deadline_after: '期限逾期 N 天',
  hearing_before: '开庭前 N 天',
  task_due: '任务到期',
  task_overdue: '任务逾期',
}
const channelLabels = { local: '本地弹窗', system: '系统通知', feishu_message: '飞书消息', feishu_task: '飞书任务' }

// 修前这六个函数一个 try/catch 都没有，而每一个都在读 casyContext.reminder.*。
// 插件 Proxy 的 get 落到 Reflect.get 返回 undefined（不是抛错），所以服务没注册上时
// 读 .rules 就是一次同步 TypeError -> rejected promise 没人接。
// onMounted 里 loadRules / loadLogs / checkEngine 三连发且都不 await，
// 整页的三个数据源同时死，页面只剩空表格和"引擎未启动"的徽标，
// 而徽标会把"读不到状态"谎报成"引擎没开"。
async function loadRules() {
  try {
    const res = await casyContext.reminder.rules()
    if (res.ok && res.data) { rules.value = res.data; loadError.value = '' }
    else loadError.value = res.error || '提醒规则加载失败'
  } catch (error) {
    loadError.value = String(error) || '提醒规则加载失败'
  }
}
// 修前日志读失败只弹一次 ElMessage：用户切个分栏再回来，toast 没了，
// 表格空着且没有任何说明——"最近 20 条"看着像"从来没有触发过"。
const logsError = ref('')
async function loadLogs() {
  try {
    const res = await casyContext.reminder.log(20)
    if (res.ok && res.data) { logs.value = res.data; logsError.value = '' }
    else logsError.value = res.error || '提醒记录加载失败'
  } catch (error) {
    logsError.value = String(error) || '提醒记录加载失败'
  }
}
async function checkEngine() {
  // 引擎是否在运行：通过启动命令幂等探测（已在运行则直接返回）。
  // 失败不能写成"引擎未启动"——那会让用户以为要再点一次启动，而真相是读不到状态。
  try {
    const res = await casyContext.reminder.startEngine(300)
    if (res.ok) engineRunning.value = true
    else if (!engineRunning.value) engineCheckError.value = res.error || '无法读取提醒引擎状态'
  } catch (error) {
    if (!engineRunning.value) engineCheckError.value = String(error) || '无法读取提醒引擎状态'
  }
}
function openCreate() {
  editingRule.value = null
  form.value = { name: '', triggerType: 'deadline_before', triggerValue: 7, channels: ['local'], messageTemplate: '', caseTypes: [], enabled: true }
  initialForm.value = JSON.stringify(form.value)
  dialogVisible.value = true
}
function openEdit(rule) {
  editingRule.value = rule
  form.value = {
    name: rule.name,
    triggerType: rule.triggerType,
    triggerValue: rule.triggerValue ?? 7,
    channels: parseChannels(rule.channels),
    messageTemplate: rule.messageTemplate || '',
    caseTypes: parseCaseTypes(rule.caseTypes),
    enabled: rule.enabled,
  }
  initialForm.value = JSON.stringify(form.value)
  dialogVisible.value = true
}
async function saveRule() {
  if (saving.value) return
  if (!form.value.name.trim()) return ElMessage.warning('请填写规则名称')
  if (!form.value.channels.length) return ElMessage.warning('请至少选择一个提醒通道')
  saving.value = true
  try {
    // channels 直接送数组：ReminderRuleInput.channels 声明的是 string[] | string，
    // 而 Rust 侧对字符串形态会再做一次序列化，送字符串会落库成双重编码的 JSON，
    // 引擎 from_str::<Vec<String>> 解析失败 → 规则永远不触发。
    const payload = { ...form.value, name: form.value.name.trim(), channels: form.value.channels, caseTypes: form.value.caseTypes.length ? JSON.stringify(form.value.caseTypes) : null }
    const res = editingRule.value
      ? await casyContext.reminder.updateRule(editingRule.value.id, payload)
      : await casyContext.reminder.createRule(payload)
    if (!res.ok) return ElMessage.error(res.error || '保存失败，输入已保留')
    ElMessage.success(editingRule.value ? '规则已更新' : '规则已创建')
    dialogVisible.value = false
    await loadRules()
  } catch (error) { ElMessage.error(String(error)) } finally { saving.value = false }
}

async function removeRule(id) {
  // 确认框没能打开要点出来：删规则是个不可逆动作，静默返回会让用户以为已经删了。
  if (!await confirmAction('删除后将不再按此规则触发提醒，已有记录会保留。', '删除提醒规则', {
    type: 'warning', confirmButtonText: '删除规则', cancelButtonText: '取消',
    failureHint: '删除确认未能打开，请重试',
  })) return
  try {
    const res = await casyContext.reminder.removeRule(id)
    if (res.ok) {
      ElMessage.success('已删除')
      loadRules()
    } else ElMessage.error(res.error || '删除失败')
  } catch (error) { ElMessage.error(String(error) || '删除失败') }
}
async function testRule(rule) {
  try {
    const res = await casyContext.reminder.test({
      ruleId: rule.id,
      channel: 'local',
      message: `测试提醒：${rule.name}`,
    })
    if (res.ok) ElMessage.success('测试提醒已发送（本地弹窗）')
    else ElMessage.error(res.error || '测试提醒发送失败')
  } catch (error) { ElMessage.error(String(error) || '测试提醒发送失败') }
}
async function startEngine() {
  try {
    const res = await casyContext.reminder.startEngine(300)
    if (res.ok) {
      engineRunning.value = true
      engineCheckError.value = ''
      ElMessage.success('提醒引擎已启动（每 5 分钟检查）')
    } else {
      // 没有 else 分支时失败是静默的：按钮点下去毫无反应，徽标仍显示"引擎未启动"，
      // 用户只会反复点。
      ElMessage.error(res.error || '提醒引擎启动失败')
    }
  } catch (error) { ElMessage.error(String(error) || '提醒引擎启动失败') }
}

onMounted(() => {
  loadRules()
  loadLogs()
  checkEngine()
})
</script>

<template>
  <div class="reminder-settings">
    <el-alert v-if="loadError" :title="loadError" type="error" :closable="false"><el-button text @click="loadRules">重试</el-button></el-alert>
    <el-alert title="休息日前工作提醒" type="info" :closable="false" description="法定节假日、周末及自己添加的休息日，如果当天仍有未完成任务、日程或期限，或休息前一天仍有工作，通知中心会特别提醒。同一事项每天最多一条；完成或改期后自动撤下，个人上班日不额外提醒。" style="margin-bottom: 20px" />
    <div class="section-head ui-row ui-row--top ui-row--between ui-mb-12">
      <div>
        <h4>提醒规则</h4>
        <p class="desc">按期限/开庭/任务自动触发，支持多通道分发</p>
      </div>
      <div class="head-actions ui-row">
        <span class="engine-badge" :class="{ running: engineRunning }">
          <el-icon><Bell /></el-icon>
          {{ engineRunning ? '引擎运行中' : '引擎未启动' }}
        </span>
        <el-button size="small" @click="startEngine">启动引擎</el-button>
        <el-tooltip v-if="engineCheckError" :content="engineCheckError" placement="top">
          <span class="engine-warn"><el-icon><Warning /></el-icon></span>
        </el-tooltip>
        <el-button size="small" type="primary" @click="openCreate">
          <el-icon><Plus /></el-icon> 新建规则
        </el-button>
      </div>
    </div>

    <el-table :data="rules" size="small" style="width: 100%">
      <el-table-column prop="name" label="规则名称" min-width="140" />
      <el-table-column label="触发条件" min-width="140">
        <template #default="{ row }">
          {{ triggerTypeLabels[row.triggerType] || row.triggerType }}
          {{ row.triggerValue !== null ? `(${row.triggerValue})` : '' }}
        </template>
      </el-table-column>
      <el-table-column label="通道" min-width="180">
        <template #default="{ row }">
          <el-tag v-for="c in parseChannels(row.channels)" :key="c" size="small" class="chan-tag">
            {{ channelLabels[c] || c }}
          </el-tag>
        </template>
      </el-table-column>
      <el-table-column label="状态" width="80">
        <template #default="{ row }">
          <el-tag v-if="parseCaseTypes(row.caseTypes).length" type="info" size="small">{{ parseCaseTypes(row.caseTypes).join(' / ') }}</el-tag>
          <el-tag v-else type="info" size="small">全部案件</el-tag>
          <el-tag :type="row.enabled ? 'success' : 'info'" size="small">{{ row.enabled ? '启用' : '停用' }}</el-tag>
        </template>
      </el-table-column>
      <el-table-column label="操作" width="170">
        <template #default="{ row }">
          <el-button size="small" text type="primary" @click="testRule(row)">测试</el-button>
          <el-button size="small" text @click="openEdit(row)">编辑</el-button>
          <el-button size="small" text type="danger" @click="removeRule(row.id)">删除</el-button>
        </template>
      </el-table-column>
    </el-table>

    <div class="section-head ui-row ui-row--top ui-row--between ui-mb-12" style="margin-top: 24px">
      <div>
        <h4>最近触发记录</h4>
        <p class="desc">最近 20 条提醒日志</p>
      </div>
      <el-button size="small" @click="loadLogs"><el-icon><RefreshRight /></el-icon> 刷新</el-button>
    </div>
    <el-alert v-if="logsError" :title="logsError" type="error" :closable="false" show-icon class="list-error">
      <el-button size="small" text type="primary" @click="loadLogs">重新加载</el-button>
    </el-alert>
    <el-table :data="logs" size="small" style="width: 100%">
      <el-table-column prop="sentAt" label="时间" width="160" />
      <el-table-column label="通道" width="100">
        <template #default="{ row }">{{ channelLabels[row.channel] || row.channel }}</template>
      </el-table-column>
      <el-table-column prop="message" label="内容" min-width="240" show-overflow-tooltip />
      <el-table-column label="状态" width="80">
        <template #default="{ row }">
          <!-- 修前是 `row.status === 'sent' ? 'success' : 'danger'`：
               reminder_log.status 的 CHECK 允许 sent/failed/snoozed/deferred，
               后两种（已延后/已推迟）被判成红色 danger，看着像出错。 -->
          <el-tag :type="row.status === 'sent' ? 'success' : row.status === 'failed' ? 'danger' : 'info'" size="small">{{ row.status }}</el-tag>
        </template>
      </el-table-column>
    </el-table>

    <el-dialog v-model="dialogVisible" :before-close="closeEditor" :title="editingRule ? '编辑提醒规则' : '新建提醒规则'" width="460px" :close-on-click-modal="false" :close-on-press-escape="!saving" :show-close="!saving">
      <el-form label-width="80px" :disabled="saving">
        <el-form-item label="规则名称">
          <el-input v-model="form.name" placeholder="如：期限前 7 天提醒" />
        </el-form-item>
        <el-form-item label="触发类型">
          <el-select v-model="form.triggerType" style="width: 100%">
            <el-option v-for="(label, key) in triggerTypeLabels" :key="key" :label="label" :value="key" />
          </el-select>
        </el-form-item>
        <el-form-item label="触发值" v-if="form.triggerType.includes('before') || form.triggerType.includes('after')">
          <el-input-number v-model="form.triggerValue" :min="0" :max="60" />
        </el-form-item>
        <el-form-item label="分发通道">
          <!-- 修前四个 el-checkbox 一条直线：460px 宽的弹窗减去 80px 标签
               只剩 380px，四项中文标签（含"飞书消息"）会溢出弹窗。 -->
          <el-checkbox-group v-model="form.channels" class="chan-group">
            <el-checkbox value="local">本地弹窗</el-checkbox>
            <el-checkbox value="system">系统通知</el-checkbox>
            <el-checkbox value="feishu_message">飞书消息</el-checkbox>
            <el-checkbox value="feishu_task">飞书任务</el-checkbox>
          </el-checkbox-group>
        </el-form-item>
        <el-form-item label="消息模板">
          <el-input v-model="form.messageTemplate" type="textarea" :autosize="{ minRows: 2, maxRows: 4 }" placeholder="留空使用默认文案。可用变量：{案件名} {期限名} {到期日} {剩余天数}" />
        </el-form-item>
        <el-form-item label="适用案件">
          <el-checkbox-group v-model="form.caseTypes">
            <el-checkbox v-for="type in CASE_TYPE_OPTIONS" :key="type" :value="type">{{ type }}</el-checkbox>
          </el-checkbox-group>
          <span class="form-hint">不选 = 对所有案件生效</span>
        </el-form-item>
        <el-form-item label="启用">
          <el-switch v-model="form.enabled" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button :disabled="saving" @click="closeEditor">取消</el-button>
        <el-button type="primary" :loading="saving" @click="saveRule">保存</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<style scoped>

.section-head h4 { margin: 0 0 4px; }
.desc { font-size: 12px; color: var(--c-text-secondary); margin: 0; }

/* 修前 .head-actions 是死 flex-row：徽标 + 启动引擎 + 新建规则 + 可能的 ⚠
   在窄设置栏（<640px）里互相挤压，按钮文字被截成"新建…"。
   两张表的 min-width 合计已超 700px，el-table 自己会出横向滚动，
   但操作行不该跟着烂。 */
.head-actions { flex-wrap: wrap; }
.list-error { margin: 0 0 12px; }
@media (max-width: 640px) {
  .head-actions { width: 100%; }
}

.engine-badge {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 12px;
  padding: 3px 10px;
  border-radius: 999px;
  background: var(--gray-50);
  color: var(--gray-400);
}
/* 修前 #f0f9eb 底 + #67c23a 字，以及 .engine-warn 的 #e6a23c。
   这三颗是 Element Plus 默认亮色主题的常量：三套暗色主题下
   "引擎运行中"是一粒惨绿药丸，"⚠"是一颗亮橙点，
   与同一行里走令牌的徽标底色（var(--gray-50)）完全脱节。 */
.engine-badge.running { background: var(--bg-success-weak); color: var(--c-success); }
.engine-warn {
  display: inline-flex;
  align-items: center;
  color: var(--c-warning);
  cursor: help;
}
.chan-tag { margin-right: 4px; }
.chan-group { display: flex; flex-wrap: wrap; gap: 4px 16px; }
.form-hint { display: block; font-size: 11px; color: var(--c-text-secondary); line-height: 1.6; }
</style>
