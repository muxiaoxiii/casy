// @vitest-environment jsdom
/**
 * 文件锁界面（M2.4）
 *
 * 守住的边界（与 Rust 侧 `dossier/locking.rs` 一致，逐条有对应 Rust 测试）：
 *   1. **绝不做无超时的锁**。界面上要有这句，还要有 TTL 上下限——
 *      持有人离职/宕机之后，没有超时的锁没有任何机制能救。
 *   2. **读取失败不能看起来像「没有锁」**。空列表和失败是两回事，
 *      失败必须是一条显眼的错误。
 *   3. **取锁必须知道「谁」**。holder 为空就是「谁在改什么」里的「谁」丢了。
 *   4. **强制解锁要理由 + 一条操作批次**，界面把这两个 prompt 都要出来，
 *      并且把权限边界写在界面上（这里没有角色表，这是近似）。
 *   5. **锁状态那句话是给第二个人的**：谁持着、还有多久。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus, { ElMessage, ElMessageBox } from 'element-plus'
import { createI18n } from 'vue-i18n'
import DossierLocksView from '../../src/modules/dossier/views/DossierLocksView.vue'

const context = vi.hoisted(() => ({ on: () => () => {} } as Record<string, unknown>))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: context }))

let wrapper: VueWrapper | undefined
afterEach(() => wrapper?.unmount())

let promptSpy: ReturnType<typeof vi.spyOn> | undefined
function autoDialogs() {
  if (!promptSpy) promptSpy = vi.spyOn(ElMessageBox, 'prompt')
  promptSpy.mockResolvedValue({ value: '持有人已离职，设备交回' } as never)
}

/**
 * 清掉 prompt 的调用记录与排队的一次性实现。
 *
 * `mockReset()` 在 vitest 4 里会把 `vi.spyOn` 的实现**还原成真的
 * `ElMessageBox.prompt`——那样第二个 prompt 会挂起不返回，测试看起来就像
 * "命令没被调用"。所以重置之后必须马上把默认返回值装回去。
 */
function resetPrompts(defaultValue = '持有人已离职，设备交回') {
  promptSpy!.mockReset()
  promptSpy!.mockResolvedValue({ value: defaultValue } as never)
}

function lock(overrides: Record<string, unknown> = {}) {
  return {
    id: 'lk1',
    fileId: 'f1',
    fileName: '权利要求书.docx',
    relativePath: '甲案/权利要求书.docx',
    rootId: 'rt1',
    holder: '张三',
    lockKind: 'exclusive',
    ttlSeconds: 1800,
    acquiredAt: '2026-11-14 10:00:00',
    expiresAt: '2026-11-14 10:30:00',
    releasedAt: null,
    releasedBy: null,
    forcedBy: null,
    forcedReason: null,
    operationId: null,
    note: '改权利要求',
    ...overrides,
  }
}

function stubService(locks: Record<string, unknown>[] = [lock()]) {
  const calls: Record<string, unknown[][]> = {
    locks: [],
    lockStatus: [],
    lockPolicy: [],
    acquireLock: [],
    releaseLock: [],
    forceReleaseLock: [],
    forceReleaseByHolder: [],
  }
  const stubs = {
    retentionDimensions: vi.fn(async () => ({
      ok: true,
      data: {
        actions: ['archive', 'delete_candidate', 'purge', 'review_only'],
        pinTargetTypes: ['revision', 'blob', 'file'],
        lockKinds: ['exclusive', 'shared'],
        minTtlSeconds: 30,
        maxTtlSeconds: 86400,
        defaultTtlSeconds: 1800,
        diffModes: ['composite', 'summary'],
      },
    })),
    locks: vi.fn(async (query: unknown) => {
      ;(calls.locks ||= []).push([query])
      return { ok: true, data: locks }
    }),
    lockStatus: vi.fn(async (fileId: string) => {
      ;(calls.lockStatus ||= []).push([fileId])
      return {
        ok: true,
        data: { locked: true, message: '张三 持着，还有 1800 秒到期。', lock: lock() },
      }
    }),
    lockPolicy: vi.fn(async (fileId: string) => {
      ;(calls.lockPolicy ||= []).push([fileId])
      return {
        ok: true,
        data: {
          fileId,
          extension: 'docx',
          defaultKind: 'exclusive',
          reason: 'docx 是二进制资产，两个人同时写会互相覆盖。',
        },
      }
    }),
    acquireLock: vi.fn(async (input: unknown) => {
      ;(calls.acquireLock ||= []).push([input])
      return { ok: true, data: lock() }
    }),
    releaseLock: vi.fn(async (lockId: string, holder: string) => {
      ;(calls.releaseLock ||= []).push([lockId, holder])
      return { ok: true, data: lock({ releasedAt: '2026-11-14 10:20:00' }) }
    }),
    forceReleaseLock: vi.fn(async (...args: unknown[]) => {
      ;(calls.forceReleaseLock ||= []).push(args)
      return { ok: true, data: lock({ releasedAt: '2026-11-14 10:20:00', forcedBy: '李四' }) }
    }),
    forceReleaseByHolder: vi.fn(async (...args: unknown[]) => {
      ;(calls.forceReleaseByHolder ||= []).push(args)
      return { ok: true, data: { released: 2, skipped: 0, reasons: [] } }
    }),
    expiringLocks: vi.fn(async () => ({ ok: true, data: [] })),
  }
  Object.assign(context, { dossier: stubs })
  return { stubs, calls }
}

