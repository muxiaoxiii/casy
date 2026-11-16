/**
 * Casy 案件文件命名规范（规则版 v1）
 *
 * 单一事实来源：AI 重命名提案、智能重命名工作台、单测都从这里取规则。
 * 修前这套规则只活在 `RenameWorkbench.vue` 的组件内部（一个不可 import 的
 * 局部函数），AI 想按同一套规范提提案就只能再抄一份——两份正则必然漂移。
 *
 * 与 Rust 侧的对应关系（改动必须同步，否则提案会在落库那一刻才被拒）：
 * - `validate_leaf_name`（commands/files.rs:185）：非空、≤240 字节、不是 `.`/`..`、
 *   无首尾 `.`/空格、无控制字符、无 `/ \ : * ? " < > |`
 * - `case_files.category` CHECK（db/schema.rs:384）：七个取值，见 CASE_FILE_CATEGORIES
 * - `relocate_files`（commands/files.rs:939）：扩展名必须与原文件一致（大小写不敏感），
 *   同名冲突由服务端 `available_link` 追加 `-1`/`-2`
 *
 * 因此本模块的职责是**在提案生成前**把规范跑一遍：能修的就地修（噪声清理、
 * 补扩展名），不能替用户决定的就报出来（冲突、超长），让卡片上有话可说。
 */

// ============================================================
// 分类（与 Rust CHECK 约束同集合）
// ============================================================

export const CASE_FILE_CATEGORIES = [
  'summons',
  'evidence',
  'submitted',
  'received',
  'internal',
  'correspondence',
  'other',
] as const

export type CaseFileCategory = (typeof CASE_FILE_CATEGORIES)[number]

export const CASE_FILE_CATEGORY_LABELS: Record<CaseFileCategory, string> = {
  summons: '传票',
  evidence: '证据',
  submitted: '交文',
  received: '收文',
  internal: '内部',
  correspondence: '通信',
  other: '其他',
}

// ============================================================
// 文件名合法性（镜像 Rust validate_leaf_name）
// ============================================================

/** Rust 侧 `len() > 240` 是**字节数**；这里同样按 UTF-8 字节计（中文 1 字 3 字节） */
export const MAX_LEAF_NAME_LENGTH = 240

// 用字符串源构造两份正则：`.test()` 用的不带 g（带 g 的正则有 lastIndex，
// 连续调用会漏判），`.replace()` 用的带 g（不带只替换第一个，非法字符会漏清）。
const ILLEGAL_CHAR_SOURCE = '[/\\\\:*?"<>|]'
const CONTROL_CHAR_SOURCE = '[\\u0000-\\u001f\\u007f]'
const ILLEGAL_CHARS = new RegExp(ILLEGAL_CHAR_SOURCE)
const ILLEGAL_CHARS_ALL = new RegExp(ILLEGAL_CHAR_SOURCE, 'g')
const CONTROL_CHARS = new RegExp(CONTROL_CHAR_SOURCE)
const CONTROL_CHARS_ALL = new RegExp(CONTROL_CHAR_SOURCE, 'g')

/** UTF-8 字节数（与 Rust `str::len()` 同口径） */
export function byteLengthOf(name: string): number {
  return new TextEncoder().encode(name).length
}

function truncateToBytes(name: string, maxBytes: number): string {
  if (byteLengthOf(name) <= maxBytes) return name
  // 按码点回退：不能把代理对劈开，也不能留下一个悬尾的点/空格
  let out = ''
  let used = 0
  for (const ch of name) {
    const size = byteLengthOf(ch)
    if (used + size > maxBytes) break
    out += ch
    used += size
  }
  return out.replace(/[.\s]+$/, '')
}

/**
 * 返回违规原因；null 表示合法。
 *
 * 逐条镜像 Rust `validate_leaf_name`（commands/files.rs:185），包括两个容易
 * 对不上的地方：
 * 1. Rust 判的是**原始串**的尾字符（`name.ends_with(['.', ' '])`），
 *    所以这里不能先 trim 再判——否则会放行一个带尾空格的名字，直到落库才被拒；
 * 2. Rust 的长度上限是**字节**，中文名 80 字就顶到 240，按字符算是 240 字。
 */
