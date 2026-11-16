/**
 * Casy 插件系统类型定义（v3.0 插件化架构 · 真实实现）
 *
 * 设计哲学 §11.11 智伴层组件化：
 * - 插件是 AI 面向业务能力的"工具注册表"（对外暴露的 MCP 与之同构）
 * - 工具执行永远走 tauriBridge → Rust 命令（写入口唯一，双路径铁律 §原则六）
 * - 确认策略按场景挂载（§11.4 effective_policy，system_minimum 不可降低）
 */

// ============================================================
// 工具
// ============================================================

/** 工具参数 JSON Schema（子集：type/properties/required/items/enum/description） */
export interface ToolParameterSchema {
  type?: string
  description?: string
  properties?: Record<string, ToolParameterSchema>
  required?: string[]
  items?: ToolParameterSchema
  enum?: string[]
}

/**
 * 工具访问面（决策契约的根基字段）
 *
 * read  = 只读调研：AI 可自由调用，结果直接进入上下文
 * write = 写变更：必须走「AI 思考 → 标准化决策 → 用户确认 → 落地执行」流水线
 */
export type ToolAccess = 'read' | 'write'

/** 风险等级（Diff 卡片风险徽标 + 批量确认的排序依据） */
export type RiskLevel = 'low' | 'medium' | 'high'

export const RISK_LEVELS: readonly RiskLevel[] = ['low', 'medium', 'high']

export const RISK_RANK: Record<RiskLevel, number> = { low: 1, medium: 2, high: 3 }

/** 风险等级 → 中文标签（Diff 卡片与批量条共用，避免两处漂移） */
export const RISK_LABELS: Record<RiskLevel, string> = {
  low: '低',
  medium: '中',
  high: '高',
}

/** 字段级变更（标准化阶段就能确定的 before → after，优先于通用实体 diff） */
export interface DecisionFieldDiff {
  field: string
  before: unknown
  after: unknown
}

/**
 * 决策上下文：写工具在生成提案前调研真实数据的受控通道。
 *
 * 只允许调用 access='read' 的工具——否则一个写工具的 standardize 就能借着
 * "调研"之名触发第二次写入，确认边界被绕开。
 */
export interface DecisionContext {
  read<T = unknown>(toolName: string, params?: Record<string, unknown>): Promise<T>
}

/** standardize 的产物：把 AI 的原始参数收敛成符合 Casy 规范的最终参数 */
export interface StandardizeResult {
  /** 规范化后的最终参数（用户确认后将原样重放执行） */
  params: Record<string, unknown>
  /** 规范合规提示（非阻断，展示在卡片上） */
  notes?: string[]
  /** 阻断性冲突：路径已被占用、命名不符合规范等。返回后不生成提案 */
  conflict?: string
  /** 结构化前后对比（如 原名 → 规范新名） */
  fieldDiffs?: DecisionFieldDiff[]
}

/** describeProposal 的产物：Diff 卡片顶部那张"决策说明" */
export interface DecisionDescription {
  /** 决策目标（一句话） */
  goal: string
  /** Casy 规范/依据（为什么是这个结果） */
  ruleBasis?: string[]
  /** 影响范围摘要 */
  impactSummary?: string
  /** 是否可逆（缺省按 riskLevel 推导：high 不可逆） */
  reversible?: boolean
}

/**
 * 标准化决策契约（K-5）
 *
 * 由 defineTool 归一后挂在 CasyTool.decision 上。任何模块只要声明它，
 * 就自动接入统一提案流水线；未声明的工具保持既有行为（向后兼容）。
 */
export interface ToolDecision {
  access: ToolAccess
  riskLevel: RiskLevel
  /** 提案目标实体类型（需落在后端白名单内才有字段级 diff） */
  entityType?: string
  /** 目标实体 id 的参数名（默认 'id'） */
  entityIdParam?: string
  /** 是否需要用户确认（缺省 access === 'write'） */
  requiresConfirmation: boolean
  /** 规范化：AI 原始参数 → 符合 Casy 规范的最终参数（含自检） */
  standardize?: (
    params: Record<string, unknown>,
    ctx: DecisionContext,
  ) => Promise<StandardizeResult> | StandardizeResult
  /** 规范校验：返回提示列表（展示在卡片上，不阻断） */
  validateRule?: (params: Record<string, unknown>) => string[]
  /** 决策描述：目标 / 规范依据 / 影响范围 */
  describeProposal?: (params: Record<string, unknown>) => DecisionDescription
}

