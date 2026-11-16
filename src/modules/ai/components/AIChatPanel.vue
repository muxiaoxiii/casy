<script setup>
import { ref, computed, watch, onMounted, onBeforeUnmount, nextTick } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import { aiToolCaller } from '../../../core/ai/tool-caller'
import { tauriCallSafe } from '../../../core/tauriBridge'
import ProposalDiffCard from './ProposalDiffCard.vue'
import { ElMessage } from 'element-plus'
import {
  ChatDotRound,
  Position,
  Loading,
  Tools,
  CircleCheck,
  CircleClose,
  Document,
  Collection,
  Briefcase,
  List,
  Link,
} from '../../../shared/icons'

// ============================================================
// 状态
// ============================================================
const messages = ref([])
const inputMessage = ref('')
const loading = ref(false)
const progress = ref('')
let controller = null
function stopRun() { controller?.abort(); progress.value = '已请求停止，当前这次请求无法中断，需等其返回或超时' }
const showToolCalls = ref(false)

// 可用提供商与模型（来自插件系统，初始化完成后自动刷新）
const providers = ref([])
const availableModels = ref([])
const selectedProvider = ref('')
const selectedModel = ref('')
let offAiConfigured = null
let offPlugins = () => {}
let modelsTimer
watch(selectedProvider, () => {
  const provider = casyContext.getProviders().find(p => p.id === selectedProvider.value)
  availableModels.value = (provider?.models || []).map(m => ({ model: m.id, label: m.name }))
  selectedModel.value = provider?.models[0]?.id || ''
})

// ── @ 引用沙箱（W1）────────────────────────────────────────
const inputRef = ref(null)
/** 输入框上方的引用 chips：{ kind, id, title } */
const refChips = ref([])
/** @ 触发选择器状态 */
const mention = ref({ visible: false, query: '', results: [], index: 0, start: 0, end: 0, error: '' })
let mentionTimer = null
let mentionSearchSeq = 0

const REF_KIND_META = {
  file: { label: '文件', icon: Document },
  knowledge: { label: '知识', icon: Collection },
  task: { label: '任务', icon: List },
  case: { label: '案件', icon: Briefcase },
}

function refIcon(kind) {
  return REF_KIND_META[kind]?.icon || Link
}

function refKindLabel(kind) {
  return REF_KIND_META[kind]?.label || kind
}

// ============================================================
// 计算属性
// ============================================================
const toolDefinitions = computed(() => {
  return casyContext.getToolDefinitions()
})

/** 最后一张提案卡片的消息下标（仅它响应快捷键） */
const lastProposalIndex = computed(() => {
  return messages.value.reduce((acc, m, i) => (m.role === 'proposal' ? i : acc), -1)
})

/**
 * 本地面板里仍待决策的提案 id。
 *
 * 不查库：卡片自己会 load()，终态时 emit('resolved') 回来，这里只维护一个
 * 已决集合。过期但用户没再看的提案仍会出现在批量条里——点下去时
 * approve 会以"提案已过期"失败，结果是如实的，不会静默通过。
 */
const resolvedProposalIds = ref(new Set())

const pendingBatchIds = computed(() =>
  messages.value
    .filter((m) => m.role === 'proposal' && !resolvedProposalIds.value.has(m.proposalId))
    .map((m) => m.proposalId),
)

const batchActing = ref(false)

/** 批量确认/拒绝后让所有卡片重新读取自己的状态 */
const proposalRefreshTick = ref(0)

async function runBatch(action) {
  if (batchActing.value || pendingBatchIds.value.length === 0) return
  batchActing.value = true
  const ids = [...pendingBatchIds.value]
  try {
    const outcomes =
      action === 'approve' ? await aiToolCaller.approveProposals(ids) : await aiToolCaller.rejectProposals(ids)
    for (const outcome of outcomes) resolvedProposalIds.value.add(outcome.proposalId)
    proposalRefreshTick.value++
    const done = outcomes.filter((o) => o.ok).length
    const failed = outcomes.filter((o) => !o.ok)
    // 逐条如实回执：批量动作最怕的就是"点了确认选择，AI 以为 5 条都成了"。
    // 失败的那几条连原因一起写进对话，模型下一轮才知道该补救哪一条。
    const lines = outcomes.map((o) => {
      const row = messages.value.find((m) => m.role === 'proposal' && m.proposalId === o.proposalId)
      const tool = row?.toolName || '提案'
      return o.ok ? `· ${tool}：${action === 'approve' ? '已执行' : '已拒绝'}` : `· ${tool}：失败（${o.error}）`
    })
    messages.value.push({
      role: 'assistant',
      content:
        `已批量${action === 'approve' ? '确认' : '拒绝'} ${done}/${ids.length} 项变更提案。\n` +
        lines.join('\n') +
        (failed.length > 0 ? '\n\n失败的项目没有落地，可以修正后重新提出。' : ''),
      timestamp: new Date(),
    })
    scrollToBottom()
  } finally {
    batchActing.value = false
  }
}

