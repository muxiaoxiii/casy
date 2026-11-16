<script setup lang="ts">
/**
 * 提案 Diff 确认卡片（W1：Cursor 式 AI Diff 确认视图 · K-5 标准决策卡片）
 *
 * 渲染一条 pending 提案：决策目标、Casy 规范依据、风险等级、变更前后对比、
 * 过期时间与状态徽标；快捷键 Cmd/Ctrl+Enter 确认、Esc 拒绝。
 * 确认经 approve_ai_proposal 换取一次性 auth_token 后重放原始写操作。
 *
 * K-5 起卡片顶部多一张"决策说明"：goal / ruleBasis / impactSummary / 风险等级 /
 * 可逆性 / 规范提示。数据随提案 payload 一起落库（`__decision` 保留键），
 * 因此刷新页面后依然看得见——不像纯前端状态那样一刷新就只剩一串参数。
 */
import { ref, computed, onMounted, onBeforeUnmount, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { tauriCallSafe } from '../../../core/tauriBridge'
import {
  Tools,
  Right,
  CircleCheck,
  CircleClose,
  Clock,
  Warning,
} from '../../../shared/icons'
import { aiToolCaller } from '../../../core/ai/tool-caller'
import {
  extractDecisionMeta,
  isDecisionMetaKey,
} from '../../../core/ai/proposals'
import type { ProposalPreviewDto, ProposalStatus } from '../../../core/ai/proposals'
import { RISK_LABELS } from '../../../core/plugin/types'
import type { RiskLevel } from '../../../core/plugin/types'

const props = defineProps<{
  proposalId: string
  /** 是否为当前响应快捷键的卡片（面板中仅最后一张提案卡片激活） */
  keyboardActive?: boolean
  /** 批量决策后由面板递增，卡片据此重新读取自己的状态 */
  refreshTick?: number
}>()

const emit = defineEmits<{
  resolved: [payload: {
    proposalId: string
    status: ProposalStatus
    ok: boolean
    error?: string
  }]
}>()

// ============================================================
// 状态
// ============================================================
const preview = ref<ProposalPreviewDto | null>(null)
const loadError = ref('')
const loading = ref(true)
const acting = ref<'' | 'approve' | 'reject' | 'renew'>('')
const nowTick = ref(Date.now())

let tickTimer: ReturnType<typeof setInterval> | null = null

// ============================================================
// 计算属性
// ============================================================
const status = computed<ProposalStatus>(() => preview.value?.proposal.status ?? 'pending')

const statusMeta = computed(() => {
  const map: Record<ProposalStatus, { label: string; tagType: 'primary' | 'success' | 'warning' | 'info' | 'danger' }> = {
    pending: { label: '待确认', tagType: 'warning' },
    approved: { label: '已授权', tagType: 'primary' },
    executed: { label: '已执行', tagType: 'success' },
    rejected: { label: '已拒绝', tagType: 'info' },
    expired: { label: '已过期', tagType: 'danger' },
  }
  return map[status.value] ?? { label: status.value, tagType: 'info' as const }
})

const toolLabel = computed(() => preview.value?.proposal.toolName ?? '')

/** K-5 决策元数据（老提案 / 扁平 payload → null，退回原来的展示） */
const decision = computed(() => extractDecisionMeta(preview.value?.proposal.payloadJson))

const riskMeta = computed(() => {
  const level: RiskLevel = decision.value?.riskLevel ?? 'medium'
  const map: Record<RiskLevel, { label: string; cls: string }> = {
    low: { label: '低风险', cls: 'pdc-risk-low' },
    medium: { label: '中风险', cls: 'pdc-risk-medium' },
    high: { label: '高风险', cls: 'pdc-risk-high' },
  }
  return { ...(map[level] ?? map.medium), text: RISK_LABELS[level] || level }
})

const entityTypeLabel = computed(() => {
  const t = preview.value?.proposal.targetEntityType ?? ''
  const map: Record<string, string> = {
    task: '任务',
    tasks: '任务',
    case: '案件',
    cases: '案件',
    knowledge: '知识',
    knowledge_item: '知识',
    knowledge_items: '知识',
    file: '文件',
    case_file: '文件',
    case_files: '文件',
    calendar_event: '日程',
    calendar_events: '日程',
    inbox_item: '收件箱',
    inbox_items: '收件箱',
    draft: '文书草稿',
    drafts: '文书草稿',
    summary: '报表',
    smart_summaries: '报表',
    sticky_note: '便签',
    sticky_notes: '便签',
  }
  return map[t] ?? t
})

/**
 * 后端字段 diff 去掉 `__decision` 保留键。
 *
 * 决策元数据是塞在 payload 顶层跟 `data` 平级的，而 ai_routes.rs 的
 * collect_patch_fields 只认 id/origin/proposalToken/data 四个元键，
 * 于是它会把 `__decision` 也当成一个待写字段吐出来。前端按同一常量过滤，
 * 免得卡片上多一行巨大的 JSON。
 */
const diffs = computed(() => {
  const raw = preview.value?.fieldDiffs ?? []
  const filtered = raw.filter((d) => !isDecisionMetaKey(d.field))
  // standardize 给了结构化前后对比时优先用它：那才是用户该核对的
  // 「原名 → 规范新名」，后端按列名 diff 出来的反而不是重点。
  if (decision.value && decision.value.fieldDiffs.length > 0) return []
  return filtered
})

const planDiffs = computed(() => decision.value?.fieldDiffs ?? [])

/**
 * 没有实体可 diff 时（save_settings / configure_ai / create_reminder_rule /
 * 三个收件箱写操作……），fieldDiffs 是空数组。修前这里只显示一句
 * "无字段级变更明细"——用户被要求对一条 **L3** 的 save_settings 提案按"确认变更"，
 * 却完全看不到将要改变什么，Diff 卡片的意义整个落空。
 * proposal.payloadJson 一直就在 preview 里，只是从来没被渲染过。
 */
const payloadEntries = computed(() => {
  const raw = preview.value?.proposal.payloadJson
  if (!raw) return []
  let parsed: unknown
  try {
    parsed = JSON.parse(raw)
  } catch {
    return [{ key: '(payload)', value: raw }]
  }
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    return [{ key: '(payload)', value: JSON.stringify(parsed) }]
  }
  return Object.entries(parsed as Record<string, unknown>).map(([key, value]) => ({
    key,
    value: typeof value === 'object' && value !== null ? JSON.stringify(value) : String(value ?? ''),
  }))
})

