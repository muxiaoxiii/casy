/**
 * 插件侧标准化决策契约（K-5）
 *
 * 内核（defineTool / decisionEngine）保证的是"契约能被归一化"；这个文件保证的是
 * **每个模块真的把契约写对了**：AI 提的变更能不能变成一张用户看得懂、服务端
 * 执行得了的卡片，取决于各插件的 standardize / validateRule / describeProposal。
 *
 * 覆盖：
 * 1. 全插件不变量——凡 policy.write 的工具，decision 必须是 write + 需确认 + 合法风险级
 *    （"任何模块注册写操作就自动接入统一提案流水线"这条承诺的机械化保证）
 * 2. 37/37 写工具全覆盖——每个写工具都同时给出 standardize 与 describeProposal，
 *    没有一个是 legacy 兜底（卡片只有一句工具描述）
 * 3. create_task 的日期归一 / 枚举校验 / 合规提示（AI "加明天的重点任务"这条链路）
 * 4. save_report_as_knowledge 的正文长度、分类枚举、缺省标题与标签
 * 5. 收尾轮补上的 15 个契约：设置/同步/提醒/知识库/收件箱/删除类
 */
import { describe, expect, it, vi } from 'vitest'
import { CasyContextImpl } from '../../src/core/plugin/context'
import { buildDecisionPlan } from '../../src/core/ai/decisionEngine'
import type { DecisionContext } from '../../src/core/plugin/types'

/**
 * 只读调研通道替身。
 *
 * `standardize` 里的软读取走的是 `ctx.read`（全局 casyContext），测试里按工具名
 * 注入固定返回；没登记的 toolName 一律抛——与 createDecisionContext 对
 * "工具不可用"的行为一致，用来验证"读不到也不阻断提案"。
 */
function readCtx(handlers: Record<string, unknown>): DecisionContext {
  return {
    async read<T>(toolName: string): Promise<T> {
      if (!(toolName in handlers)) throw new Error(`调研工具不可用: ${toolName}`)
      return handlers[toolName] as T
    },
  }
}

async function allPlugins() {
  const plugins = await import('../../src/core/plugins')
  const { WorkspacePlugin } = await import('../../src/core/plugins/workspace-plugin')
  const ctx = new CasyContextImpl()
  for (const Plugin of [...Object.values(plugins), WorkspacePlugin]) await ctx.use(new Plugin())
  return ctx
}

describe('全插件写契约不变量', () => {
  it('每个写工具都自动拿到了"需确认"的标准化契约', async () => {
    const ctx = await allPlugins()
    const writes = ctx.getRegisteredTools().filter((t) => t.policy?.write === true)

    expect(writes.length).toBeGreaterThan(10)
    for (const tool of writes) {
      expect(tool.decision?.access, `${tool.name} 的 decision.access`).toBe('write')
      expect(tool.decision?.requiresConfirmation, `${tool.name} 必须要求确认`).toBe(true)
      expect(['low', 'medium', 'high'], `${tool.name} 的风险等级`).toContain(tool.decision?.riskLevel)
      // 风险等级要能映射回确认级：high→L3，其余→L2（显式写过 level 的除外）
      const expected = tool.decision?.riskLevel === 'high' ? 'L3' : 'L2'
      expect(tool.policy?.level, `${tool.name} 的确认级应与风险匹配`).toBe(expected)
    }
  })

  it('37/37 写工具全部给出标准化决策，没有一个停在 legacy 兜底', async () => {
    const ctx = await allPlugins()
    const writes = ctx.getRegisteredTools().filter((t) => t.policy?.write === true)

    // 这个数字是闸门：新增写工具时要么补契约，要么 consciously 改这里。
    // 停在 legacy 的卡片只有一句工具描述——没有规范依据，也没有前后对比。
    expect(writes.length).toBe(37)
    for (const tool of writes) {
      expect(tool.decision?.standardize, `${tool.name} 需要 standardize（前置校验/冲突检测）`).toBeTruthy()
      expect(
        tool.decision?.describeProposal,
        `${tool.name} 需要 describeProposal（目标/依据/影响范围）`,
      ).toBeTruthy()
    }

    // 用户点名要"AI 能自主决策"的几类操作，一个都不能停在 legacy
    for (const name of [
      'rename_case_files',
      'move_case_files',
      'set_case_file_category',
      'import_files_to_case',
      'register_case_files',
      'add_case_file',
      'delete_case_file',
      'create_task',
      'snooze_task',
      'update_task',
      'toggle_task',
      'delete_task',
      'create_case',
      'update_case',
      'delete_case',
      'triage_inbox_item',
      'file_inbox_item',
      'process_inbox_item',
      'dismiss_inbox_item',
      'add_inbox_item',
      'create_calendar_event',
      'update_calendar_event',
      'move_calendar_event',
      'delete_calendar_event',
      'create_draft',
      'update_draft',
      'create_knowledge',
      'update_knowledge',
      'delete_knowledge',
      'save_report_as_knowledge',
      'record_confirmed_fact',
      'create_reminder_rule',
      'start_reminder_engine',
      'manual_sync_push',
      'manual_sync_pull',
      'save_settings',
      'configure_ai',
    ]) {
      const tool = ctx.getTool(name)
      expect(tool, `${name} 应已注册`).toBeTruthy()
      expect(
        tool?.decision?.standardize && tool?.decision?.describeProposal,
        `${name} 需要标准化决策契约`,
      ).toBeTruthy()
    }
  })

  it('高危删除与全局设置变更标高风险且不可逆', async () => {
    const ctx = await allPlugins()
    for (const name of ['delete_case', 'delete_task', 'delete_knowledge', 'delete_calendar_event', 'save_settings', 'configure_ai']) {
      const tool = ctx.getTool(name)!
      expect(tool.decision?.riskLevel, `${name} 的风险等级`).toBe('high')
      expect(tool.policy?.level, `${name} 的确认级`).toBe('L3')
    }
    // 软删除（可恢复）不跟着升级：case_file 有"已移除"恢复入口
    const soft = ctx.getTool('delete_case_file')!
    expect(soft.decision?.riskLevel).toBe('medium')
  })
})

