<script setup lang="ts">
/**
 * NotificationBell —— W2 Linear 式安静通知中心（顶栏入口）
 *
 * 设计语义：
 * - Inbox-Zero：通知是"待处理项"而非历史记录，「处理掉」即从列表消失；
 * - 克制的灰蓝角标（不用刺眼红），未读为 0 时不显示角标；
 * - 60s 轮询未读数，面板打开时拉取全量列表；
 * - payloadJson 含 caseId/taskId 时点击跳转对应路由（/cases/:id、/tasks）。
 */
import { casyContext } from '../../../core/plugin/context'
import { observeChanges } from '../../../core/observeChanges'
import { computed, ref, onMounted, onUnmounted } from 'vue'
import { useRouter } from 'vue-router'
import { ElMessage } from 'element-plus'
import { Bell, AlarmClock, InfoFilled, Check, Delete, CircleCheck } from '../../../shared/icons'
import { tauriCall, tauriCallSafe } from '../../../core/tauriBridge'
import type { AppNotification } from '../../../types/bindings'
import EmptyState from '../../../shared/components/EmptyState.vue'

// ── 本地类型契约 ──
// AppNotification 与 bindings.ts 里的生成产物一字不差，这里直接引生成产物，
// 不留第二份定义（同一套字段两个源头，后端加字段时只会改到一个）。
interface NotificationPayload {
  caseId?: string | null
  taskId?: string | null
  calendarDate?: string | null
  level?: string | null
}

const router = useRouter()

const unreadCount = ref(0)
const notifications = ref<AppNotification[]>([])
// R2：待处理 / 已处理两个视图（read_at 一直有，此前只展示未读，"处理掉"后无从回看）
const activeTab = ref('pending')
/** 稍后提醒的定时器：id -> timer（应用退出即失效，UI 已明确标注） */
const snoozeTimers = new Map<string, ReturnType<typeof setTimeout>>()
const panelOpen = ref(false)
const listLoading = ref(false)
const listError = ref('')
const countError = ref('')
const bellRef = ref<HTMLElement | null>(null)

/**
 * 本地改动序号。
 *
 * dismiss / snooze / 标记已读 都会改 `notifications`，而 `observeChanges`
 * （80ms 防抖）随时可能再拉一次全量列表。若那份快照的请求发生在某次本地改动
 * **之前**，它就不包含那次改动：直接覆盖会把用户刚"处理掉"的那条又放回列表里，
 * 看起来就是"点了没用，它自己长回来了"。
 */
let localMutation = 0
/** 全量列表请求序号：连开/连关面板时过期响应不许覆盖新响应 */
let listRequest = 0
/** 角标轮询序号：60s 轮询与事件触发的刷新并发时，慢的那个不许回退数字 */
let countRequest = 0

onUnmounted(() => { for (const timer of snoozeTimers.values()) clearTimeout(timer); snoozeTimers.clear() })
onUnmounted(observeChanges(casyContext, ['task','calendar','holiday'], async () => { await refreshUnread(); if (panelOpen.value) await loadList() }))

let pollTimer: ReturnType<typeof setInterval> | null = null

async function refreshUnread() {
  const request = ++countRequest
  const n = await tauriCall('unread_notification_count', {}, { silent: true })
  if (request !== countRequest) return
  if (typeof n === 'number') { unreadCount.value = n; countError.value = '' }
  else {
    // 角标轮询失败：不得静默显示 0（那等于"没有待办"）
    countError.value = '未读数量读取失败'
    console.warn('[Casy] 未读通知数量读取失败')
  }
}

async function loadList() {
  const request = ++listRequest
  const seenMutation = localMutation
  listLoading.value = true
  listError.value = ''
  const list = await tauriCall('list_notifications', {}, { silent: true })
  if (request !== listRequest) return
  listLoading.value = false
  if (seenMutation !== localMutation) return
  if (Array.isArray(list)) notifications.value = list
  else {
    // 读取失败不得渲染成"暂无待处理通知"
    listError.value = '通知列表读取失败'
    console.warn('[Casy] 通知列表读取失败')
  }
}

const pendingList = computed(() => notifications.value.filter((n) => !n.readAt))
const handledList = computed(() => notifications.value.filter((n) => !!n.readAt))
const visibleList = computed(() => activeTab.value === 'handled' ? handledList.value : pendingList.value)

