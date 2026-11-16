// @vitest-environment jsdom
/**
 * 便签编辑器（V2 规格 §6.2）的保存纪律。
 *
 * 守住的边界：
 *   1. **IME 合成中不发保存。** compositionstart → compositionend 之间 textarea
 *      里是半截拼音，此刻提交等于把乱码写进库。
 *   2. **防抖约 500–900ms。** 连续输入只在停手后发一次。
 *   3. **失焦 flush。** 用户切窗时未发送的草稿立刻发一次。
 *   4. **没落库不显示"已保存"。** 只有后端回 saved 才进 saved 态。
 *   5. **冲突不自动重试覆盖。** 后端回 conflict 时要带当前版本，
 *      并且本地内容一个字不动，等用户显式选择。
 *   6. **保存失败保留内容 + 可重试。**
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import StickyEditor from '../../src/modules/sticky/components/StickyEditor.vue'

const calls = vi.hoisted(() => ({
  get: vi.fn(),
  update: vi.fn(),
  archive: vi.fn(),
  info: vi.fn(),
  read: vi.fn(),
  entityLinks: vi.fn(),
  saveRecovery: vi.fn(),
}))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    sticky: { get: calls.get, update: calls.update, archive: calls.archive },
    capture: { info: calls.info, read: calls.read, entityLinks: calls.entityLinks },
    emit: vi.fn(),
  },
}))
// 恢复草稿写的是 editor_recovery，跟这里的保存纪律无关；给个永不失败的桩。
vi.mock('../../src/core/tauriBridge', () => ({
  tauriCallSafe: (name: string) => {
    if (name === 'save_editor_recovery') return calls.saveRecovery()
    return Promise.resolve({ ok: true, data: null })
  },
}))

let wrapper: VueWrapper | undefined
afterEach(() => { wrapper?.unmount(); vi.restoreAllMocks(); vi.resetAllMocks(); vi.useRealTimers() })

const NOTE = {
  id: 'note-1',
  title: '庭审要点',
  bodyMarkdown: '待补：现有技术范围',
  color: 'amber',
  revision: 3,
  assetIds: [],
}

interface SetupOptions {
  note?: typeof NOTE
  /** 每次保存返回什么。默认成功并 revision+1。 */
  update?: () => Promise<unknown>
}

function setup(options: SetupOptions = {}) {
  const note = options.note ?? NOTE
  calls.get.mockResolvedValue({ ok: true, data: note })
  // 每个用例自己的 update 桩在 setup 里就位，但要在 mount 前生效——
  // 若放在 mount 之后，第一次失焦 flush 用的还是默认值（这个坑在
  // inboxExportDialog 踩过一次：setup() 会把用例级 mock 盖掉）。
  calls.update.mockImplementation(
    options.update ?? (() => Promise.resolve({ ok: true, data: { status: 'saved', note: { ...note, revision: note.revision + 1 } } })),
  )
  calls.saveRecovery.mockResolvedValue({ ok: true, data: null })
  wrapper = mount(StickyEditor, {
    props: { noteId: note.id },
    global: { plugins: [ElementPlus], stubs: { StickyAssetStrip: true } },
  })
  return wrapper
}

/** idle 态不渲染状态徽标（没有待保存内容），那时读到的就是空串。 */
const state = (w: VueWrapper) =>
  w.find('[role="status"]').exists() ? w.get('[role="status"]').text() : ''
const textarea = (w: VueWrapper) => w.get('textarea')

