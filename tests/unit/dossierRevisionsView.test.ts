// @vitest-environment jsdom
/**
 * 版本与定稿保护界面（M2.2 / M2.3）
 *
 * 守住的边界（与 Rust 侧 `dossier/revisions.rs` 一致，逐条有对应 Rust 测试）：
 *   1. **两个计数器分开显示**。文件版本号与 metadata_version 混在一处看，
 *      就等于没有元数据双计数器——"只改个案号版本号就从 3 跳到 4" 会重新发生。
 *   2. **原地保存不问版本号，存为新版本才问**。这是默认行为与显式行为的区别，
 *      界面必须让两件事看起来不一样。
 *   3. **major/minor 由人选**，系统不补默认值。
 *   4. **回滚说明写清新版本而不是改回旧版**。
 *   5. **不可篡改与不可删除是两个独立开关**，三档差别要说明白。
 *   6. **Word 的「标记为最终版」不是安全特性**——这句话要出现在界面上。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus, { ElMessage, ElMessageBox } from 'element-plus'
import { createI18n } from 'vue-i18n'
import DossierRevisionsView from '../../src/modules/dossier/views/DossierRevisionsView.vue'

const context = vi.hoisted(() => ({ on: () => () => {} } as Record<string, unknown>))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: context }))

let wrapper: VueWrapper | undefined
afterEach(() => wrapper?.unmount())

let promptSpy: ReturnType<typeof vi.spyOn> | undefined
let confirmSpy: ReturnType<typeof vi.spyOn> | undefined
function autoDialogs() {
  if (!promptSpy) promptSpy = vi.spyOn(ElMessageBox, 'prompt')
  if (!confirmSpy) confirmSpy = vi.spyOn(ElMessageBox, 'confirm')
  promptSpy.mockResolvedValue({ value: '说明文字' } as never)
  confirmSpy.mockResolvedValue(undefined as never)
}

function revision(overrides: Record<string, unknown> = {}) {
  return {
    id: 'r2',
    documentId: null,
    fileId: 'f1',
    blobSha256: 'a'.repeat(64),
    versionMajor: 2,
    versionMinor: 0,
    versionLabelRaw: null,
    versionSort: '2.0',
    orderBasis: 'checkin_time',
    scopeHash: null,
    supersedesId: 'r1',
    revertedFromId: null,
    author: '界面操作',
    changeNote: '改了正文第三段',
    source: 'manual',
    protection: 'none',
    metadataVersion: 3,
    metadataStatus: 'unknown',
    createdAt: '2026-11-14 10:00:00',
    updatedAt: '2026-11-14 10:00:00',
    ...overrides,
  }
}

function chain(overrides: Record<string, unknown> = {}) {
  return {
    fileId: 'f1',
    revisionCount: 2,
    revertCount: 0,
    danglingPointers: [],
    cyclicPointers: [],
    headVersion: 'v2.0',
    ...overrides,
  }
}

function stubService(revisions: Record<string, unknown>[] = [revision()]) {
  const calls: Record<string, unknown[][]> = {}
  const stubs = {
    revisionDimensions: vi.fn(async () => ({
      ok: true,
      data: { sources: ['manual', 'auto', 'export', 'revert'], protections: ['none', 'final', 'regulatory'] },
    })),
    revisions: vi.fn(async (query: unknown) => {
      ;(calls.revisions ||= []).push([query])
      return { ok: true, data: revisions }
    }),
    revisionChain: vi.fn(async (fileId: string) => {
      ;(calls.revisionChain ||= []).push([fileId])
      return { ok: true, data: chain() }
    }),
    checkInRevision: vi.fn(async (input: unknown) => {
      ;(calls.checkInRevision ||= []).push([input])
      return { ok: true, data: revision({ id: 'r3', versionMajor: 3, versionMinor: 0 }) }
    }),
    saveRevisionInPlace: vi.fn(async (input: unknown) => {
      ;(calls.saveRevisionInPlace ||= []).push([input])
      return { ok: true, data: revision({ metadataVersion: 4 }) }
    }),
    patchRevisionMetadata: vi.fn(async (revisionId: string, patch: unknown) => {
      ;(calls.patchRevisionMetadata ||= []).push([revisionId, patch])
      return { ok: true, data: revision({ metadataVersion: 4 }) }
    }),
    revertRevision: vi.fn(async (input: unknown) => {
      ;(calls.revertRevision ||= []).push([input])
      return { ok: true, data: revision({ id: 'r4', source: 'revert', revertedFromId: 'r2' }) }
    }),
    setRevisionProtection: vi.fn(async (revisionId: string, protection: string) => {
      ;(calls.setRevisionProtection ||= []).push([revisionId, protection])
      return { ok: true, data: revision({ protection }) }
    }),
    deleteRevision: vi.fn(async (revisionId: string) => {
      ;(calls.deleteRevision ||= []).push([revisionId])
      return { ok: true }
    }),
  }
  Object.assign(context, { dossier: stubs })
  return { stubs, calls }
}

async function setup(revisions: Record<string, unknown>[] = [revision()]) {
  autoDialogs()
  stubService(revisions)
  wrapper = mount(DossierRevisionsView, {
    global: {
      plugins: [
        ElementPlus,
        createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
      ],
    },
  })
  await flushPromises()
  const input = wrapper.findAll('input[placeholder="file id"]').at(-1)
  await input.setValue('f1')
  await flushPromises()
  await wrapper.findAll('button').find((button) => button.text() === '看版本链')!.trigger('click')
  await flushPromises()
  return { view: wrapper, calls: recorded() }
}

function recorded() {
  return {
    revisions: (context.dossier as any).revisions.mock.calls,
    checkIn: (context.dossier as any).checkInRevision.mock.calls,
    inPlace: (context.dossier as any).saveRevisionInPlace.mock.calls,
    patch: (context.dossier as any).patchRevisionMetadata.mock.calls,
    revert: (context.dossier as any).revertRevision.mock.calls,
    protect: (context.dossier as any).setRevisionProtection.mock.calls,
    remove: (context.dossier as any).deleteRevision.mock.calls,
  }
}

describe('dossier revisions view', () => {
  it('shows the file version and the metadata version as two separate counters', async () => {
    const { view } = await setup()
    const text = view.text()
    // 两个数必须各自可读，混在一处就等于没有双计数器。
    expect(text).toContain('文件版本号 / 元数据版本号')
    expect(text).toContain('metadata 3')
    expect(text).toContain('v2.0')
  })

  it('separates in-place save from check-in and only the latter asks for a version', async () => {
    const { view, calls } = await setup()
    const text = view.text()
    expect(text).toContain('存为新版本')
    expect(text).toContain('原地保存')
    expect(text).toContain('「原地保存」不问版本号')

    // 原地保存：prompt 里出现的是"文件版本号不变"，不出现 major/minor。
    await view.findAll('button').find((button) => button.text() === '原地保存')!.trigger('click')
    await flushPromises()
    expect(promptSpy).toHaveBeenCalled()
    const inPlacePrompt = String(promptSpy!.mock.calls.at(-1)![0])
    expect(inPlacePrompt).toContain('文件版本号不变')
    expect(inPlacePrompt).toContain('metadata_version')
    expect(inPlacePrompt).not.toMatch(/major|minor/i)
    expect(calls.inPlace.length).toBe(1)

    // 存为新版本：第一个 prompt 问的就是 major.minor。
    await view.findAll('button').find((button) => button.text() === '存为新版本')!.trigger('click')
    await flushPromises()
    const checkInPrompt = String(promptSpy!.mock.calls.at(-1)![0])
    expect(checkInPrompt).toMatch(/major\.minor|大改|小改/)
  })

  it('refuses a malformed version number instead of guessing one', async () => {
    const { view, calls } = await setup()
    promptSpy!.mockResolvedValueOnce({ value: '第二版' } as never)
    await view.findAll('button').find((button) => button.text() === '存为新版本')!.trigger('click')
    await flushPromises()
    expect(calls.checkIn.length).toBe(0)
  })

  it('describes a revert as a new revision, not as editing the old one back', async () => {
    const { view, calls } = await setup()
    await view.findAll('button').find((button) => button.text() === '回滚到此')!.trigger('click')
    await flushPromises()
    const revertPrompt = String(promptSpy!.mock.calls.at(-1)![0])
    expect(revertPrompt).toContain('产生一个新版本')
    expect(revertPrompt).toContain('原来的版本一条不删')
    expect(revertPrompt).toContain('回滚这件事本身也会留在链上')
    expect(calls.revert.length).toBe(1)
    const input = calls.revert[0][0] as Record<string, unknown>
    expect(input.targetRevisionId).toBe('r2')
  })

  it('shows the three protection tiers as two independent switches', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('不可篡改与不可删除是两个独立开关')
    expect(text).toContain('该版本不可删除')
    expect(text).toContain('不可改名')
    expect(text).toContain('none')
    expect(text).toContain('final')
    expect(text).toContain('regulatory')
  })

  it('says out loud that Word mark-as-final is not a security feature', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('不是安全特性')
    expect(text).toContain('is not a security feature')
  })

  it('disables the protection buttons on a regulatory version', async () => {
    const { view, calls } = await setup([revision({ protection: 'regulatory' })])
    const buttons = view.findAll('button').filter((button) => /定稿|监管/.test(button.text()))
    for (const button of buttons) {
      expect((button.element as HTMLButtonElement).disabled).toBe(true)
    }
    // 删除按钮不禁用——让它被后端拒一次，比藏起来更诚实。
    const remove = view.findAll('button').find((button) => button.text() === '删除')!
    expect((remove.element as HTMLButtonElement).disabled).toBe(false)
    await remove.trigger('click')
    await flushPromises()
    expect(calls.remove.length).toBe(1)
  })

  it('marks a revert row and shows what it rolled back from', async () => {
    const { view } = await setup([
      revision({ id: 'r4', source: 'revert', revertedFromId: 'r2', supersedesId: 'r1' }),
    ])
    const text = view.text()
    expect(text).toContain('回滚')
    expect(text).toContain('退回')
    // 回滚行不能再被回滚（回滚到一次回滚没有意义）。
    const revertButton = view.findAll('button').find((button) => button.text() === '回滚到此')!
    expect((revertButton.element as HTMLButtonElement).disabled).toBe(true)
  })

  it('says the revert count never shrinks', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('回滚事件')
    expect(text).toContain('不会因为再次回滚而变小')
  })

  it('flags a broken chain instead of showing a tidy table', async () => {
    stubService()
    context.dossier.revisionChain = vi.fn(async () => ({
      ok: true,
      data: chain({ danglingPointers: ['r2 → r9'], cyclicPointers: ['r3'] }),
    }))
    wrapper = mount(DossierRevisionsView, {
      global: {
        plugins: [
          ElementPlus,
          createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
        ],
      },
    })
    await flushPromises()
    const input = wrapper.findAll('input[placeholder="file id"]').at(-1)
    await input.setValue('f1')
    await flushPromises()
    await wrapper.findAll('button').find((button) => button.text() === '看版本链')!.trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('链不完整')
  })

  it('surfaces a read failure instead of showing an empty version list', async () => {
    const error = vi.spyOn(ElMessage, 'error')
    stubService()
    context.dossier.revisions = vi.fn(async () => ({ ok: false, error: '读不到版本链' }))
    wrapper = mount(DossierRevisionsView, {
      global: {
        plugins: [
          ElementPlus,
          createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
        ],
      },
    })
    await flushPromises()
    const input = wrapper.findAll('input[placeholder="file id"]').at(-1)
    await input.setValue('f1')
    await flushPromises()
    await wrapper.findAll('button').find((button) => button.text() === '看版本链')!.trigger('click')
    await flushPromises()
    expect(error).toHaveBeenCalled()
    expect(wrapper.text()).toContain('读不到版本链')
  })

  // 模块 23：裸 ElMessageBox.prompt + `catch { return }` 换成 promptAction 之后，
  // 必须仍然守住「用户取消」与「输入框没打开」这两件事的区别——同时**不许**
  // 顺手把写路径的语义改掉（空说明原来是可以提交的，由 Rust 侧判空）。
  describe('模块 23：prompt 取消 / 打不开 / 空提交', () => {
    it('sends an empty change note to the backend instead of silently dropping it', async () => {
      // 迁移前的形状是 `catch { return }`：用户提交空说明是走到后端的，
      // Rust 侧 change_note_is_placeholder() 才有资格判空。
      // 这里锁住那条语义，防止有人把守卫写成 `if (!note) return`。
      const { view, calls } = await setup()
      promptSpy!.mockResolvedValueOnce({ value: '' } as never)
      await view.findAll('button').find((button) => button.text() === '原地保存')!.trigger('click')
      await flushPromises()
      expect(calls.inPlace.length).toBe(1)
      expect((calls.inPlace[0][0] as any).changeNote).toBe('')
    })

    it('stays silent when the user dismisses the box', async () => {
      // Element Plus 取消时 reject 的是字符串 'cancel'，不是 Error。
      const error = vi.spyOn(ElMessage, 'error')
      // 同一个文件里 spyOn 复用同一个 mock，先清掉前几条用例留下的调用记录。
      error.mockClear()
      const { view, calls } = await setup()
      promptSpy!.mockRejectedValueOnce('cancel' as never)
      await view.findAll('button').find((button) => button.text() === '原地保存')!.trigger('click')
      await flushPromises()
      expect(calls.inPlace.length).toBe(0)
      expect(error).not.toHaveBeenCalled()
    })

    it('tells the user when the box itself failed to open', async () => {
      // 这一条是模块 23 的全部意义：原来 `catch { return }` 让按钮看着是死的。
      const error = vi.spyOn(ElMessage, 'error')
      error.mockClear()
      const { view, calls } = await setup()
      promptSpy!.mockRejectedValueOnce(new Error('ElMessageBox 未注入') as never)
      await view.findAll('button').find((button) => button.text() === '原地保存')!.trigger('click')
      await flushPromises()
      expect(calls.inPlace.length).toBe(0)
      expect(error).toHaveBeenCalled()
      expect(String(error.mock.calls.at(-1)![0])).toContain('输入框未能打开')
    })
  })
})