/** 过期倒计时文案 */
const expiresText = computed(() => {
  const p = preview.value?.proposal
  if (!p) return ''
  if (p.status !== 'pending') return ''
  const remainMs = new Date(p.expiresAt.replace(' ', 'T')).getTime() - nowTick.value
  // expiresAt 是非空 String（gateway.rs:17），不会有 null 解引用；但历史脏数据
  // 可能是空串或别的格式，那时 getTime() 是 NaN，而 NaN <= 0 是 false，
  // 会一路漏到 Math.floor(NaN/60000)，页脚渲染出"NaN 分 NaN 秒后过期"。
  if (!Number.isFinite(remainMs)) return ''
  if (remainMs <= 0) return '已过期'
  const minutes = Math.floor(remainMs / 60000)
  const seconds = Math.floor((remainMs % 60000) / 1000)
  return minutes > 0 ? `${minutes} 分 ${seconds} 秒后过期` : `${seconds} 秒后过期`
})

const isPending = computed(() => !!preview.value && status.value === 'pending' && !acting.value)

// ============================================================
// 方法
// ============================================================
async function load() {
  loading.value = true
  loadError.value = ''
  try {
    // 用 tauriCallSafe 而不是 tauriCall：后者失败时会弹一个 toast 再返回 null，
    // 这里就没法区分"调用失败"和"提案真的没了"，只能一律显示成"不存在"。
    const result = await tauriCallSafe('get_proposal_preview', { proposalId: props.proposalId })
    if (result.ok) {
      // TauriResult 的 data 是 T | undefined；预览这个值必须非空才算拿到了
      preview.value = result.data ?? null
    } else {
      preview.value = null
      loadError.value = result.error || '提案预览加载失败'
    }
  } finally {
    loading.value = false
  }
}

function formatValue(v: unknown): string {
  if (v === null || v === undefined || v === '') return '（空）'
  let text: string
  if (typeof v === 'object') {
    try {
      text = JSON.stringify(v)
    } catch {
      text = String(v)
    }
  } else {
    text = String(v)
  }
  return text.length > 160 ? text.slice(0, 160) + '…' : text
}