async function setup(locks: Record<string, unknown>[] = [lock()]) {
  autoDialogs()
  const { stubs, calls } = stubService(locks)
  wrapper = mount(DossierLocksView, {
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
    locks: (context.dossier as any).locks.mock.calls,
    acquire: (context.dossier as any).acquireLock.mock.calls,
    release: (context.dossier as any).releaseLock.mock.calls,
    forceReleaseOne: (context.dossier as any).forceReleaseLock.mock.calls,
    forceReleaseByHolder: (context.dossier as any).forceReleaseByHolder.mock.calls,
  }
}

describe('dossier locks view', () => {
  it('states the no-permanent-lock rule and the TTL bounds on screen', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('绝不做无超时的锁')
    // 上下限来自后端，界面必须显示，而不是写死在文案里。
    expect(text).toContain('30')
    expect(text).toContain('86400')
    expect(text).toContain('1800')
  })

  it('shows a read failure as an error rather than as an empty lock list', async () => {
    autoDialogs()
    const stubs = {
      retentionDimensions: vi.fn(async () => ({ ok: true, data: {} })),
      locks: vi.fn(async () => ({ ok: false, error: '数据库已锁' })),
    }
    Object.assign(context, { dossier: stubs })
    wrapper = mount(DossierLocksView, {
      global: {
        plugins: [
          ElementPlus,
          createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
        ],
      },
    })
    await flushPromises()
    const text = wrapper.text()
    expect(text).toContain('数据库已锁')
    // 这句话是重点：空列表不是"查过了，没有锁"。
    expect(text).toContain('不是「查过了，没有锁」')
  })

  it('refuses to take a lock without a holder', async () => {
    const { view, calls } = await setup()
    await view.findAll('input[placeholder="file id"]').at(-1)!.setValue('f1')
    await flushPromises()
    await view.findAll('button').find((button) => button.text() === '取锁')!.trigger('click')
    await flushPromises()
    expect(calls.acquireLock.length).toBe(0)
  })

  it('asks for a TTL and rejects a non-positive one', async () => {
    const { view, calls } = await setup()
    const holder = view.findAll('input[placeholder="持锁人（你）"]').at(-1)
    await holder.setValue('张三')
    await view.findAll('input[placeholder="file id"]').at(-1)!.setValue('f1')
    await flushPromises()

    promptSpy!.mockResolvedValueOnce({ value: '0' } as never)
    await view.findAll('button').find((button) => button.text() === '取锁')!.trigger('click')
    await flushPromises()
    expect(calls.acquireLock.length).toBe(0)

    promptSpy!.mockResolvedValueOnce({ value: '1800' } as never)
    await view.findAll('button').find((button) => button.text() === '取锁')!.trigger('click')
    await flushPromises()
    expect(calls.acquireLock.length).toBe(1)
    // 界面上不做 TTL 上下限的第二道判断：那是 Rust 侧的权威。
    expect((calls.acquireLock[0][0] as any).ttlSeconds).toBe(1800)
  })

  it('asks for a reason and an operation id before force-releasing', async () => {
    const { view, calls } = await setup()
    resetPrompts()
    promptSpy!.mockResolvedValueOnce({ value: '持有人已离职，设备交回' } as never)
    promptSpy!.mockResolvedValueOnce({ value: 'op-2026-11-14-01' } as never)
    await view.findAll('button').find((button) => button.text() === '强制解锁')!.trigger('click')
    await flushPromises()
    // 两个 prompt：先理由，后操作批次。少任何一个就不该调命令。
    expect(promptSpy!.mock.calls.length).toBe(2)
    expect(calls.forceReleaseLock.length).toBe(1)
    const [lockId, actor, reason, operationId] = calls.forceReleaseLock[0] as unknown[]
    expect(lockId).toBe('lk1')
    expect(reason).toBe('持有人已离职，设备交回')
    // 操作批次必须和理由分开要出来——同一个输入框里塞两个东西就会漏。
    expect(operationId).toBe('op-2026-11-14-01')
    expect(String(promptSpy!.mock.calls[0][0])).toContain('必须写理由')
  })

  it('does not force-release when the operation id prompt is cancelled', async () => {
    const { view, calls } = await setup()
    resetPrompts()
    promptSpy!.mockResolvedValueOnce({ value: '持有人已离职' } as never)
    // 第二个 prompt 取消（prompt 被拒绝时抛 catch）→ 直接返回，不调命令。
    promptSpy!.mockRejectedValueOnce('cancel' as never)
    await view.findAll('button').find((button) => button.text() === '强制解锁')!.trigger('click')
    await flushPromises()
    expect(calls.forceReleaseLock.length).toBe(0)
  })

  it('explains on screen that the permission boundary is an approximation', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('强制解锁的权限边界')
    expect(text).toContain('批次的当事人不能是持锁人本人')
    // 没有角色表这一点必须说清，否则用户会以为"管理员"是个已实现的角色。
    expect(text).toContain('没有角色表')
    expect(text).toContain('近似')
  })

  it('shows the lock status as a message addressed to the second person', async () => {
    const { view } = await setup()
    await view.findAll('input[placeholder="file id"]').at(-1)!.setValue('f1')
    await flushPromises()
    await view.findAll('button').find((button) => button.text() === '看锁状态')!.trigger('click')
    await flushPromises()
    const text = view.text()
    expect(text).toContain('这个文件现在被锁着')
    expect(text).toContain('张三 持着，还有 1800 秒到期。')
    // 按扩展名的策略也要说清：为什么这个文件默认要锁。
    expect(text).toContain('docx 是二进制资产')
  })

  it('does not call ElMessage.error on the happy path', async () => {
    const spy = vi.spyOn(ElMessage, 'error')
    await setup()
    expect(spy).not.toHaveBeenCalled()
  })
})
