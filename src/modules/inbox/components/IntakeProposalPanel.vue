<script setup>
/**
 * IntakeProposalPanel —— 待确认建议（UPDATE_PLAN 0.2.0 Phase 1 前端）
 *
 * 铁律的可视化：抽取出的开庭事实**不自动建日程**，全部在这里等用户裁决；
 * 每条建议都带页码出处（"依据：传票第 N 页"），这是自动建档敢让用户信的前提。
 *
 * C1 冲突（同案已有开庭且日期不同）渲染三选一：
 *   两个开庭都建立 / 改期（旧排期标记改期并留痕）/ 都不是开庭（类型误判）。
 * C2 同日撞期（开庭/期限/任务堆在同一天）渲染"仍要建立 / 不建立"。
 * 无案件时先让用户选归卷案件（uncertain_case）。
 */
import { ref, computed, onMounted } from 'vue'
import { ElMessage } from 'element-plus'
import { casyContext } from '../../../core/plugin/context'
import { promptAction } from '../../../shared/composables/useConfirmAction'
import { Calendar, Warning, Check, Close } from '../../../shared/icons'

const proposals = ref([])
const cases = ref([])
const loading = ref(false)
const busy = ref(false)
const rejectReason = ref('')
const rejectingId = ref('')
const assignCaseIds = ref({})
// 加载失败必须说出来。之前两个 load 都是"失败就静默返回"，
// 而整个面板是 v-if="pending.length"——查询一失败面板直接消失，
// 用户看到的是"没有待确认建议"，跟"查过了确实没有"长得一模一样。
const loadError = ref('')
const caseLoadError = ref('')

const pending = computed(() => proposals.value.filter((p) => p.status === 'pending'))

// Phase 2 ②：按冲突类型分列——待定归属 / 有冲突 / 可直接确认。
// 对应验收标准"冲突/判重/待定归属分列"，让用户能先集中处理某一类。
const filter = ref('all')
const conflictKind = (p) => p.conflict?.kind || ''
const filters = [
  { value: 'all', label: '全部' },
  { value: 'unassigned', label: '待定归属' },
  { value: 'conflict', label: '有冲突' },
  { value: 'ready', label: '可直接确认' },
]
const CONFLICT_KINDS = ['same_case_hearing_date', 'same_day_collision']
const isConflict = (p) => CONFLICT_KINDS.includes(conflictKind(p))

const filterCounts = computed(() => ({
  all: pending.value.length,
  unassigned: pending.value.filter((p) => conflictKind(p) === 'uncertain_case').length,
  conflict: pending.value.filter(isConflict).length,
  ready: pending.value.filter((p) => !conflictKind(p)).length,
}))
const filteredPending = computed(() => {
  if (filter.value === 'unassigned') return pending.value.filter((p) => conflictKind(p) === 'uncertain_case')
  if (filter.value === 'conflict') return pending.value.filter(isConflict)
  if (filter.value === 'ready') return pending.value.filter((p) => !conflictKind(p))
  return pending.value
})

function docTypeLabel(type) {
  return ({ summons: '传票', hearing_notice: '口审通知书', judgment: '判决书', ruling: '裁定书' }[type]) || type || '文书'
}

function evidenceLine(p) {
  const ev = p.evidence && p.evidence[0] ? p.evidence[0] : {}
  const parts = [docTypeLabel(ev.docType)]
  if (ev.caseNo) parts.push(ev.caseNo)
  if (ev.court) parts.push(ev.court)
  if (ev.legalBasis) parts.push(ev.legalBasis)
  return parts.filter(Boolean).join(' · ')
}

function pageText(p) {
  const ev = p.evidence && p.evidence[0] ? p.evidence[0] : {}
  return ev.page ? `第 ${ev.page} 页` : '页码未定位'
}

function isDeadline(p) {
  return p.kind === 'create_deadline'
}

function actionLabel(p) {
  return isDeadline(p) ? '建议建立期限' : '建议建立开庭'
}

