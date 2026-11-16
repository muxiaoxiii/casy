<script setup>
import { useRouter } from 'vue-router'
import { ElMessage } from 'element-plus'
import { ref, computed, onMounted, onBeforeUnmount } from 'vue'
import { casyContext } from '../../../core/plugin/context'
const router = useRouter()
import { View, RefreshRight, Timer, Check } from '../../../shared/icons'
import EmptyState from '../../../shared/components/EmptyState.vue'

// ============================================================
// 数据
// ============================================================
const logs = ref([])
const loading = ref(false)
const activeTab = ref('all')

// ============================================================
// 解析提醒消息，提取结构化信息
// ============================================================
function parseReminderMessage(message) {
  const result = { caseName: '', type: '', dueDate: '', daysLeft: null, status: '' }
  const lines = message.split('\n')
  for (const line of lines) {
    // 任务提醒的模板是 `任务: …\n关联案件: …`（reminder.rs:450 的
    // format!("任务: {}\n关联案件: {}\n截止日期: {}\n状态: {}")），
    // 前缀不是"案件:"。原来只认"案件:"，于是**每一行任务提醒都显示
    // "未知案件"**，而案件名就在 message 里躺着。
    // 注意不能用 line.replace('案件:', '')——'关联案件: X'.replace 会把
    // 第一处"案件:"替换掉得到"关 X"。按前缀长度切才对。
    if (line.startsWith('关联案件:')) result.caseName = line.slice('关联案件:'.length).trim()
    else if (line.startsWith('案件:')) result.caseName = line.slice('案件:'.length).trim()
    if (line.startsWith('期限:')) result.type = line.replace('期限:', '').trim()
    if (line.startsWith('任务:')) result.type = line.replace('任务:', '').trim()
    if (line.startsWith('庭审:')) result.type = line.replace('庭审:', '').trim()
    if (line.startsWith('截止日期:')) result.dueDate = line.replace('截止日期:', '').trim()
    if (line.startsWith('日期:')) result.dueDate = line.replace('日期:', '').trim()
    if (line.startsWith('剩余:')) {
      const m = line.match(/-?\d+/)
      if (m) result.daysLeft = parseInt(m[0])
    }
    if (line.startsWith('状态:')) result.status = line.replace('状态:', '').trim()
  }
  return result
}

// ============================================================
// R1-R4 分级计算
// 优先使用后端 reminder_log.level，回退到前端解析（兼容旧数据）
// ============================================================
function classifyLevel(entry) {
  if (entry.level && ['R1', 'R2', 'R3', 'R4'].includes(entry.level)) {
    return entry.level
  }
  const parsed = parseReminderMessage(entry.message)
  const days = parsed.daysLeft

  if (days === null) {
    // 无法解析天数，根据 ruleId 关联规则或回退
    if (parsed.status.includes('逾期') || parsed.status.includes('overdue')) return 'R4'
    return 'R1'
  }
  if (days < 0) return 'R4'
  if (days === 0) return 'R3'
  if (days <= 1) return 'R2'
  return 'R1'
}

/** 已处理的提醒 id。后端没有 dismissed 状态可写（见模板里的说明），
 *  所以"不复发"这一层由前端在本次会话内兜住：标记后立刻从列表和统计里摘掉。
 *  刷新页面会回来——这是后端能力边界，不是漏做。 */
const acknowledgedIds = ref(new Set())
const acknowledgingId = ref('')

const enrichedLogs = computed(() => {
  return logs.value
    // 用户标了"已处理"的本会话内不再出现，也不计入下面的级别统计
    .filter(entry => !acknowledgedIds.value.has(entry.id))
    .map(entry => {
      const parsed = parseReminderMessage(entry.message)
      const level = classifyLevel(entry)
      return { ...entry, parsed, level }
    })
})

/**
 * 级别配色。
 *
 * 修前两处问题：
 * 1. R4 的 tagType 是空串 ''。Element Plus 的 tag 用 `ns.m(type || "primary")`
 *    （node_modules/element-plus/es/components/tag/src/tag.vue_...:27），
 *    空串不是"中性"而是**回落成 primary 蓝**。于是严重度梯度读成
 *    R1 橙 / R2 橙 / R3 红 / **R4 蓝** —— 最严重的一级拿到最平静的颜色，
 *    而同一行左侧的级别牌是红的。统计卡和列表行两处都中招。
 * 2. color 写死 EP hex（#E6A23C/#F56C6C/#C00000），这些值不属于任何一套主题，
 *    暗色主题下会被当成亮色块用。现在走语义令牌，8 套主题各自有值。
 */
