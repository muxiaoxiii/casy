/**
 * Casy 命名规范 / 日程字段规范 —— 规则层单测
 *
 * 这两个模块是 AI 提案的"标准化"依据，规则错了不会报错，只会安静地提出一个
 * 不符合 Casy 规范的名字或一个服务端必然拒绝的日期。所以每条规则都要有用例，
 * 特别是"不猜"的那几条（提取不到日期就整段不要）。
 */
import { describe, expect, it } from 'vitest'
import {
  CASE_FILE_CATEGORIES,
  byteLengthOf,
  classifyDocType,
  dedupeName,
  extractFileDate,
  extractFileDateMatch,
  findLeafNameViolation,
  planCaseFileRenames,
  sanitizeLeafName,
  stripNameNoise,
  suggestCaseFileName,
} from '../../src/core/ai/namingRules'
import {
  describeDateShift,
  normalizeDate,
  normalizeEventTitle,
  normalizeTime,
} from '../../src/core/ai/scheduleRules'

describe('findLeafNameViolation · 镜像 Rust validate_leaf_name', () => {
  it('合法名字返回 null', () => {
    expect(findLeafNameViolation('20260824_证据_庭审记录.pdf')).toBe(null)
  })

  it('空 / 纯空白拒绝', () => {
    expect(findLeafNameViolation('')).toContain('不能为空')
    expect(findLeafNameViolation('   ')).toContain('不能为空')
  })

  it('. 与 .. 拒绝', () => {
    expect(findLeafNameViolation('.')).toContain('. 或 ..')
    expect(findLeafNameViolation('..')).toContain('. 或 ..')
  })

  it('首尾点/空格拒绝', () => {
    expect(findLeafNameViolation('abc.')).toContain('以点或空格结尾')
    expect(findLeafNameViolation('abc ')).toContain('以点或空格结尾')
  })

  it('路径分隔符与 Windows 保留字符拒绝', () => {
    for (const bad of ['a/b', 'a\\b', 'a:b', 'a*b', 'a?b', 'a"b', 'a<b', 'a>b', 'a|b']) {
      expect(findLeafNameViolation(bad)).toContain('非法字符')
    }
  })

  it('超长拒绝并带上长度', () => {
    expect(findLeafNameViolation('x'.repeat(241))).toContain('过长')
  })

  it('长度按字节算（Rust str::len），80 个中文名就顶到 240 字节', () => {
    expect(findLeafNameViolation('案'.repeat(80))).toBe(null)
    expect(findLeafNameViolation('案'.repeat(81))).toContain('过长')
    expect(findLeafNameViolation('案'.repeat(81))).toContain('243')
  })

  it('sanitizeLeafName 截断时按字节且不劈开代理对', () => {
    const cleaned = sanitizeLeafName(`${'案'.repeat(90)}_尾`)
    expect(byteLengthOf(cleaned)).toBeLessThanOrEqual(240)
    expect(cleaned.endsWith('_尾')).toBe(false) // 尾部被截掉，不补孤零零的下划线
    expect(findLeafNameViolation(cleaned)).toBe(null)
  })

  it('控制字符拒绝', () => {
    expect(findLeafNameViolation('ab')).toContain('控制字符')
  })

  it('sanitizeLeafName 把非法字符换成下划线并去掉尾点', () => {
    expect(sanitizeLeafName('a/b:c*d')).toBe('a_b_c_d')
    expect(sanitizeLeafName('abc.')).toBe('abc')
    expect(sanitizeLeafName('..')).toBe('')
  })
})

describe('extractFileDate · 不猜日期', () => {
  it('识别 20260824 / 2026-08-24 / 2026.8.24 / 2026年8月24日', () => {
    expect(extractFileDate('20260824庭审')).toBe('20260824')
    expect(extractFileDate('2026-08-24庭审')).toBe('20260824')
    expect(extractFileDate('2026.8.24庭审')).toBe('20260824')
    expect(extractFileDate('2026_08_24庭审')).toBe('20260824')
    expect(extractFileDate('2026年8月24日庭审')).toBe('20260824')
  })

  it('无年份的中文日期补当前年份，并保留原始写法', () => {
    const m = extractFileDateMatch('8月24日庭审')
    expect(m?.date).toBe(`${new Date().getFullYear()}0824`)
    expect(m?.raw).toBe('8月24日')
  })

  it('没有日期就返回 null，绝不编一个', () => {
    expect(extractFileDate('庭审记录')).toBe(null)
    expect(extractFileDate('证据材料')).toBe(null)
    // 13 月 / 2 月 30 日这类不存在的日期同样不认
    expect(extractFileDate('2026-13-01')).toBe(null)
    expect(extractFileDate('2026-02-30')).toBe(null)
  })
})