async function onRenew(){
  if(acting.value)return
  acting.value='renew'
  try {const result=await tauriCallSafe('renew_ai_proposal',{proposalId:props.proposalId});if(!result.ok)throw new Error(result.error);await load();ElMessage.success('已重新核对当前数据，请检查新的差异后再确认变更。')}
  catch(error){ElMessage.error(String(error))}finally{acting.value=''}
}

async function onApprove() {
  if (!isPending.value) return
  acting.value = 'approve'
  let ok = false
  let error = ''
  try {
    const result = await aiToolCaller.approveProposalAndExecute(props.proposalId)
    await load()
    ok = result.ok
    error = result.error || ''
    if (result.ok) {
      ElMessage.success('变更已确认并执行')
    } else {
      ElMessage.error('执行失败：' + (result.error || '未知错误'))
    }
  } finally {
    acting.value = ''
  }
  // 把真实结果交给面板：onProposalResolved 会据此向 AI 回执"已执行/执行失败"。
  // 修前只传 status（approved/executed），AI 于是把"授权成功但执行失败"也当成
  // 变更落地，下一轮照着这个错误前提继续推理。
  emit('resolved', { proposalId: props.proposalId, status: status.value, ok, error })
}

async function onReject() {
  if (!isPending.value) return
  acting.value = 'reject'
  let ok = false
  let error = ''
  try {
    // void 命令陷阱（审查 N9）：reject_ai_proposal 成功/失败都返回 null，
    // 旧写法 `ok !== null` 恒 false，"已拒绝"永不显示。改用 tauriCallSafe 判定 result.ok。
    const result = await tauriCallSafe('reject_ai_proposal', { proposalId: props.proposalId })
    ok = result.ok
    error = result.error || ''
    if (!result.ok) {
      ElMessage.error('拒绝失败：' + (result.error || '未知错误'))
      return
    }
    await load()
    ElMessage.info('已拒绝该变更')
    // 提案终态：清理 tool-caller 登记表（防单例 Map 泄漏）
    aiToolCaller.discardProposal(props.proposalId)
  } finally {
    acting.value = ''
  }
  emit('resolved', { proposalId: props.proposalId, status: status.value, ok, error })
}

/** 快捷键：Cmd/Ctrl+Enter 确认，Esc 拒绝（仅激活卡片且焦点不在聊天输入框时） */
function handleGlobalKeydown(e: KeyboardEvent) {
  if (!props.keyboardActive || !isPending.value) return
  // 卡片挂在 el-tab-pane 里，切 tab 只是 v-show 成 display:none——DOM 还在、
  // 这个 window 监听器也还活着。不判可见性的话，用户在"审计日志"tab 里按一下 Esc
  // 就会把一张他根本没看见的提案给拒掉（SQLite 里 reject_proposal 真的会写）。
  const root = document.querySelector<HTMLElement>('.proposal-diff-card')
  if (!root || root.offsetParent === null) return
  // 有模态弹窗（el-dialog/drawer/message-box 等 overlay）打开时不抢占 Esc/Enter
  if (document.querySelector('.el-overlay')) return
  // el-select 的下拉浮层**不带** .el-overlay（那是 dialog/drawer/message-box 才有的类），
  // 它teleport 到 body 上、类是 .el-popper / .el-select-dropdown。修前这里只排除了
  // .chat-input / .ProseMirror / [contenteditable]，于是用户点开左上角「提供商/模型」
  // 下拉、按 Esc 想关掉下拉框 → onReject() 同时执行，reject_ai_proposal 真的写库，
  // 提案被无声作废，没有任何提示、也没有二次确认。聚焦 el-switch / el-tabs 页签时同理。
  if (document.querySelector('.el-popper, .el-select-dropdown, .el-message-box')) return
  const target = e.target as HTMLElement | null
  if (target?.closest?.('.chat-input')) return
  // 富文本编辑器（tiptap）内的 Cmd+Enter/Esc 不触发提案操作
  if (target?.closest?.('.ProseMirror, [contenteditable="true"]')) return
  // 输入法候选窗开着时 Esc 是关候选窗的，不能顺手把提案拒掉
  if (e.isComposing) return
  if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
    e.preventDefault()
    onApprove()
  } else if (e.key === 'Escape') {
    e.preventDefault()
    onReject()
  }
}

