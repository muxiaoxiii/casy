import { ElMessage } from 'element-plus'
import { tauriCallSafe } from '../core/tauriBridge'

/**
 * 编辑恢复草稿（`save_editor_recovery` / `recover_editor_drafts`）。
 *
 * `kind` 是**显式类型**，不是可选项：
 *  · `'document'` —— 文书工坊的草稿，恢复时另存为"（恢复草稿）"文书；
 *  · `'sticky'`   —— 桌面便签，恢复时**另建一张**"（恢复草稿）"便签，
 *    并且记住 `baseRevision`（崩溃时基于哪一版），让重启后的冲突处理
 *    能说清楚"你基于第 N 版，原便签已经第 M 版了"。
 *
 * 为什么不加一个"默认"：以前这里把 kind 硬编码成 `'document'`，任何别的
 * 编辑器复用这个 composable 都会被存成文书草稿，恢复时就变成一条错类型的
 * 知识/文书。后端 `recover_editor_drafts` 现在对未知 kind 的处理是
 * **不当知识稿恢复也不删**——所以这里必须传对类型，不能省略。
 */
export type DraftKind = 'document' | 'sticky'

export interface DraftSnapshot {
  id: string
  title: string
  content: string
  kind: DraftKind
  /** 仅 sticky：这份草稿基于的便签 revision。后端据此判断崩溃期间是否有人改过。 */
  baseRevision?: number
}

export function useDraftRecovery(kind: DraftKind = 'document') {
  const sessionId = crypto.randomUUID()
  const native = () => Boolean((window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__)
  let latest: DraftSnapshot | null | undefined
  let pending: Promise<void> | null = null
  function write(draft: Omit<DraftSnapshot, 'kind'> | null): Promise<void> {
    if (!native()) return Promise.resolve()
    latest = draft ? { ...draft, kind } : null
    if (pending) return pending
    pending = (async () => {
      try {
        while (latest !== undefined) {
          const snapshot = latest
          latest = undefined
          // tauriCallSafe 的参数是 Record<string, unknown>；接口没有索引签名，
          // 显式过一道而不是给 DraftSnapshot 加索引签名（那会让所有字段都可任意访问）。
          const result = await tauriCallSafe('save_editor_recovery', { sessionId, draft: snapshot as unknown as Record<string, unknown> })
          if (!result.ok) throw new Error(result.error || '恢复草稿保存失败')
        }
      } finally { pending = null }
    })()
    pending.catch(error => ElMessage.error(String(error)))
    return pending
  }
  async function recover() {
    if (!native()) return
    const result = await tauriCallSafe('recover_editor_drafts', {})
    if (!result.ok) ElMessage.error(result.error || '读取恢复草稿失败')
    else if (result.data) ElMessage.info(`已找回 ${result.data} 份内容，保留为恢复草稿`)
  }
  return { checkpoint: (draft: Omit<DraftSnapshot, 'kind'>) => { void write(draft) }, clear: () => write(null), recover }
}
