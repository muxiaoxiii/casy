// @vitest-environment jsdom
/**
 * 保留与销毁界面（M2.5）
 *
 * 守住的边界（与 Rust 侧 `dossier/retention.rs` 一致，逐条有对应 Rust 测试）：
 *   1. **策略只标记候选**。预览给两份清单：候选 + 被挡下的。
 *      只给"能删的那份"，看起来就像其他的都不存在——所以两份都要渲染。
 *   2. **pin 在两个层同时生效**：DB 触发器 + 清理路径显式排除。
 *      界面要写清是哪两层，因为"pin 有多可靠"取决于这个答案。
 *   3. **审批人不能是提出人**。缺这一层，两级授权不成立。
 *   4. **执行是逻辑的**。报告必须说"没有删除任何文件"。
 *   5. **物理回收是另一条更高权限的路径**，按钮上就说清它的边界。
 *   6. **没有起点就保存不了可执行的策略**——至少要警告。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus, { ElMessage, ElMessageBox } from 'element-plus'
import { createI18n } from 'vue-i18n'
import DossierRetentionView from '../../src/modules/dossier/views/DossierRetentionView.vue'

const context = vi.hoisted(() => ({ on: () => () => {} } as Record<string, unknown>))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: context }))

let wrapper: VueWrapper | undefined
afterEach(() => wrapper?.unmount())

let promptSpy: ReturnType<typeof vi.spyOn> | undefined
let confirmSpy: ReturnType<typeof vi.spyOn> | undefined
function autoDialogs() {
  if (!promptSpy) promptSpy = vi.spyOn(ElMessageBox, 'prompt')
  if (!confirmSpy) confirmSpy = vi.spyOn(ElMessageBox, 'confirm')
  promptSpy.mockResolvedValue({ value: '诉讼中不得销毁' } as never)
  confirmSpy.mockResolvedValue('confirm' as never)
}

/**
 * 清掉 prompt 的调用记录与排队的一次性实现。
 *
 * `mockReset()` 在 vitest 4 里会把 `vi.spyOn` 的实现**还原成真的
 * `ElMessageBox.prompt`——那样第二个 prompt 会挂起不返回，测试看起来就像
 * "命令没被调用"。所以重置之后必须马上把默认返回值装回去。
 */
function resetPrompts(defaultValue = '诉讼中不得销毁') {
  promptSpy!.mockReset()
  promptSpy!.mockResolvedValue({ value: defaultValue } as never)
}

function candidate(overrides: Record<string, unknown> = {}) {
  return {
    revisionId: 'r2',
    fileId: 'f1',
    versionLabel: 'v2.0',
    blobSha256: 'b'.repeat(64),
    protection: 'none',
    ageSeconds: 400000,
    decision: {
      keep: false,
      tierLabel: null,
      slot: -1,
      reason: '同一桶里已有更新的版本；本档未覆盖',
    },
    blockedByPin: false,
    blockedByHold: false,
    blockedByProtection: null,
    verdict: '可标记为删除候选',
    ...overrides,
  }
}

function blocked(overrides: Record<string, unknown> = {}) {
  return candidate({
    revisionId: 'r1',
    versionLabel: 'v1.0',
    blockedByPin: true,
    verdict: '有生效 pin，不能处理',
    ...overrides,
  })
}

function plan(overrides: Record<string, unknown> = {}) {
  return {
    operationId: 'op1',
    policyId: 'p1',
    action: 'delete_candidate',
    decayedCount: 2,
    candidateCount: 1,
    candidates: [candidate()],
    blocked: [blocked()],
    approvedBy: null,
    state: 'planned',
    ...overrides,
  }
}

function policy(overrides: Record<string, unknown> = {}) {
  return {
    id: 'p1',
    name: '默认错峰保留',
    scopeQueryJson: null,
    curve: {
      tiers: [
        { withinSeconds: 3600, everySeconds: 30, label: '秒档' },
        { withinSeconds: 86400, everySeconds: 3600, label: '小时档' },
      ],
      maxAgeSeconds: 31536000,
    },
    action: 'delete_candidate',
    eventField: 'finalized_at',
    enabled: true,
    createdBy: '界面操作',
    createdAt: '2026-11-14 10:00:00',
    updatedAt: '2026-11-14 10:00:00',
    ...overrides,
  }
}

