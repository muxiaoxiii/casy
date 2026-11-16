import { defineStore } from 'pinia'
import { casyContext } from '../core/plugin/context'
import { parseLocalDate } from '../shared/utils/date'
import type { CalendarEvent } from '../types'
import type { HolidayCalendarEntry } from '../types/ipc'

interface CalendarState {
  events: CalendarEvent[]
  loading: boolean
  currentYear: number
  currentMonth: number
  holidayEntries: HolidayCalendarEntry[]
  /** 节假日加载失败原因；空串表示正常。UI 必须区分"没数据"和"读失败"。 */
  holidayError: string
  /**
   * 最近一次日程列表加载失败的原因；空串表示上一次加载成功。
   *
   * 原实现在 `result.ok` 为假时什么都不记：`events` 停在 `[]`，
   * 于是"读取失败"和"这个月真的没有日程"对调用方完全同形。
   * HomeView / CalendarView 都直接渲染 `events.length === 0` 的空态
   * （"今日暂无日程"），后端一抖就显示成"你今天没有庭要开"——
   * 这正是这个字段要避免的误读。
   */
  eventsError: string
}

export const useCalendarStore = defineStore('calendar', {
  state: (): CalendarState => ({
    events: [],
    loading: false,
    currentYear: new Date().getFullYear(),
    currentMonth: new Date().getMonth() + 1,
    holidayEntries: [],
    holidayError: '',
    eventsError: '',
  }),

  getters: {
    eventsByDate: (state): Record<string, CalendarEvent[]> => {
      const map: Record<string, CalendarEvent[]> = {}
      for (const event of state.events) {
        if (!map[event.date]) map[event.date] = []
        map[event.date].push(event)
      }
      return map
    },
    isWorkday: (state) => {
      return (dateStr: string) => {
        // format: YYYY-MM-DD
        const entry = state.holidayEntries.find(h => h.date === dateStr)
        if (entry) {
          return entry.kind === 'workday'
        }
        // If not explicitly holiday/workday, fallback to weekend check.
        // `new Date('YYYY-MM-DD')` 按 UTC 午夜解析，与本地日期语义不符；更重要的是
        // 非法字符串会让 getDay() 返回 NaN，而 `NaN !== 0 && NaN !== 6` 为真，
        // 于是垃圾日期被判成"工作日"。改用本地解析，解析失败一律算非工作日。
        const d = parseLocalDate(dateStr)
        if (!d) return false
        const day = d.getDay()
        return day !== 0 && day !== 6
      }
    }
  },

  actions: {
    /**
     * @returns 失败原因；成功返回空串。节假日缺失会让 isWorkday 退化成纯周末判断，
     *          调用方必须把这个原因呈现出来，否则界面只会静静显示错的工作日。
     */
    async loadHolidays(year: number): Promise<string> {
      const result = await casyContext.calendar.holidays(year)
      if (result.ok && result.data) {
        this.holidayEntries = result.data.entries || []
        this.holidayError = ''
        return ''
      }
      const reason = result.error || '节假日加载失败'
      this.holidayError = reason
      return reason
    },

    async loadEvents(year?: number, month?: number): Promise<void> {
      this.loading = true
      try {
        if (year) this.currentYear = year
        if (month) this.currentMonth = month
        // 两个请求都要 await：原先只解构 p1，p2 一旦 reject 就没人接，
        // loading 永远停在 true，页面只剩骨架。
        const [result, holidayError] = await Promise.all([
          casyContext.calendar.events(this.currentYear, this.currentMonth),
          this.loadHolidays(this.currentYear),
        ])
        if (result.ok && result.data) {
          this.events = result.data
          this.eventsError = ''
        } else {
          // 失败不能顺手清空 events：用户此刻看到的是上一次成功加载的日程，
          // 清了就变成"全没了"。但原因必须留痕，否则界面上只剩一个理直气壮的空态。
          this.eventsError = result.error || '日程加载失败'
        }
        if (holidayError) console.error('节假日加载失败:', holidayError)
      } finally {
        this.loading = false
      }
    },

    prevMonth(): void {
      if (this.currentMonth === 1) {
        this.currentYear--
        this.currentMonth = 12
      } else {
        this.currentMonth--
      }
      this.loadEvents()
    },

    nextMonth(): void {
      if (this.currentMonth === 12) {
        this.currentYear++
        this.currentMonth = 1
      } else {
        this.currentMonth++
      }
      this.loadEvents()
    },

    goToday(): void {
      this.currentYear = new Date().getFullYear()
      this.currentMonth = new Date().getMonth() + 1
      this.loadEvents()
    },
  },
})
