/**
 * 日程字段规范化（K-5 决策契约的日程侧规则）
 *
 * 模型给日期/时间是重灾区："2026年11月20日"、"11/20"、"20:30"、"下午3点"、
 * "明天"都可能出现，而 Rust 侧 `move_calendar_event` / `defer_task` 只认
 * `YYYY-MM-DD`（后者直接 parse_from_str，不合规就 Err）。
 * 因此在提案生成前统一收口成服务端吃得下的形状，并且**绝不猜**：
 * 解析不了就报冲突，让模型重新问用户，而不是编一个日期。
 */

const ISO_DATE = /^(\d{4})-(\d{2})-(\d{2})$/
const ISO_TIME = /^(\d{1,2}):(\d{2})(?::(\d{2}))?$/

export interface NormalizedDate {
  /** YYYY-MM-DD */
  date: string
  /** 原始写法（用于"依据"展示） */
  raw: string
}

/**
 * 归一日期。支持：
 * - 2026-11-20 / 2026-11-20T09:00（截到日期部分）
 * - 2026/11/20、2026.11.20
 * - 2026年11月20日
 * - 11月20日（补当前年份）
 *
 * 同时做真实历校验：2 月 30 日、13 月这种会被 `NaiveDate::parse_from_str` 拒的
 * 值在这里就挡住，否则要等落库那一刻才看到一句 Rust 错误串。
 */
export function normalizeDate(value: unknown): NormalizedDate | null {
  if (typeof value !== 'string') return null
  const raw = value.trim()
  if (!raw) return null

  const iso = raw.match(ISO_DATE)
  if (iso) return build(iso[1], iso[2], iso[3], raw)

  const cjk = raw.match(/^(\d{4})年(\d{1,2})月(\d{1,2})日?/)
  if (cjk) return build(cjk[1], cjk[2], cjk[3], raw)

  const slashed = raw.match(/^(\d{4})[/.](\d{1,2})[/.](\d{1,2})/)
  if (slashed) return build(slashed[1], slashed[2], slashed[3], raw)

  const noYear = raw.match(/^(\d{1,2})月(\d{1,2})日?/)
  if (noYear) return build(String(new Date().getFullYear()), noYear[1], noYear[2], raw)

  // ISO 日期时间串：取日期部分
  const dateTime = raw.match(/^(\d{4}-\d{2}-\d{2})[T ]/)
  if (dateTime) return build(dateTime[1].slice(0, 4), dateTime[1].slice(5, 7), dateTime[1].slice(8, 10), raw)

  return null
}

function build(year: string, month: string, day: string, raw: string): NormalizedDate | null {
  const y = Number(year)
  const m = Number(month)
  const d = Number(day)
  if (!Number.isInteger(y) || !Number.isInteger(m) || !Number.isInteger(d)) return null
  if (m < 1 || m > 12 || d < 1 || d > 31) return null
  // 用 Date 做真实历校验（2 月 30 日会溢出）
  const probe = new Date(Date.UTC(y, m - 1, d))
  if (probe.getUTCFullYear() !== y || probe.getUTCMonth() !== m - 1 || probe.getUTCDate() !== d) return null
  return { date: `${year.padStart(4, '0')}-${String(m).padStart(2, '0')}-${String(d).padStart(2, '0')}`, raw }
}

/** 归一时刻为 HH:MM；秒被截掉（Rust 侧 start_time/end_time 是 HH:MM） */
export function normalizeTime(value: unknown): string | null {
  if (typeof value !== 'string') return null
  const raw = value.trim()
  if (!raw) return null
  const m = raw.match(ISO_TIME)
  if (!m) return null
  const h = Number(m[1])
  const minute = Number(m[2])
  if (h > 23 || minute > 59) return null
  return `${String(h).padStart(2, '0')}:${String(minute).padStart(2, '0')}`
}

/** 日程标题：去首尾空白，禁止换行（会撕坏 Markdown 与导出） */
export function normalizeEventTitle(value: unknown): string {
  if (typeof value !== 'string') return ''
  return value.replace(/[\r\n]+/g, ' ').trim()
}

/** 批量改期时给一条人话说明（卡片上的影响摘要用） */
export function describeDateShift(from: string | null, to: string): string {
  if (!from) return `安排到 ${to}`
  const fromDate = normalizeDate(from)
  if (!fromDate) return `从 ${from} 改到 ${to}`
  const fromMs = Date.parse(`${fromDate.date}T00:00:00Z`)
  const toMs = Date.parse(`${to}T00:00:00Z`)
  if (!Number.isFinite(fromMs) || !Number.isFinite(toMs)) return `从 ${fromDate.date} 改到 ${to}`
  const days = Math.round((toMs - fromMs) / 86400000)
  if (days === 0) return '日期不变'
  if (days > 0) return `从 ${fromDate.date} 延后 ${days} 天到 ${to}`
  return `从 ${fromDate.date} 提前 ${-days} 天到 ${to}`
}