export function findLeafNameViolation(name: string): string | null {
  if (!name.trim()) return '文件名不能为空'
  const bytes = byteLengthOf(name)
  if (bytes > MAX_LEAF_NAME_LENGTH) {
    return `文件名过长（≤${MAX_LEAF_NAME_LENGTH} 字节，当前 ${bytes} 字节）`
  }
  if (name === '.' || name === '..') return '文件名不能是 . 或 ..'
  if (name.endsWith('.') || name.endsWith(' ')) return '文件名不能以点或空格结尾'
  if (CONTROL_CHARS.test(name)) return '文件名包含控制字符'
  if (ILLEGAL_CHARS.test(name)) return '文件名包含非法字符 / \\ : * ? " < > |'
  return null
}

/** 把名字修到合法（修不了就返回空串，由调用方报冲突） */
export function sanitizeLeafName(name: string): string {
  const withoutIllegal = name.replace(ILLEGAL_CHARS_ALL, '_').replace(CONTROL_CHARS_ALL, '')
  const collapsed = withoutIllegal.replace(/[.\s]+$/, '')
  if (!collapsed.trim() || collapsed === '.' || collapsed === '..') return ''
  return truncateToBytes(collapsed, MAX_LEAF_NAME_LENGTH)
}

// ============================================================
// 规则提取：日期 + 文档类型 + 噪声清理
// ============================================================

/**
 * 文档类型关键词表。
 *
 * 词表与 RenameWorkbench 的 TYPE_KEYWORDS 一致（顺序即优先级：命中第一个就停），
 * 另补 Rust `files::auto_classify`（files/mod.rs:342）用到的几个类型词，
 * 让 AI 提的建议和手动工作台落在同一套词汇上。
 */
export const DOC_TYPE_KEYWORDS: readonly string[] = [
  '请求书', '答辩状', '答辩', '判决', '决定', '裁定', '调解书',
  '起诉状', '上诉状', '代理词', '意见陈述', '庭审', '口审', '传票',
  '证据', '清单', '报告', '函件', '委托书', '营业执照', '身份证',
  '会议纪要', '复盘', '扫描件',
]

/** 日期提取结果：归一值 + 原始匹配文本（后者用于从主体里摘掉日期段） */
interface DateMatch {
  /** YYYYMMDD */
  date: string
  /** 在原名里实际出现的形式（"2026-08-24" / "20260824" / "8月24日" …） */
  raw: string
}

/**
 * 带年份的日期：`20260824`（Casy 规范名本身就是这个形态，必须能 round-trip）
 * 或 `2026-08-24` / `2026.8.24` / `2026_08_24` / `2026年8月24日`。
 *
 * 分组：1=年，2=月（分隔形式），3=日（分隔形式），4/5=紧凑形态的月/日。
 * 注意紧凑形态是"年四位 + 月两位 + 日两位"，不能写成 `(\d{8})` 跟在
 * `(20\d{2})` 后面——那样永远多要四位数字，一个都匹配不上。
 *
 * 月/日刻意不用 `0?[1-9]|[12]\d|3[01]` 这种宽松交替：`0?[1-9]` 排在前面时，
 * "24" 会被啃成 "2"（`[1-9]` 命中 '2'），于是 2026-08-24 解析成 20260802。
 */
const FULL_DATE = /(20\d{2})(?:[-._年](\d{1,2})[-._月](\d{1,2})日?|(\d{2})(\d{2}))/

/** 无年份的中文日期：`8月24日`（补当前年份） */
const NO_YEAR_DATE = /(\d{1,2})月(\d{1,2})日/

function isRealCalendarDate(year: number, month: number, day: number): boolean {
  if (month < 1 || month > 12 || day < 1 || day > 31) return false
  const probe = new Date(Date.UTC(year, month - 1, day))
  return (
    probe.getUTCFullYear() === year && probe.getUTCMonth() === month - 1 && probe.getUTCDate() === day
  )
}

function toCompactDate(year: number, month: number, day: number): string {
  return `${year}${String(month).padStart(2, '0')}${String(day).padStart(2, '0')}`
}

/**
 * 从文件名主干提取日期，归一为 YYYYMMDD；提取不到返回 null（不猜）。
 *
 * 同时返回 `raw`：无年份的"8月24日"归一成 20260824 后，按归一值去主体里
 * 删日期是删不掉的（主体里根本没有"20260824"这个串），必须按原始形态删。
 *
 * 真实历校验放在这里而不是交给服务端：`2026-02-30` 这种值 Rust 的
 * `validate_leaf_name` 根本不看（它只管字符合法性），会一路通过并落成一个
 * 永远查不到的日期，所以必须在提案生成前挡掉。
 */