// ============================================================
// 生命周期
// ============================================================
onMounted(() => {
  load()
  tickTimer = setInterval(() => {
    nowTick.value = Date.now()
  }, 1000)
  window.addEventListener('keydown', handleGlobalKeydown)
})

// 批量决策走的是 aiToolCaller.approveProposals / rejectProposals，绕过了本组件的
// onApprove/onReject，所以卡片不会自己知道状态变了。面板递增 refreshTick 通知重读，
// 否则批量确认后那几张卡片还挂着"待确认"和可点的按钮（再点会得到"提案不存在"）。
watch(
  () => props.refreshTick,
  () => {
    if (props.refreshTick !== undefined && props.refreshTick > 0) load()
  },
)

onBeforeUnmount(() => {
  if (tickTimer) clearInterval(tickTimer)
  window.removeEventListener('keydown', handleGlobalKeydown)
  // 终态（过期/已执行/已拒绝）或面板被销毁：清理 tool-caller 登记表。
  // 原来只有 onReject 一条路径会 discardProposal，于是提案过期后用户直接走开、
  // 组件卸载、以及 AIChatPanel 的 clearChat() 都会在单例 Map 里留下
  // { proposal, toolName, params }——params 是完整的写操作内容，直到进程结束才释放。
  if (status.value !== 'pending') aiToolCaller.discardProposal(props.proposalId)
})
</script>