const levelConfig = {
  R1: { label: 'R1 温和', color: 'var(--c-warning)', tone: 'warning', desc: '截止前 T-3 天' },
  R2: { label: 'R2 明确', color: 'var(--c-warning)', tone: 'warning', desc: '截止前 T-1 天' },
  R3: { label: 'R3 强提醒', color: 'var(--c-danger)', tone: 'danger', desc: '到期当天' },
  R4: { label: 'R4 逾期', color: 'var(--c-danger)', tone: 'danger', desc: '超过截止' },
}

// ============================================================
// 统计
// ============================================================
const stats = computed(() => {
  const map = { R1: 0, R2: 0, R3: 0, R4: 0 }
  for (const item of enrichedLogs.value) {
    map[item.level]++
  }
  return map
})

// ============================================================
// 当前 Tab 过滤
// ============================================================
const filteredLogs = computed(() => {
  if (activeTab.value === 'all') return enrichedLogs.value
  return enrichedLogs.value.filter(item => item.level === activeTab.value)
})

const tabs = [
  { key: 'all', label: '全部' },
  { key: 'R1', label: 'R1 温和' },
  { key: 'R2', label: 'R2 明确' },
  { key: 'R3', label: 'R3 强提醒' },
  { key: 'R4', label: 'R4 逾期' },
]

// ============================================================
// 操作
// ============================================================
const loadError = ref('')
/** 请求序号：连点"刷新"时过期响应不许写状态 */
let logRevision = 0

async function acknowledge(item) {
  if (acknowledgingId.value) return
  acknowledgingId.value = item.id
  try {
    const res = await casyContext.reminder.recordFeedback({
      reminderLogId: item.id,
      taskId: item.taskId || null,
      // 只能送 snoozed：reminder_log.status 的 CHECK 里没有 dismissed
      status: 'snoozed',
    })
    if (!res.ok) { ElMessage.error(res.error || '标记失败，请重试'); return }
    acknowledgedIds.value.add(item.id)
    ElMessage.success('已标记为处理过，本条不再计入提醒计数')
  } catch (e) {
    ElMessage.error(String(e) || '标记失败，请重试')
  } finally {
    acknowledgingId.value = ''
  }
}

async function loadLogs() {
  const request = ++logRevision
  loading.value = true
  loadError.value = ''
  try {
    const res = await casyContext.reminder.log(200)
    if (request !== logRevision) return
    if (res.ok && res.data) {
      logs.value = res.data
    } else {
      // 审计 P2：失败不得展示虚假"已发送"数据——显式错误态 + 可重试
      loadError.value = res.error || '提醒记录加载失败'
      logs.value = []
    }
  } catch (e) {
    if (request !== logRevision) return
    // 原来没有 try/catch。main.js 是不等 initializePluginSystem() 就 app.mount() 的
    // （src/main.js:61-69），窗口期内深链到 /reminder 时 casyContext.reminder 还是
    // undefined（context.ts 的 Proxy 对缺失服务返回 undefined，不抛），于是这里抛
    // TypeError、onMounted 不接 → loading 永真 → 列表一直转圈，
    // 而 el-alert 要等 loadError 才渲染，用户连重试按钮都看不到。
    loadError.value = e instanceof Error ? e.message : '提醒记录加载失败'
    logs.value = []
  } finally {
    if (request === logRevision) loading.value = false
  }
}

function getDaysTagType(days) {
  // days 为 null（消息里没有"剩余:"行）时，`null <= 1` 成立，原来会拿到
  // warning 橙色——而文案显示的是"-"。给一个没有信息的标签上警示色。
  if (days === null || days === undefined) return 'info'
  if (days <= 0) return 'danger'
  if (days === 1) return 'warning'
  return 'info'
}

function getDaysText(days) {
  if (days === null) return '-'
  if (days < 0) return `逾期 ${Math.abs(days)} 天`
  if (days === 0) return '今天到期'
  return `${days} 天后`
}

function viewDetail(entry) {
  if (entry.caseId) router.push({ name: 'case-detail', params: { id: entry.caseId } })
  else if (entry.taskId) router.push({ path: '/tasks', query: { edit: entry.taskId } })
}

// ============================================================
// 生命周期
// ============================================================
onMounted(loadLogs)
onBeforeUnmount(() => { logRevision++ })
</script>