/** defineTool 的 decision 入参：全部可选，缺省由 policy 推导 */
export type ToolDecisionInput = Partial<Omit<ToolDecision, 'access' | 'riskLevel' | 'requiresConfirmation'>> & {
  access?: ToolAccess
  riskLevel?: RiskLevel
  requiresConfirmation?: boolean
}

/**
 * 工具确认策略（声明式，K-1 策略上收）
 *
 * 由 Context.executeTool 统一计算 effective_level 并强制 requestConfirm，
 * 工具实现内部不得再手写确认——策略声明与执行分离，删不可漏。
 */
export interface ToolPolicy {
  /** 是否外部写操作（进入 effective_policy 计算的 L3 触发条件） */
  write?: boolean
  /** 最低确认级（与系统最小级取 max；缺省 L1 不弹确认） */
  level?: ConfirmLevel
  /** 确认弹窗标题（缺省用工具名） */
  title?: string
  /** 动态确认文案（缺省用工具描述） */
  message?: (params: Record<string, unknown>) => string
}

/** AI 可调用的业务工具（与 MCP 工具定义同构） */
export interface CasyTool {
  name: string
  description: string
  category: string
  parameters: ToolParameterSchema
  /** 声明式确认策略：由 executeTool 统一执行；未声明视为只读 L1 */
  policy?: ToolPolicy
  /** 标准化决策契约（K-5）：写工具经它接入统一提案流水线 */
  decision?: ToolDecision
  /** 执行工具；返回与 tauriCallSafe 一致的 { ok, data, error } */
  execute(params: Record<string, unknown>): Promise<{
    ok: boolean
    data?: unknown
    error?: string
  }>
}

// ============================================================
// 技能（内部访问外部，§11.11 ② —— 按需加载，不占常驻上下文）
// ============================================================

export interface CasySkill {
  name: string
  description: string
  execute(params: Record<string, unknown>): Promise<unknown>
}

// ============================================================
// AI 提供商与模型（智伴层组件化的"模型适配器"）
// ============================================================

export interface CasyModel {
  id: string
  name: string
}

export interface CasyProvider {
  /** 提供商 id：'ollama' | 'openai' | 'deepseek' ... */
  id: string
  name: string
  /** 后端 AiConfig.mode：'ollama' | 'openai' | 'noop' */
  mode: string
  apiUrl: string
  apiKey?: string
  models: CasyModel[]
}

// ============================================================
// 确认机制（§11.4 Confirmer）
// ============================================================

export type ConfirmLevel = 'L1' | 'L2' | 'L3'

export interface ConfirmRequest {
  level: ConfirmLevel
  title: string
  message: string
  /** L2 逐项确认的条目 */
  items?: string[]
  /** 确认成功后回调（可选） */
  onConfirm?: () => void | Promise<void>
}

// ============================================================
// 插件
// ============================================================

export interface CasyPlugin {
  name: string
  version: string
  description: string
  install(ctx: CasyContext): Promise<void> | void
  uninstall(ctx: CasyContext): Promise<void> | void
}

// ============================================================
// 事件
// ============================================================

export type CasyEventHandler = (payload: unknown) => void

// ============================================================
// 上下文（容器）—— 9 个业务插件 + AI 工具循环的唯一入口
// ============================================================
// ============================================================
// cordis 风格内核（对标 DeepSeek Harness / @deepseek-ai/cordis）
// 数据通路：视图 → ctx 服务（Service 注入）→ tauriBridge → Rust 命令
// ============================================================

/** 服务依赖声明：插件/服务启动前必须已注册的服务名 */
export type InjectKey = string

/**
 * 业务服务基类（数据通路的节点）
 *
 * 每个业务模块一个 Service，注册到 Context 后可通过 ctx.<name> 访问：
 *   ctx.cases.list() / ctx.tasks.create() / ...
 * 服务内部封装 tauriBridge 调用（写入口唯一，双路径铁律）。
 */
export abstract class Service {
  /** 声明依赖：启动本服务前必须已注册的服务名 */
  static inject: InjectKey[] = []

  constructor(public readonly ctx: CasyContext) {}

  /** Successful mutations invalidate projections without copying domain records. */
  protected async mutation<T extends { ok: boolean }>(domain: string, operation: Promise<T>): Promise<T> {
    const result = await operation
    if (result.ok) this.ctx.emit(`${domain}:changed`)
    return result
  }

  /** 服务初始化（可选覆写） */
  async setup(): Promise<void> {}

  /** 服务卸载清理（可选覆写） */
  async dispose(): Promise<void> {}
}