/** R2：稍后提醒——现在收起，1 小时后按原内容重新写入（应用需保持运行） */
async function snoozeOne(n: AppNotification) {
  localMutation++
  const res = await tauriCallSafe('dismiss_notification', { id: n.id })
  if (!res.ok) { ElMessage.error('稍后提醒设置失败，请重试'); return }
  const idx = notifications.value.findIndex((x) => x.id === n.id)
  if (idx >= 0) notifications.value.splice(idx, 1)
  if (!n.readAt) unreadCount.value = Math.max(0, unreadCount.value - 1)
  const existing = snoozeTimers.get(n.id)
  if (existing) clearTimeout(existing)
  const timer = setTimeout(async () => {
    snoozeTimers.delete(n.id)
    const created = await tauriCallSafe('create_notification', {
      kind: n.type,
      title: n.title,
      body: n.body,
      payloadJson: n.payloadJson,
    })
    if (created.ok) { await loadList(); await refreshUnread() }
    // 1 小时后这条是静默失败的话，用户等的那声提醒就永远不来了
    else ElMessage.error('稍后提醒的通知未能重新创建，请在通知中心手动核对')
  }, 60 * 60 * 1000)
  snoozeTimers.set(n.id, timer)
  ElMessage.success('已稍后提醒：1 小时后重新出现（应用需保持运行）')
}

async function togglePanel() {
  panelOpen.value = !panelOpen.value
  if (panelOpen.value) await loadList()
}

function onItemCommand(command: string, n: AppNotification) {
  if (command === 'snooze') void snoozeOne(n)
  else void dismissOne(n)
}

async function dismissOne(n: AppNotification) {
  // 乐观移除（Inbox-Zero：处理即消失）；失败回滚并提示
  localMutation++
  const idx = notifications.value.findIndex(x => x.id === n.id)
  notifications.value = notifications.value.filter(x => x.id !== n.id)
  if (!n.readAt) unreadCount.value = Math.max(0, unreadCount.value - 1)
  const res = await tauriCallSafe('dismiss_notification', { id: n.id })
  if (!res.ok) {
    if (idx >= 0) notifications.value.splice(Math.min(idx, notifications.value.length), 0, n)
    if (!n.readAt) unreadCount.value += 1
    ElMessage.error('处理通知失败，请重试')
  }
}

async function dismissAll() {
  localMutation++
  const backup = [...notifications.value]
  const backupUnread = unreadCount.value
  // 后端这一句的条件是 dismissed_at IS NULL，**不区分读没读**：点一次"全部清空"，
  // 待处理和已处理档案一起从库里消失（notifications.rs 的
  // dismiss_all_notifications，Rust 侧有测试钉住）。所以本地也整份清空。
  notifications.value = []
  unreadCount.value = 0
  const res = await tauriCallSafe('dismiss_all_notifications', {})
  if (!res.ok) {
    notifications.value = backup
    unreadCount.value = backupUnread
    ElMessage.error('清空失败，请重试')
  }
}

function parsePayload(n: AppNotification): NotificationPayload | null {
  if (!n.payloadJson) return null
  try {
    return JSON.parse(n.payloadJson) as NotificationPayload
  } catch {
    return null
  }
}

function hasTarget(n: AppNotification): boolean {
  const p = parsePayload(n)
  return !!(p && (p.caseId || p.taskId || p.calendarDate))
}

/**
 * 标记已读。
 *
 * 本地先渲染成已读（用户已经点下去、也跳走了，回滚只会更错），所以 IPC 失败时
 * 不能默默算了：库里还是未读，下次打开通知中心这条会回到"待处理"，
 * 用户会以为点坏了。说清楚它会回潮。
 */
async function markRead(n: AppNotification) {
  const marked = await tauriCallSafe('mark_notification_read', { id: n.id })
  if (!marked.ok) ElMessage.error('标记已读失败，重新打开通知中心时它可能仍显示为未读')
}

async function openNotification(n: AppNotification) {
  if (!n.readAt) {
    localMutation++
    unreadCount.value = Math.max(0, unreadCount.value - 1)
    n.readAt = new Date().toISOString()
    void markRead(n)
  }
  const p = parsePayload(n)
  if (p?.calendarDate) {
    panelOpen.value = false
    router.push({ path: '/calendar', query: { date: p.calendarDate, view: 'day' } })
  } else if (p?.caseId) {
    panelOpen.value = false
    router.push(`/cases/${p.caseId}`)
  } else if (p?.taskId) {
    panelOpen.value = false
    // 携带定位 query（TasksView 消费 ?edit= 打开任务抽屉）
    router.push({ path: '/tasks', query: { edit: p.taskId } })
  }
}

