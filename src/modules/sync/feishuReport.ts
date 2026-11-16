/**
 * 飞书拉取/推送报告的呈现口径。
 *
 * 原来只有 SyncStatusView 一份（它的 showFeishuReport），设置页的
 * FeishuSettings 是另一份手抄的 `ElMessage.success('飞书数据拉取完成')`。
 * 两边差在哪：后端 `sync_feishu_pull_inner` 会把逐条失败和分页不完整
 * 都塞进 report.errors，并且 `record_pull_outcome` 在 errors 非空时
 * **故意不刷新** last_pull_at / last_push_at（feishu.rs 的 docstring 写着
 * "有任何失败就不刷新时间戳"）。所以 50 条里挂 40 条时命令返回 ok:true、
 * pulled:10、errors 40 条、时间戳还是旧的。
 *
 * 设置页那份手抄的把 report 整个丢掉，只报"拉取完成"——绿色的成功提示
 * 配一个没动过的旧时间戳，用户的结论是两边已经一致。
 */

export interface FeishuSyncReportLike {
  pulled?: number
  pushed?: number
  errors?: string[]
}

export interface FeishuReportView {
  /** 非空表示"部分成功"，调用方应渲染成持久告警而不是一次性 toast */
  partial: string
  /** 一次性提示的正文 */
  toast: string
  level: 'success' | 'warning'
}

/** 把一份 report 翻译成"该给用户看什么" */
export function describeFeishuReport(kind: string, report: FeishuSyncReportLike | null | undefined): FeishuReportView {
  const count = kind === '拉取' ? report?.pulled : report?.pushed
  const errors = report?.errors || []
  if (errors.length) {
    return {
      partial: `${kind}失败 ${errors.length} 条：${errors.slice(0, 3).join('；')}${errors.length > 3 ? ' 等' : ''}`,
      toast: `${kind}完成：${count ?? 0} 条，其中 ${errors.length} 条失败`,
      level: 'warning',
    }
  }
  if (!count) return { partial: '', toast: `没有需要${kind}的记录`, level: 'success' }
  return { partial: '', toast: `${kind}完成：${count} 条`, level: 'success' }
}
