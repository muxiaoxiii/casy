/**
 * 办案备忘纯工具（从 CaseListView.vue 拆分 · 低风险重构）
 *
 * 只包含无副作用纯函数，供 useCaseMemos composable 复用，并可直接单测。
 * 不触碰 IPC 类型 / CommandMap。
 */
import { todayLocalISO } from '../../../shared/utils/date'

/** 备忘记录项 */
export interface MemoItem {
  id: string
  title: string
  content: string
  date: string
  time?: string
  tags?: string[]
  createdAt?: string
  [key: string]: unknown
}

/**
 * 带年份的日期形式：`2026年8月28日` / `2026-8-28` / `2026/8/28` / `2026年8月28`。
 * 前后各加一条断言，免得把 `12026-8-28` 这种长数字串的中间四位当年份啃下来。
 */
const MEMO_DATE_WITH_YEAR = /(?<!\d)(\d{4})\s*[-/年]\s*(\d{1,2})\s*[-/月]\s*(\d{1,2})(?!\d)/
/** 缺年份的日期形式：`8月28日` / `8月28`（年份由调用方补当前年） */
const MEMO_DATE_MONTH_DAY = /(?<!\d)(\d{1,2})\s*月\s*(\d{1,2})\s*日?(?!\d)/

/**
 * 把文本里抓到的日期归一成 YYYY-MM-DD。
 *
 * 月份/日期补零，越界（13 月 / 32 日）返回 undefined 而不是塞一个非法串进数据库。
 */
export function normalizeMemoDate(raw: string | undefined, now = new Date()): string | undefined {
  if (!raw) return undefined
  const build = (year: number, month: number, day: number): string | undefined => {
    if (!Number.isFinite(year) || !Number.isFinite(month) || !Number.isFinite(day)) return undefined
    if (month < 1 || month > 12 || day < 1 || day > 31) return undefined
    return `${String(year).padStart(4, '0')}-${String(month).padStart(2, '0')}-${String(day).padStart(2, '0')}`
  }
  const withYear = raw.match(MEMO_DATE_WITH_YEAR)
  if (withYear) return build(Number(withYear[1]), Number(withYear[2]), Number(withYear[3]))
  const monthDay = raw.match(MEMO_DATE_MONTH_DAY)
  if (monthDay) return build(now.getFullYear(), Number(monthDay[1]), Number(monthDay[2]))
  return undefined
}

/** 从案件 notes 字段解析备忘列表（优先级：合法 JSON 数组 > 单条字符串兜底） */
export function parseMemosFromNotes(notes: string | null | undefined): MemoItem[] {
  if (!notes) return []
  try {
    const parsed: unknown = JSON.parse(notes)
    if (Array.isArray(parsed)) {
      // 元素必须是对象。原来是 `parsed as MemoItem[]` 直接断言，
      // 而消费方（CaseListView 的 fullTimelineItems）会读 m.id / m.title /
      // m.date，模板再解引用 party.name 之类——库里存了 `[null]` 时
      // 渲染函数里抛异常，整个 pane 白屏，不只是备忘块消失。
      return parsed.filter((m): m is MemoItem => m !== null && typeof m === 'object')
    }
  } catch {
    // 不是 JSON，走下面的纯文本兜底
  }
  // notes 是一条历史遗留的纯文本时，**不要给它编一个日期**。
  //
  // 原实现在两个兜底分支里都写死 `date: '2026-08-28'`，于是一条老备忘
  // 在时间轴上显示成 2026-08-28——一个和内容毫无关系、还随发布版本
  // 漂移的魔法日期。更糟的是 `fullTimelineItems` 的取值链是
  // `m.date || m.createdAt || ''`（CaseListView.vue:252），写死的日期
  // 恒为真，于是真正的 createdAt 永远排不上用场，这条备忘还会被
  // 按 2026-08-28 排到时间轴很靠后的位置。
  //
  // 改成 ''：消费端的 `|| m.createdAt || ''` 链自然兜底，
  // 排序用空串（排最前，见 CaseListView.vue:329 的 localeCompare），
  // 渲染出来就是没有日期——这才是"不知道"的诚实表达。
  return [{ id: '1', title: '办案备忘', content: notes, date: '' }]
}

/** 构造一条备忘记录（日期用本地时区 todayLocalISO，时间取当前 HH:MM） */
export function buildMemoRecord(input: {
  title?: string
  content: string
  tags?: string[]
  caseName?: string
}): MemoItem {
  const now = new Date()
  const dateStr = todayLocalISO()
  const timeStr = `${String(now.getHours()).padStart(2, '0')}:${String(now.getMinutes()).padStart(2, '0')}`
  return {
    id: Date.now().toString(),
    title: input.title || `办案备忘 · ${dateStr}`,
    content: input.content,
    date: dateStr,
    time: timeStr,
    tags: [...(input.tags || []), `#${(input.caseName || '').slice(0, 8) || '案件'}`],
  }
}

/** 备忘 NLP 智能提炼结果 */
export interface MemoExtraction {
  detection: 'event' | 'task' | 'none'
  /** 文本中识别到的日期（若有），已归一为 YYYY-MM-DD */
  eventDate?: string
  eventTitle?: string
  eventType?: string
  taskName?: string
}

/**
 * 简易 NLP 抽取：从备忘正文识别开庭/口审 → 事件，截止/到期/提交 → 待办。
 * 若检出日期则一并返回归一化的 eventDate（YYYY-MM-DD，见 normalizeMemoDate）。
 */
export function extractMemoIntent(text: string, fallbackTitle?: string): MemoExtraction {
  if (!text) return { detection: 'none' }
  const dateMatch =
    text.match(/\d{4}[-/年]\d{1,2}[-/月]\d{1,2}/) || text.match(/\d{1,2}月\d{1,2}日/)
  const eventDate = normalizeMemoDate(dateMatch?.[0])

  if (text.includes('开庭') || text.includes('口审')) {
    return { detection: 'event', eventDate, eventTitle: '法庭开庭审理', eventType: 'court' }
  }
  if (text.includes('截止') || text.includes('到期') || text.includes('提交')) {
    return { detection: 'task', eventDate, taskName: fallbackTitle || text.slice(0, 30) }
  }
  return { detection: 'none', eventDate }
}