describe('sticky editor save discipline', () => {
  it('does not save while IME composition is in progress, then saves when it ends', async () => {
    vi.useFakeTimers()
    const w = setup()
    await flushPromises()
    expect(state(w)).toBe('')

    await textarea(w).trigger('compositionstart')
    await textarea(w).setValue('zhong')
    await flushPromises()
    // 合成期间：状态可以是 dirty，但绝不能有任何一次 IPC 发出去。
    vi.advanceTimersByTime(2000)
    await flushPromises()
    expect(calls.update).not.toHaveBeenCalled()

    await textarea(w).trigger('compositionend')
    await flushPromises()
    vi.advanceTimersByTime(900)
    await flushPromises()
    expect(calls.update).toHaveBeenCalledTimes(1)
    expect(state(w)).toBe('已保存')
  })

  it('debounces a burst of typing into a single save', async () => {
    vi.useFakeTimers()
    const w = setup()
    await flushPromises()
    for (const value of ['a', 'ab', 'abc', 'abcd']) {
      await textarea(w).setValue(value)
      vi.advanceTimersByTime(100)
    }
    await flushPromises()
    expect(calls.update).not.toHaveBeenCalled()
    vi.advanceTimersByTime(900)
    await flushPromises()
    expect(calls.update).toHaveBeenCalledTimes(1)
    expect(calls.update.mock.calls[0][0].bodyMarkdown).toBe('abcd')
  })

  it('flushes on blur so switching windows never loses the last edit', async () => {
    const w = setup()
    await flushPromises()
    await textarea(w).setValue('切窗前最后一句')
    await flushPromises()
    // 不等防抖，直接失焦
    await textarea(w).trigger('blur')
    await flushPromises()
    expect(calls.update).toHaveBeenCalledTimes(1)
    expect(state(w)).toBe('已保存')
  })

  it('keeps local text and offers a retry when the backend fails', async () => {
    const w = setup({ update: () => Promise.resolve({ ok: false, error: 'CAS-3008|数据库忙' }) })
    await flushPromises()
    await textarea(w).setValue('不能丢的内容')
    await textarea(w).trigger('blur')
    await flushPromises()

    expect(state(w)).toBe('保存失败')
    expect(w.get('[role="alert"]').text()).toContain('CAS-3008')
    // 内容还在输入框里，没有被失败清掉
    expect((textarea(w).element as HTMLTextAreaElement).value).toBe('不能丢的内容')
    // 明确的重试按钮，而不是组件自己偷偷重试
    const retry = w.findAll('button').find((node) => node.text() === '重试保存')!
    expect(retry.exists()).toBe(true)

    calls.update.mockResolvedValue({ ok: true, data: { status: 'saved', note: { ...NOTE, revision: 4 } } })
    await retry.trigger('click')
    await flushPromises()
    expect(calls.update).toHaveBeenCalledTimes(2)
    expect(state(w)).toBe('已保存')
  })

  it('surfaces a conflict with the remote revision and never overwrites it', async () => {
    const remote = { ...NOTE, title: '别人改过的标题', bodyMarkdown: '别人写的正文', revision: 7 }
    let served = 0
    const w = setup({
      update: () => {
        served += 1
        // 第一次撞冲突；用户选了"用我的版本覆盖"之后那次按成功返回。
        if (served === 1) {
          return Promise.resolve({ ok: true, data: { status: 'conflict', currentNote: remote, message: '便签已被别处修改（你基于第 3 版）' } })
        }
        return Promise.resolve({ ok: true, data: { status: 'saved', note: { ...remote, revision: 8 } } })
      },
    })
    await flushPromises()
    await textarea(w).setValue('我这边的内容')
    await textarea(w).trigger('blur')
    await flushPromises()

    expect(state(w)).toBe('有冲突')
    // 冲突面板要说人话：基于哪一版、当前第几版、保留双方不由组件决定。
    const conflictBox = w.get('.conflict-box')
    expect(conflictBox.text()).toContain('此便签已在别处修改')
    expect(conflictBox.text()).toContain('不会替你覆盖')
    // 冲突之后**不许**再自动发一次写入——那会把别人刚写的盖掉。
    expect(calls.update).toHaveBeenCalledTimes(1)

    // 用我的版本覆盖：以服务端最新 revision（7）为 baseRevision 再写一次。
    // 这是**明确的第二次用户意图**，不是组件自作主张。
    await w.findAll('button').find((node) => node.text() === '用我的版本覆盖')!.trigger('click')
    await flushPromises()
    expect(calls.update).toHaveBeenCalledTimes(2)
    expect(calls.update.mock.calls[1][0].expectedRevision).toBe(7)
    expect(calls.update.mock.calls[1][0].bodyMarkdown).toBe('我这边的内容')
    expect(state(w)).toBe('已保存')
  })

  it('lets the user adopt the remote version instead of forcing a write', async () => {
    const remote = { ...NOTE, title: '别人改过的标题', bodyMarkdown: '别人写的正文', revision: 7 }
    let served = 0
    const w = setup({
      update: () => {
        served += 1
        if (served === 1) {
          return Promise.resolve({ ok: true, data: { status: 'conflict', currentNote: remote, message: '便签已被别处修改（你基于第 3 版）' } })
        }
        return Promise.resolve({ ok: true, data: { status: 'saved', note: { ...remote, revision: 8 } } })
      },
    })
    await flushPromises()
    await textarea(w).setValue('我这边的内容')
    await textarea(w).trigger('blur')
    await flushPromises()

    await w.findAll('button').find((node) => node.text() === '采用别处的版本')!.trigger('click')
    await flushPromises()
    // 本地草稿被服务端内容替换（用户显式点的），且没有再发写入
    expect((textarea(w).element as HTMLTextAreaElement).value).toBe('别人写的正文')
    expect(calls.update).toHaveBeenCalledTimes(1)
    expect(state(w)).toBe('')
    expect(w.find('.conflict-box').exists()).toBe(false)
  })

  it('reports the revision it read, so the backend can detect a stale write', async () => {
    const w = setup({ note: { ...NOTE, revision: 42 } })
    await flushPromises()
    // 没改过内容就失焦：不该发任何写入（没有脏数据）。
    await textarea(w).trigger('blur')
    await flushPromises()
    expect(calls.update).not.toHaveBeenCalled()

    await textarea(w).setValue('改了一个字')
    await textarea(w).trigger('blur')
    await flushPromises()
    expect(calls.update.mock.calls[0][0].expectedRevision).toBe(42)
  })
})