function confirmLabel(p) {
  return isDeadline(p) ? '建立期限' : '建立开庭'
}

function targetText(p) {
  if (isDeadline(p)) {
    const name = p.payload?.deadlineName || '法定期限'
    const due = String(p.payload?.dueDate || '').slice(0, 10)
    return due ? `${name} · ${due}` : name
  }
  return String(p.payload?.hearingDate || '').slice(0, 16)
}

function entityLabel(type) {
  return ({ hearing: '开庭', deadline: '期限', task: '任务' }[type]) || type
}

async function load() {
  loading.value = true
  loadError.value = ''
  const result = await casyContext.files.proposals('pending')
  loading.value = false
  if (result.ok && Array.isArray(result.data)) {
    proposals.value = result.data
  } else {
    proposals.value = []
    loadError.value = result.error || '待确认建议加载失败'
  }
}

async function loadCases() {
  caseLoadError.value = ''
  const result = await casyContext.cases.listAll()
  if (result.ok && Array.isArray(result.data)) {
    cases.value = result.data
  } else {
    cases.value = []
    caseLoadError.value = result.error || '案件列表加载失败'
  }
}

async function confirm(p, option, extra = {}) {
  if (busy.value) return
  busy.value = true
  const resolution = { option, ...extra }
  const result = await casyContext.files.confirmProposal(p.id, resolution)
  busy.value = false
  if (!result.ok) { ElMessage.error(result.error || '确认失败'); return }
  if (option === 'reschedule') {
    ElMessage.success('已登记改期，旧排期已标记')
  } else if (option === 'not_hearing' || option === 'not_deadline') {
    ElMessage.success('已记录，不建立')
  } else {
    ElMessage.success(isDeadline(p) ? '已建立法定期限' : '已建立开庭排期')
  }
  await load()
}

/** C1：改期——需要用户确认取代哪条旧排期，并留依据 */
async function reschedule(p) {
  const existing = p.conflict?.existing || []
  if (!existing.length) { ElMessage.warning('没有可取代的排期'); return }
  // 原来一个 try 同时罩住 prompt 和 confirm，catch 里写着"用户取消"：
  // 输入框没能打开、以及 confirmProposal 抛异常（插件系统未就绪时
  // casyContext.files 是 undefined）全被吞掉，面板看着像点了没反应。
  const value = await promptAction(
    `改期依据（如：传票改期通知）：`,
    '标记改期',
    { confirmButtonText: '确认改期', cancelButtonText: '取消', inputPlaceholder: '改期依据',
      failureHint: '改期依据输入框未能打开，请重试' },
  )
  if (value === null) return
  try {
    await confirm(p, 'reschedule', {
      supersedeHearingId: existing[0].id,
      reason: value || '传票改期',
    })
  } catch (error) { ElMessage.error(error instanceof Error ? error.message : '登记改期失败') }
}

/** uncertain_case：先选归卷案件 */
async function assignCase(p) {
  const id = assignCaseIds.value[p.id]
  if (!id) { ElMessage.warning('请先选择归卷案件'); return }
  await confirm(p, 'assign_case', { caseId: id })
}

/**
 * 切换某条建议的"不采用"输入框。
 * rejectReason 是单个 ref：切换条目时必须清空，否则 A 条写好的理由
 * 会残留到 B 条上，用户不一定会发现，于是把错误的理由记到了另一条上。
 */
function toggleReject(p) {
  rejectingId.value = rejectingId.value === p.id ? '' : p.id
  rejectReason.value = ''
}

async function reject(p) {
  const reason = String(rejectReason.value || '').trim()
  if (!reason) { ElMessage.warning('请填写不采用的原因'); return }
  const result = await casyContext.files.rejectProposal(p.id, reason)
  if (!result.ok) { ElMessage.error(result.error || '记录失败'); return }
  rejectingId.value = ''
  rejectReason.value = ''
  ElMessage.success('已记录，后续推荐会参考这个判断')
  await load()
}