<template>
  <div class="reminder-view">
    <!-- 顶部统计卡片 -->
    <div class="stats-row">
      <div
        v-for="(cfg, key) in levelConfig"
        :key="key"
        class="stat-card"
        role="button" tabindex="0" :aria-pressed="activeTab === key" @keydown.enter="activeTab = key" @keydown.space.prevent="activeTab = key"
        :class="{ active: activeTab === key }"
        :style="{ borderColor: cfg.color }"
        @click="activeTab = key"
      >
        <div class="stat-card-head">
          <!-- 修前 effect="dark" + EP hex：白字压在 #E6A23C 上只有 2.2:1。
               现在用 scoped .level-tag 自己画（浅底 + 语义色字），8 套主题都成立。 -->
          <el-tag class="level-tag" :class="'level-tag--' + cfg.tone" size="small" round>{{ cfg.label }}</el-tag>
        </div>
        <div class="stat-card-count" :style="{ color: cfg.color }">{{ stats[key] }}</div>
        <div class="stat-card-desc">{{ cfg.desc }}</div>
      </div>
    </div>

    <!-- Tab 分页 + 列表 -->
    <div class="reminder-body">
      <div class="reminder-tabs">
        <!-- 修前是裸 <div> + @click：没有 role、没有 tabindex、没有 @keydown。
             这一行带着每级的计数，是视觉上最主导的筛选控件，键盘用户却一个都
             Tab 不到（只能绕道上面四张有 role/tabindex 的统计卡）。
             现在改成真 <button>，键盘和读屏都走同一条路。 -->
        <button
          v-for="tab in tabs"
          :key="tab.key"
          type="button"
          class="tab-btn"
          :class="{ active: activeTab === tab.key }"
          :aria-pressed="activeTab === tab.key"
          @click="activeTab = tab.key"
        >
          {{ tab.label }}
          <span v-if="tab.key !== 'all'" class="tab-count">{{ stats[tab.key] || 0 }}</span>
        </button>
        <div class="tab-spacer" />
        <el-button size="small" :icon="RefreshRight" aria-label="刷新提醒记录" @click="loadLogs" :loading="loading">刷新</el-button>
      </div>

      <!-- 列表 -->
      <div class="reminder-list" v-loading="loading">
        <el-alert v-if="loadError" :title="loadError" type="error" :closable="false"><el-button text @click="loadLogs">重试</el-button></el-alert>
        <div v-if="filteredLogs.length === 0 && !loadError" class="empty-state">
          <EmptyState
            v-if="activeTab !== 'all'"
            type="search"
            title="暂无提醒记录"
            description="该级别下暂无记录，可切换其他级别查看"
            action-text="查看全部"
            @action="activeTab = 'all'"
          />
          <EmptyState v-else type="custom" hide-action title="暂无提醒记录" />
        </div>

        <div
          v-for="item in filteredLogs"
          :key="item.id"
          class="reminder-item"
          :class="[`level-${item.level}`]"
        >
          <!-- 左侧级别标识 -->
          <div class="item-level" :class="'level-' + item.level">
            {{ item.level }}
          </div>

          <!-- 主体信息 -->
          <div class="item-body">
            <div class="item-top">
              <span class="item-case">{{ item.parsed.caseName || '未知案件' }}</span>
              <el-tag class="level-tag" :class="'level-tag--' + levelConfig[item.level].tone" size="small">
                {{ levelConfig[item.level].label }}
              </el-tag>
            </div>
            <div class="item-type">{{ item.parsed.type || '提醒' }}</div>
            <div class="item-meta">
              <span class="meta-date ui-row">
                <el-icon><Timer /></el-icon>
                {{ item.parsed.dueDate || '-' }}
              </span>
              <el-tag
                :type="getDaysTagType(item.parsed.daysLeft)"
                size="small"
                round
                effect="plain"
              >
                {{ getDaysText(item.parsed.daysLeft) }}
              </el-tag>
              <span class="meta-channel">{{ item.channel }}</span>
              <span class="meta-time">{{ item.sentAt || '' }}</span>
            </div>
          </div>

          <!-- 右侧操作 -->
          <div class="item-actions">
            <el-button v-if="item.caseId || item.taskId" size="small" text type="primary" @click="viewDetail(item)">
              <el-icon><View /></el-icon> 查看
            </el-button>
            <!-- 修前这一区只有一个"查看"：整个列表只能看、不能标记。
                 reminder_log 是 append-only 到 casyContext.reminder.log(200) 的硬上限，
                 一条用户已经办完的 R4 会永远留在列表里、并且一直计入 R4 统计卡。
                 record_reminder_feedback 全链路都在（commandMap / services/reminder.ts:48 /
                 reminder.rs:1689），却只有 ReminderToast 一个调用方。
                 注意：reminder_log.status 的 CHECK 只允许 sent/failed/snoozed/deferred
                 （db/schema.rs:1791-1792），**没有 dismissed**，所以这里只能送 'snoozed' ——
                 后端据此把该行标成 snoozed 并写一条 reminded 行为事件。
                 另外 already_sent()（reminder.rs:1047-1081）数行数时**不带 status 过滤**，
                 也就是说这个窗口内本来就不会重发，标记不会让情况变好也不会变坏。 -->
            <el-button
              size="small"
              text
              :loading="acknowledgingId === item.id"
              :disabled="acknowledgingId !== ''"
              @click="acknowledge(item)"
            >
              <el-icon><Check /></el-icon> 已处理
            </el-button>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.reminder-view {
  height: 100%;
  display: flex;
  flex-direction: column;
  padding: 20px;
  gap: 20px;
  overflow: hidden;
}