describe('create_task · 决策契约', () => {
  async function loadTaskTool() {
    const { TasksPlugin } = await import('../../src/core/plugins/tasks-plugin')
    const ctx = new CasyContextImpl()
    const created: unknown[] = []
    ;(ctx as unknown as { tasks: unknown }).tasks = { create: vi.fn(async (data: unknown) => { created.push(data); return { ok: true, data: { id: 't1' } } }) }
    await new TasksPlugin().install(ctx)
    return { tool: ctx.getTool('create_task')!, created }
  }

  it('中文日期 / 斜杠日期归一为 YYYY-MM-DD', async () => {
    const { tool } = await loadTaskTool()
    const plan = await buildDecisionPlan(tool, {
      taskName: '  准备口审材料  ',
      startDate: '2026年11月21日',
      dueDate: '2026/11/22',
      priority: 'urgent',
      taskType: 'action',
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.params.taskName).toBe('准备口审材料')
    expect(plan.params.startDate).toBe('2026-11-21')
    expect(plan.params.dueDate).toBe('2026-11-22')
    expect(plan.fieldDiffs.map((d) => d.field)).toEqual(['任务名称', '开始日期', '截止日期'])
    expect(plan.goal).toContain('准备口审材料')
    expect(plan.ruleBasis.length).toBeGreaterThan(0)
  })

  it('认不出的日期报冲突，不编一个', async () => {
    const { tool } = await loadTaskTool()
    const plan = await buildDecisionPlan(tool, { taskName: '准备材料', dueDate: '下周五' })
    expect(plan.ok).toBe(false)
    if (plan.ok) return
    expect(plan.error).toContain('无法识别为日期')
  })

  it('优先级 / 任务类型越界报冲突（服务端 CHECK 会拒）', async () => {
    const { tool } = await loadTaskTool()
    const badPriority = await buildDecisionPlan(tool, { taskName: 'x', priority: 'P0' })
    expect(badPriority.ok).toBe(false)
    if (!badPriority.ok) expect(badPriority.error).toContain('优先级')

    const badType = await buildDecisionPlan(tool, { taskName: 'x', taskType: 'todo' })
    expect(badType.ok).toBe(false)
    if (!badType.ok) expect(badType.error).toContain('任务类型')
  })

  it('截止早于开始、等待类缺 waitingFor 只提示不阻断', async () => {
    const { tool } = await loadTaskTool()
    const plan = await buildDecisionPlan(tool, {
      taskName: '提交证据',
      startDate: '2026-11-20',
      dueDate: '2026-11-18',
      taskType: 'waiting',
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.warnings.join()).toContain('截止日期早于开始日期')
    expect(plan.warnings.join()).toContain('waitingFor')
  })

  it('缺任务名报冲突', async () => {
    const { tool } = await loadTaskTool()
    const plan = await buildDecisionPlan(tool, { taskName: '   ' })
    expect(plan.ok).toBe(false)
  })
})

describe('add_case_file · 把文件挂到案件上', () => {
  async function load() {
    const { FilesPlugin } = await import('../../src/core/plugins/files-plugin')
    const ctx = new CasyContextImpl()
    await new FilesPlugin().install(ctx)
    return ctx.getTool('add_case_file')!
  }

  it('分类越界报冲突（服务端 CHECK 会拒）', async () => {
    const plan = await buildDecisionPlan(await load(), {
      caseId: 'c1',
      filePath: '/tmp/证据.pdf',
      category: 'evidence_x',
    })
    expect(plan.ok).toBe(false)
    if (!plan.ok) return
    expect(plan.error).toContain('summons')
  })

  it('合法分类给出文件名/案件/分类三段前后对比', async () => {
    const plan = await buildDecisionPlan(await load(), {
      caseId: 'c1',
      filePath: '/tmp/证据三.pdf',
      category: 'evidence',
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.fieldDiffs).toEqual([
      { field: '文件名', before: null, after: '证据三.pdf' },
      { field: '所属案件', before: null, after: 'c1' },
      { field: '分类', before: null, after: 'evidence' },
    ])
    expect(plan.warnings).toEqual([])
    expect(plan.goal).toContain('证据三.pdf')
  })

  it('文件名不合规时在卡片上提示，并指向 rename_case_files', async () => {
    const plan = await buildDecisionPlan(await load(), { caseId: 'c1', filePath: '/tmp/庭审:记录.pdf' })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.warnings.join()).toContain('rename_case_files')
  })

  it('缺路径报冲突', async () => {
    const plan = await buildDecisionPlan(await load(), { caseId: 'c1' })
    expect(plan.ok).toBe(false)
    if (!plan.ok) return
    expect(plan.error).toContain('filePath')
  })
})

describe('file_inbox_item · 收件箱归档到案件', () => {
  async function load() {
    const { InboxPlugin } = await import('../../src/core/plugins/inbox-plugin')
    const ctx = new CasyContextImpl()
    await new InboxPlugin().install(ctx)
    return ctx.getTool('file_inbox_item')!
  }

  it('给出状态与归属的前后对比，并声明不可逆', async () => {
    const plan = await buildDecisionPlan(await load(), { id: 'i1', caseId: 'c1', category: 'received' })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.fieldDiffs.map((d) => d.field)).toEqual(['状态', '归属案件', '文件分类'])
    expect(plan.entityType).toBe('inbox_item')
    expect(plan.entityId).toBe('i1')
    expect(plan.reversible).toBe(false)
  })

  it('缺案件 id 报冲突', async () => {
    const plan = await buildDecisionPlan(await load(), { id: 'i1' })
    expect(plan.ok).toBe(false)
  })
})

describe('update_task / create_case · 补丁与新建的契约', () => {
  it('update_task 归一 data 内的日期，缺 data 报冲突', async () => {
    const { TasksPlugin } = await import('../../src/core/plugins/tasks-plugin')
    const ctx = new CasyContextImpl()
    await new TasksPlugin().install(ctx)
    const tool = ctx.getTool('update_task')!

    const plan = await buildDecisionPlan(tool, { id: 't1', data: { dueDate: '2026年12月1日', priority: 'urgent' } })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect((plan.params.data as Record<string, unknown>).dueDate).toBe('2026-12-01')
    expect(plan.fieldDiffs).toEqual([{ field: '截止日期', before: null, after: '2026-12-01' }])
    expect(plan.entityId).toBe('t1')

    const empty = await buildDecisionPlan(tool, { id: 't1' })
    expect(empty.ok).toBe(false)

    const badDate = await buildDecisionPlan(tool, { id: 't1', data: { dueDate: '下周五' } })
    expect(badDate.ok).toBe(false)
  })

  it('create_case 校验必填与轨道枚举', async () => {
    const { CasesPlugin } = await import('../../src/core/plugins/cases-plugin')
    const ctx = new CasyContextImpl()
    await new CasesPlugin().install(ctx)
    const tool = ctx.getTool('create_case')!

    const ok = await buildDecisionPlan(tool, { caseName: '专利无效案', clientName: '某公司', track: 'patent_invalidation' })
    expect(ok.ok).toBe(true)
    if (!ok.ok) return
    expect(ok.fieldDiffs.map((d) => d.field)).toEqual(['案件名称', '客户名称', '案件轨道'])
    expect(ok.goal).toContain('专利无效案')

    const noClient = await buildDecisionPlan(tool, { caseName: '专利无效案' })
    expect(noClient.ok).toBe(false)
    if (!noClient.ok) expect(noClient.error).toContain('clientName')

    const badTrack = await buildDecisionPlan(tool, { caseName: 'x', clientName: 'y', track: 'criminal' })
    expect(badTrack.ok).toBe(false)
    if (!badTrack.ok) expect(badTrack.error).toContain('civil_tort')
  })
})

describe('save_report_as_knowledge · 决策契约', () => {
  async function loadReportsCtx() {
    const { ReportsPlugin } = await import('../../src/core/plugins/reports-plugin')
    const ctx = new CasyContextImpl()
    ;(ctx as unknown as { calendar: unknown }).calendar = {
      generateDailyBrief: vi.fn(async () => ({ ok: true, data: { markdown: '# 日报' } })),
      generateWeeklySummary: vi.fn(async () => ({ ok: true, data: { markdown: '# 周报' } })),
    }
    ;(ctx as unknown as { ai: unknown }).ai = { listSummaries: vi.fn(async () => ({ ok: true, data: [] })) }
    await new ReportsPlugin().install(ctx)
    return ctx
  }

  it('三个读取工具都是只读（无 AI 也能出报表）', async () => {
    const ctx = await loadReportsCtx()
    for (const name of ['generate_daily_report', 'generate_weekly_report', 'list_reports']) {
      const t = ctx.getTool(name)!
      expect(t.policy?.write, name).toBe(false)
      expect(t.decision?.access, name).toBe('read')
      expect(t.decision?.requiresConfirmation, name).toBe(false)
    }
  })

  it('正文过短报冲突并提示先取报表', async () => {
    const ctx = await loadReportsCtx()
    const plan = await buildDecisionPlan(ctx.getTool('save_report_as_knowledge')!, {
      reportKind: 'weekly',
      content: '太短',
    })
    expect(plan.ok).toBe(false)
    if (!plan.ok) return
    expect(plan.error).toContain('generate_weekly_report')
  })

  it('分类越界报冲突', async () => {
    const ctx = await loadReportsCtx()
    const plan = await buildDecisionPlan(ctx.getTool('save_report_as_knowledge')!, {
      reportKind: 'daily',
      content: 'x'.repeat(40),
      category: 'daily',
    })
    expect(plan.ok).toBe(false)
    if (!plan.ok) return
    expect(plan.error).toContain('inspiration')
  })

  it('缺省标题 / 分类 / 标签有稳定规则，并给出前后对比', async () => {
    const ctx = await loadReportsCtx()
    const plan = await buildDecisionPlan(ctx.getTool('save_report_as_knowledge')!, {
      reportKind: 'daily',
      content: `# 每日早报\n今天完成了 3 项任务，沉淀了 2 条知识。\n\n一句送你：${'有推进就很值得。'.padEnd(40, '。')}`,
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.params.category).toBe('log')
    expect(String(plan.params.title)).toMatch(/^日报 \d{4}-\d{2}-\d{2}$/)
    expect(String(plan.params.tags)).toBe('日报')
    expect(plan.fieldDiffs.map((d) => d.field)).toEqual(['标题', '分类', '正文长度'])
    expect(plan.goal).toContain('日报')
    // 落知识库是可逆的新增，不该被标成高风险
    expect(plan.riskLevel).toBe('low')
    expect(plan.reversible).toBe(true)
  })
})

// ============================================================
// 收尾轮：剩下 15 个写工具的契约
// ============================================================

describe('save_settings · 全局设置变更', () => {
  async function load() {
    const { SettingsPlugin } = await import('../../src/core/plugins/settings-plugin')
    const ctx = new CasyContextImpl()
    await new SettingsPlugin().install(ctx)
    return ctx.getTool('save_settings')!
  }

  it('普通设置键给出逐键前后对比', async () => {
    const plan = await buildDecisionPlan(await load(), {
      data: { theme: 'dark', language: 'zh-CN' },
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.riskLevel).toBe('high')
    expect(plan.reversible).toBe(false)
    expect(plan.fieldDiffs).toEqual([
      { field: 'theme', before: null, after: 'dark' },
      { field: 'language', before: null, after: 'zh-CN' },
    ])
    expect(plan.goal).toContain('2 个设置项')
  })

  it('空 data / 非对象报冲突', async () => {
    expect((await buildDecisionPlan(await load(), { data: {} })).ok).toBe(false)
    expect((await buildDecisionPlan(await load(), {})).ok).toBe(false)
    const notObject = await buildDecisionPlan(await load(), { data: 'theme=dark' })
    expect(notObject.ok).toBe(false)
  })

  it('凭据类键一律拒绝（服务端是覆盖语义，会换掉钥匙串里的真密码）', async () => {
    const plan = await buildDecisionPlan(await load(), {
      data: { webdav_password: 'hallucinated', theme: 'dark' },
    })
    expect(plan.ok).toBe(false)
    if (plan.ok) return
    expect(plan.error).toContain('webdav_password')
    expect(plan.error).toContain('AI 不写入')
  })

  it('整批都是受保护键时报冲突：服务端会静默跳过，等于没有变更', async () => {
    const plan = await buildDecisionPlan(await load(), { data: { ai_api_url: 'http://x', ai_model: 'y' } })
    expect(plan.ok).toBe(false)
    if (plan.ok) return
    expect(plan.error).toContain('静默跳过')
  })

  it('部分受保护键时放行，并提示哪些会被跳过', async () => {
    const plan = await buildDecisionPlan(await load(), { data: { theme: 'dark', ai_api_key: 'sk-x' } })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.warnings.join()).toContain('ai_api_key')
    expect(plan.fieldDiffs.map((d) => d.field)).toEqual(['theme'])
  })

  it('personal_calendar_days 的形状在提案阶段校验（服务端只给一句 serde 错误）', async () => {
    const tool = await load()
    const badDate = await buildDecisionPlan(tool, {
      data: { personal_calendar_days: [{ date: '2026-13-40', kind: 'holiday' }] },
    })
    expect(badDate.ok).toBe(false)
    if (!badDate.ok) expect(badDate.error).toContain('personal_calendar_days[0].date')

    const badKind = await buildDecisionPlan(tool, {
      data: { personal_calendar_days: [{ date: '2026-11-21', kind: 'vacation' }] },
    })
    expect(badKind.ok).toBe(false)
    if (!badKind.ok) expect(badKind.error).toContain('holiday / workday')

    const halfWindow = await buildDecisionPlan(tool, {
      data: { personal_calendar_days: [{ date: '2026-11-21', kind: 'workday', start_time: '09:00' }] },
    })
    expect(halfWindow.ok).toBe(false)
    if (!halfWindow.ok) expect(halfWindow.error).toContain('start_time')

    const ok = await buildDecisionPlan(tool, {
      data: { personal_calendar_days: [{ date: '2026-11-21', kind: 'workday', start_time: '09:00', end_time: '18:00' }] },
    })
    expect(ok.ok).toBe(true)
  })

  it('quote_sources 须为 4 项短文本', async () => {
    const plan = await buildDecisionPlan(await load(), { data: { quote_sources: ['a', 'b', 'c'] } })
    expect(plan.ok).toBe(false)
    if (!plan.ok) return
    expect(plan.error).toContain('quote_sources')
  })
})

describe('configure_ai · AI 后端切换', () => {
  async function load() {
    const { SettingsPlugin } = await import('../../src/core/plugins/settings-plugin')
    const ctx = new CasyContextImpl()
    await new SettingsPlugin().install(ctx)
    return ctx.getTool('configure_ai')!
  }

  it('openai 模式缺 endpoint 报冲突（否则会静默回落到默认地址）', async () => {
    const plan = await buildDecisionPlan(await load(), { mode: 'openai' })
    expect(plan.ok).toBe(false)
    if (!plan.ok) return
    expect(plan.error).toContain('endpoint')
  })

  it('endpoint 不是 http(s) URL 时报冲突', async () => {
    const plan = await buildDecisionPlan(await load(), { mode: 'ollama', endpoint: 'localhost:11434' })
    expect(plan.ok).toBe(false)
    if (!plan.ok) return
    expect(plan.error).toContain('http(s)')
  })

  it('apiKey 不交给 AI 写入（会覆盖设置页里已经能用的那把）', async () => {
    const plan = await buildDecisionPlan(await load(), { mode: 'openai', endpoint: 'https://api.example.com/v1', apiKey: 'sk-xxx' })
    expect(plan.ok).toBe(false)
    if (!plan.ok) return
    expect(plan.error).toContain('apiKey')
  })

  it('模式非法时报冲突，合法时给出三段对比', async () => {
    const bad = await buildDecisionPlan(await load(), { mode: 'gpt4' })
    expect(bad.ok).toBe(false)

    const plan = await buildDecisionPlan(await load(), {
      mode: 'ollama',
      endpoint: 'http://127.0.0.1:11434',
      model: 'qwen2.5:7b',
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.riskLevel).toBe('high')
    expect(plan.reversible).toBe(false)
    expect(plan.fieldDiffs).toEqual([
      { field: 'AI 模式', before: null, after: 'ollama' },
      { field: '接口地址', before: null, after: 'http://127.0.0.1:11434' },
      { field: '模型', before: null, after: 'qwen2.5:7b' },
    ])
    expect(plan.goal).toContain('ollama')
  })

  it('noop 会提示智伴层停用', async () => {
    const plan = await buildDecisionPlan(await load(), { mode: 'noop' })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.warnings.join()).toContain('noop')
  })
})

describe('manual_sync_push / pull · 同步前置检查', () => {
  async function load(name: 'manual_sync_push' | 'manual_sync_pull') {
    const { SyncPlugin } = await import('../../src/core/plugins/sync-plugin')
    const ctx = new CasyContextImpl()
    await new SyncPlugin().install(ctx)
    return ctx.getTool(name)!
  }

  it('未配置 WebDAV 时报冲突，不让用户对一张注定失败的卡片按确认', async () => {
    const plan = await buildDecisionPlan(await load('manual_sync_push'), {}, {
      ctx: readCtx({ get_sync_status: { configured: false } }),
    })
    expect(plan.ok).toBe(false)
    if (!plan.ok) return
    expect(plan.error).toContain('未配置 WebDAV')
  })

  it('已配置时给出前后对比，并把上次同步时间带到卡片上', async () => {
    const plan = await buildDecisionPlan(await load('manual_sync_push'), {}, {
      ctx: readCtx({ get_sync_status: { configured: true, lastSyncAt: '2026-11-15 09:00:00' } }),
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.fieldDiffs).toEqual([
      { field: '远程快照 casy.db', before: '上一份远程快照', after: '本地当前快照' },
    ])
    expect(plan.warnings.join()).toContain('2026-11-15 09:00:00')
    expect(plan.reversible).toBe(false)
  })

  it('上次连接失败时提示，但不阻断', async () => {
    const plan = await buildDecisionPlan(await load('manual_sync_pull'), {}, {
      ctx: readCtx({ get_sync_status: { configured: true, connectionState: 'failed', lastError: '401' } }),
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.warnings.join()).toContain('401')
  })

  it('读不到同步状态时降级放行（交给执行阶段报错）', async () => {
    const plan = await buildDecisionPlan(await load('manual_sync_pull'), {}, { ctx: readCtx({}) })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.warnings.join()).toContain('远程可能没有可拉取的快照')
  })

  it('拉取明确标注会替换本地资料库', async () => {
    const plan = await buildDecisionPlan(await load('manual_sync_pull'), {}, {
      ctx: readCtx({ get_sync_status: { configured: true } }),
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.impactSummary).toContain('本地资料库被远程快照替换')
    expect(plan.reversible).toBe(false)
  })
})

describe('create_reminder_rule · 触发类型与天数', () => {
  async function load() {
    const { ReminderPlugin } = await import('../../src/core/plugins/reminder-plugin')
    const ctx = new CasyContextImpl()
    await new ReminderPlugin().install(ctx)
    return ctx.getTool('create_reminder_rule')!
  }

  it('触发类型越界报冲突（服务端 CHECK 会拒）', async () => {
    const plan = await buildDecisionPlan(await load(), { name: 'x', triggerType: 'every_monday' })
    expect(plan.ok).toBe(false)
    if (!plan.ok) return
    expect(plan.error).toContain('deadline_before')
  })

  it('负天数报冲突：(0..=trigger) 会变空区间，规则建了却永不触发', async () => {
    const plan = await buildDecisionPlan(await load(), { name: 'x', triggerType: 'deadline_before', triggerValue: -3 })
    expect(plan.ok).toBe(false)
    if (!plan.ok) return
    expect(plan.error).toContain('不小于 0')
  })

  it('channels 归一成 JSON 数组（"local" 原样落库会让 parse_channels 读出空数组）', async () => {
    const plan = await buildDecisionPlan(await load(), {
      name: '答辩前提醒',
      triggerType: 'deadline_before',
      triggerValue: 7,
      channels: 'local',
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.params.channels).toBe('["local"]')
    expect(plan.warnings.join()).toContain('归一')
    expect(plan.fieldDiffs.map((d) => d.field)).toEqual(['规则名称', '触发类型', '触发天数', '通知渠道'])
    expect(plan.goal).toContain('答辩前提醒')
    expect(plan.goal).toContain('7 天')
  })

  it('不看天数的触发类型给出提示，避免用户以为调过参数', async () => {
    const plan = await buildDecisionPlan(await load(), {
      name: '任务到期',
      triggerType: 'task_due',
      triggerValue: 3,
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.warnings.join()).toContain('task_due 不看触发天数')
  })

  it('缺规则名报冲突', async () => {
    const plan = await buildDecisionPlan(await load(), { name: '  ', triggerType: 'task_due' })
    expect(plan.ok).toBe(false)
  })
})

describe('start_reminder_engine · 间隔按服务端口径归一', () => {
  async function load() {
    const { ReminderPlugin } = await import('../../src/core/plugins/reminder-plugin')
    const ctx = new CasyContextImpl()
    await new ReminderPlugin().install(ctx)
    return ctx.getTool('start_reminder_engine')!
  }

  it('越界间隔按 clamp(30,3600) 归一，并说明服务端会用的实际值', async () => {
    const tooFast = await buildDecisionPlan(await load(), { intervalSeconds: 5 })
    expect(tooFast.ok).toBe(true)
    if (!tooFast.ok) return
    expect(tooFast.params.intervalSeconds).toBe(30)
    expect(tooFast.warnings.join()).toContain('30')

    const tooSlow = await buildDecisionPlan(await load(), { intervalSeconds: 86400 })
    expect(tooSlow.ok).toBe(true)
    if (!tooSlow.ok) return
    expect(tooSlow.params.intervalSeconds).toBe(3600)
  })

  it('未提供间隔时按 300 秒，非正数报冲突', async () => {
    const plan = await buildDecisionPlan(await load(), {})
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.params.intervalSeconds).toBe(300)

    const bad = await buildDecisionPlan(await load(), { intervalSeconds: -1 })
    expect(bad.ok).toBe(false)
  })
})

describe('update_knowledge · 补丁字段契约', () => {
  async function load() {
    const { KnowledgePlugin } = await import('../../src/core/plugins/knowledge-plugin')
    const ctx = new CasyContextImpl()
    await new KnowledgePlugin().install(ctx)
    return ctx.getTool('update_knowledge')!
  }

  it('空 data / 全未知字段报冲突（服务端会静默忽略，却返回已保存）', async () => {
    expect((await buildDecisionPlan(await load(), { id: 'k1', data: {} })).ok).toBe(false)

    const allUnknown = await buildDecisionPlan(await load(), { id: 'k1', data: { body: 'x', note: 'y' } })
    expect(allUnknown.ok).toBe(false)
    if (!allUnknown.ok) return
    expect(allUnknown.error).toContain('body')
    expect(allUnknown.error).toContain('title')
  })

  it('部分未知字段时放行并提示将被忽略', async () => {
    const plan = await buildDecisionPlan(await load(), { id: 'k1', data: { title: '新标题', body: 'x' } })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.warnings.join()).toContain('body')
    expect(plan.fieldDiffs).toEqual([{ field: '标题', before: null, after: '新标题' }])
  })

  it('读得到当前条目时给出真实前后对比，值没变则报冲突', async () => {
    const ctx = readCtx({
      get_knowledge_detail: { item: { title: '旧标题', category: 'method', tags: 'a,b' } },
    })
    const plan = await buildDecisionPlan(await load(), { id: 'k1', data: { title: '新标题' } }, { ctx })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.fieldDiffs).toEqual([{ field: '标题', before: '旧标题', after: '新标题' }])

    const same = await buildDecisionPlan(await load(), { id: 'k1', data: { title: '旧标题' } }, { ctx })
    expect(same.ok).toBe(false)
    if (same.ok) return
    expect(same.error).toContain('完全相同')
  })

  it('标题为空报冲突；分类越界只提示（后端 v23 起无 CHECK）', async () => {
    const empty = await buildDecisionPlan(await load(), { id: 'k1', data: { title: '  ' } })
    expect(empty.ok).toBe(false)

    const odd = await buildDecisionPlan(await load(), { id: 'k1', data: { title: 'x', category: '随手记' } })
    expect(odd.ok).toBe(true)
    if (!odd.ok) return
    expect(odd.warnings.join()).toContain('随手记')
  })

  it('读不到当前条目时不阻断，降级成只显示将要写入的值', async () => {
    const plan = await buildDecisionPlan(await load(), { id: 'k1', data: { title: '新标题' } }, { ctx: readCtx({}) })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.warnings.join()).toContain('未能读到条目当前内容')
  })
})

describe('delete_knowledge · 硬删除的高危标注', () => {
  async function load() {
    const { KnowledgePlugin } = await import('../../src/core/plugins/knowledge-plugin')
    const ctx = new CasyContextImpl()
    await new KnowledgePlugin().install(ctx)
    return ctx.getTool('delete_knowledge')!
  }

  it('标高风险 + 不可逆，并说明级联影响', async () => {
    const plan = await buildDecisionPlan(await load(), { id: 'k1' }, {
      ctx: readCtx({ get_knowledge_detail: { item: { title: '答辩策略', category: 'method' } } }),
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.riskLevel).toBe('high')
    expect(plan.reversible).toBe(false)
    expect(plan.fieldDiffs).toEqual([
      { field: '知识条目', before: '答辩策略', after: '（删除）' },
      { field: '分类', before: 'method', after: '（删除）' },
    ])
    expect(plan.warnings.join()).toContain('配图目录')
  })

  it('读不到条目标题时降级成 id，缺 id 报冲突', async () => {
    const plan = await buildDecisionPlan(await load(), { id: 'k1' }, { ctx: readCtx({}) })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.fieldDiffs[0].before).toBe('k1')
    expect((await buildDecisionPlan(await load(), {})).ok).toBe(false)
  })
})

describe('create_knowledge · tags 形状归一', () => {
  async function load() {
    const { KnowledgePlugin } = await import('../../src/core/plugins/knowledge-plugin')
    const ctx = new CasyContextImpl()
    await new KnowledgePlugin().install(ctx)
    return ctx.getTool('create_knowledge')!
  }

  it('数组 tags 归一成逗号分隔字符串（否则 serde 整条拒掉）', async () => {
    const plan = await buildDecisionPlan(await load(), {
      title: '  口审策略  ',
      content: '先从技术特征对比入手',
      tags: ['专利', ' 答辩 ', ''],
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.params.tags).toBe('专利,答辩')
    expect(plan.warnings.join()).toContain('逗号分隔')
  })

  it('缺标题/正文报冲突', async () => {
    expect((await buildDecisionPlan(await load(), { content: 'x' })).ok).toBe(false)
    expect((await buildDecisionPlan(await load(), { title: 'x' })).ok).toBe(false)
  })
})

describe('add_inbox_item · 来源类型归一', () => {
  async function load() {
    const { InboxPlugin } = await import('../../src/core/plugins/inbox-plugin')
    const ctx = new CasyContextImpl()
    await new InboxPlugin().install(ctx)
    return ctx.getTool('add_inbox_item')!
  }

  it('别名归一到存储域，卡片上显示的是落库值', async () => {
    const plan = await buildDecisionPlan(await load(), { content: '  核对测试材料  ', sourceType: 'text' })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.params.sourceType).toBe('note')
    expect(plan.warnings.join()).toContain('存储域')
    expect(plan.fieldDiffs[1]).toEqual({ field: '内容', before: null, after: '核对测试材料' })
  })

  it('file 类型缺 sourcePath 报冲突（服务端到执行阶段才报"请选择存在的普通文件"）', async () => {
    const plan = await buildDecisionPlan(await load(), { content: 'x', sourceType: 'file' })
    expect(plan.ok).toBe(false)
    if (!plan.ok) return
    expect(plan.error).toContain('sourcePath')
  })

  it('缺内容报冲突', async () => {
    expect((await buildDecisionPlan(await load(), { content: '   ' })).ok).toBe(false)
  })
})

describe('process_inbox_item / dismiss_inbox_item · 状态前置校验', () => {
  async function load(name: 'process_inbox_item' | 'dismiss_inbox_item') {
    const { InboxPlugin } = await import('../../src/core/plugins/inbox-plugin')
    const ctx = new CasyContextImpl()
    await new InboxPlugin().install(ctx)
    return ctx.getTool(name)!
  }

  const rows = [
    { id: 'i1', title: '对方提交的补充证据', status: 'pending', contentText: '' },
    { id: 'i2', title: '已归档项', status: 'filed', contentText: '' },
    { id: 'i3', title: '已忽略项', status: 'ignored', contentText: '' },
  ]

  it('非 pending 项报冲突（服务端只处理 pending）', async () => {
    const plan = await buildDecisionPlan(await load('process_inbox_item'), { id: 'i3' }, {
      ctx: readCtx({ list_inbox_items: rows }),
    })
    expect(plan.ok).toBe(false)
    if (!plan.ok) return
    expect(plan.error).toContain('ignored')
  })

  it('pending 项把原文预览带到卡片上', async () => {
    const plan = await buildDecisionPlan(await load('process_inbox_item'), { id: 'i1' }, {
      ctx: readCtx({ list_inbox_items: rows }),
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.warnings.join()).toContain('对方提交的补充证据')
    expect(plan.fieldDiffs[0]).toEqual({ field: '收件项', before: '对方提交的补充证据', after: '已分类待分拣' })
    expect(plan.entityType).toBe('inbox_item')
    expect(plan.entityId).toBe('i1')
  })

  it('已归档项不能忽略', async () => {
    const plan = await buildDecisionPlan(await load('dismiss_inbox_item'), { id: 'i2' }, {
      ctx: readCtx({ list_inbox_items: rows }),
    })
    expect(plan.ok).toBe(false)
    if (!plan.ok) return
    expect(plan.error).toContain('filed')
  })

  it('读不到列表时不阻断（分页只回 100 条，"没找到"不等于不存在）', async () => {
    const plan = await buildDecisionPlan(await load('process_inbox_item'), { id: 'i9' }, { ctx: readCtx({}) })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.warnings.join()).toContain('未能读到收件箱列表')
  })
})

describe('delete_case / delete_task / delete_case_file · 删除类契约', () => {
  async function load(name: 'delete_case' | 'delete_task' | 'delete_case_file') {
    const ctx = new CasyContextImpl()
    if (name === 'delete_case') {
      const { CasesPlugin } = await import('../../src/core/plugins/cases-plugin')
      await new CasesPlugin().install(ctx)
    } else if (name === 'delete_task') {
      const { TasksPlugin } = await import('../../src/core/plugins/tasks-plugin')
      await new TasksPlugin().install(ctx)
    } else {
      const { FilesPlugin } = await import('../../src/core/plugins/files-plugin')
      await new FilesPlugin().install(ctx)
    }
    return ctx.getTool(name)!
  }

  it('delete_case 标高危不可逆，并读得到案件名', async () => {
    const plan = await buildDecisionPlan(await load('delete_case', 'cases-plugin'), { id: 'c1' }, {
      ctx: readCtx({ get_case: { caseName: '专利无效案', caseNo: '(2026)京01行初123号', clientName: '某公司' } }),
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.riskLevel).toBe('high')
    expect(plan.reversible).toBe(false)
    expect(plan.fieldDiffs).toEqual([
      { field: '案件名称', before: '专利无效案', after: '（删除）' },
      { field: '案号', before: '(2026)京01行初123号', after: '（删除）' },
      { field: '委托人', before: '某公司', after: '（删除）' },
    ])
    expect(plan.warnings.join()).toContain('CASCADE')
  })

  it('delete_case 读不到详情时降级成 id，缺 id 报冲突', async () => {
    const plan = await buildDecisionPlan(await load('delete_case', 'cases-plugin'), { id: 'c1' }, { ctx: readCtx({}) })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.fieldDiffs[0].before).toBe('c1')
    expect((await buildDecisionPlan(await load('delete_case', 'cases-plugin'), {})).ok).toBe(false)
  })

  it('delete_task 标高危不可逆（软删除但界面无恢复入口）', async () => {
    const plan = await buildDecisionPlan(await load('delete_task', 'tasks-plugin'), { id: 't1' })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.riskLevel).toBe('high')
    expect(plan.reversible).toBe(false)
    expect(plan.warnings.join()).toContain('软删除')
    expect((await buildDecisionPlan(await load('delete_task', 'tasks-plugin'), { id: ' ' })).ok).toBe(false)
  })

  it('delete_case_file 文件不在列表时报冲突（list_case_files 不带分页，结论确定）', async () => {
    const plan = await buildDecisionPlan(await load('delete_case_file', 'files-plugin'), { caseId: 'c1', fileId: 'f9' }, {
      ctx: readCtx({ list_case_files: [{ id: 'f1', fileName: '证据一.pdf' }] }),
    })
    expect(plan.ok).toBe(false)
    if (!plan.ok) return
    expect(plan.error).toContain('f9')
  })

  it('delete_case_file 命中时给出文件名对比，且按可逆呈现（软删除可恢复）', async () => {
    const plan = await buildDecisionPlan(await load('delete_case_file', 'files-plugin'), { caseId: 'c1', fileId: 'f1' }, {
      ctx: readCtx({ list_case_files: [{ id: 'f1', fileName: '证据一.pdf', category: 'evidence' }] }),
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.riskLevel).toBe('medium')
    expect(plan.reversible).toBe(true)
    expect(plan.fieldDiffs).toEqual([
      { field: '文件名', before: '证据一.pdf', after: '（移除）' },
      { field: '分类', before: 'evidence', after: '（移除）' },
    ])
    // entityIdParam='fileId'：不声明的话后端拿不到实体 id，卡片就没有字段级 diff
    expect(plan.entityType).toBe('file')
    expect(plan.entityId).toBe('f1')
  })

  it('delete_case_file 缺任一 id 报冲突', async () => {
    expect((await buildDecisionPlan(await load('delete_case_file', 'files-plugin'), { caseId: 'c1' })).ok).toBe(false)
    expect((await buildDecisionPlan(await load('delete_case_file', 'files-plugin'), { fileId: 'f1' })).ok).toBe(false)
  })
})

describe('record_confirmed_fact · 长期记忆写入', () => {
  async function load() {
    const { WorkspacePlugin } = await import('../../src/core/plugins/workspace-plugin')
    const ctx = new CasyContextImpl()
    await new WorkspacePlugin().install(ctx)
    return ctx.getTool('record_confirmed_fact')!
  }

  it('过短/过长在提案阶段报冲突（原来要等用户按完确认才被拒）', async () => {
    const short = await buildDecisionPlan(await load(), { text: '好的' })
    expect(short.ok).toBe(false)
    if (!short.ok) expect(short.error).toContain('过短')

    const long = await buildDecisionPlan(await load(), { text: 'x'.repeat(401) })
    expect(long.ok).toBe(false)
    if (!long.ok) expect(long.error).toContain('401')
  })

  it('合法内容给出内容与主题的对比，并声明不可逆', async () => {
    const plan = await buildDecisionPlan(await load(), { text: '口审前先把技术特征比对表过一遍', topic: '案件习惯' })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.fieldDiffs).toEqual([
      { field: '事实内容', before: null, after: '口审前先把技术特征比对表过一遍' },
      { field: '主题', before: null, after: '案件习惯' },
    ])
    expect(plan.reversible).toBe(false)
    expect(plan.warnings.join()).toContain('200 条')
  })

  it('已经记过的事实给出提示而不是冲突（execute 是去重入列）', async () => {
    const plan = await buildDecisionPlan(await load(), { text: '口审前先把技术特征比对表过一遍' }, {
      ctx: readCtx({ list_confirmed_facts: { facts: [{ text: '口审前先把技术特征比对表过一遍' }], total: 3 } }),
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.warnings.join()).toContain('已经记录过')
    expect(plan.warnings.join()).toContain('3 条')
  })
})

describe('delete_calendar_event · 读得到日程时给可读卡片', () => {
  async function load() {
    const { CalendarPlugin } = await import('../../src/core/plugins/calendar-plugin')
    const ctx = new CasyContextImpl()
    await new CalendarPlugin().install(ctx)
    return ctx.getTool('delete_calendar_event')!
  }

  it('标高危不可逆，并把日期与标题写进前后对比', async () => {
    const plan = await buildDecisionPlan(await load(), { id: 'e1' }, {
      ctx: readCtx({ list_calendar_events: [{ id: 'e1', title: '口审开庭', eventDate: '2026-11-21' }] }),
    })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.riskLevel).toBe('high')
    expect(plan.reversible).toBe(false)
    expect(plan.fieldDiffs).toEqual([{ field: '日程', before: '2026-11-21 口审开庭', after: '（删除）' }])
  })

  it('读不到时降级成 id，缺 id 报冲突', async () => {
    const plan = await buildDecisionPlan(await load(), { id: 'e1' }, { ctx: readCtx({}) })
    expect(plan.ok).toBe(true)
    if (!plan.ok) return
    expect(plan.fieldDiffs[0].before).toBe('e1')
    expect((await buildDecisionPlan(await load(), {})).ok).toBe(false)
  })
})