function typeIcon(type: string) {
  if (type === 'reminder' || type === 'rest_day_work') return AlarmClock
  return InfoFilled
}

/** 相对时间：刚刚 / n 分钟前 / n 小时前 / 昨天 / 月-日 */
function relativeTime(iso: string | null): string {
  if (!iso) return ''
  // SQLite datetime('now','localtime') 输出 'YYYY-MM-DD HH:MM:SS'，按本地时间解析
  const normalized = iso.includes('T') ? iso : iso.replace(' ', 'T')
  const t = new Date(normalized)
  if (Number.isNaN(t.getTime())) return iso
  const diff = Date.now() - t.getTime()
  const min = Math.floor(diff / 60000)
  if (min < 1) return '刚刚'
  if (min < 60) return `${min} 分钟前`
  const hr = Math.floor(min / 60)
  if (hr < 24) return `${hr} 小时前`
  if (hr < 48) return '昨天'
  return `${t.getMonth() + 1}月${t.getDate()}日`
}

function onClickOutside(e: MouseEvent) {
  if (panelOpen.value && bellRef.value && !bellRef.value.contains(e.target as Node)) {
    // 每条通知的操作菜单是 el-dropdown，Element Plus 默认 teleported=true，
    // 菜单挂在 document.body 上。于是点菜单项的 mousedown 落在 bellRef 外面，
    // 这里先把面板连同 el-dropdown 一起卸载，菜单项的 click 就永远到不了——
    // "处理掉 / 1 小时后再次提醒"整个下拉是死的（用户看到菜单一闪，面板收起）。
    // 不能改成 :teleported="false"：.nc-panel 是 overflow:hidden，菜单会被裁掉。
    // 可见的 .el-popper 只可能由某个 trigger 的 click 打开，而那次 click 若在面板内，
    // 当时并没有关面板，所以这里不关也是自洽的。
    const target = e.target
    if (!(target instanceof Element) || !target.closest('.el-popper, .el-dropdown-menu')) panelOpen.value = false
  }
}

onMounted(() => {
  refreshUnread()
  pollTimer = setInterval(refreshUnread, 60_000)
  document.addEventListener('mousedown', onClickOutside)
})

onUnmounted(() => {
  if (pollTimer) clearInterval(pollTimer)
  document.removeEventListener('mousedown', onClickOutside)
})
</script>