export function extractFileDateMatch(stem: string): DateMatch | null {
  const full = stem.match(FULL_DATE)
  if (full) {
    const year = Number(full[1])
    // 紧凑形态的月/日在 4/5 组；分隔形态在 2/3 组
    const month = Number(full[4] !== undefined ? full[4] : full[2])
    const day = Number(full[5] !== undefined ? full[5] : full[3])
    if (isRealCalendarDate(year, month, day)) {
      return { date: toCompactDate(year, month, day), raw: full[0] }
    }
    // 月/日越界（2026-13-01 / 2026-02-30）：整段不认，绝不"猜一个最近的合法日"
  }

  const noYear = stem.match(NO_YEAR_DATE)
  if (noYear) {
    const year = new Date().getFullYear()
    const month = Number(noYear[1])
    const day = Number(noYear[2])
    if (isRealCalendarDate(year, month, day)) {
      return { date: toCompactDate(year, month, day), raw: noYear[0] }
    }
  }
  return null
}

/** 从文件名主干提取日期，归一为 YYYYMMDD；提取不到返回 null（不猜） */
export function extractFileDate(stem: string): string | null {
  return extractFileDateMatch(stem)?.date ?? null
}

/** 识别文档类型关键词；命中表内第一个就停（与工作台一致） */
export function classifyDocType(fileName: string): string | null {
  const stem = fileName.replace(/\.[^.]+$/, '')
  for (const keyword of DOC_TYPE_KEYWORDS) {
    if (stem.includes(keyword)) return keyword
  }
  return null
}

/** 去掉"副本(1)"、"扫描件_"、"微信图片_2024-"这类噪声前缀/后缀 */
export function stripNameNoise(stem: string): string {
  return stem
    .replace(/[(（]\d+[)）]\s*$/g, '')
    .replace(/^(扫描件|微信图片|截图|Screenshot)_?[\d\-_]*/i, '')
    .replace(/[_\s-]+$/g, '')
    .trim()
}

export interface NameSuggestion {
  /** 建议新名（含扩展名；提取不到任何信息时等于原名） */
  name: string
  /** 依据片段（日期 / 类型），供 Diff 卡片展示"为什么这么建议" */
  chips: string[]
  /** 规范提示（未猜日期、名称被清理等） */
  notes: string[]
}

/**
 * 按 Casy 规范建议一个新文件名。
 *
 * 组装规则（与 RenameWorkbench 相同）：`日期_文档类型_清洗后主体`，
 * 三段各自为空则省略，绝不留孤零零的下划线。
 *
 * 铁律：**不猜**。日期提取不到就整段不要——编一个日期比没有日期危险得多。
 */
export function suggestCaseFileName(original: string, opts: { caseNo?: string | null } = {}): NameSuggestion {
  const notes: string[] = []
  const extMatch = original.match(/\.[^.]+$/)
  const ext = extMatch ? extMatch[0] : ''
  const stem = ext ? original.slice(0, -ext.length) : original

  const dateMatch = extractFileDateMatch(stem)
  const date = dateMatch?.date ?? null
  const type = classifyDocType(stem)
  const chips: string[] = []
  if (date) chips.push(date)
  if (type) chips.push(type)

  let body = stripNameNoise(stem)
  // 按原始形态摘掉日期段："8月24日"归一成 20260824 后，主体里并没有那个串
  if (dateMatch) body = body.split(dateMatch.raw).join('').replace(/^日/, '')
  if (type) body = body.split(type).join('')
  body = body.replace(/^[_\s-]+|[_\s-]+$/g, '').replace(/_{2,}/g, '_')

  const segments = [date, type, body].filter((s): s is string => !!s)
  let name = segments.join('_')

  if (!name) {
    // 一整串都是噪声：保留原名，让用户自己决定，不发明一个名字
    notes.push('无法从原文件名提取有效信息，建议保持原名或手动填写')
    name = stem
  }
  if (!date) notes.push('未识别到日期，新名不含日期段')
  if (!type) notes.push('未识别到文档类型，新名不含类型段')

  // 扩展名必须原样保留：Rust relocate_files 拒绝改扩展名（大小写不敏感）
  if (ext && !name.toLowerCase().endsWith(ext.toLowerCase())) name = name + ext

  const violation = findLeafNameViolation(name)
  if (violation) {
    const fixed = sanitizeLeafName(name)
    notes.push(`原名不符合命名规范（${violation}），已清理`)
    name = fixed || original
  }
  if (opts.caseNo && !name.includes(opts.caseNo)) {
    notes.push(`新名未包含案号 ${opts.caseNo}（Casy 规范建议含案号，请确认是否补充）`)
  }
  return { name, chips, notes }
}