// ============================================================
// 生命周期
// ============================================================
onMounted(() => {
  loadModels()
  offAiConfigured = casyContext.on('ai:configured', ({ activeId }) => {
    selectedProvider.value = activeId || ''
    loadModels()
  })
  addSystemMessage()
  // 插件系统异步初始化：就绪后刷新提供商/模型 + 重建欢迎语（避免时序竞态）
  offPlugins = casyContext.on('plugins:ready', () => {
    loadModels()
    // 若欢迎语还是空工具清单，则重建
    if (messages.value.length === 1 && messages.value[0].role === 'system') {
      messages.value[0].content = buildIntro()
    }
  })
  // 兜底：插件可能已在挂载前就绪（plugins:ready 事件已错过），延迟再刷一次。
  // 修前这里还顺手 offPlugins() 把监听器摘了——registerProviders() 在
  // initializer.ts:86，位于 11 个 `await casyContext.use(plugin)` 之后，
  // 所以 plugins:ready 一定晚于提供商就绪；整条初始化链（含 settings.get()、
  // get_ai_profiles 两次 IPC）一旦超过 800ms（冷启动/大库慢盘），监听器已被摘掉，
  // loadModels() 不会再次执行 → 提供商与模型两个下拉整个会话保持空 placeholder，
  // 看着像"没配 AI"，而 AI 本身仍随后端 active profile 正常工作、用户却切不了模型。
  // 监听器在 onBeforeUnmount 里本来就会摘，这里只兜底刷新、不摘。
  modelsTimer = setTimeout(loadModels, 800)
})

onBeforeUnmount(() => {
  controller?.abort()
  offAiConfigured?.()
  offPlugins()
  clearTimeout(modelsTimer)
  if (mentionTimer) clearTimeout(mentionTimer)
})

// ============================================================
// 函数
// ============================================================
function loadModels() {
  const list = casyContext.getProviders()
  providers.value = list.map(p => ({ id: p.id, name: p.name, mode: p.mode }))
  if (!list.some(p => p.id === selectedProvider.value)) selectedProvider.value = list[0]?.id || ''
  const provider = list.find(p => p.id === selectedProvider.value)
  availableModels.value = (provider?.models || []).map(m => ({ model: m.id, label: m.name }))
  if (!availableModels.value.some(m => m.model === selectedModel.value)) selectedModel.value = availableModels.value[0]?.model || ''
}

function buildIntro() {
  return '可以围绕一件案子，串联任务、日程、笔记和文书。使用 @ 指定资料，或直接描述你要推进的工作。'
}
const starterPrompts = [
  { title: '梳理案件下一步', detail: '结合任务、笔记与文书找出缺口', prompt: '请先列出进行中的案件，让我选择一件，然后读取该案的跨模块上下文，梳理下一步行动及缺失资料。' },
  { title: '安排接下来的一周', detail: '核对期限、日程与待办工作量', prompt: '请读取当前任务、未来一周的日程和法定期限，帮我分析冲突与空闲时间，并给出可执行的排期建议。' },
  { title: '准备文书写作', detail: '查阅关联笔记和已保存工作稿', prompt: '请先列出我的文书草稿供我选择，再读取选中文书和对应案件的笔记，列出写作所需事实、证据和待核实事项，注明资料来源。' },
]
function useStarter(prompt) { inputMessage.value = prompt; inputRef.value?.focus() }

function addSystemMessage() {
  messages.value.push({
    role: 'system',
    content: buildIntro(),
    timestamp: new Date(),
  })
}

