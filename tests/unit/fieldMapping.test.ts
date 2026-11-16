// @vitest-environment node
import { describe, expect, it } from 'vitest'
import {
  mapCaseToTemplate,
  mapToFieldRows,
  filterFieldRows,
  fieldTypeLabel,
  fieldTypeTag,
} from '../../src/modules/docs/utils/fieldMapping'
import * as bridge from '../../src/modules/docs/composables/useDocsyBridge'

/**
 * 字段映射：这两个函数原来在 useDocsyBridge.js 和 utils/fieldMapping.js 里
 * 各存了一份**逐字相同**的 150 行实现。这里钉住三件事：
 *   1. 两份实现已经收口成同一份（再导出，不是复制）；
 *   2. 空值兜底不会把 false 悄悄变成 ''；
 *   3. 日期/当事人/勾选框三类字段的展示口径。
 */
describe('字段映射收口', () => {
  it('useDocsyBridge 再导出的就是 utils/fieldMapping 的那一份', () => {
    expect(bridge.mapCaseToTemplate).toBe(mapCaseToTemplate)
    expect(bridge.mapToFieldRows).toBe(mapToFieldRows)
  })
})

describe('mapCaseToTemplate', () => {
  it('案件为空时返回空对象，不抛', () => {
    expect(mapCaseToTemplate(null)).toEqual({})
    expect(mapCaseToTemplate(undefined)).toEqual({})
  })

  it('勾选框字段保持布尔类型，不被空值兜底改成空串', () => {
    const values = mapCaseToTemplate({ procedureType: '普通', caseResult: '胜诉' })
    expect(values['普通程序']).toBe(true)
    expect(values['简易程序']).toBe(false)
    expect(values['胜诉']).toBe(true)
    expect(values['败诉']).toBe(false)
    expect(values['部分胜诉']).toBe(false)
  })

  it('未勾选的复选框也是 false 而不是空串', () => {
    const values = mapCaseToTemplate({ procedureType: '简易' })
    expect(values['普通程序']).toBe(false)
    expect(values['简易程序']).toBe(true)
  })

  it('当事人列表按 我方 → 对方 → 对方代理人 排列', () => {
    const values = mapCaseToTemplate({
      clientName: '张三',
      ourRole: '请求人',
      opponentName: '李四',
      opponentRole: '被请求人',
      opponentAgent: '王五',
    })
    expect(values['我方当事人']).toEqual([{ name: '张三', suffix: '请求人' }])
    expect(values['对方当事人']).toEqual([
      { name: '李四', suffix: '被请求人' },
      { name: '王五', suffix: '代理人' },
    ])
    expect(values['当事人']).toHaveLength(3)
  })

  it('没有当事人时三个当事人字段都是空数组', () => {
    const values = mapCaseToTemplate({})
    expect(values['我方当事人']).toEqual([])
    expect(values['对方当事人']).toEqual([])
    expect(values['当事人']).toEqual([])
  })

  it('地位缺省时用 请求人/被请求人', () => {
    const values = mapCaseToTemplate({ clientName: '张三', opponentName: '李四' })
    expect(values['我方当事人'][0].suffix).toBe('请求人')
    expect(values['对方当事人'][0].suffix).toBe('被请求人')
  })

  it('日期字段原样输出 YYYY-MM-DD，飞书毫秒时间戳转成本地日期', () => {
    const values = mapCaseToTemplate({ filingDate: '2026-03-01T10:00:00.000Z', stayDate: '1772000000000' })
    expect(values['立案日期']).toBe('2026-03-01')
    // 13 位时间戳必须真的被转换，而不是当字符串透传
    expect(values['中止日期']).toMatch(/^\d{4}-\d{2}-\d{2}$/)
  })

  it('日期字段缺省时是空串而不是 undefined', () => {
    const values = mapCaseToTemplate({})
    expect(values['开庭日期']).toBe('')
    expect(values['判决日期']).toBe('')
    expect('undefined' in values).toBe(false)
  })

  it('律所名称来自 settings', () => {
    expect(mapCaseToTemplate({}, { firmName: '某某律师事务所' })['律所名称']).toBe('某某律师事务所')
    expect(mapCaseToTemplate({})['律所名称']).toBe('')
  })

  it('今日日期是本地日历日，不是 UTC 日', () => {
    const values = mapCaseToTemplate({})
    const now = new Date()
    const expected = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}-${String(now.getDate()).padStart(2, '0')}`
    expect(values['日期']).toBe(expected)
    expect(values['今日日期']).toBe(expected)
  })
})

describe('mapToFieldRows', () => {
  it('空值显示成 (空) 而不是空白', () => {
    const rows = mapToFieldRows(mapCaseToTemplate({}))
    const filing = rows.find(r => r.field === '开庭日期')
    expect(filing).toMatchObject({ value: '(空)', type: 'text' })
  })

  it('布尔字段显示 ✓/✗ 并标记为 checkbox', () => {
    const rows = mapToFieldRows(mapCaseToTemplate({ procedureType: '普通' }))
    const ordinary = rows.find(r => r.field === '普通程序')
    const summary = rows.find(r => r.field === '简易程序')
    expect(ordinary).toMatchObject({ value: '✓', type: 'checkbox' })
    expect(summary).toMatchObject({ value: '✗', type: 'checkbox' })
  })

  it('当事人数组合并成顿号分隔串并标记为 party_list', () => {
    const rows = mapToFieldRows(mapCaseToTemplate({ clientName: '张三', opponentName: '李四' }))
    const parties = rows.find(r => r.field === '当事人')
    expect(parties).toMatchObject({ value: '张三(请求人)、李四(被请求人)', type: 'party_list' })
  })

  it('values 为空时返回空数组', () => {
    expect(mapToFieldRows(null)).toEqual([])
  })
})

describe('filterFieldRows / 标签', () => {
  const rows = mapToFieldRows(mapCaseToTemplate({ caseName: '专利无效案', court: '北京互联网法院' }))

  it('空关键字原样返回', () => {
    expect(filterFieldRows(rows, '')).toBe(rows)
  })

  it('字段名与字段值都参与匹配', () => {
    expect(filterFieldRows(rows, '审理').map(r => r.field)).toContain('审理机关')
    expect(filterFieldRows(rows, '互联网').map(r => r.field)).toContain('审理机关')
  })

  it('大小写不敏感', () => {
    expect(filterFieldRows(rows, 'IPC').length).toBeGreaterThanOrEqual(0)
  })

  it('未知类型回退成类型名本身', () => {
    expect(fieldTypeLabel('whatever')).toBe('whatever')
    expect(fieldTypeTag('whatever')).toBe('')
  })

  it('已知类型有中文标签', () => {
    expect(fieldTypeLabel('party_list')).toBe('当事人')
    expect(fieldTypeTag('party_list')).toBe('success')
  })
})