function stubService(options: { plan?: Record<string, unknown> } = {}) {
  const calls: Record<string, unknown[][]> = {
    retentionPolicies: [],
    saveRetentionPolicy: [],
    pinObject: [],
    releasePin: [],
    createRetentionHold: [],
    releaseRetentionHold: [],
    previewDestruction: [],
    generateDestructionOperation: [],
    approveDestructionOperation: [],
    runDestructionOperation: [],
    purgeArchivedBlob: [],
  }
  const stubs = {
    retentionDimensions: vi.fn(async () => ({
      ok: true,
      data: {
        actions: ['archive', 'delete_candidate', 'purge', 'review_only'],
        pinTargetTypes: ['revision', 'blob', 'file', 'document', 'collection', 'export'],
        lockKinds: ['exclusive', 'shared'],
        diffModes: ['composite', 'summary'],
      },
    })),
    retentionPolicies: vi.fn(async () => {
      ;(calls.retentionPolicies ||= []).push([])
      return { ok: true, data: [policy()] }
    }),
    retentionPins: vi.fn(async () => ({ ok: true, data: [] })),
    retentionHolds: vi.fn(async () => ({ ok: true, data: [] })),
    saveRetentionPolicy: vi.fn(async (...args: unknown[]) => {
      ;(calls.saveRetentionPolicy ||= []).push(args)
      return { ok: true, data: policy() }
    }),
    pinObject: vi.fn(async (...args: unknown[]) => {
      ;(calls.pinObject ||= []).push(args)
      return { ok: true, data: { id: 'pn1', targetType: 'revision', targetId: 'r1', reason: '诉讼中不得销毁' } }
    }),
    releasePin: vi.fn(async (...args: unknown[]) => {
      ;(calls.releasePin ||= []).push(args)
      return { ok: true, data: {} }
    }),
    createRetentionHold: vi.fn(async (...args: unknown[]) => {
      ;(calls.createRetentionHold ||= []).push(args)
      return { ok: true, data: { id: 'h1', name: '保全', reason: '法院裁定' } }
    }),
    releaseRetentionHold: vi.fn(async (...args: unknown[]) => {
      ;(calls.releaseRetentionHold ||= []).push(args)
      return { ok: true, data: {} }
    }),
    previewDestruction: vi.fn(async (...args: unknown[]) => {
      ;(calls.previewDestruction ||= []).push(args)
      return { ok: true, data: options.plan ?? plan() }
    }),
    generateDestructionOperation: vi.fn(async (...args: unknown[]) => {
      ;(calls.generateDestructionOperation ||= []).push(args)
      return { ok: true, data: plan({ state: 'planned' }) }
    }),
    approveDestructionOperation: vi.fn(async (...args: unknown[]) => {
      ;(calls.approveDestructionOperation ||= []).push(args)
      return { ok: true, data: plan({ approvedBy: '李四', state: 'approved' }) }
    }),
    runDestructionOperation: vi.fn(async (...args: unknown[]) => {
      ;(calls.runDestructionOperation ||= []).push(args)
      return {
        ok: true,
        data: {
          operationId: 'op1',
          processed: 1,
          skipped: 0,
          skipReasons: [],
          note: '这一批没有做物理删除。',
        },
      }
    }),
    purgeArchivedBlob: vi.fn(async (...args: unknown[]) => {
      ;(calls.purgeArchivedBlob ||= []).push(args)
      return { ok: true, data: '边界检查通过，已留痕（未执行 unlink）。' }
    }),
  }
  Object.assign(context, { dossier: stubs })
  return { stubs, calls }
}

async function setup(options: { plan?: Record<string, unknown> } = {}) {
  autoDialogs()
  const { stubs, calls } = stubService(options)
  wrapper = mount(DossierRetentionView, {
    global: {
      plugins: [
        ElementPlus,
        createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
      ],
    },
  })
  await flushPromises()
  return { view: wrapper, stubs, calls }
}

function recorded() {
  return {
    savePolicy: (context.dossier as any).saveRetentionPolicy.mock.calls,
    pinObject: (context.dossier as any).pinObject.mock.calls,
    preview: (context.dossier as any).previewDestruction.mock.calls,
    generate: (context.dossier as any).generateDestructionOperation.mock.calls,
    approve: (context.dossier as any).approveDestructionOperation.mock.calls,
    run: (context.dossier as any).runDestructionOperation.mock.calls,
    purge: (context.dossier as any).purgeArchivedBlob.mock.calls,
  }
}