async function sendMessage() {
  const content = inputMessage.value.trim()
  if (!content || loading.value) return
  closeMention()

  // 引用 chips → context_refs（随本轮发送，发送后清空）
  const sentRefs = refChips.value.slice()
  const contextRefs = sentRefs.map(c => ({ kind: c.kind, id: c.id }))
  refChips.value = []

  // 添加用户消息
  messages.value.push({
    role: 'user',
    content,
    refs: sentRefs,
    timestamp: new Date(),
  })

  inputMessage.value = ''
  loading.value = true
  controller = new AbortController()
  progress.value = '正在读取工作上下文…'

  try {
    // 设置模型
    aiToolCaller.setModel(selectedProvider.value, selectedModel.value)

    // 构建消息历史（仅真实对话内容；提案卡片不进入历史）
    const history = messages.value
      .filter(m => (m.role === 'user' || m.role === 'assistant') && m.content)
      .map(m => ({
        role: m.role,
        content: m.content,
      }))

    // 调用 AI（带工具调用 + @ 引用沙箱）
    // 不要再塞一条 system 人设：chatWithTools 第一件事就是
    // `messages.filter(m => m.role !== 'system')`，然后注入自己的 buildSystemPrompt(tools)。
    // 那条字符串到不了模型，只是让人以为它生效了。
    const result = await aiToolCaller.chatWithTools(
      history,
      // 修前这里还传了一个 autoConfirm: false——chatWithTools 的函数体里一次都没读过
      // 这个字段（tool-caller.ts 的 opts 已同步删除）。写操作的授权只有提案网关一条路。
      { contextRefs, signal: controller.signal, onProgress: message => { if (!controller?.signal.aborted) progress.value = message } }
    )

    // 添加 AI 响应
    messages.value.push({
      role: 'assistant',
      content: result.content,
      toolCalls: result.toolCalls,
      toolResults: result.toolResults,
      usedRefs: result.usedRefs,
      timestamp: new Date(),
    })

    // AI 产生的写操作 → 提案 Diff 确认卡片（就地审批，不跳转）
    for (const p of result.proposals || []) {
      messages.value.push({
        role: 'proposal',
        proposalId: p.id,
        timestamp: new Date(),
      })
    }

    // 如果有工具调用结果，添加工具调用详情
    if (result.toolCalls.length > 0) {
      messages.value.push({
        role: 'system',
        content: `执行了 ${result.toolCalls.length} 个工具调用`,
        toolCallDetails: result.toolCalls.map((tc, i) => ({
          name: tc.name,
          params: tc.params,
          result: result.toolResults[i],
        })),
        timestamp: new Date(),
      })
    }
  } catch (error) {
    console.error('AI error:', error)
    const msg = error instanceof Error ? error.message : String(error)
    messages.value.push({
      role: 'assistant',
      content: '抱歉，发生了错误：' + msg,
      timestamp: new Date(),
    })
  } finally {
    loading.value = false
    scrollToBottom()
  }
}

/** 提案卡片审批完成后的跟进提示 */
function onProposalResolved(payload) {
  const id = payload?.proposalId
  if (id) resolvedProposalIds.value.add(id)
  // 执行失败也要说清楚：只说"变更已执行"会让模型照着错误前提继续推理。
  if (payload && payload.ok === false) {
    messages.value.push({
      role: 'assistant',
      content: `这项变更没有落地：${payload.error || '未知原因'}。可以修正后重新提出。`,
      timestamp: new Date(),
    })
    scrollToBottom()
    return
  }
  const text = {
    executed: '变更已执行。',
    rejected: '变更已拒绝。',
    expired: '提案已过期。',
    approved: '提案已授权。',
  }[payload?.status]
  if (!text) return
  // 必须是 assistant 而不是 system：sendMessage 的历史过滤只放行 user/assistant
  // （messages.filter(m => m.role === 'user' || m.role === 'assistant')）。
  // 用 system 的话，模型下一轮看到的只有用户的请求，没有任何"那次写入已经落地"的记录——
  // 用户接着说"改成下周四好了"，模型不知道周五那次已经执行，会重新提一个相互冲突的提案。
  messages.value.push({ role: 'assistant', content: text, timestamp: new Date() })
  scrollToBottom()
}

// ============================================================
// @ 引用选择器
// ============================================================
function getTextarea() {
  return inputRef.value?.textarea || null
}

/** 输入/光标移动后同步 @ 触发状态 */
function syncMentionState() {
  const ta = getTextarea()
  if (!ta) return
  const caret = ta.selectionStart ?? 0
  const before = inputMessage.value.slice(0, caret)
  const atIdx = before.lastIndexOf('@')
  if (atIdx < 0) return closeMention()
  // '@' 前必须是行首或空白，避免误伤邮箱等文本
  if (atIdx > 0 && !/\s/.test(before[atIdx - 1])) return closeMention()
  const query = before.slice(atIdx + 1)
  if (/\s/.test(query)) return closeMention()
  mention.value.visible = true
  mention.value.query = query
  mention.value.start = atIdx
  mention.value.end = caret
  scheduleMentionSearch(query)
}

function scheduleMentionSearch(query) {
  if (mentionTimer) clearTimeout(mentionTimer)
  mentionTimer = setTimeout(() => runMentionSearch(query), 200)
}

