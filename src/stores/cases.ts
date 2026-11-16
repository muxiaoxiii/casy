import { defineStore } from 'pinia'
import { casyContext } from '../core/plugin/context'
import { notifyDataChange } from '../core/autoPush'
import type {
  Case,
  CaseFilter,
  CaseListResponse,
  CaseStats,
  DashboardStats,
  CreateCaseInput,
  UpdateCaseInput,
  CaseStatus,
  TrackType,
  CivilStatus,
  InvalidationStatus,
  AdminStatus,
  CaseRoute,
} from '../types'

interface CasesState {
  listRequest: number
  caseRequest: number
  cases: Case[]
  currentCase: Case | null
  loading: boolean
  listError: string
  /** 当前案件详情加载失败的原因（`loadCase` 失败时 currentCase 会是 null，
   *  没有这个字段的话详情页只能显示成"案件不存在"，而真实原因可能是 DB 锁/超时） */
  caseError: string
  /** 统计类查询（stats / dashboard）最近一次失败的原因。
   *  原实现 `if (result.ok && result.data)` 之后什么都不记，于是统计失败时
   *  界面继续显示上一次的数字——用户看到的是一个理直气壮的过期计数。 */
  statsError: string
  total: number
  page: number
  perPage: number
  filter: CaseFilter
  stats: CaseStats
  dashboard: DashboardStats
}

