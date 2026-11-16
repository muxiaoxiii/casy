import { describe, expect, it } from 'vitest'
import {
  extractMemoIntent,
  normalizeMemoDate,
  parseMemosFromNotes,
} from '../../src/modules/cases/lib/memoUtils'
import { filterAndSortFiles, formatFileSize, getFileExt } from '../../src/modules/cases/lib/fileUtils'

const YEAR = new Date().getFullYear()

describe('parseMemosFromNotes', () => {
  it('parses a JSON array of memos into every element', () => {
    const notes = JSON.stringify([
      { id: 'a', title: '第一次', content: '甲', date: '2026-01-01' },
      { id: 'b', title: '第二次', content: '乙', date: '2026-02-02' },
    ])
    const memos = parseMemosFromNotes(notes)
    expect(memos).toHaveLength(2)
    expect(memos.map((m) => m.id)).toEqual(['a', 'b'])
    expect(memos[1].date).toBe('2026-02-02')
  })

  // 原来是 `parsed as MemoItem[]` 直接断言。消费方读 m.id/m.title/m.date，
  // 模板再解引用——库里存了 [null] 时渲染函数抛异常，整个 pane 白屏。
  it('drops non-object elements instead of letting them reach the render function', () => {
    expect(parseMemosFromNotes('[null, "x", 3, {"id":"a","content":"y"}]')).toEqual([
      { id: 'a', content: 'y' },
    ])
    expect(parseMemosFromNotes('[null]')).toEqual([])
    expect(parseMemosFromNotes('[]')).toEqual([])
  })

  it('returns [] for empty notes', () => {
    expect(parseMemosFromNotes('')).toEqual([])
    expect(parseMemosFromNotes(null)).toEqual([])
    expect(parseMemosFromNotes(undefined)).toEqual([])
  })

  // 原实现给纯文本兜底写死 date:'2026-08-28'。那个日期和内容毫无关系，
  // 还会盖住消费端的 `m.date || m.createdAt` 兜底链（CaseListView.vue:252），
  // 让真正的 createdAt 永远排不上用场。
  it('never invents a date for a legacy plain-text note', () => {
    for (const notes of ['老备忘正文', '{"not":"an array"}', '123', '[broken json']) {
      const [memo] = parseMemosFromNotes(notes)
      expect(memo.content).toBe(notes)
      expect(memo.date).toBe('')
      expect(memo.date).not.toBe('2026-08-28')
    }
  })

  it('gives the plain-text fallback the same shape regardless of why JSON parsing failed', () => {
    const notJson = parseMemosFromNotes('plain text')[0]
    const badJson = parseMemosFromNotes('[oops')[0]
    const jsonNotArray = parseMemosFromNotes('{"a":1}')[0]
    expect(Object.keys(notJson).sort()).toEqual(Object.keys(badJson).sort())
    expect(Object.keys(notJson).sort()).toEqual(Object.keys(jsonNotArray).sort())
  })
})

describe('normalizeMemoDate', () => {
  it('normalizes every accepted input form to YYYY-MM-DD', () => {
    expect(normalizeMemoDate('2026年8月28日')).toBe('2026-08-28')
    expect(normalizeMemoDate('2026-8-28')).toBe('2026-08-28')
    expect(normalizeMemoDate('2026/8/28')).toBe('2026-08-28')
    expect(normalizeMemoDate('2026年8月28')).toBe('2026-08-28')
  })

  // 原实现只 replace 第一个 '年'/'月'/'日'，且完全不给斜杠形式补零：
  //   '2026/8/28' → '2026/8/28'（原样返回，违反"已归一为 YYYY-MM-DD"的契约）
  //   '8月28日'   → '8-28'      （没有年份，是个非法日期串）
  it('fills in the current year when the text omits it', () => {
    expect(normalizeMemoDate('8月28日')).toBe(`${YEAR}-08-28`)
    expect(normalizeMemoDate('9月20日')).toBe(`${YEAR}-09-20`)
  })

  it('rejects impossible and absent dates instead of emitting a malformed string', () => {
    expect(normalizeMemoDate('13月32日')).toBeUndefined()
    expect(normalizeMemoDate('0月0日')).toBeUndefined()
    expect(normalizeMemoDate('没有日期')).toBeUndefined()
    expect(normalizeMemoDate(undefined)).toBeUndefined()
  })

  // 原实现的正则把 `(\d{4})?` 设成可选后整体还能匹配 "12026-8"（年份=1202、
  // 月份=6、日期=8），产出 '1202-06-08' 这种看着像日期其实全是错的值。
  // 现在前后加 `(?<!\d)`/`(?!\d)` 断言，长数字串直接判为"没日期"。
  it('does not treat the middle of a long digit run as a year', () => {
    expect(normalizeMemoDate('12026-8-28')).toBeUndefined()
  })

  // 前缀是一串案号噪声时，仍然要能捞出尾部真正的"8月28日"
  it('still finds a trailing month-day after a noisy case-number prefix', () => {
    expect(normalizeMemoDate('案号2026123年8月28日')).toBe(`${YEAR}-08-28`)
  })
})