async function runMentionSearch(query) {
  const q = query.trim()
  if (!q) {
    mention.value.results = []
    mention.value.index = 0
    return
  }
  // 竞态防护：只接受最新一次搜索的响应（旧响应丢弃）
  const reqId = ++mentionSearchSeq
  // 候选来源：全局搜索（知识+文件 FTS）/ 任务搜索 / 案件搜索；单路失败不影响其他
  const [gs, ts, cs] = await Promise.all([
    tauriCallSafe('global_search', { query: q }),
    tauriCallSafe('search_tasks', { query: q }),
    tauriCallSafe('search_cases', { query: q }),
  ])
  if (reqId !== mentionSearchSeq) return
  // 弹窗已经被关掉（用户按了 Esc）就不要再回填：否则 syncMentionState 下一次
  // 把 visible 置 true 时，屏幕上先摆着上一次查询的旧结果，200ms 内还能被 Enter 选中。
  if (!mention.value.visible) return
  // 三路全失败时不能渲染成"无匹配结果"：那等于告诉用户"查过了，没有"，
  // 而实际上一次都没查成（库被备份锁住、FTS 索引损坏、迁移中途）。
  if (!gs.ok && !ts.ok && !cs.ok) {
    mention.value.results = []
    mention.value.index = 0
    mention.value.error = gs.error || ts.error || cs.error || '搜索失败'
    return
  }
  mention.value.error = ''
  const results = []
  const seen = new Set()
  const push = (kind, id, title, sub) => {
    if (!id || !title) return
    const key = kind + ':' + id
    if (seen.has(key)) return
    seen.add(key)
    results.push({ kind, id, title, sub: sub || '' })
  }
  if (gs.ok && Array.isArray(gs.data)) {
    for (const r of gs.data.slice(0, 6)) {
      // global_search 的 item_type 有五种：case / hearing / deadline / knowledge / file。
      // 原来是 `r.itemType === 'file' ? 'file' : 'knowledge'`，把案件也标成 knowledge，
      // 而 context_refs 的 "knowledge" 臂按 knowledge_items.id 查——案件 id 永远查不中，
      // resolve_one 返回 Ok(None)，build_controlled_context 只 log::debug! 一行。
      // 结果是：chip 上写着"知识 · 张三诉李四"（标签也错），模型侧一点上下文都没注入，
      // "引用来源"里也看不到这一项，全程只有标签错这一个信号。
      // hearing / deadline 后端根本不解析，直接不出现比给一个坏引用好。
      if (!['file', 'knowledge', 'task', 'case'].includes(r.itemType)) continue
      push(r.itemType, r.id, r.title, r.category)
    }
  }
  if (ts.ok && Array.isArray(ts.data)) {
    for (const t of ts.data.slice(0, 5)) {
      push('task', t.id, t.taskName, t.dueDate ? '截止 ' + t.dueDate : '')
    }
  }
  if (cs.ok && Array.isArray(cs.data)) {
    for (const c of cs.data.slice(0, 5)) {
      push('case', c.id, c.caseName, c.clientName)
    }
  }
  mention.value.results = results.slice(0, 12)
  mention.value.index = 0
}

function handleKeydown(e) {
  // 输入法组合期：Enter 是上词键，Esc 是关候选窗键。这里挂的是普通 textarea 的
  // @keydown，没有 ProseMirror 那道 inOrNearComposition 兜底，必须自己判。
  // 修前没有这一条：syncMentionState 对「@ 后无非空白字符」就置 visible=true，
  // 中文拼音期间一直为真 → 按 Enter 确认候选词时 e.preventDefault() +
  // pickMention(results[0])，不只没上词，反而插一条错误引用 chip 并删掉刚打的字。
  if (e.isComposing) return
  if (!mention.value.visible) return
  const total = mention.value.results.length
  if (e.key === 'ArrowDown' && total > 0) {
    e.preventDefault()
    mention.value.index = (mention.value.index + 1) % total
  } else if (e.key === 'ArrowUp' && total > 0) {
    e.preventDefault()
    mention.value.index = (mention.value.index - 1 + total) % total
  } else if (e.key === 'Enter' && !e.ctrlKey && !e.metaKey && !e.shiftKey) {
    // Shift+Enter 要留给换行：输入框是 :rows="2" 的多行域，
    // 弹窗开着的时候把 Shift+Enter 也吃掉，用户没法在写长请求时换行。
    e.preventDefault()
    if (total > 0) {
      pickMention(mention.value.results[mention.value.index])
    } else {
      closeMention()
    }
  } else if (e.key === 'Escape') {
    e.preventDefault()
    e.stopPropagation()
    closeMention()
  }
}