export const useCasesStore = defineStore('cases', {
  state: (): CasesState => ({
    listRequest: 0,
    caseRequest: 0,
    cases: [],
    currentCase: null,
    loading: false,
    listError: '',
    caseError: '',
    statsError: '',
    total: 0,
    page: 1,
    perPage: 50,
    filter: {
      track: null,
      client: null,
      court: null,
      status: null,
      search: '',
      sortBy: 'filing_date',
      dateFrom: null,
      dateTo: null,
      civilStatus: null,
      invalidationStatus: null,
      adminStatus: null,
      caseRoute: null,
    },
    stats: {
      total: 0,
      active: 0,
      closed: 0,
      byTrack: [],
      byClient: [],
    },
    dashboard: {
      activeCount: 0,
      totalCount: 0,
      closedCount: 0,
      deadlineWarnings: [],
      recentActivities: [],
      byTrack: [],
    },
  }),

  getters: {
    activeCases: (state): Case[] =>
      state.cases.filter((c) => c.caseStatus !== '已完结'),

    groupedByClient: (state): Record<string, Case[]> => {
      const groups: Record<string, Case[]> = {}
      for (const c of state.cases) {
        const key = c.clientName || '未知客户'
        if (!groups[key]) groups[key] = []
        groups[key].push(c)
      }
      return groups
    },

    groupedByTrack: (state): Record<string, Case[]> => {
      const trackLabels: Record<TrackType, string> = {
        patent_invalidation: '专利无效',
        admin_litigation: '行政诉讼',
        civil_tort: '民事侵权',
        other: '其他',
      }
      const groups: Record<string, Case[]> = {}
      for (const c of state.cases) {
        const key = trackLabels[c.track] || c.track || '其他'
        if (!groups[key]) groups[key] = []
        groups[key].push(c)
      }
      return groups
    },

    /** 按轨道路由分组（新状态机） */
    groupedByRoute: (state): Record<string, Case[]> => {
      const groups: Record<string, Case[]> = {}
      for (const c of state.cases) {
        const key = c.caseRoute || '民事诉讼'
        if (!groups[key]) groups[key] = []
        groups[key].push(c)
      }
      return groups
    },
  },

  actions: {
    async setFilter(patch: Partial<CaseFilter>): Promise<void> {
      Object.assign(this.filter, patch)
      this.page = 1
      await this.loadCases()
    },
    async loadCases(): Promise<void> {
      const request = ++this.listRequest
      this.loading = true
      this.listError = ''
      try {
      const result = await casyContext.cases.list({
        track: this.filter.track || null,
        client: this.filter.client || null,
        court: this.filter.court || null,
        status: this.filter.status || null,
        search: this.filter.search || null,
        sortBy: this.filter.sortBy,
        dateFrom: this.filter.dateFrom || null,
        dateTo: this.filter.dateTo || null,
        deadlineFrom: this.filter.deadlineFrom || null,
        deadlineTo: this.filter.deadlineTo || null,
        hearingFrom: this.filter.hearingFrom || null,
        hearingTo: this.filter.hearingTo || null,
        operator: this.filter.operator || null,
        page: this.page,
        perPage: this.perPage,
        // 新状态机筛选
        civilStatus: this.filter.civilStatus || null,
        invalidationStatus: this.filter.invalidationStatus || null,
        adminStatus: this.filter.adminStatus || null,
        caseRoute: this.filter.caseRoute || null,
      })
      if (request !== this.listRequest) return
      if (result.ok && result.data) {
        this.cases = result.data.items || []
        this.total = result.data.total || 0
        // 页号夹回合法范围。
        //
        // 后端 `list_cases` 的 page 只有 `.max(1)` 下界（db/cases.rs），
        // 没有上界；而 total 会在别处删除案件后变小（case:deleted 事件触发
        // loadCases 时并不重置 page）。于是停在最后一页时：
        //   items 返回空 → 侧栏显示"暂无匹配案件"
        //   total 变成 0 → 分页控件直接消失
        // 用户除了清筛选没有任何路回到第 1 页，看起来像案件全丢了。
        const maxPage = Math.max(1, Math.ceil(this.total / this.perPage))
        if (this.page > maxPage) {
          this.page = maxPage
          await this.loadCases()
          return
        }
      } else this.listError = result.error || '案件加载失败'
      } catch (e) { if (request === this.listRequest) this.listError = String(e) } finally {if(request===this.listRequest)this.loading = false}
    },

    async loadCase(id: string): Promise<{ ok: boolean; data?: Case; error?: string }> {
      const request=++this.caseRequest
      this.currentCase=null
      this.caseError=''
      const result = await casyContext.cases.get(id)
      if (request===this.caseRequest && result.ok && result.data) {
        this.currentCase = result.data
      }
      // 失败要留痕：原来失败时 currentCase 停在 null，详情页只能渲染成
      // "案件不存在或已删除"，而真实原因可能是数据库锁、IPC 超时。
      // 两者对用户该采取的行动完全不同（一个是翻列表，一个是重试）。
      if (request===this.caseRequest && !result.ok) this.caseError = result.error || '案件详情加载失败'
      return result
    },

    async createCase(data: CreateCaseInput): Promise<{ ok: boolean; data?: Case; error?: string }> {
      const result = await casyContext.cases.create({ ...data })
      if (result.ok) {
        // 新案件按立案日期倒序排在第 1 页。原来不重置 page，停在最后一页
        // 创建成功后 loadCases() 取回的还是没有新案件的那一页，
        // CaseListView 的 watcher 再强行选中当前页 items[0] 并改写 URL——
        // 表现为"案件已创建"之后工作台默默跳到一个不相干的案件上。
        this.page = 1
        await this.loadCases()
        await this.loadStats()
        notifyDataChange()
      }
      return result
    },

    async updateCase(id: string, data: UpdateCaseInput): Promise<{ ok: boolean; data?: Case; error?: string }> {
      const result = await casyContext.cases.update(id, { ...data })
      if (result.ok && result.data) {
        const idx = this.cases.findIndex((c) => c.id === id)
        // 列表专属字段不能被 update 的返回值覆盖。
        //
        // `update_case` 返回的是 `db::cases::Case`（`src-tauri/src/db/cases.rs:10`），
        // 那三个字段虽然存在于结构体上，但**只有 list_cases 的批量路径会填它们**
        // （同文件 :290-296），单行更新路径一律是 None → 线上是 null。
        // 直接 spread 就会把卡片上已有的"期限 N 天后到期 / …开庭"提示抹成空，
        // 且没有任何地方会重新加载列表来补回来。
        //
        // 症状：在案件列表里存一条办案备忘（`CaseListView.vue:521` 调的就是这个
        // action，且存完不 loadCases），该案件卡片的期限/开庭提示整行消失，
        // 刷新页面才回来。用户会以为期限被改掉了。
        const listOnly = idx >= 0
          ? {
              deadlineUrgency: this.cases[idx].deadlineUrgency,
              nextDeadlineDate: this.cases[idx].nextDeadlineDate,
              nextHearingDate: this.cases[idx].nextHearingDate,
            }
          : {}
        if (idx >= 0) this.cases[idx] = { ...this.cases[idx], ...result.data, ...listOnly }
        if (this.currentCase?.id === id) {
          this.currentCase = { ...this.currentCase, ...result.data }
        }
        await this.loadStats()
        notifyDataChange()
      }
      return result
    },

    async deleteCase(id: string): Promise<{ ok: boolean; error?: string }> {
      const result = await casyContext.cases.remove(id)
      if (result.ok) {
        await this.loadCases()
        await this.loadStats()
        notifyDataChange()
      }
      return result
    },

    /**
     * 关键字搜索案件。
     *
     * 走 setFilter 而不是直接把结果塞进 `cases`：原实现是
     * `this.cases = result.data`，既不动 `total` 也不动 `page` 更不动 `filter.search`。
     * 于是搜完之后分页控件仍显示旧总数，用户点"第 2 页"会触发 loadCases()
     * 回到未筛选的列表——搜索看起来"自己失效了"。
     * 目前这个 action 零调用方，但形状上就是个状态污染陷阱，接上就会中招。
     */
    async searchCases(query: string): Promise<{ ok: boolean; data?: Case[]; error?: string }> {
      await this.setFilter({ search: query })
      return { ok: true, data: this.cases }
    },

    async loadStats(): Promise<void> {
      const result = await casyContext.cases.stats()
      if (result.ok && result.data) {
        this.stats = result.data
        this.statsError = ''
      } else {
        // 统计失败不能静默：原实现失败时什么都不记，界面继续显示上一次的数字。
        // 一个理直气壮显示着的过期计数，比一个明确的错误更危险。
        this.statsError = result.error || '案件统计加载失败'
      }
    },

    async loadDashboard(): Promise<void> {
      const result = await casyContext.calendar.dashboardStats()
      if (result.ok && result.data) {
        this.dashboard = result.data
        this.statsError = ''
      } else {
        this.statsError = result.error || '仪表盘统计加载失败'
      }
    },
  },
})