/**
 * Fiber——插件/服务的生命周期单元（对标 cordis Fiber）
 *
 * 插件启动返回 Fiber；dispose() 时自动执行其 effects（事件监听、定时器等），
 * 避免卸载插件后残留监听器。
 */
export interface Fiber {
  /** 作用域名称（插件名/服务名） */
  name: string
  /** 注册一个清理函数，dispose 时执行 */
  effect(cleanup: () => void): void
  /** 已注册的清理函数数量（调试用） */
  readonly effectCount: number
  /** 是否已释放 */
  readonly disposed: boolean
  /** 释放：按注册逆序执行所有清理函数 */
  dispose(): void
}

/** 日志记录器（对标 cordis logger） */
export interface CasyLogger {
  info(message: string, ...args: unknown[]): void
  warn(message: string, ...args: unknown[]): void
  error(message: string, ...args: unknown[]): void
}

/** 服务提供器：把一个 Service 实例注册到 ctx.<name> */
export interface ServiceProvider {
  name: string
  service: Service
  /** 依赖的服务名（服务未就绪则拒绝注册） */
  inject: InjectKey[]
}


export interface CasyContext {
  // ── 插件管理 ──
  use(plugin: CasyPlugin): Promise<void>
  unuse(name: string): Promise<void>
  getPlugins(): CasyPlugin[]

  // ── 工具注册 ──
  registerTool(tool: CasyTool): void
  unregisterTool(name: string): void
  getRegisteredTools(): CasyTool[]
  getTools(): CasyTool[]
  getTool(name: string): CasyTool | null
  getToolDefinitions(): Array<Pick<CasyTool, 'name' | 'description' | 'parameters'>>
  /** 用户级工具策略：禁用名单 + 写操作审批（always_ask / always_approve / always_reject） */
  setToolPolicy(policies: { disabled?: string[]; writeApproval?: Record<string, 'always_ask' | 'always_approve' | 'always_reject'> }): void
  getToolPolicy(): { disabled: string[]; writeApproval: Record<string, 'always_ask' | 'always_approve' | 'always_reject'> }
  /** opts.origin='ai' 时执行结果发 tool:executed 内部事件（audit_events 归因，K-3） */
  executeTool(
    name: string,
    params: Record<string, unknown>,
    opts?: { origin?: 'user' | 'ai'; turnId?: string; runId?: string | null }
  ): Promise<{
    ok: boolean
    data?: unknown
    error?: string
  }>

  // ── 技能注册 ──
  registerSkill(skill: CasySkill): void
  unregisterSkill(name: string): void
  executeSkill(name: string, params: Record<string, unknown>): Promise<unknown>

  // ── AI 提供商 ──
  registerProvider(provider: CasyProvider): void
  replaceProviders(providers: CasyProvider[]): void
  getProviders(): CasyProvider[]
  getModels(): CasyModel[]

  // ── 事件系统（前端级 pub/sub；领域事件见后端 audit_events） ──
  on(event: string, handler: CasyEventHandler): () => void
  emit(event: string, payload?: unknown): void

  // ── 律师画像（§11.2 时机智能） ──
  setProfile(profile: Record<string, unknown>): void
  getProfile(): Record<string, unknown>

  // ── 确认机制（§11.4 effective_policy 前端镜像） ──
  calculateEffectiveLevel(opts: {
    isExternalWrite?: boolean
    modelQuality?: 'local_small' | 'local_large' | 'cloud' | string
    userPolicy?: ConfirmLevel
  }): ConfirmLevel
  requestConfirm(req: ConfirmRequest): Promise<boolean>

  // ── cordis 风格：服务注入（数据通路） ──
  /** 注册服务：ctx.<name> 可访问 */
  provide(name: string, service: Service, inject?: InjectKey[]): void
  /** 卸载服务 */
  unprovide(name: string): void
  /** 取服务实例；未注册返回 undefined */
  getService<T extends Service>(name: string): T | undefined
  /** 已注册的服务名列表 */
  getServiceNames(): string[]

  // ── cordis 风格：Fiber 生命周期 ──
  /** 启动一个插件（返回 Fiber；dispose 时自动清理 effects） */
  plugin(plugin: CasyPlugin): Promise<Fiber>
  /** 在指定 Fiber 作用域注册清理函数（默认当前活跃 fiber） */
  effect(cleanup: () => void): void
  /** 创建子作用域 Fiber（隔离 effects，dispose 不触碰父级） */
  fork(name: string): Fiber

  // ── cordis 风格：Logger ──
  logger: CasyLogger
  /** 获取带作用域名的 logger */
  getLogger(scope: string): CasyLogger
}