function pickMention(item) {
  if (!item) return
  const { start, end } = mention.value
  // 移除输入框中的 @query 文本，引用以 chip 形式承载
  inputMessage.value = inputMessage.value.slice(0, start) + inputMessage.value.slice(end)
  // context_refs::MAX_REFS = 10，build_controlled_context 直接 take(10)。
  // 不限量的话第 11 项起既不解析也不进 usedRefs，而提示条还在报"已引用 14 项上下文"。
  if (refChips.value.length >= 10) {
    ElMessage.warning('单次最多引用 10 项上下文，请先取消部分引用')
    closeMention()
    return
  }
  if (!refChips.value.some(c => c.kind === item.kind && c.id === item.id)) {
    refChips.value.push({ kind: item.kind, id: item.id, title: item.title })
  }
  closeMention()
  nextTick(() => {
    const ta = getTextarea()
    if (ta) {
      ta.focus()
      ta.setSelectionRange(start, start)
    }
  })
}

function closeMention() {
  mention.value.visible = false
  mention.value.results = []
  mention.value.index = 0
  mention.value.error = ''
}

function removeChip(index) {
  refChips.value.splice(index, 1)
}

function scrollToBottom() {
  nextTick(() => {
    const container = document.querySelector('.chat-messages')
    if (container) {
      container.scrollTop = container.scrollHeight
    }
  })
}

function formatTime(date) {
  if (!date) return ''
  return new Date(date).toLocaleTimeString('zh-CN', {
    hour: '2-digit',
    minute: '2-digit'
  })
}

function clearChat() {
  if (loading.value) return
  // 卡片从 messages 里消失，但 tool-caller 的 pendingProposals 是进程内单例 Map，
  // 不清就会一直攥着这些写操作的完整 params。清空聊天不该让人丢掉待批提案的登记。
  for (const m of messages.value) {
    if (m.role === 'proposal') aiToolCaller.discardProposal(m.proposalId)
  }
  messages.value = []
  refChips.value = []
  resolvedProposalIds.value = new Set()
  closeMention()
  addSystemMessage()
}
</script>