onMounted(() => { void load(); void loadCases() })
</script>

<template>
  <section v-if="pending.length || loadError" class="proposal-panel" aria-label="待确认建议">
    <header class="proposal-head ui-row ui-row--between">
      <div class="ui-row" style="gap: 8px">
        <el-icon :size="16" color="var(--c-warning)"><Warning /></el-icon>
        <strong>待确认建议 · {{ pending.length }}</strong>
        <span class="proposal-sub">抽取出的开庭/期限事实不会自动建日程，请你确认</span>
      </div>
      <el-button text size="small" :loading="loading" @click="load">刷新</el-button>
    </header>
    <!-- 查询失败要说出来，并且给重试。沉默会让"没查到"和"查失败"长得一样。 -->
    <el-alert v-if="loadError" class="proposal-error" :title="loadError" type="error" :closable="false">
      <el-button text @click="load">重试</el-button>
    </el-alert>

    <nav v-if="pending.length > 1" class="proposal-filters" aria-label="按类型筛选建议">
      <button
        v-for="f in filters"
        :key="f.value"
        type="button"
        class="filter-chip"
        :class="{ active: filter === f.value }"
        :aria-pressed="filter === f.value"
        @click="filter = f.value"
      >
        {{ f.label }}<span>{{ filterCounts[f.value] }}</span>
      </button>
    </nav>

    <article v-for="p in filteredPending" :key="p.id" class="proposal-card">
      <div class="proposal-card-head ui-row ui-row--between ui-row--wrap">
        <span class="proposal-action">{{ actionLabel(p) }}：<strong>{{ targetText(p) }}</strong></span>
        <span class="proposal-conf">{{ Math.round((p.confidence || 0) * 100) }}%</span>
      </div>
      <p class="proposal-evidence">依据：{{ evidenceLine(p) }} · {{ pageText(p) }}</p>

      <!-- C1：同案开庭日期不一致 -->
      <div v-if="p.conflict && p.conflict.kind === 'same_case_hearing_date'" class="proposal-conflict">
        <p class="conflict-title">该案件已有开庭排期，日期不同：</p>
        <ul class="conflict-existing">
          <li v-for="item in p.conflict.existing" :key="item.id">
            {{ String(item.date || '').slice(0, 16) }}<template v-if="item.name"> · {{ item.name }}</template><template v-if="item.venue"> · {{ item.venue }}</template>
          </li>
        </ul>
        <p class="conflict-question">是真的两个开庭，还是改期了？</p>
        <div class="conflict-actions ui-row ui-row--wrap">
          <el-button size="small" type="primary" :loading="busy" @click="confirm(p, 'two_hearings')">两个开庭都建立</el-button>
          <el-button size="small" :loading="busy" @click="reschedule(p)">改期（留痕）</el-button>
          <el-button size="small" text :loading="busy" @click="confirm(p, 'not_hearing')">都不是开庭</el-button>
        </div>
      </div>

      <!-- C2：同日多实体撞期（开庭/期限/任务） -->
      <div v-else-if="p.conflict && p.conflict.kind === 'same_day_collision'" class="proposal-conflict">
        <p class="conflict-title">同一天已有其他硬时间点：</p>
        <ul class="conflict-existing">
          <li v-for="item in p.conflict.existing" :key="item.id">
            {{ entityLabel(item.entityType) }} · {{ String(item.date || '').slice(0, 16) }}<template v-if="item.name"> · {{ item.name }}</template><template v-if="item.legalBasis"> · {{ item.legalBasis }}</template>
          </li>
        </ul>
        <p class="conflict-question">仍要建立吗？</p>
        <div class="conflict-actions ui-row ui-row--wrap">
          <el-button size="small" type="primary" :loading="busy" @click="confirm(p, 'confirm')">仍要建立</el-button>
          <el-button size="small" text :loading="busy" @click="confirm(p, isDeadline(p) ? 'not_deadline' : 'not_hearing')">不建立</el-button>
        </div>
      </div>

      <!-- C4：归属未定 -->
      <div v-else-if="p.conflict && p.conflict.kind === 'uncertain_case'" class="proposal-conflict">
        <p class="conflict-title">未能匹配到案件，请选择归卷案件：</p>
        <div class="conflict-actions ui-row ui-row--wrap">
          <el-select v-model="assignCaseIds[p.id]" size="small" filterable clearable placeholder="选择案件" style="width: 220px">
            <el-option v-for="c in cases" :key="c.id" :value="c.id" :label="c.caseNo ? `${c.caseName} · ${c.caseNo}` : c.caseName" />
          </el-select>
          <el-button size="small" type="primary" :loading="busy" @click="assignCase(p)">确认并建立</el-button>
        </div>
        <!-- 案件列表拉不到时，这个下拉是空的：不说清楚就等于把用户关死在死胡同里。 -->
        <el-alert v-if="caseLoadError" class="conflict-error" :title="`案件列表读取失败：${caseLoadError}`" type="error" :closable="false">
          <el-button text @click="loadCases">重试</el-button>
        </el-alert>
      </div>

      <!-- 无冲突：直接确认 -->
      <div v-else class="conflict-actions ui-row ui-row--wrap">
        <el-button size="small" type="primary" :loading="busy" @click="confirm(p, 'confirm')">{{ confirmLabel(p) }}</el-button>
      </div>

      <footer class="proposal-foot ui-row ui-row--between">
        <el-button text size="small" @click="toggleReject(p)">不采用</el-button>
      </footer>
      <div v-if="rejectingId === p.id" class="proposal-reject ui-row">
        <el-input v-model="rejectReason" size="small" placeholder="为什么不适用？（如：日期看错了）" />
        <el-button size="small" :loading="busy" @click="reject(p)">记录</el-button>
      </div>
    </article>
  </section>
