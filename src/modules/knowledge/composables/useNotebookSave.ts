import { nextTick, onBeforeUnmount, ref, watch, type Ref } from 'vue'

export interface NotebookDraft {
  id: string
  title: string
  content: string
  category: string
  tags: string
  linkedCaseId: string
  parentId: string
  /** K1：法律字段（法条笔记） */
  lawName?: string
  articleNo?: string
  effectiveDate?: string
}

export function useNotebookSave(options: {
  draft: Ref<NotebookDraft>
  syncEditor: (commitSources?: boolean) => void
  update: (id: string, data: Record<string, unknown>) => Promise<{ ok: boolean; error?: string }>
  onSaved: (id: string, data: Record<string, unknown>) => void
  onError: (message: string) => void
  onConflict?: () => void
  recovery?: {
    write: (draft: NotebookDraft) => Promise<void>
    clear: () => Promise<void>
  }
}) {
  const dirty = ref(false)
  const saving = ref(false)
  const error = ref('')
  const conflicted = ref(false)
  let revision = 0
  let hydrating = false
  let timer: ReturnType<typeof setTimeout> | undefined
  let pending: Promise<boolean> | null = null
  let disposed = false
  let baselineContent = options.draft.value.content
  let recoveryPending: Promise<void> = Promise.resolve()
  let recoveryLatest: NotebookDraft | null | undefined
  let recoveryRunning = false

  function checkpoint(draft: NotebookDraft | null) {
    if (!options.recovery) return
    recoveryLatest = draft ? { ...draft } : null
    if (recoveryRunning) return
    recoveryRunning = true
    recoveryPending = (async () => {
      try {
        while (recoveryLatest !== undefined) {
          const snapshot = recoveryLatest
          recoveryLatest = undefined
          if (snapshot) await options.recovery!.write(snapshot)
          else await options.recovery!.clear()
        }
      } finally { recoveryRunning = false }
    })()
    recoveryPending.catch(cause => options.onError(`恢复草稿保存失败：${String(cause)}`))
  }

  function changed() {
    if (hydrating || disposed || !options.draft.value.id) return
    revision++
    dirty.value = true
    error.value = ''
    checkpoint(options.draft.value)
    clearTimeout(timer)
    timer = setTimeout(() => { void flush(false) }, 900)
  }
  watch(options.draft, changed, { deep: true, flush: 'sync' })

  function hydrate(value: NotebookDraft) {
    hydrating = true
    options.draft.value = value
    baselineContent = value.content
    conflicted.value = false
    revision++
    dirty.value = false
    error.value = ''
    hydrating = false
  }

  function flush(commitSources = true): Promise<boolean> {
    clearTimeout(timer)
    // Autosave must not close a source panel while the user is typing in it.
    if(commitSources) {
      try { options.syncEditor(true) }
      catch(cause) { error.value=String(cause); options.onError(error.value); return Promise.resolve(false) }
    }
    if (conflicted.value) { if (commitSources) options.onConflict?.(); return Promise.resolve(false) }
    if (pending) return pending
    // All callers await the entire drain, including edits made during a write.
    pending = (async () => {
      try {
        await nextTick()
        while (!disposed) {
          options.syncEditor(false)
          await nextTick()
          if (!dirty.value || !options.draft.value.id) return true
          const draft = options.draft.value
          const id = draft.id
          const savingRevision = revision
          const data = {
            expectedContent: baselineContent,
            title: draft.title.trim() || '无标题笔记', content: draft.content,
            category: draft.category, tags: draft.tags || null,
            linkedCaseId: draft.linkedCaseId || null, parentId: draft.parentId || null,
            // K1：法律字段一并提交（空串归一为 null，避免把空字符串写进日期列）
            lawName: draft.lawName?.trim() || null,
            articleNo: draft.articleNo?.trim() || null,
            effectiveDate: draft.effectiveDate?.trim() || null,
            status: 'current',
          }
          saving.value = true
          const result = await options.update(id, data)
          if (!result.ok) throw new Error(result.error || '保存失败，修改仍保留在编辑器中')
          baselineContent = data.content
          error.value = ''
          // 先通知外部再等恢复草稿：recoveryPending 是恢复草稿的写入链，
          // 它 reject 会掉进下面的 catch，把一次成功的保存报成"保存失败"，
          // 并且跳过 onSaved——列表行的 updatedAt、双链面板、历史面板都不刷新。
          options.onSaved(id, data)
          if (options.draft.value.id === id && revision === savingRevision) {
            dirty.value = false
            checkpoint(null)
            try { await recoveryPending }
            catch (cause) { console.error('恢复草稿清理失败（保存本身已成功）', cause) }
          }
        }
        return false
      } catch (cause) {
        error.value = cause instanceof Error ? cause.message : String(cause)
        if (error.value.includes('EDIT_CONFLICT')) { conflicted.value = true; options.onConflict?.() }
        else options.onError(error.value)
        return false
      } finally {
        saving.value = false
        pending = null
        clearTimeout(timer)
      }
    })()
    return pending
  }

  function clearRecovery() {
    checkpoint(null)
    return recoveryPending
  }
  onBeforeUnmount(() => { disposed = true; clearTimeout(timer) })
  return { dirty, saving, error, conflicted, hydrate, changed, flush, clearRecovery }
}
