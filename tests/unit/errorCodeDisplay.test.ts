import { describe, expect, it } from 'vitest'
import { humanErrorMessage } from '../../src/core/tauriBridge'

/**
 * 统一错误码的人话剥离。
 *
 * `error_code.rs` 的模块注释里就写着："前端 tauriBridge 原样透传 error 字符串，
 * UI 展示 `|` 后的人话部分即可"——但此前没有任何一处真的去切那个 `|`，
 * 于是全仓库 ~289 处 `ElMessage.error(result.error || '...')` 把
 * `CAS-1001|任务不存在: t-123` 整个糊给用户。
 *
 * 这几个用例同时钉住"不能误切"：业务文案里出现竖线、或前缀不是 CAS-数字 时
 * 必须原样返回，否则会把用户自己填的内容切掉一半。
 */
describe('humanErrorMessage', () => {
  it('strips the CAS-<code> support prefix, keeping the human part', () => {
    expect(humanErrorMessage('CAS-1001|任务不存在: t-123')).toBe('任务不存在: t-123')
    expect(humanErrorMessage('CAS-1100|领域名称不能为空')).toBe('领域名称不能为空')
    expect(humanErrorMessage('CAS-2001|日程不存在')).toBe('日程不存在')
  })

  it('leaves plain backend errors untouched', () => {
    expect(humanErrorMessage('no such column: blocked_reason')).toBe('no such column: blocked_reason')
    expect(humanErrorMessage('update_task 失败')).toBe('update_task 失败')
  })

  it('does not split on a pipe that is not a CAS- code prefix', () => {
    // 业务文案里的竖线（用户输入的标题、备注回显）不能被切
    expect(humanErrorMessage('任务「A|B」已存在')).toBe('任务「A|B」已存在')
    expect(humanErrorMessage('|leading pipe')).toBe('|leading pipe')
  })

  it('handles empty and degenerate input', () => {
    expect(humanErrorMessage('')).toBe('')
    expect(humanErrorMessage('CAS-1001|')).toBe('')
    expect(humanErrorMessage('CAS-1001')).toBe('CAS-1001')
    // 前缀形似但不是数字序号：不切
    expect(humanErrorMessage('CAS-XYZ|消息')).toBe('CAS-XYZ|消息')
  })
})