// ============================================================
// 批量规划：原名 → 规范新名 + 冲突预检
// ============================================================

export interface RenameCandidate {
  id: string
  fileName: string
}

export interface RenamePlanRow {
  id: string
  originalName: string
  suggestedName: string
  /** false = 无需改名（建议名与原名相同），不进提案 */
  changed: boolean
  chips: string[]
  notes: string[]
  /** 批内冲突说明（已按 Rust 的 `-n` 方案预解，仍可能因磁盘上未登记文件再变） */
  conflict: string | null
}

export interface RenamePlan {
  rows: RenamePlanRow[]
  /** 需要用户留意的汇总（不阻断） */
  notes: string[]
}

/**
 * 规划一批重命名。
 *
 * 冲突预检分两种，处理方式不同：
 * - **建议名撞上本批另一个文件的当前名** → 预解析成 `stem-n.ext`（与 Rust
 *   `available_link` 同一套序号方案），让卡片上的"after"就是将要发生的名字；
 * - **建议名撞上磁盘上未登记的文件** → 前端看不见，只能提示"服务端可能再追序号"。
 */
export function planCaseFileRenames(
  files: RenameCandidate[],
  opts: { caseNo?: string | null } = {},
): RenamePlan {
  const takenByName = new Set(files.map((f) => f.fileName))
  const claimed = new Set<string>()
  // 预解要避开的名字 = 本批已认领的建议名 ∪ 案件内现有文件名。
  // 只躲前者是不够的：某个"不改名"文件的现名也占着坑，只躲 claimed 会让
  // 建议名正好落在它身上，卡片上的 after 与真正落地的名字差一个序号。
  const reserved = (): Set<string> => new Set<string>([...takenByName, ...claimed])
  const rows: RenamePlanRow[] = []
  const notes: string[] = []

  for (const file of files) {
    const suggestion = suggestCaseFileName(file.fileName, opts)
    const rowNotes = [...suggestion.notes]
    let conflict: string | null = null
    let target = suggestion.name

    if (target === file.fileName) {
      rows.push({
        id: file.id,
        originalName: file.fileName,
        suggestedName: target,
        changed: false,
        chips: suggestion.chips,
        notes: rowNotes,
        conflict: null,
      })
      continue
    }

    if (claimed.has(target)) {
      const deduped = dedupeName(target, reserved())
      conflict = `与同批另一文件的建议名相同，已按服务端规则预解为 ${deduped}`
      rowNotes.push(conflict)
      target = deduped
    } else if (takenByName.has(target) && target !== file.fileName) {
      const deduped = dedupeName(target, reserved())
      conflict = `目标名与案件内现有文件「${target}」相同，已按服务端规则预解为 ${deduped}`
      rowNotes.push(conflict)
      target = deduped
    }
    claimed.add(target)

    rows.push({
      id: file.id,
      originalName: file.fileName,
      suggestedName: target,
      changed: true,
      chips: suggestion.chips,
      notes: rowNotes,
      conflict,
    })
  }

  const changed = rows.filter((r) => r.changed)
  if (changed.length > 0) {
    notes.push(`本次将重命名 ${changed.length} 个文件；磁盘上未登记的同名文件仍可能使服务端再追加序号`)
  }
  if (rows.some((r) => !r.changed)) {
    notes.push('已符合规范或无法提取信息的文件保持原名，不会出现在提案中')
  }
  return { rows, notes }
}

/** 与 Rust available_link 同一套序号方案：`stem-1.ext`、`stem-2.ext`… */
export function dedupeName(name: string, taken: Set<string>): string {
  const ext = name.match(/\.[^.]+$/)?.[0] ?? ''
  const stem = ext ? name.slice(0, -ext.length) : name
  for (let n = 1; n <= 10000; n++) {
    const candidate = `${stem}-${n}${ext}`
    if (!taken.has(candidate)) return candidate
  }
  return `${stem}-10000${ext}`
}