<template>
  <div ref="bellRef" class="nc-root">
    <!-- 铃铛按钮 + 克制灰蓝角标 -->
    <button
      class="nc-bell-btn"
      :class="{ open: panelOpen }"
      title="通知中心"
      @click="togglePanel"
    >
      <el-icon :size="17"><Bell /></el-icon>
      <!-- 修前这里只看 unreadCount > 0。refreshUnread 失败时 countError 被置上、
           而 unreadCount 停在最后一次成功的值上，于是角标和右上角那枚红色 "!"
           同时渲染——两个都 absolute 定位在铃铛右上（.nc-badge top:2px/right:0，
           .nc-count-error top:0/right:-2px），糊成一团谁都读不了。
           读失败时未读数本身就是不可信的，让位给错误标记。 -->
      <span v-if="unreadCount > 0 && !countError" class="nc-badge">
        {{ unreadCount > 99 ? '99+' : unreadCount }}
      </span>
      <el-tooltip v-if="countError" :content="`${countError}，点击重试`" placement="bottom">
        <!-- 修前 role="alert" 挂在一个可点击元素上（role 不匹配：alert 不是交互角色），
             且没有 tabindex/@keydown——"点击重试"这个提示只对鼠标成立。
             现在它是真 button，用 aria-label 说清点击后果，提示交给 el-tooltip。 -->
        <button type="button" class="nc-count-error" :aria-label="`${countError}，点击重试`" @click.stop="refreshUnread">!</button>
      </el-tooltip>
    </button>

    <!-- 自绘 dropdown 面板（transform/opacity 动效） -->
    <transition name="nc-pop">
      <div v-if="panelOpen" class="nc-panel">
        <div class="nc-header">
          <span class="nc-title">通知中心</span>
          <button
            v-if="notifications.length"
            class="nc-clear-all"
            @click="dismissAll"
          >
            <el-icon :size="12"><Delete /></el-icon>
            全部清空
          </button>
        </div>

        <!-- R2：待处理 / 已处理 -->
        <div class="nc-tabs" role="tablist">
          <button role="tab" :aria-selected="activeTab === 'pending'" :class="{ active: activeTab === 'pending' }" @click="activeTab = 'pending'">待处理 {{ pendingList.length }}</button>
          <button role="tab" :aria-selected="activeTab === 'handled'" :class="{ active: activeTab === 'handled' }" @click="activeTab = 'handled'">已处理 {{ handledList.length }}</button>
        </div>

        <div v-if="listLoading" class="nc-empty">加载中…</div>

        <div v-else-if="listError" class="nc-empty nc-error" role="alert">
          <span>{{ listError }}</span>
          <el-button text @click="loadList">重试</el-button>
        </div>

        <div v-else-if="!visibleList.length" class="nc-empty">
          <EmptyState
            type="custom"
            compact
            hide-action
            :title="notifications.length ? (activeTab === 'pending' ? '暂无待处理通知' : '暂无已处理通知') : '一切就绪，暂无待处理通知'"
          />
        </div>

        <div v-else class="nc-list">
          <div
            v-for="n in visibleList"
            :key="n.id"
            class="nc-item"
            :class="{ unread: !n.readAt, clickable: hasTarget(n) }"
            @click="openNotification(n)"
          >
            <span class="nc-item-icon" :data-type="n.type">
              <el-icon :size="14"><component :is="typeIcon(n.type)" /></el-icon>
            </span>
            <div class="nc-item-body">
              <div class="nc-item-top ui-row ui-row--between">
                <span class="nc-item-title">{{ n.title }}</span>
                <span class="nc-item-time">{{ relativeTime(n.createdAt) }}</span>
              </div>
              <p v-if="n.body" class="nc-item-text">{{ n.body }}</p>
            </div>
            <el-dropdown trigger="click" @command="(command: string) => onItemCommand(command, n)" @click.stop>
              <button class="nc-item-dismiss" title="处理掉" @click.stop>
                <el-icon :size="13"><Check /></el-icon>
              </button>
              <template #dropdown>
                <el-dropdown-menu>
                  <el-dropdown-item command="dismiss">处理掉</el-dropdown-item>
                  <el-dropdown-item command="snooze">1 小时后再次提醒</el-dropdown-item>
                </el-dropdown-menu>
              </template>
            </el-dropdown>
          </div>
        </div>
      </div>
    </transition>
  </div>
</template>

<style scoped>
.nc-root {
  position: relative;
  flex-shrink: 0;
}

.nc-bell-btn {
  position: relative;
  width: 34px;
  height: 34px;
  border-radius: 6px;
  border: none;
  background: transparent;
  color: var(--c-text-regular);
  cursor: pointer;
  display: grid;
  place-items: center;
  transition: background var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out);
}

.nc-bell-btn:hover,
.nc-bell-btn.open {
  background: var(--c-bg-hover);
  color: var(--c-text);
}

/* 未读数读取失败标记（不得静默显示 0） */
.nc-count-error {
  position: absolute;
  top: 0;
  right: -2px;
  width: 15px;
  height: 15px;
  border-radius: 8px;
  background: var(--c-danger, #d14343);
  color: #fff;
  font-size: 10px;
  font-weight: 700;
  line-height: 15px;
  text-align: center;
  cursor: pointer;
}

/* 克制的灰蓝角标（非刺眼红） */
.nc-badge {
  position: absolute;
  top: 2px;
  right: 0;
  min-width: 15px;
  height: 15px;
  padding: 0 4px;
  border-radius: 8px;
  background: #5b7a9e;
  color: #fff;
  font-size: 9.5px;
  font-weight: 700;
  font-family: var(--font-mono);
  display: grid;
  place-items: center;
  line-height: 1;
  box-shadow: 0 0 0 1.5px var(--c-bg-topbar);
}

.nc-panel {
  position: absolute;
  top: calc(100% + 8px);
  right: 0;
  width: 340px;
  max-height: 420px;
  display: flex;
  flex-direction: column;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  box-shadow: var(--shadow-sm), 0 8px 24px rgba(15, 23, 42, 0.12);
  z-index: 100;
  overflow: hidden;
}

.nc-pop-enter-active {
  transition: opacity var(--motion-base) var(--ease-out), transform var(--motion-base) var(--ease-out);
}
.nc-pop-leave-active {
  transition: opacity var(--motion-fast) var(--ease-out), transform var(--motion-fast) var(--ease-out);
}
.nc-pop-enter-from,
.nc-pop-leave-to {
  opacity: 0;
  transform: translateY(-6px);
}

.nc-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 12px 14px;
  border-bottom: 1px solid var(--c-border);
  flex-shrink: 0;
}