<template>
  <div class="proposal-diff-card" :class="`pdc-${status}`">
    <!-- 头部：工具名 + 目标实体 + 状态徽标 -->
    <div class="pdc-header">
      <el-icon class="pdc-header-icon"><Tools /></el-icon>
      <span class="pdc-title">{{ toolLabel }}</span>
      <span v-if="preview?.targetEntityName" class="pdc-target">
        {{ entityTypeLabel }} · {{ preview.targetEntityName }}
      </span>
      <el-tag size="small" :type="statusMeta.tagType" effect="light" class="pdc-status-tag">
        {{ statusMeta.label }}
      </el-tag>
    </div>

    <!-- 加载中 -->
    <div v-if="loading" class="pdc-loading">加载提案预览…</div>

    <template v-else-if="preview">
      <!-- K-5 决策说明：目标 / 规范依据 / 影响范围 / 风险等级 -->
      <div v-if="decision" class="pdc-decision">
        <div class="pdc-decision-goal">
          <span class="pdc-risk-badge" :class="riskMeta.cls">{{ riskMeta.label }}</span>
          <span v-if="!decision.reversible" class="pdc-irreversible">不可逆</span>
          <span class="pdc-goal-text">{{ decision.goal || toolLabel }}</span>
        </div>
        <div v-if="decision.impactSummary" class="pdc-decision-impact">{{ decision.impactSummary }}</div>
        <div v-if="decision.ruleBasis.length > 0" class="pdc-decision-basis">
          <span class="pdc-basis-label">依据</span>
          <ul>
            <li v-for="(basis, i) in decision.ruleBasis" :key="i">{{ basis }}</li>
          </ul>
        </div>
        <div v-if="decision.warnings.length > 0" class="pdc-decision-warnings">
          <el-icon><Warning /></el-icon>
          <ul>
            <li v-for="(w, i) in decision.warnings" :key="i">{{ w }}</li>
          </ul>
        </div>
      </div>

      <!-- 字段级 Diff -->
      <div v-if="diffs.length > 0" class="pdc-diff">
        <div v-for="d in diffs" :key="d.field" class="pdc-row" :class="{ unchanged: !d.changed }">
          <div class="pdc-field">{{ d.field }}</div>
          <div class="pdc-values">
            <span class="pdc-before" :class="{ empty: d.before === null || d.before === undefined }">
              {{ formatValue(d.before) }}
            </span>
            <el-icon class="pdc-arrow"><Right /></el-icon>
            <span class="pdc-after">{{ formatValue(d.after) }}</span>
          </div>
        </div>
      </div>
      <!-- standardize 产出的规划对比：重命名的「原名 → 规范新名」走这里 -->
      <div v-else-if="planDiffs.length > 0" class="pdc-diff">
        <div class="pdc-payload-note">按 Casy 规范规划的前后对比：</div>
        <div v-for="d in planDiffs" :key="d.field" class="pdc-row">
          <div class="pdc-field">{{ d.field }}</div>
          <div class="pdc-values">
            <span class="pdc-before" :class="{ empty: d.before === null || d.before === undefined }">
              {{ formatValue(d.before) }}
            </span>
            <el-icon class="pdc-arrow"><Right /></el-icon>
            <span class="pdc-after">{{ formatValue(d.after) }}</span>
          </div>
        </div>
      </div>
      <!-- 修前只有上面那个 v-else 一句"无字段级变更明细"：实体不在后端白名单里的
           写操作（收件箱处理/归档/忽略、保存设置、配置 AI、建提醒规则、手动同步）
           全都落到这里，而它们恰恰是最需要看清内容的几项。改成把 payload 摊开。 -->
      <div v-else-if="payloadEntries.length > 0" class="pdc-diff">
        <div class="pdc-payload-note">
          该操作没有可对比的实体记录，以下是将要写入的内容：
        </div>
        <div v-for="entry in payloadEntries" :key="entry.key" class="pdc-row">
          <div class="pdc-field">{{ entry.key }}</div>
          <div class="pdc-values">
            <span class="pdc-after">{{ formatValue(entry.value) }}</span>
          </div>
        </div>
      </div>
      <div v-else class="pdc-no-diff">无字段级变更明细</div>

      <!-- 底部：过期时间 + 操作/终态 -->
      <div class="pdc-footer">
        <span v-if="status === 'pending'" class="pdc-expires">
          <el-icon><Clock /></el-icon>
          {{ expiresText }}
        </span>
        <span v-else class="pdc-terminal">
          <el-icon v-if="status === 'executed'"><CircleCheck /></el-icon>
          <el-icon v-else-if="status === 'rejected'"><CircleClose /></el-icon>
          <el-icon v-else><Warning /></el-icon>
          {{ statusMeta.label }}
        </span>

        <el-button v-if="status==='pending' || status==='expired'" size="small" :disabled="!!acting" @click="onRenew">重新核对并续期（不执行）</el-button>
        <div v-if="status === 'pending'" class="pdc-actions">
          <el-button size="small" :loading="acting === 'reject'" @click="onReject">
            拒绝
            <kbd class="pdc-kbd">Esc</kbd>
          </el-button>
          <el-button
            size="small"
            type="primary"
            :loading="acting === 'approve'"
            @click="onApprove"
          >
            确认变更
            <kbd class="pdc-kbd">⌘/Ctrl↵</kbd>
          </el-button>
        </div>
      </div>
    </template>

    <!-- 读取失败。原来这里写死"提案不存在或已被清理"，而 getProposalPreview 走的是
         tauriCall：任何失败都弹一个 toast 然后返回 null。于是库被备份锁住时，
         卡片永久显示"提案不存在"，toast 里却是 database is locked——
         用户以为提案被回收了，不再去找它，卡片也永远不会重试。
         get_proposal_preview 返回的是 Result<ProposalPreviewDto, String> 而不是 Option，
         null 只可能是"调用失败"，"行真的没了"会以错误串 提案不存在: <id> 出现在 toast 里。 -->
    <div v-else-if="loadError" class="pdc-loading">
      提案预览读取失败：{{ loadError }}
      <el-button size="small" text :loading="loading" @click="load">重试</el-button>
    </div>
    <div v-else class="pdc-loading">提案不存在或已被清理</div>
  </div>
</template>

<style scoped>
.proposal-diff-card {
  max-width: 88%;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  overflow: hidden;
  font-size: 13px;
}

.pdc-pending {
  border-color: var(--c-warning);
}

.pdc-header {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 12px;
  background: var(--c-bg-subtle);
  border-bottom: 1px solid var(--c-border-light);
}

.pdc-header-icon {
  color: var(--c-primary);
  flex-shrink: 0;
}

.pdc-title {
  font-weight: 600;
  color: var(--c-text-heading);
  font-family: var(--font-mono);
  font-size: 12px;
}

