// @vitest-environment jsdom
/**
 * 笔记本自动保存链上的两个缺陷：
 *
 * 1. 恢复草稿写失败被报成"保存失败"。
 *    useNotebookSave.flush 里 `await recoveryPending` 在 update 成功之后；
 *    恢复草稿的写入链 reject 会掉进同一个 catch，于是：
 *      · 用户看到"保存失败：恢复草稿保存失败：…"，而内容其实已经落库；
 *      · onSaved 被跳过 —— 列表行 updatedAt 不刷新、双链/历史面板不重载。
 *
 * 2. 失败必须保留 dirty 与重试能力（这条原本就有测试，这里补的是"成功后
 *    恢复草稿清理失败不影响 dirty/onSaved"这一半）。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import { defineComponent, ref } from 'vue'
import { useNotebookSave, type NotebookDraft } from '../../src/modules/knowledge/composables/useNotebookSave'

const wrappers: ReturnType<typeof mount>[] = []
afterEach(() => { wrappers.splice(0).forEach(w => w.unmount()); vi.useRealTimers() })

const draftData = (): NotebookDraft => ({
  id: 'a', title: '研究', content: '原文', category: 'reference', tags: '', linkedCaseId: '', parentId: '',
})

function setup(
  update: ReturnType<typeof vi.fn>,
  recovery?: { write: ReturnType<typeof vi.fn>; clear: ReturnType<typeof vi.fn> },
  syncEditor: (commitSources?: boolean) => void = () => {},
) {
  const draft = ref(draftData())
  const onError = vi.fn()
  const onSaved = vi.fn()
  let save!: ReturnType<typeof useNotebookSave>
  wrappers.push(mount(defineComponent({
    setup() {
      save = useNotebookSave({ draft, update, onError, onSaved, syncEditor, recovery })
      return () => null
    },
  })))
  return { save, draft, onError, onSaved }
}

describe('useNotebookSave · 恢复草稿与保存结果解耦', () => {
  it('保存成功后，即使恢复草稿清理失败也不报"保存失败"、onSaved 照发', async () => {
    vi.useFakeTimers()
    const update = vi.fn().mockResolvedValue({ ok: true })
    // clear 失败：flush 里 checkpoint(null) 之后要 await recoveryPending
    const recovery = { write: vi.fn().mockResolvedValue(undefined), clear: vi.fn().mockRejectedValue(new Error('恢复草稿清理失败')) }
    const { save, draft, onError, onSaved } = setup(update, recovery)

    draft.value.content = '改过的正文'
    await vi.advanceTimersByTimeAsync(901)

    expect(update).toHaveBeenCalledTimes(1)
    expect(onSaved).toHaveBeenCalledTimes(1)
    expect(save.error.value).toBe('')
    expect(save.dirty.value).toBe(false)
    // 若真有提示，只能来自恢复草稿自己的 .catch，不能是保存链的 catch
    for (const [message] of onError.mock.calls) {
      expect(String(message)).toContain('恢复草稿')
      expect(String(message).startsWith('保存失败')).toBe(false)
    }
  })

  it('真正的保存失败仍然报错并保留 dirty', async () => {
    vi.useFakeTimers()
    const update = vi.fn().mockResolvedValue({ ok: false, error: 'CAS-4001|知识条目不存在' })
    const { save, draft, onError, onSaved } = setup(update)

    draft.value.content = '改过的正文'
    await vi.advanceTimersByTimeAsync(901)

    expect(onSaved).not.toHaveBeenCalled()
    expect(onError).toHaveBeenCalled()
    expect(save.dirty.value).toBe(true)
    expect(save.error.value).toContain('知识条目不存在')
  })
})