/* ── 统计卡片行 ──────────────────────────────── */
/* 修前固定 repeat(4, 1fr) 且没有任何媒体查询：四张统计卡在任何窗口宽度下
   都挤在一行，窄窗里 28px 的数字加 el-tag 就溢出。 */
.stats-row {
  display: grid;
  grid-template-columns: repeat(4, 1fr);
  gap: 12px;
  flex-shrink: 0;
}

@media (max-width: 900px) {
  .stats-row { grid-template-columns: repeat(2, 1fr); }
}

@media (max-width: 480px) {
  .stats-row { grid-template-columns: 1fr; }
}

.stat-card {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  /* 修前 #ddd：暗色主题下每张卡左缘一道亮灰线。默认交给 --c-border-strong；
     模板上的 :style="{ borderColor: cfg.color }"（cfg.color 现在是 var(--c-*)）
     会在选中时整圈盖掉它，左缘也就跟着变成级别色。 */
  border-left: 3px solid var(--c-border-strong);
  border-radius: 8px;
  padding: 14px 16px;
  cursor: pointer;
  transition:
    box-shadow var(--motion-fast) var(--ease-out),
    border-color var(--motion-fast) var(--ease-out);
}

.stat-card:hover {
  box-shadow: var(--shadow-sm);
}

.stat-card.active {
  box-shadow: var(--shadow-md);
}

.stat-card-head {
  margin-bottom: 8px;
}

.stat-card-count {
  font-size: 28px;
  font-weight: 700;
  line-height: 1;
  margin-bottom: 4px;
}

.stat-card-desc {
  font-size: 12px;
  color: var(--gray-400);
}

/* ── Tab 行 ─────────────────────────────────── */
.reminder-body {
  flex: 1;
  display: flex;
  flex-direction: column;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: 8px;
  overflow: hidden;
}

.reminder-tabs {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 4px;
  padding: 10px 16px;
  /* 修前 #F0F0F0：三套暗色主题的 --c-border 是 #145365/#303744/#2a3a52，
     于是整个暗色列表的每条分割线都是一道亮白 1px。 */
  border-bottom: 1px solid var(--c-border);
  flex-shrink: 0;
}

/* 修前这些筛选 tab 是裸 <div> + @click：没有 role、没有 tabindex、没有 @keydown。
   带每级计数的这一行是视觉上最主导的控件，键盘用户却一个都 Tab 不到
   （只能绕道上面四张有 role/tabindex 的统计卡）。 */
.tab-btn {
  padding: 6px 14px;
  border-radius: 6px;
  font-size: 13px;
  color: var(--c-text-regular);
  cursor: pointer;
  transition:
    background var(--motion-fast) var(--ease-out),
    color var(--motion-fast) var(--ease-out);
  display: flex;
  align-items: center;
  gap: 6px;
}

.tab-btn:hover {
  background: var(--c-bg-hover);
}

.tab-btn:active { background: var(--c-bg-selected); }

.tab-btn:focus-visible { outline: 2px solid var(--c-primary); outline-offset: 2px; }

/* 修前 #EFF6FF 底 + #2563EB 字：暗色主题里是一粒白药丸落在深色 tab 栏上 */
.tab-btn.active {
  background: var(--c-primary-light);
  color: var(--c-primary);
  font-weight: 500;
}

.tab-count {
  font-size: 11px;
  background: var(--c-border);
  /* 修前 #606266 压在 var(--c-border) 上 ≈ 2.1:1 */
  color: var(--c-text-secondary);
  border-radius: 999px;
  padding: 1px 6px;
  min-width: 18px;
  text-align: center;
}

.tab-btn.active .tab-count {
  background: var(--c-primary-soft);
  color: var(--c-primary);
}

.tab-spacer {
  flex: 1;
}

/* ── 提醒列表 ──────────────────────────────── */
.reminder-list {
  flex: 1;
  overflow-y: auto;
  padding: 8px;
}