.nc-title {
  font-size: 13px;
  font-weight: 700;
  color: var(--c-text-heading);
}

.nc-clear-all {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  border: none;
  background: transparent;
  color: var(--c-text-secondary);
  font-size: 11.5px;
  cursor: pointer;
  padding: 3px 6px;
  border-radius: var(--c-radius);
  transition: color var(--motion-fast) var(--ease-out), background var(--motion-fast) var(--ease-out);
}

.nc-clear-all:hover {
  color: var(--c-text);
  background: var(--c-bg-hover);
}

.nc-empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 8px;
  padding: 36px 0;
  font-size: 12px;
  color: var(--slate-gray-light);
}

.nc-empty.nc-error {
  color: var(--c-danger, #d14343);
  gap: 4px;
}

.nc-empty-icon {
  color: var(--status-success);
  opacity: 0.7;
}

.nc-list {
  overflow-y: auto;
  display: flex;
  flex-direction: column;
}

.nc-item {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  padding: 10px 14px;
  border-bottom: 1px solid var(--c-border);
  transition: background var(--motion-fast) var(--ease-out);
}

.nc-item:last-child { border-bottom: none; }

.nc-item.clickable { cursor: pointer; }
.nc-item.clickable:hover { background: var(--c-bg-hover); }

.nc-item.unread .nc-item-title { font-weight: 600; }

.nc-item-icon {
  flex-shrink: 0;
  width: 26px;
  height: 26px;
  border-radius: var(--c-radius-lg);
  display: grid;
  place-items: center;
  margin-top: 1px;
  color: #5b7a9e;
  background: color-mix(in srgb, #5b7a9e 12%, transparent);
}

.nc-item-icon[data-type='reminder'] {
  color: var(--c-warning, #b0823a);
  background: color-mix(in srgb, #b0823a 12%, transparent);
}

.nc-item-body {
  flex: 1;
  min-width: 0;
}

.nc-item-top {
  align-items: baseline;
  gap: 8px;
}

.nc-item-title {
  font-size: 12.5px;
  color: var(--c-text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.nc-item-time {
  flex-shrink: 0;
  font-size: 10.5px;
  color: var(--slate-gray-light);
}

.nc-item-text {
  margin: 3px 0 0;
  font-size: 11.5px;
  line-height: 1.5;
  color: var(--c-text-secondary);
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
  white-space: pre-line;
}

.nc-item-dismiss {
  flex-shrink: 0;
  width: 22px;
  height: 22px;
  border-radius: 50%;
  border: 1px solid var(--c-border);
  background: transparent;
  color: var(--c-text-secondary);
  cursor: pointer;
  display: grid;
  place-items: center;
  margin-top: 2px;
  opacity: 0;
  transition: opacity var(--motion-fast) var(--ease-out), color var(--motion-fast) var(--ease-out),
    border-color var(--motion-fast) var(--ease-out);
}

.nc-item:hover .nc-item-dismiss { opacity: 1; }
/* 修前只有 :hover 一条路。全局 @media (hover:none) 兜底（workspace.css:107-110）
   那份选择器名单里没有 .nc-item-dismiss，而且它列的全是 .content-scroll 的后代——
   通知铃铛在顶栏、根本不在 .content-scroll 里，匹配不上。
   于是触屏设备上这枚"处理掉"按钮**永久不可见**，整个处理/稍后提醒菜单都打不开；
   键盘用户 Tab 上去也是聚焦一个看不见的控件（全局 :focus-visible 会绕着空气画圈）。
   这里自己补 focus-within，并把它加进全局 hover:none 名单。 */
.nc-item:focus-within .nc-item-dismiss { opacity: 1; }

.nc-item-dismiss:hover {
  color: var(--status-success);
  border-color: var(--status-success);
}

@media (prefers-reduced-motion: reduce) {
  .nc-pop-enter-active,
  .nc-pop-leave-active,
  .nc-bell-btn,
  .nc-item,
  .nc-item-dismiss,
  .nc-clear-all {
    transition: none;
  }
}
.nc-tabs { display: flex; gap: 4px; padding: 8px 12px 4px; border-bottom: 1px solid var(--c-border-light); }
.nc-tabs button { padding: 4px 10px; font-size: 12px; border: 0; border-radius: 4px; background: transparent; color: var(--c-text-secondary); cursor: pointer; }
.nc-tabs button.active { background: var(--c-bg-subtle); color: var(--c-text); font-weight: 600; }
</style>
