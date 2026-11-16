/**
 * 标准化决策契约的共用小工具（K-5 收尾轮）
 *
 * 这一轮把剩下 15 个写工具从 legacy 兜底补成标准化契约。它们有近一半的动作是重复的
 * （取必填 id、软读取当前实体、把正文截成卡片上的一行），所以抽到这个模块，
 * 而不是在 6 个插件里各抄一遍——抄的那份会漂移。
 *
 * 三条约束都是这轮动手前查出来的，改动前先读：
 *
 * 1. **`standardize` 返回的 params 只能包含业务字段**。
 *    提案批准后 Rust 侧会拿命令自己的入参重建 payload 做哈希比对
 *    （gateway.rs::validate_and_consume_token 第 5 步 "Payload mismatch"）。
 *    在 params 里塞一个"只是为了卡片好看"的键（比如案件名），写入会直接失败。
 *    想要卡片好看，请写进 `fieldDiffs` / `notes`，不要写进 params。
 *
 * 2. **软读取失败不能让提案生成失败**，否则用户连卡片都看不到
 *    （工具被用户禁用、实体已被删、IPC 报错都会走到这里）。
 *    只有"读到了、且结论确定"的矛盾才报 `conflict`。
 *
 * 3. **分页列表不能当穷举用**。`list_inbox_items` 默认只回 100 条，
 *    "没在这一页里"不等于"不存在"——那种情况只能提示，不能阻断。
 */

import type { DecisionContext, StandardizeResult } from '../plugin/types'

/**
 * 批量取必填字符串参数。
 *
 * 返回 null 表示全部就位；否则返回一个可以直接 `return` 的冲突结果。
 * 空串与纯空白都算缺失（模型的常见输出是 `"  "`）。
 */
export function requireTexts(
  params: Record<string, unknown>,
  fields: Array<[key: string, label: string]>,
): StandardizeResult | null {
  for (const [key, label] of fields) {
    const value = params[key]
    if (typeof value !== 'string' || !value.trim()) {
      return { params, conflict: `缺少${label} ${key}` }
    }
  }
  return null
}

/**
 * 软读取：调研通道失败时返回 null，不阻断提案。
 *
 * `createDecisionContext().read` 对"工具不存在 / 被用户禁用 / 命令报错"都是抛，
 * 而这三件事都不构成"这个变更不该做"。调用方拿到 null 时应当降级
 * （比如卡片上只显示 id），不要报冲突。
 */
export async function softRead<T>(
  ctx: DecisionContext,
  toolName: string,
  params: Record<string, unknown> = {},
): Promise<T | null> {
  try {
    return await ctx.read<T>(toolName, params)
  } catch {
    return null
  }
}

/** 正文预览：卡片上的 goal 用，超长截断并加省略号 */
export function previewText(text: unknown, max = 30): string {
  const value = text === null || text === undefined ? '' : String(text).trim()
  if (!value) return ''
  return value.length > max ? `${value.slice(0, max)}…` : value
}

/** 把任意设置值渲染成卡片上的一行（对象/数组走紧凑 JSON，字符串原样） */
export function previewValue(value: unknown, max = 40): string {
  if (value === null) return 'null'
  if (value === undefined) return '（未提供）'
  if (typeof value === 'string') return previewText(value, max)
  if (typeof value === 'number' || typeof value === 'boolean') return String(value)
  try {
    const json = JSON.stringify(value)
    return json.length > max ? `${json.slice(0, max)}…` : json
  } catch {
    return '（无法序列化）'
  }
}