<template>
  <div class="ai-chat-panel">
    <!-- 顶部工具栏 -->
    <div class="chat-toolbar ui-row ui-row--between">
      <div class="model-selector">
        <el-select
          v-model="selectedProvider"
          size="small"
          style="width: 120px"
          placeholder="提供商"
        >
          <el-option
            v-for="p in providers"
            :key="p.id"
            :label="p.name"
            :value="p.id"
          />
        </el-select>

        <el-select
          v-model="selectedModel"
          size="small"
          style="width: 150px"
          placeholder="模型"
        >
          <el-option
            v-for="m in availableModels"
            :key="m.model"
            :label="m.label"
            :value="m.model"
          />
        </el-select>
      </div>

      <div class="toolbar-actions ui-row">
        <el-switch
          v-model="showToolCalls"
          size="small"
          active-text="显示工具调用"
          inactive-text=""
        />
        <el-button size="small" :disabled="loading" @click="clearChat">清空</el-button>
      </div>
    </div>

    <!-- 消息列表 -->
    <div class="chat-messages">
      <section v-if="!messages.some(m => m.role === 'user')" class="ai-workspace-start">
        <span class="ai-start-label">CASY · 工作智伴</span><h2>从一件事，连接整个工作台。</h2><p>读懂资料，梳理下一步。每一次修改，先给你可核对的提案。</p>
        <div class="ai-starter-grid"><button v-for="item in starterPrompts" :key="item.title" type="button" @click="useStarter(item.prompt)"><strong>{{ item.title }} <span>↗</span></strong><small>{{ item.detail }}</small></button></div>
      </section>
      <div
        v-for="(msg, index) in messages"
        :key="index"
        :class="['message', `message-${msg.role}`]"
      >
        <!-- 系统消息 -->
        <div v-if="msg.role === 'system'" class="system-message">
          <div class="system-content" style="white-space: pre-wrap">{{ msg.content }}</div>

          <!-- 工具调用详情 -->
          <div v-if="msg.toolCallDetails && showToolCalls" class="tool-call-details">
            <div
              v-for="(tc, i) in msg.toolCallDetails"
              :key="i"
              class="tool-call-item"
            >
              <div class="tool-call-header">
                <el-icon><Tools /></el-icon>
                <span class="tool-name">{{ tc.name }}</span>
              </div>
              <div class="tool-call-params">
                <pre>{{ JSON.stringify(tc.params, null, 2) }}</pre>
              </div>
              <div class="tool-call-result">
                <el-icon v-if="tc.result?.ok !== false" color="#67C23A"><CircleCheck /></el-icon>
                <el-icon v-else color="#F56C6C"><CircleClose /></el-icon>
                <span>{{ tc.result?.ok !== false ? '成功' : '失败' }}</span>
                <!-- 失败原因必须露出来：只有一个红叉和"失败"两个字，用户不知道该重试还是该改请求 -->
                <span v-if="tc.result?.error" class="tool-call-error">{{ tc.result.error }}</span>
                <!-- 写工具返回的是 { ok: true, data: { pendingProposalId } }：
                     不说明的话会显示成绿色"成功"，而这次写操作根本没有执行 -->
                <span v-else-if="tc.result?.data?.pendingProposalId" class="tool-call-hint">已生成提案，等待下方卡片审批</span>
              </div>
            </div>
          </div>
        </div>

        <!-- 用户消息 -->
        <div v-else-if="msg.role === 'user'" class="user-message">
          <div class="message-content">{{ msg.content }}</div>
          <!-- 随消息发出的引用 -->
          <div v-if="msg.refs?.length" class="msg-refs">
            <el-tag
              v-for="r in msg.refs"
              :key="r.kind + r.id"
              size="small"
              effect="plain"
              class="ref-chip readonly"
            >
              <el-icon><component :is="refIcon(r.kind)" /></el-icon>
              <span>{{ r.title }}</span>
            </el-tag>
          </div>
          <div class="message-time">{{ formatTime(msg.timestamp) }}</div>
        </div>

        <!-- AI 消息 -->
        <div v-else-if="msg.role === 'assistant'" class="assistant-message">
          <div class="message-content">{{ msg.content }}</div>

          <!-- 引用来源 -->
          <div v-if="msg.usedRefs?.length" class="msg-refs">
            <span class="msg-refs-label">引用来源</span>
            <el-tag
              v-for="r in msg.usedRefs"
              :key="r.kind + r.id"
              size="small"
              effect="plain"
              class="ref-chip readonly"
            >
              <el-icon><component :is="refIcon(r.kind)" /></el-icon>
              <span>{{ r.title }}</span>
            </el-tag>
          </div>

          <!-- 工具调用摘要 -->
          <div v-if="msg.toolCalls?.length > 0 && showToolCalls" class="tool-calls-summary">
            <el-tag size="small" type="info">
              调用了 {{ msg.toolCalls.length }} 个工具
            </el-tag>
          </div>

          <div class="message-time">{{ formatTime(msg.timestamp) }}</div>
        </div>

        <!-- 提案 Diff 确认卡片（W1） -->
        <div v-else-if="msg.role === 'proposal'" class="proposal-message">
          <ProposalDiffCard
            :proposal-id="msg.proposalId"
            :keyboard-active="index === lastProposalIndex"
            :refresh-tick="proposalRefreshTick"
            @resolved="onProposalResolved"
          />
        </div>
      </div>

      <!-- K-5 批量决策条：一次梳理产生多张卡片时逐条点太慢 -->
      <div v-if="pendingBatchIds.length >= 2" class="proposal-batch-bar">
        <span class="pbb-label">还有 {{ pendingBatchIds.length }} 项变更待你决策</span>
        <div class="pbb-actions">
          <el-button size="small" :loading="batchActing" @click="runBatch('reject')">全部拒绝</el-button>
          <el-button size="small" type="primary" :loading="batchActing" @click="runBatch('approve')">
            全部确认（{{ pendingBatchIds.length }}）
          </el-button>
        </div>
      </div>

      <!-- 加载中 -->
      <div v-if="loading" class="message message-loading">
        <el-icon class="loading-icon"><Loading /></el-icon>
        <span role="status">{{ progress }}</span>
      </div>
    </div>

    <!-- 输入区域 -->
    <div class="chat-input-area">
      <!-- 引用 chips -->
      <div v-if="refChips.length > 0" class="ref-chips">
        <el-tag
          v-for="(c, i) in refChips"
          :key="c.kind + c.id"
          size="small"
          closable
          class="ref-chip"
          @close="removeChip(i)"
        >
          <el-icon><component :is="refIcon(c.kind)" /></el-icon>
          <span>{{ c.title }}</span>
        </el-tag>
        <span class="ref-chips-hint">已引用 {{ refChips.length }} 项上下文</span>
      </div>

      <div class="chat-input ui-row">
        <el-input
          ref="inputRef"
          v-model="inputMessage"
          type="textarea"
          :rows="2"
          placeholder="输入消息，@ 可引用文件 / 知识 / 任务 / 案件"
          @input="syncMentionState"
          @keyup="syncMentionState"
          @click="syncMentionState"
          @keydown="handleKeydown"
          @keydown.enter.ctrl="sendMessage"
          @keydown.enter.meta="sendMessage"
        />
        <!-- 说明白一点：AbortSignal 只被 chatWithTools 在每轮开头和每轮 await 之后检查，
             传不到 tauriBridge → invoke，所以当前这次 IPC 取消不掉，最坏要等 ai_chat 的
             180s 超时。按钮文案不能让人以为点了就停了。 -->
        <el-button v-if="loading" @click="stopRun" :disabled="controller?.signal.aborted">
          {{ controller?.signal.aborted ? '正在停止…' : '停止' }}
        </el-button>
        <el-button
          v-else
          type="primary"
          :icon="Position"
          @click="sendMessage"
        >
          发送
        </el-button>
      </div>

      <!-- @ 引用候选浮层 -->
      <div v-if="mention.visible" class="mention-popover">
        <div v-if="mention.results.length > 0" class="mention-list">
          <div
            v-for="(item, i) in mention.results"
            :key="item.kind + item.id"
            class="mention-item"
            :class="{ active: i === mention.index }"
            @mousedown.prevent="pickMention(item)"
            @mouseenter="mention.index = i"
          >
            <el-icon class="mention-icon"><component :is="refIcon(item.kind)" /></el-icon>
            <span class="mention-title">{{ item.title }}</span>
            <span v-if="item.sub" class="mention-sub">{{ item.sub }}</span>
            <span class="mention-kind">{{ refKindLabel(item.kind) }}</span>
          </div>
        </div>
        <div v-else class="mention-empty">
          <template v-if="mention.error">搜索失败：{{ mention.error }}</template>
          <template v-else>{{ mention.query ? '无匹配结果' : '输入以搜索 文件 / 知识 / 任务 / 案件' }}</template>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.ai-chat-panel {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: var(--c-bg-card);
  border-radius: 8px;
  overflow: hidden;
}