</template>

<style scoped>
.proposal-panel { margin-bottom: 16px; border: 1px solid var(--c-warning); border-radius: 8px; background: var(--c-bg-card); overflow: hidden; }
.proposal-head { padding: 10px 14px; background: var(--c-warning-light); }
.proposal-filters { display: flex; flex-wrap: wrap; gap: 6px; padding: 8px 14px; border-bottom: 1px solid var(--c-border-light); }
.filter-chip { display: inline-flex; align-items: center; gap: 5px; padding: 3px 9px; font-size: 12px; border: 1px solid var(--c-border); border-radius: 12px; background: var(--c-bg-card); color: var(--c-text-secondary); cursor: pointer; }
.filter-chip.active { border-color: var(--c-primary); color: var(--c-primary); font-weight: 600; }
.filter-chip span { font-size: 11px; opacity: 0.75; }
.proposal-sub { font-size: 12px; color: var(--c-text-secondary); }
.proposal-error { margin: 8px 14px; }
.conflict-error { margin-top: 8px; }
.proposal-card { padding: 12px 14px; border-top: 1px solid var(--c-border-light); }
.proposal-card-head { gap: 8px; }
.proposal-action { font-size: 13px; }
.proposal-conf { font-size: 11px; color: var(--c-text-secondary); }
.proposal-evidence { margin: 6px 0 10px; font-size: 12px; color: var(--c-text-secondary); line-height: 1.6; }
.proposal-conflict { padding: 10px 12px; border-radius: 6px; background: var(--c-bg-subtle); }
.conflict-title { margin: 0 0 6px; font-size: 12px; font-weight: 600; }
.conflict-existing { margin: 0 0 8px; padding-left: 18px; font-size: 12px; color: var(--c-text-regular); line-height: 1.8; }
.conflict-question { margin: 0 0 8px; font-size: 12px; color: var(--c-warning); font-weight: 600; }
.conflict-actions { gap: 8px; }
.proposal-foot { margin-top: 8px; }
.proposal-reject { gap: 8px; margin-top: 8px; }
</style>