.empty-state {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  height: 300px;
  color: var(--gray-300);
}

.empty-state p {
  margin-top: 12px;
  font-size: 14px;
}

/* 修前这一整段写死 6 个 hex，而列表底色是 var(--c-bg-card)。
   实测对比度（#303133 案件名 / #606266 期限类型）：
     dark        #181D27  →  1.30 : 1  /  2.76 : 1
     docket-dark #111c2e  →  1.31 : 1  /  2.80 : 1
     solarized-dark #073642 → 1.00 : 1 / 2.13 : 1
   也就是说三套暗色主题里**每一条提醒的案件名都看不见**，只剩橙色的级别牌、
   el-tag、期限类型和 meta 行。.level-R4 的 #FFF5F5 更是在暗色列表里
   横一块纯白卡片，整个列表看着断成两截。
   现在全部走语义令牌；R4 用 --bg-risk-weak + --c-danger，
   R3/R2/R1 用 --c-danger / --c-warning。 */
.reminder-item {
  display: flex;
  align-items: stretch;
  gap: 12px;
  padding: 12px 14px;
  border: 1px solid var(--c-border);
  border-radius: 8px;
  margin-bottom: 8px;
  transition:
    border-color var(--motion-fast) var(--ease-out),
    box-shadow var(--motion-fast) var(--ease-out),
    background var(--motion-fast) var(--ease-out);
  background: var(--c-bg-card);
}

.reminder-item:hover {
  border-color: var(--c-border-strong);
  box-shadow: var(--shadow-sm);
}

.reminder-item.level-R4 {
  border-left: 3px solid var(--c-danger);
  background: var(--bg-risk-weak);
}

.reminder-item.level-R3 {
  border-left: 3px solid var(--c-danger);
}

.reminder-item.level-R2 {
  border-left: 3px solid var(--c-warning);
}

.reminder-item.level-R1 {
  border-left: 3px solid var(--c-warning);
  opacity: 0.85;
}

/* 左侧级别标识。
   修前 color:#fff 压在 levelConfig.color 上：暗色主题的 --c-warning/#C49646
   配白字只有 2.3:1。改成"浅底 + 语义色字"——--c-warning-light 在亮色主题是
   #F6F3EA、在暗色主题是 #362912，两个方向都和 --c-warning 形成足够对比，
   不需要新造 contrast 令牌。 */
.item-level {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 36px;
  min-height: 36px;
  border-radius: 6px;
  font-size: 12px;
  font-weight: 700;
  flex-shrink: 0;
  align-self: center;
}

.item-level.level-R1, .item-level.level-R2 {
  background: var(--bg-warning-weak);
  color: var(--c-warning);
}

.item-level.level-R3, .item-level.level-R4 {
  background: var(--bg-risk-weak);
  color: var(--c-danger);
}

/* 级别牌：浅底 + 语义色字，替掉 effect="dark" 的 EP 白字压 hex */
.level-tag { --el-tag-bg-color: var(--c-bg-subtle); --el-tag-border-color: var(--c-border); --el-tag-text-color: var(--c-text); }
.level-tag--warning { --el-tag-bg-color: var(--bg-warning-weak); --el-tag-border-color: var(--c-warning); --el-tag-text-color: var(--c-warning); }
.level-tag--danger { --el-tag-bg-color: var(--bg-risk-weak); --el-tag-border-color: var(--c-danger); --el-tag-text-color: var(--c-danger); }

/* 主体 */
.item-body {
  flex: 1;
  min-width: 0;
}

.item-top {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 4px;
}

.item-case {
  font-size: 14px;
  font-weight: 600;
  /* 修前 #303133：三套暗色主题下与 --c-bg-card 只有 1.00–1.31:1，完全看不见 */
  color: var(--c-text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.item-type {
  font-size: 13px;
  /* 修前 #606266：暗色下 2.13–2.80:1，同样不达 AA */
  color: var(--c-text-secondary);
  margin-bottom: 6px;
}

/* 修前没有 flex-wrap：四个子元素（日期 + tag + 渠道 + 时间）在 .item-body
   （min-width:0）里被压到比内容还窄，结果不是换行而是溢出。 */
.item-meta {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 10px;
  font-size: 12px;
  color: var(--gray-400);
}

.meta-date {
  gap: 3px;
}

.meta-channel {
  padding: 1px 6px;
  background: var(--gray-50);
  border-radius: 4px;
}

/* 右侧操作 */
.item-actions {
  display: flex;
  flex-direction: column;
  justify-content: center;
  gap: 2px;
  flex-shrink: 0;
}
</style>