.chat-toolbar {
  padding: 8px 12px;
  border-bottom: 1px solid var(--c-border);
  background: var(--c-bg-subtle);
}

.model-selector {
  display: flex;
  gap: 8px;
}

.toolbar-actions {
  gap: 12px;
}

.chat-messages {
  flex: 1;
  overflow-y: auto;
  padding: 16px;
}

.message {
  margin-bottom: 16px;
}

.system-message {
  background: var(--c-bg-subtle);
  border-radius: 8px;
  padding: 12px;
  font-size: 13px;
  color: var(--gray-500);
  white-space: pre-wrap;
}

.user-message {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
}

.user-message .message-content {
  background: var(--c-primary-container);
  color: var(--c-on-primary-container);
  border-radius: 8px 8px 0 8px;
  padding: 8px 12px;
  max-width: 80%;
  /* 修前有 white-space:pre-wrap 但无 overflow-wrap：超长无空格串（一坨 base64、
     长 URL）会把气泡撑破并引出横向滚动条，而不是在气泡内断行 */
  overflow-wrap: anywhere;
}

.assistant-message {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
}

.assistant-message .message-content {
  background: var(--c-bg-subtle);
  color: var(--c-text);
  border-radius: 8px 8px 8px 0;
  padding: 8px 12px;
  max-width: 80%;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.proposal-message {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
}

/* ── K-5 批量决策条 ─────────────────────────────────────────────── */

.proposal-batch-bar {
  position: sticky;
  bottom: 0;
  z-index: 2;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin: 8px 0 4px;
  padding: 8px 12px;
  background: var(--c-bg-card);
  border: 1px solid var(--c-warning);
  border-radius: var(--c-radius-lg);
  font-size: 13px;
}

.pbb-label {
  color: var(--c-text-heading);
  font-weight: 600;
}

.pbb-actions {
  display: flex;
  gap: 8px;
  flex-shrink: 0;
}

/* 克制动效：用户明确要求减少动态时不做位移动画 */
@media (prefers-reduced-motion: reduce) {
  .proposal-batch-bar {
    transition: none;
  }
}

.msg-refs {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 6px;
}

.msg-refs-label {
  font-size: 11px;
  color: var(--c-text-placeholder);
}

.message-time {
  font-size: 11px;
  color: var(--gray-400);
  margin-top: 4px;
}

.tool-calls-summary {
  margin-top: 8px;
}

.tool-call-details {
  margin-top: 12px;
  border-top: 1px solid var(--c-border);
  padding-top: 12px;
}

.tool-call-item {
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: 6px;
  padding: 8px;
  margin-bottom: 8px;
}

.tool-call-header {
  display: flex;
  align-items: center;
  gap: 6px;
  font-weight: 500;
  margin-bottom: 4px;
}

.tool-name {
  color: var(--c-primary);
}

.tool-call-params {
  background: var(--c-bg-subtle);
  border-radius: 4px;
  padding: 4px 8px;
  font-size: 12px;
  overflow-x: auto;
}

.tool-call-params pre {
  margin: 0;
  font-family: var(--font-mono);
}

.tool-call-result {
  display: flex;
  align-items: center;
  gap: 4px;
  margin-top: 4px;
  font-size: 12px;
}

.tool-call-error {
  color: #F56C6C;
  word-break: break-all;
}

.tool-call-hint {
  color: #E6A23C;
}

.message-loading {
  display: flex;
  align-items: center;
  gap: 8px;
  color: var(--gray-500);
}

.loading-icon {
  animation: spin 1s linear infinite;
}

@keyframes spin {
  from { transform: rotate(0deg); }
  to { transform: rotate(360deg); }
}

/* ── 输入区域（含 @ 引用） ─────────────────────────────── */
.chat-input-area {
  position: relative;
  border-top: 1px solid var(--c-border);
}

.ref-chips {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  padding: 8px 12px 0;
}

.ref-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  max-width: 240px;
}