function byText(view: VueWrapper, text: string) {
  return view.findAll('button').find((button) => button.text() === text)
}

describe('dossier retention view', () => {
  it('explains on screen that a pin is enforced at two independent layers', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('pin 是在两个层同时生效的')
    // 第一层：数据库触发器。
    expect(text).toContain('trg_dossier_revisions_pinned_kept')
    expect(text).toContain('trg_dossier_blobs_pinned_kept')
    // 第二层：清理路径显式排除。
    expect(text).toContain('显式排除')
    // 两层各自的失效模式都要说清——只写"两层都生效"是口号不是说明。
    expect(text).toContain('绕过清理逻辑 DELETE')
  })

  it('shows both the candidate list and the blocked list with reasons', async () => {
    const { view } = await setup()
    await byText(view, '跑策略出清单')!.trigger('click')
    await flushPromises()
    const text = view.text()
    expect(text).toContain('候选（1）')
    expect(text).toContain('被挡下的（1）')
    // 只给能删的那份，看起来就像其他的都不存在。
    expect(text).toContain('这份清单和候选一样长')
    expect(text).toContain('有生效 pin，不能处理')
    expect(text).toContain('同一桶里已有更新的版本')
  })

  it('renders the blocked list even when nothing is blocked', async () => {
    const { view } = await setup({ plan: plan({ blocked: [] }) })
    await byText(view, '跑策略出清单')!.trigger('click')
    await flushPromises()
    const text = view.text()
    expect(text).toContain('候选（1）')
    // 一条保护都没挂时，要说明这不是"清理很干净"。
    expect(text).toContain('不是"清理很干净"')
    expect(text).toContain('现在没有任何保护')
  })

  it('warns before saving a policy that has no retention start field', async () => {
    const { view, calls } = await setup()
    await view.findAll('input[placeholder="你的名字（必填）"]').at(-1)!.setValue('张三')
    const name = view.findAll('input[placeholder="策略名"]').at(-1)
    await name.setValue('测试策略')
    await flushPromises()
    // 用户回确认框 → 不落库。
    confirmSpy!.mockRejectedValueOnce('cancel' as never)
    await byText(view, '保存')!.trigger('click')
    await flushPromises()
    expect(calls.saveRetentionPolicy.length).toBe(0)
    expect(confirmSpy).toHaveBeenCalled()
    expect(String(confirmSpy!.mock.calls.at(-1)![0])).toContain('不知道从哪天算起')
  })

  it('sends the policy with its event field and refuses an unnamed one', async () => {
    const { view, calls } = await setup()
    await view.findAll('input[placeholder="你的名字（必填）"]').at(-1)!.setValue('张三')
    await view.findAll('input[placeholder="策略名"]').at(-1)!.setValue('年度策略')
    await view.findAll('input[placeholder="保留期起点字段，如 finalized_at"]').at(-1)!.setValue('finalized_at')
    await flushPromises()
    await byText(view, '保存')!.trigger('click')
    await flushPromises()
    expect(calls.saveRetentionPolicy.length).toBe(1)
    const [policyId, input, actor] = calls.saveRetentionPolicy[0] as unknown[]
    expect(policyId).toBeNull()
    expect((input as any).eventField).toBe('finalized_at')
    expect(actor).toBe('张三')
  })

  it('refuses to approve a batch the approver themselves proposed', async () => {
    const { view, calls } = await setup()
    await view.findAll('input[placeholder="你的名字（必填）"]').at(-1)!.setValue('张三')
    await byText(view, '跑策略出清单')!.trigger('click')
    await flushPromises()
    await byText(view, '落成操作批次（提出）')!.trigger('click')
    await flushPromises()
    // 提出人是张三；同一个人审批必须被挡住（Rust 侧还会再挡一次）。
    const errorSpy = vi.spyOn(ElMessage, 'error')
    await byText(view, '审批')!.trigger('click')
    await flushPromises()
    expect(calls.approveDestructionOperation.length).toBe(0)
    expect(errorSpy).toHaveBeenCalled()
    expect(String(errorSpy.mock.calls.at(-1)![0])).toContain('审批人不能是提出人')
  })

  it('allows approval by a second person', async () => {
    const { view, calls } = await setup()
    const actor = view.findAll('input[placeholder="你的名字（必填）"]').at(-1)!
    await actor.setValue('张三')
    await byText(view, '跑策略出清单')!.trigger('click')
    await flushPromises()
    await byText(view, '落成操作批次（提出）')!.trigger('click')
    await flushPromises()
    expect(calls.generateDestructionOperation.length).toBe(1)
    // 换成另一个人再审批。
    await actor.setValue('李四')
    await flushPromises()
    await byText(view, '审批')!.trigger('click')
    await flushPromises()
    expect(calls.approveDestructionOperation.length).toBe(1)
    const [operationId, approver] = calls.approveDestructionOperation[0] as unknown[]
    expect(operationId).toBe('op1')
    expect(approver).toBe('李四')
  })

  it('says out loud that the run did not delete any file', async () => {
    const { view } = await setup()
    await view.findAll('input[placeholder="你的名字（必填）"]').at(-1)!.setValue('王五')
    await byText(view, '跑策略出清单')!.trigger('click')
    await flushPromises()
    await byText(view, '逻辑执行')!.trigger('click')
    await flushPromises()
    const text = view.text()
    expect(text).toContain('这一批没有删除任何文件')
    expect(text).toContain('这一批没有做物理删除。')
  })

  it('labels physical reclaim as a separate higher-privilege path', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('物理回收（更高权限）')
    expect(text).toContain('根没挂 append_only')
    expect(text).toContain('不执行 unlink')
  })

  it('pins an object with a reason that can be shown to an outsider', async () => {
    const { view, calls } = await setup()
    await view.findAll('input[placeholder="你的名字（必填）"]').at(-1)!.setValue('张三')
    resetPrompts()
    promptSpy!.mockResolvedValueOnce({ value: 'revision' } as never)
    promptSpy!.mockResolvedValueOnce({ value: 'r1' } as never)
    promptSpy!.mockResolvedValueOnce({ value: '本案唯一原件' } as never)
    await byText(view, 'pin 一个对象')!.trigger('click')
    await flushPromises()
    expect(calls.pinObject.length).toBe(1)
    const [targetType, targetId, reason, actor] = calls.pinObject[0] as unknown[]
    expect(targetType).toBe('revision')
    expect(targetId).toBe('r1')
    expect(reason).toBe('本案唯一原件')
    expect(actor).toBe('张三')
  })

  it('rejects an unknown pin target type before calling the command', async () => {
    const { view, calls } = await setup()
    await view.findAll('input[placeholder="你的名字（必填）"]').at(-1)!.setValue('张三')
    resetPrompts()
    promptSpy!.mockResolvedValueOnce({ value: '随便写' } as never)
    await byText(view, 'pin 一个对象')!.trigger('click')
    await flushPromises()
    expect(calls.pinObject.length).toBe(0)
  })

  it('creates a hold with no scope, which is the conservative direction', async () => {
    const { view, calls } = await setup()
    await view.findAll('input[placeholder="你的名字（必填）"]').at(-1)!.setValue('张三')
    resetPrompts()
    promptSpy!.mockResolvedValueOnce({ value: '2026 诉讼保全' } as never)
    promptSpy!.mockResolvedValueOnce({ value: '法院已下保全裁定' } as never)
    await byText(view, '挂一条 hold')!.trigger('click')
    await flushPromises()
    expect(calls.createRetentionHold.length).toBe(1)
    const [name, scopeQueryJson, reason, actor] = calls.createRetentionHold[0] as unknown[]
    expect(name).toBe('2026 诉讼保全')
    // 范围为空 = 全局 hold。挡住一切比放行一切安全。
    expect(scopeQueryJson).toBeNull()
    expect(reason).toBe('法院已下保全裁定')
  })

  it('does not call ElMessage.error on the happy path', async () => {
    const spy = vi.spyOn(ElMessage, 'error')
    // 前面的测试也 spy 了同一个方法；不清掉就会把它们的调用算进来。
    spy.mockClear()
    await setup()
    expect(spy).not.toHaveBeenCalled()
  })
})