.pdc-target {
  color: var(--c-text-secondary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  flex: 1;
  min-width: 0;
}

.pdc-status-tag {
  flex-shrink: 0;
}

.pdc-loading {
  padding: 16px 12px;
  color: var(--c-text-secondary);
}

/* ── K-5 决策说明（目标 / 依据 / 影响 / 风险） ─────────────────────────── */

.pdc-decision {
  padding: 10px 12px;
  border-bottom: 1px solid var(--c-border-light);
  background: var(--c-bg-subtle);
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.pdc-decision-goal {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.pdc-goal-text {
  font-weight: 600;
  color: var(--c-text-heading);
  line-height: 1.4;
}

.pdc-risk-badge {
  flex-shrink: 0;
  font-size: 11px;
  line-height: 1;
  padding: 3px 6px;
  border-radius: var(--c-radius-sm);
  border: 1px solid currentColor;
  font-family: var(--font-mono);
}

.pdc-risk-low {
  color: var(--c-success);
}

.pdc-risk-medium {
  color: var(--c-warning);
}

.pdc-risk-high {
  color: var(--c-danger);
}

.pdc-irreversible {
  flex-shrink: 0;
  font-size: 11px;
  line-height: 1;
  padding: 3px 6px;
  border-radius: var(--c-radius-sm);
  background: var(--c-danger-light);
  color: var(--c-danger);
}

.pdc-decision-impact {
  font-size: 12px;
  color: var(--c-text-secondary);
  line-height: 1.5;
}

.pdc-decision-basis {
  display: flex;
  gap: 6px;
  font-size: 12px;
  color: var(--c-text-secondary);
  line-height: 1.5;
}

.pdc-basis-label {
  flex-shrink: 0;
  color: var(--c-primary);
  font-family: var(--font-mono);
}

.pdc-decision-basis ul,
.pdc-decision-warnings ul {
  margin: 0;
  padding-left: 16px;
}

.pdc-decision-warnings {
  display: flex;
  gap: 6px;
  font-size: 12px;
  color: var(--c-warning);
  line-height: 1.5;
}

.pdc-decision-warnings .el-icon {
  flex-shrink: 0;
  margin-top: 2px;
}

.pdc-diff {
  padding: 6px 0;
}

.pdc-row {
  display: flex;
  gap: 12px;
  padding: 6px 12px;
  border-bottom: 1px solid var(--c-border-lighter);
}

.pdc-row:last-child {
  border-bottom: none;
}

.pdc-row.unchanged {
  opacity: 0.55;
}

.pdc-field {
  width: 120px;
  flex-shrink: 0;
  color: var(--c-text-secondary);
  font-family: var(--font-mono);
  font-size: 12px;
  padding-top: 1px;
  overflow: hidden;
  text-overflow: ellipsis;
}

.pdc-values {
  display: flex;
  align-items: center;
  gap: 8px;
  flex: 1;
  min-width: 0;
  flex-wrap: wrap;
}

.pdc-before {
  background: var(--c-danger-light);
  color: var(--c-danger);
  text-decoration: line-through;
  border-radius: var(--c-radius-sm);
  padding: 1px 6px;
  word-break: break-all;
}

.pdc-before.empty {
  text-decoration: none;
  background: transparent;
  color: var(--c-text-placeholder);
}

.pdc-arrow {
  color: var(--c-text-placeholder);
  flex-shrink: 0;
}

.pdc-after {
  background: var(--c-success-light);
  color: var(--c-success);
  border-radius: var(--c-radius-sm);
  padding: 1px 6px;
  word-break: break-all;
}

.pdc-payload-note {
  padding: 0 0 8px;
  font-size: 12px;
  color: var(--c-text-secondary);
  line-height: 1.5;
}

.pdc-no-diff {
  padding: 12px;
  color: var(--c-text-placeholder);
}

.pdc-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 8px 12px;
  border-top: 1px solid var(--c-border-light);
  background: var(--c-bg-subtle);
}

.pdc-expires,
.pdc-terminal {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 12px;
  color: var(--c-text-secondary);
}

.pdc-actions {
  display: flex;
  gap: 8px;
}

.pdc-kbd {
  margin-left: 6px;
  font-family: var(--font-mono);
  font-size: 10px;
  opacity: 0.65;
}
</style>