.ref-chip :deep(span),
.ref-chip span {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ref-chip.readonly {
  cursor: default;
}

.ref-chips-hint {
  font-size: 11px;
  color: var(--c-text-placeholder);
}

.chat-input {
  padding: 12px;
}

.chat-input .el-textarea {
  flex: 1;
}

/* ── @ 候选浮层 ────────────────────────────────────────── */
.mention-popover {
  position: absolute;
  left: 12px;
  right: 12px;
  bottom: 100%;
  margin-bottom: 4px;
  background: var(--c-bg-elevated);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  box-shadow: 0 8px 24px rgba(0, 0, 0, 0.12);
  max-height: 280px;
  overflow-y: auto;
  z-index: 10;
}

.mention-list {
  padding: 4px;
}

.mention-item {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 7px 10px;
  border-radius: var(--c-radius);
  cursor: pointer;
  font-size: 13px;
}

.mention-item.active {
  background: var(--c-primary-light);
}

.mention-icon {
  color: var(--c-primary);
  flex-shrink: 0;
}

.mention-title {
  color: var(--c-text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  flex: 1;
  min-width: 0;
}

.mention-sub {
  font-size: 11px;
  color: var(--c-text-placeholder);
  flex-shrink: 0;
  max-width: 160px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.mention-kind {
  font-size: 11px;
  color: var(--c-text-secondary);
  background: var(--c-bg-subtle);
  border-radius: var(--c-radius-sm);
  padding: 1px 6px;
  flex-shrink: 0;
}

.mention-empty {
  padding: 14px 12px;
  font-size: 12px;
  color: var(--c-text-placeholder);
  text-align: center;
}
</style>

<style scoped>
.ai-workspace-start { padding: 48px 12px 32px; max-width: 820px; margin: 0 auto; }
.ai-start-label { font-size: 10px; color: var(--c-primary); letter-spacing: .14em; }
.ai-workspace-start h2 { font-size: clamp(22px, 2.5vw, 32px); font-weight: 550; letter-spacing: -.04em; margin: 18px 0 12px; }
.ai-workspace-start p { font-size: 13px; line-height: 1.8; color: var(--c-text-secondary); }
.ai-starter-grid { display: grid; grid-template-columns: repeat(3, 1fr); gap: 12px; margin-top: 30px; }
.ai-starter-grid button { text-align: left; padding: 18px; font: inherit; color: var(--c-text); background: var(--c-bg-card); border: 1px solid var(--c-border); border-radius: 10px; cursor: pointer; }
.ai-starter-grid strong { display: flex; gap: 12px; justify-content: space-between; font-size: 13px; font-weight: 500; }
.ai-starter-grid strong span { color: var(--c-primary); }
.ai-starter-grid small { display: block; color: var(--c-text-secondary); line-height: 1.7; font-size: 11px; margin-top: 10px; }
.ai-starter-grid button:hover { border-color: var(--c-primary); background: var(--c-primary-light); }
@media(max-width: 900px){ .ai-starter-grid { grid-template-columns: 1fr; } .ai-workspace-start { padding: 24px 0; } }
</style>