describe('extractMemoIntent', () => {
  it('returns a normalized eventDate, not the raw matched text', () => {
    expect(extractMemoIntent('请于2026/8/28提交答辩状')).toMatchObject({
      detection: 'task',
      eventDate: '2026-08-28',
    })
    expect(extractMemoIntent('2026年8月28日开庭')).toMatchObject({
      detection: 'event',
      eventDate: '2026-08-28',
      eventType: 'court',
    })
  })

  it('uses the fallback title for tasks and the fixed title for events', () => {
    expect(extractMemoIntent('明天截止', '答辩状').taskName).toBe('答辩状')
    expect(extractMemoIntent('口审安排').eventTitle).toBe('法庭开庭审理')
  })

  it('detects nothing without a keyword, and still reports a bare date', () => {
    expect(extractMemoIntent('')).toEqual({ detection: 'none' })
    expect(extractMemoIntent('随便记一笔 2026年1月2日')).toMatchObject({
      detection: 'none',
      eventDate: '2026-01-02',
    })
  })
})

describe('formatFileSize', () => {
  it('keeps the unit defined past the GB boundary', () => {
    // 原来 sizes 只有 4 项而 i 没有上界，1 TiB 时 i=4 → "1 undefined"
    expect(formatFileSize(1024)).toBe('1 KB')
    expect(formatFileSize(1024 ** 3)).toBe('1 GB')
    expect(formatFileSize(1024 ** 4)).toBe('1 TB')
    expect(formatFileSize(1024 ** 5)).toBe('1024 TB')
    expect(formatFileSize(null)).toBe('0 B')
    expect(formatFileSize(0)).toBe('0 B')
  })
})

describe('filterAndSortFiles · 目录过滤', () => {
  const files = [
    { fileName: 'a.pdf', category: 'evidence', filePath: '/root/05_证据材料/a.pdf' },
    { fileName: 'b.pdf', category: 'evidence', filePath: '/root/08_法院文书/b.pdf' },
    { fileName: 'c.pdf', category: 'summons', filePath: '/root/05_证据材料/子目录/c.pdf' },
  ]

  it('matches on the directory segment of filePath only', () => {
    const out = filterAndSortFiles(files, { selectedDirRel: '05_证据材料' })
    expect(out.map((f) => f.fileName)).toEqual(['a.pdf', 'c.pdf'])
  })

  // 原来还有 `|| f.category === rel`：目录名恰好等于某个文件分类值时，
  // 会把别的目录下同分类文件一起捞进来。
  it('never matches a file because its category equals the directory name', () => {
    const out = filterAndSortFiles(files, { selectedDirRel: 'evidence' })
    expect(out).toEqual([])
  })

  it('does not mutate the input array', () => {
    const before = files.map((f) => f.fileName)
    filterAndSortFiles(files, { selectedDirRel: '05_证据材料', sortOrder: 'name' })
    expect(files.map((f) => f.fileName)).toEqual(before)
  })
})