describe('classifyDocType / stripNameNoise', () => {
  it('按词表顺序命中第一个关键词', () => {
    expect(classifyDocType('庭审记录.pdf')).toBe('庭审')
    expect(classifyDocType('答辩状.docx')).toBe('答辩状')
    expect(classifyDocType('随便起的名字.pdf')).toBe(null)
  })

  it('噪声前缀/副本后缀被清掉', () => {
    expect(stripNameNoise('扫描件_2024_abc')).toBe('abc')
    expect(stripNameNoise('微信图片_20241120-abc')).toBe('abc')
    expect(stripNameNoise('庭审记录(1)')).toBe('庭审记录')
  })
})

describe('suggestCaseFileName · 组装规则', () => {
  it('日期_类型_主体 三段齐全', () => {
    expect(suggestCaseFileName('2026-08-24 庭审记录.pdf').name).toBe('20260824_庭审_记录.pdf')
  })

  it('中文无年份日期的原始串也要从主体里摘掉', () => {
    // 修前按归一值 20260824 去删，主体里根本没这个串，名字会变成
    // "20260824_庭审_8月24日记录.pdf"——日期出现两遍。
    const name = suggestCaseFileName('8月24日庭审记录.pdf').name
    expect(name).toBe(`${new Date().getFullYear()}0824_庭审_记录.pdf`)
    expect(name).not.toContain('8月24日')
  })

  it('扩展名必须原样保留（服务端拒绝改扩展名）', () => {
    expect(suggestCaseFileName('20260824_证据_材料.PDF').name.endsWith('.PDF')).toBe(true)
    expect(suggestCaseFileName('20260824_证据_材料').name).toBe('20260824_证据_材料')
  })

  it('没有扩展名时不凭空补一个', () => {
    expect(suggestCaseFileName('20260824_证据_材料').name).toBe('20260824_证据_材料')
  })

  it('已合规的紧凑形态名字必须原样返回（否则每次都自我改名）', () => {
    // 修前紧凑形 20260824 提取不到日期，建议名变成"证据_20260824_材料.pdf"——
    // 已经符合规范的文件会被反复重命名，卡片上永远有活干。
    const plan = planCaseFileRenames([{ id: '1', fileName: '20260824_证据_材料.pdf' }])
    expect(plan.rows[0]?.changed).toBe(false)
    expect(plan.rows[0]?.suggestedName).toBe('20260824_证据_材料.pdf')
  })

  it('提取不到任何信息时保留原名并提示，不发明名字', () => {
    // "截图"既是噪声前缀又不在类型词表里，三段全空
    const s = suggestCaseFileName('截图.pdf')
    expect(s.name).toBe('截图.pdf')
    expect(s.notes.join()).toContain('无法从原文件名提取有效信息')
  })

  it('缺日期/缺类型分别给出提示', () => {
    expect(suggestCaseFileName('庭审记录.pdf').notes.join()).toContain('未识别到日期')
    expect(suggestCaseFileName('20260824_abc.pdf').notes.join()).toContain('未识别到文档类型')
  })

  it('建议名不含案号时提示（不擅自把案号塞进去）', () => {
    const s = suggestCaseFileName('20260824_证据_材料.pdf', { caseNo: 'ZL20261001' })
    expect(s.notes.join()).toContain('ZL20261001')
    expect(s.name).not.toContain('ZL20261001')
  })

  it('原名含非法字符时清理并留痕', () => {
    const s = suggestCaseFileName('20260824_证据:a/b.pdf')
    expect(s.name).toContain('_')
    expect(s.notes.join()).toContain('已清理')
    expect(findLeafNameViolation(s.name)).toBe(null)
  })
})

describe('planCaseFileRenames · 冲突预检', () => {
  const files = [
    { id: '1', fileName: '2026-08-24 庭审记录.pdf' },
    { id: '2', fileName: '扫描件_20241120-证据材料.pdf' },
    { id: '3', fileName: '已符合规范的文件.txt' },
  ]

  it('只把有变化的行算作 changed', () => {
    const plan = planCaseFileRenames(files)
    const changed = plan.rows.filter((r) => r.changed)
    expect(changed.map((r) => r.id)).toEqual(['1', '2'])
    expect(plan.rows.find((r) => r.id === '3')?.changed).toBe(false)
  })

  it('同一批里两个不同原名指向同一建议名 → 按服务端 -n 方案预解并说明', () => {
    const plan = planCaseFileRenames([
      { id: 'a', fileName: '微信图片_20260824_证据_x.pdf' },
      { id: 'b', fileName: '扫描件_20260824_证据_x.pdf' },
    ])
    const names = plan.rows.map((r) => r.suggestedName)
    expect(names).toEqual(['20260824_证据_x.pdf', '20260824_证据_x-1.pdf'])
    expect(plan.rows[1]?.conflict).toContain('同批')
  })

  it('建议名撞上案件内另一个不改名文件的现名 → 预解（不能只躲本批认领名）', () => {
    const plan = planCaseFileRenames([
      { id: 'a', fileName: '20260824_证据_x.pdf' },
      { id: 'b', fileName: '扫描件_20260824_证据_x.pdf' },
    ])
    expect(plan.rows[0]?.changed).toBe(false)
    const rowB = plan.rows.find((r) => r.id === 'b')!
    expect(rowB.suggestedName).toBe('20260824_证据_x-1.pdf')
    expect(rowB.conflict).toContain('现有文件')
  })

  it('预解名还要躲开"不改名文件"的现名（after 必须等于真正落地的名字）', () => {
    // x.pdf 与 x-1.pdf 都已被案件内文件占着。只躲 claimed 会建议成 x-1.pdf，
    // 服务端再追一个序号变成 x-2.pdf，卡片上的 after 就骗人了。
    const plan = planCaseFileRenames([
      { id: 'keep1', fileName: '20260824_证据_x.pdf' },
      { id: 'keep2', fileName: '20260824_证据_x-1.pdf' },
      { id: 'b', fileName: '扫描件_20260824_证据_x.pdf' },
    ])
    const rowB = plan.rows.find((r) => r.id === 'b')!
    expect(rowB.suggestedName).toBe('20260824_证据_x-2.pdf')
  })

  it('空列表不炸', () => {
    expect(planCaseFileRenames([]).rows).toEqual([])
  })
})

describe('dedupeName · 与 Rust available_link 同一套序号', () => {
  it('追加 -1/-2 并保留扩展名', () => {
    const taken = new Set(['a.pdf', 'a-1.pdf'])
    expect(dedupeName('a.pdf', taken)).toBe('a-2.pdf')
  })

  it('无扩展名也按同一方案', () => {
    expect(dedupeName('a', new Set(['a']))).toBe('a-1')
  })
})

describe('CASE_FILE_CATEGORIES · 与 DB CHECK 约束同集合', () => {
  it('七个取值一个不少', () => {
    expect([...CASE_FILE_CATEGORIES]).toEqual([
      'summons',
      'evidence',
      'submitted',
      'received',
      'internal',
      'correspondence',
      'other',
    ])
  })
})

describe('normalizeDate · 日程日期归一', () => {
  it('接受 ISO / 斜杠 / 中文 / 无年份中文', () => {
    expect(normalizeDate('2026-11-20')?.date).toBe('2026-11-20')
    expect(normalizeDate('2026/11/20')?.date).toBe('2026-11-20')
    expect(normalizeDate('2026年11月20日')?.date).toBe('2026-11-20')
    expect(normalizeDate('2026-11-20T09:00')?.date).toBe('2026-11-20')
    expect(normalizeDate('11月20日')?.date).toBe(`${new Date().getFullYear()}-11-20`)
  })

  it('不存在的日期拒绝（否则要等落库才看到 Rust 错误串）', () => {
    expect(normalizeDate('2026-02-30')).toBe(null)
    expect(normalizeDate('2026-13-01')).toBe(null)
  })

  it('认不出的写法返回 null，不猜', () => {
    expect(normalizeDate('下周五')).toBe(null)
    expect(normalizeDate('')).toBe(null)
    expect(normalizeDate(42)).toBe(null)
  })
})

describe('normalizeTime / normalizeEventTitle', () => {
  it('HH:MM 与 HH:MM:SS 都收成 HH:MM', () => {
    expect(normalizeTime('9:30')).toBe('09:30')
    expect(normalizeTime('09:30:15')).toBe('09:30')
  })

  it('越界时刻拒绝', () => {
    expect(normalizeTime('24:00')).toBe(null)
    expect(normalizeTime('12:60')).toBe(null)
    expect(normalizeTime('下午3点')).toBe(null)
  })

  it('标题去首尾空白并压掉换行（会撕坏 Markdown 与导出）', () => {
    expect(normalizeEventTitle('  开庭\n准备  ')).toBe('开庭 准备')
    expect(normalizeEventTitle(null)).toBe('')
  })
})

describe('describeDateShift · 改期卡片上的人话', () => {
  it('同一天说"日期不变"', () => {
    expect(describeDateShift('2026-11-20', '2026-11-20')).toBe('日期不变')
  })

  it('延后/提前分别给出天数', () => {
    expect(describeDateShift('2026-11-20', '2026-11-25')).toBe('从 2026-11-20 延后 5 天到 2026-11-25')
    expect(describeDateShift('2026-11-20', '2026-11-17')).toBe('从 2026-11-20 提前 3 天到 2026-11-17')
  })

  it('读不到原日期时不乱说', () => {
    expect(describeDateShift(null, '2026-11-25')).toBe('安排到 2026-11-25')
  })
})
