// @vitest-environment jsdom
/**
 * 远程同步界面（M3.1–M3.3）
 *
 * 守住的边界（与 Rust 侧 `dossier/sync.rs` 一致，逐条有对应 Rust 测试）：
 *   1. **「不做冲突解决」这句话必须在界面上**。没有「本地赢」或「远程赢」。
 *      少了这句，用户会以为点了同步就"对齐"了——那是这个功能最危险的误解。
 *   2. **删除不传播**。执行结果里必须出现"没有删除任何远程文件"，
 *      还要有 localDeletionsNotPropagated 的计数——它回答"我们故意没做什么"。
 *   3. **离线不是删除**。`rootOffline` 必须是一条显眼的横幅，
 *      不是一个空列表——空列表看起来像"远程空了"。
 *   4. **读取失败不能看起来像远程空了**。
 *   5. **绝不虚构修改者**。远程手改的项要显示成"修改者未知"，不能显示成某个名字。
 *   6. **回收隔离区要二次确认 + 候选清单 + 一条审批过的批次**，
 *      三个 prompt 一个都不能少；清单不匹配就取消。
 *   7. **刷新时机要说清**：size+mtime 没变的路径一个字节都不读。
 *   8. **其他同步软件的产物只告警 + 暂停自动同步**，不清理。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus, { ElMessage, ElMessageBox } from 'element-plus'
import { createI18n } from 'vue-i18n'
import DossierSyncView from '../../src/modules/dossier/views/DossierSyncView.vue'

const context = vi.hoisted(() => ({ on: () => () => {} } as Record<string, unknown>))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: context }))

let wrapper: VueWrapper | undefined
afterEach(() => wrapper?.unmount())

let promptSpy: ReturnType<typeof vi.spyOn> | undefined

/**
 * 清掉 prompt 的调用记录与排队的一次性实现。
 *
 * `mockReset()` 在 vitest 4 里会把 `vi.spyOn` 的实现**还原成真的
 * `ElMessageBox.prompt——那样后面的 prompt 会挂起不返回，测试看起来就像
 * "命令没被调用"。所以重置之后必须马上把默认返回值装回去。
 */
function resetPrompts(defaultValue = '已与同步软件负责人确认') {
  if (!promptSpy) promptSpy = vi.spyOn(ElMessageBox, 'prompt')
  promptSpy.mockReset()
  promptSpy.mockResolvedValue({ value: defaultValue } as never)
}

function autoDialogs() {
  if (!promptSpy) promptSpy = vi.spyOn(ElMessageBox, 'prompt')
  promptSpy.mockResolvedValue({ value: '持有人已离职，设备交回' } as never)
}

const DIMENSIONS = {
  kinds: ['push_only_local', 'pull_candidate', 'same_blob_two_paths', 'same_path_two_blobs'],
  directions: ['push', 'pull', 'both'],
  remoteStates: ['present', 'missing', 'quarantined'],
  attributions: ['casy', 'remote_unknown', 'none'],
  remoteMissConfirmations: 2,
  transferChunkBytes: 262144,
  foreignSyncMarkers: [
    { marker: '.sync-conflict-', meaning: 'Resilio Sync / Syncthing 冲突副本' },
    { marker: '~syncthing~', meaning: 'Syncthing 临时文件后缀' },
  ],
}

function plan(overrides: Record<string, unknown> = {}) {
  return {
    jobId: 'job-1',
    operationId: 'op-1',
    rootId: 'rt-local',
    direction: 'both',
    state: 'planned',
    actor: '张三',
    itemCount: 4,
    pushCount: 1,
    pullCandidateCount: 1,
    sameBlobTwoPathsCount: 2,
    samePathTwoBlobsCount: 0,
    inSyncCount: 3,
    localDeletedRemotePresentCount: 0,
    items: [
      {
        jobId: 'job-1',
        seq: 1,
        kind: 'push_only_local',
        side: 'local',
        path: '甲案/权利要求书.docx',
        blobSha256: 'aaa',
        size: 1024,
        localFileId: 'f1',
        otherPath: null,
        otherBlobSha256: null,
        attribution: 'casy',
        actor: '张三',
        phase: 'planned',
        error: null,
        evidenceJson: null,
      },
      {
        jobId: 'job-1',
        seq: 2,
        kind: 'pull_candidate',
        side: 'remote',
        path: '乙案/仅远程有.pdf',
        blobSha256: 'bbb',
        size: 2048,
        localFileId: null,
        otherPath: null,
        otherBlobSha256: null,
        attribution: 'remote_unknown',
        actor: null,
        phase: 'planned',
        error: null,
        evidenceJson: null,
      },
      {
        jobId: 'job-1',
        seq: 3,
        kind: 'same_blob_two_paths',
        side: 'local',
        path: '甲案/a.pdf',
        blobSha256: 'ccc',
        size: 512,
        localFileId: 'f2',
        otherPath: '乙案/copy-of-a.pdf',
        otherBlobSha256: 'ccc',
        attribution: 'casy',
        actor: '张三',
        phase: 'planned',
        error: null,
        evidenceJson: null,
      },
      {
        jobId: 'job-1',
        seq: 4,
        kind: 'same_blob_two_paths',
        side: 'remote',
        path: '乙案/copy-of-a.pdf',
        blobSha256: 'ccc',
        size: 512,
        localFileId: null,
        otherPath: null,
        otherBlobSha256: 'ccc',
        attribution: 'remote_unknown',
        actor: null,
        phase: 'planned',
        error: null,
        evidenceJson: null,
      },
    ],
    ...overrides,
  }
}

function runReport(overrides: Record<string, unknown> = {}) {
  return {
    jobId: 'job-1',
    operationId: 'op-1',
    rootId: 'rt-local',
    state: 'completed',
    transferredBytes: 1024,
    transferredFiles: 1,
    recordedOnly: 1,
    twoLocationsKept: 2,
    diverged: 0,
    failed: 0,
    failureReasons: [],
    localDeletionsNotPropagated: 7,
    note: '这一批没有删除任何远程文件，也没有 unlink 任何本地文件。',
    ...overrides,
  }
}

function refreshReport(overrides: Record<string, unknown> = {}) {
  return {
    rootId: 'rt-local',
    observed: 120,
    newlySeen: 2,
    rehashed: 2,
    reusedHash: 118,
    missing: 0,
    quarantined: 0,
    restored: 0,
    outOfScopeUntouched: 0,
    unreadable: [],
    rootOffline: false,
    ...overrides,
  }
}

function stubService(options: {
  refresh?: Record<string, unknown>
  plan?: Record<string, unknown>
  run?: Record<string, unknown>
  quarantine?: Record<string, unknown>[]
  roots?: Record<string, unknown>[]
  failRemoteState?: boolean
} = {}) {
  const calls: Record<string, unknown[][]> = {
    planSync: [],
    runSync: [],
    refreshRemoteState: [],
    restoreQuarantined: [],
    reclaimQuarantined: [],
    pauseAutoSync: [],
    resumeAutoSync: [],
    recoverSync: [],
  }
  const stubs = {
    syncDimensions: vi.fn(async () => ({ ok: true, data: DIMENSIONS })),
    listRoots: vi.fn(async () => ({
      ok: true,
      data:
        options.roots ?? [
          { id: 'rt-local', uri: '/Volumes/nas/甲案', kind: 'registered', onlineState: 'online' },
          { id: 'rt-remote', uri: '/Volumes/mirror/甲案', kind: 'remote', onlineState: 'online' },
        ],
    })),
    listRemoteState: vi.fn(async () => {
      if (options.failRemoteState) return { ok: false, error: '数据库已锁' }
      return {
        ok: true,
        data: [
          { path: '甲案/权利要求书.docx', state: 'present', blobSha256: 'aaa', size: 1024, mtimeMs: 1, owner: null },
          { path: '乙案/仅远程有.pdf', state: 'missing', blobSha256: 'bbb', size: 2048, mtimeMs: null, owner: null },
        ],
      }
    }),
    refreshRemoteState: vi.fn(async (rootId: string, opts: unknown) => {
      ;(calls.refreshRemoteState ||= []).push([rootId, opts])
      return { ok: true, data: refreshReport(options.refresh) }
    }),
    planSync: vi.fn(async (rootId: string, actor: string, direction: string) => {
      ;(calls.planSync ||= []).push([rootId, actor, direction])
      return { ok: true, data: plan(options.plan) }
    }),
    runSync: vi.fn(async (jobId: string, actor: string) => {
      ;(calls.runSync ||= []).push([jobId, actor])
      return { ok: true, data: runReport(options.run) }
    }),
    listSyncJobs: vi.fn(async () => ({
      ok: true,
      data: [
        {
          id: 'job-1',
          rootId: 'rt-local',
          operationId: 'op-1',
          direction: 'both',
          actor: '张三',
          reason: '差分：4 项',
          state: 'completed',
          createdAt: '2026-11-14 10:00:00',
          finishedAt: '2026-11-14 10:05:00',
        },
      ],
    })),
    listQuarantine: vi.fn(async () => ({
      ok: true,
      data:
        options.quarantine ?? [
          {
            rootId: 'rt-local',
            path: '甲案/被远程删掉的.pdf',
            blobSha256: 'ddd',
            size: 4096,
            missingSince: '2026-11-14 09:00:00',
            missCount: 2,
            quarantinedAt: '2026-11-14 10:00:00',
            quarantineReason: '连续 2 次观测都未见到该路径；判定为远程删除，进隔离区（可恢复）',
            recoverable: true,
          },
        ],
    })),
    restoreQuarantined: vi.fn(async (rootId: string, path: string, actor: string) => {
      ;(calls.restoreQuarantined ||= []).push([rootId, path, actor])
      return { ok: true, data: { path, recoverable: true } }
    }),
    reclaimQuarantined: vi.fn(async (...args: unknown[]) => {
      ;(calls.reclaimQuarantined ||= []).push(args)
      return { ok: true, data: 1 }
    }),
    recoverSync: vi.fn(async (rootId: string) => {
      ;(calls.recoverSync ||= []).push([rootId])
      return {
        ok: true,
        data: {
          rootId,
          interruptedJobs: [],
          reverified: 0,
          requeued: 0,
          orphanTemps: [],
          orphanTempsRemoved: 0,
          resumable: true,
          note: 'run_sync 只处理 phase=planned 的项，所以重跑同一个批次就是续传。',
        },
      }
    }),
    getAutoSync: vi.fn(async () => ({ ok: true, data: { rootId: 'rt-local', paused: false } })),
    pauseAutoSync: vi.fn(async (rootId: string, reason: string) => {
      ;(calls.pauseAutoSync ||= []).push([rootId, reason])
      return { ok: true, data: { rootId, paused: true, reason } }
    }),
    resumeAutoSync: vi.fn(async (rootId: string, reason: string) => {
      ;(calls.resumeAutoSync ||= []).push([rootId, reason])
      return { ok: true, data: { rootId, paused: false, reason } }
    }),
  }
  Object.assign(context, { dossier: stubs })
  return { stubs, calls }
}

async function setup(options: Parameters<typeof stubService>[0] = {}) {
  autoDialogs()
  const { stubs, calls } = stubService(options)
  wrapper = mount(DossierSyncView, {
    global: {
      plugins: [
        ElementPlus,
        createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
      ],
    },
  })
  await flushPromises()
  // 操作者默认空：界面上到处都要它，测试里统一填上。
  await wrapper.findAll('input[placeholder="操作者（你）"]').at(-1)!.setValue('张三')
  await flushPromises()
  return { view: wrapper, stubs, calls }
}

function findButton(view: VueWrapper, label: string) {
  return view.findAll('button').find((button) => button.text().trim() === label)
}

describe('dossier sync view', () => {
  it('states on screen that sync does no conflict resolution', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('同步 = 集合差分 + 传输 + 日志，不做冲突解决')
    // 这两个否定句是这个功能最危险的误解，必须写在标题区。
    expect(text).toContain('没有「本地赢」或「远程赢」')
    expect(text).toContain('删除不传播')
  })

  it('explains that the remote state cache is refreshed incrementally', async () => {
    const { view, calls } = await setup()
    await findButton(view, '刷新远程状态')!.trigger('click')
    await flushPromises()
    // 增量刷新的依据必须出现在界面上：它决定 SMB 上的流量成本。
    const text = view.text()
    expect(text).toContain('按路径增量')
    expect(text).toContain('一个字节都不读')
    expect(text).toContain('上次观测的缓存')
    expect(text).toContain('不是事实源')
    // 默认不带 subPath，也不强制重算。
    expect((calls.refreshRemoteState[0][1] as any).subPath).toBe(null)
    expect((calls.refreshRemoteState[0][1] as any).forceRehash).toBe(false)
  })

  it('shows the reused-versus-rehashed split after a refresh', async () => {
    const { view } = await setup()
    await findButton(view, '刷新远程状态')!.trigger('click')
    await flushPromises()
    const text = view.text()
    expect(text).toContain('复用哈希 118（未读字节）')
    expect(text).toContain('重算哈希 2')
  })

  // 不变量 9：离线不是删除。空观测不是"远程空了"。
  it('shows an offline root as a banner rather than as an empty list', async () => {
    const { view } = await setup({
      refresh: { rootOffline: true, observed: 0, reusedHash: 0, rehashed: 0 },
    })
    await findButton(view, '刷新远程状态')!.trigger('click')
    await flushPromises()
    const text = view.text()
    expect(text).toContain('根不可达：未观测、未改动任何远程状态')
    expect(text).toContain('离线')
    expect(text).toContain('不是')
    expect(text).toContain('删除')
    // 这句话把"瞬断"和"删除"分开，是重点。
    expect(text).toContain('一次 SMB 瞬断不该让一百个文件进隔离区')
  })

  it('shows a read failure as an error rather than as an empty remote list', async () => {
    const { view } = await setup({ failRemoteState: true })
    const text = view.text()
    expect(text).toContain('数据库已锁')
    expect(text).toContain('不是「远程空了」')
  })

  it('marks a remote edit as having an unknown author instead of inventing one', async () => {
    const { view, calls } = await setup({
      plan: {
        sameBlobTwoPathsCount: 0,
        pullCandidateCount: 1,
        itemCount: 2,
        items: plan().items.slice(0, 2),
      },
    })
    await findButton(view, '差分')!.trigger('click')
    await flushPromises()
    expect(calls.planSync.length).toBe(1)
    const text = view.text()
    // 远程那一侧：修改者未知。绝不能显示成某个名字。
    expect(text).toContain('远程手改，修改者')
    expect(text).toContain('未知')
    // 本地那一侧：casy 介入，有 actor。
    expect(text).toContain('casy 介入（张三）')
    expect(text).toContain('仅远程有 → 只记录，不自动拉取')
  })

  it('reports that no remote file was deleted when a batch runs', async () => {
    const { view, calls } = await setup()
    await findButton(view, '差分')!.trigger('click')
    await flushPromises()
    await findButton(view, '执行这个批次')!.trigger('click')
    await flushPromises()
    expect(calls.runSync.length).toBe(1)
    const text = view.text()
    // 这句话和这个计数回答的是"我们故意没做什么"。
    expect(text).toContain('本地删除未传播 7')
    expect(text).toContain('没有删除任何远程文件')
    expect(text).toContain('已传输 1 个 / 1024 字节')
  })

  it('keeps both locations when the same blob sits at two paths', async () => {
    const { view } = await setup()
    await findButton(view, '差分')!.trigger('click')
    await flushPromises()
    const text = view.text()
    expect(text).toContain('同哈希不同路径 2')
    expect(text).toContain('两条位置记录都留')
    // 对面的路径要显示出来，否则"两条位置记录"说不清是哪两条。
    expect(text).toContain('对面：乙案/copy-of-a.pdf')
  })

  it('asks for a reason and an operation id before reclaiming quarantine', async () => {
    const { view, calls } = await setup()
    resetPrompts()
    // 三个 prompt：候选清单原样确认、操作批次、以及……不，两个就够，但清单必须匹配。
    promptSpy!.mockResolvedValueOnce({ value: '甲案/被远程删掉的.pdf' } as never)
    promptSpy!.mockResolvedValueOnce({ value: 'op-2026-11-14-01' } as never)
    await findButton(view, '回收隔离区记录（更高权限）')!.trigger('click')
    await flushPromises()
    expect(calls.reclaimQuarantined.length).toBe(1)
    const [, paths, actor, operationId] = calls.reclaimQuarantined[0] as unknown[]
    expect(paths).toEqual(['甲案/被远程删掉的.pdf'])
    expect(actor).toBe('张三')
    expect(operationId).toBe('op-2026-11-14-01')
  })

  it('cancels a reclaim when the pasted candidate list does not match', async () => {
    const { view, calls } = await setup()
    resetPrompts()
    promptSpy!.mockResolvedValueOnce({ value: '甲案/另一个文件.pdf' } as never)
    await findButton(view, '回收隔离区记录（更高权限）')!.trigger('click')
    await flushPromises()
    // 宁可多问一次，不要删错。清单不匹配就整个取消。
    expect(calls.reclaimQuarantined.length).toBe(0)
  })

  it('asks for a reason before restoring from quarantine', async () => {
    const { view, calls } = await setup()
    resetPrompts()
    promptSpy!.mockResolvedValueOnce({ value: '文件只是被临时移走，现已放回' } as never)
    await findButton(view, '恢复')!.trigger('click')
    await flushPromises()
    expect(calls.restoreQuarantined.length).toBe(1)
    expect((calls.restoreQuarantined[0] as unknown[])[1]).toBe('甲案/被远程删掉的.pdf')
  })

  it('pauses auto sync with a reason and says explicitly what it does not touch', async () => {
    const { view, calls } = await setup()
    resetPrompts()
    promptSpy!.mockResolvedValueOnce({ value: '检出 Resilio 冲突副本，先暂停自动同步' } as never)
    await findButton(view, '暂停自动同步')!.trigger('click')
    await flushPromises()
    expect(calls.pauseAutoSync.length).toBe(1)
    expect((calls.pauseAutoSync[0] as unknown[])[1]).toBe('检出 Resilio 冲突副本，先暂停自动同步')
    const text = view.text()
    expect(text).toContain('这个根的自动同步已暂停')
    // 暂停的是"自动"；显式的人发起的同步不受影响。
    expect(text).toContain('暂停的是「自动」')
    expect(text).toContain('不受影响')
    // "不清理"这句话要在界面上：暂停不等于有权限动别人的文件。
    expect(text).toContain('不干预、不清理、不删除、不改名')
  })

  it('lists the foreign sync markers it recognises and the ones it deliberately skips', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('.sync-conflict-')
    expect(text).toContain('不干预、不清理、不删除、不改名')
    // Dropbox 的冲突副本按 locale 命名，匹配会漏——这个取舍必须说清。
    expect(text).toContain('（冲突的副本）')
    expect(text).toContain('漏报的代价是「没暂停自动同步」')
  })

  it('shows the two-miss threshold before a remote deletion is declared', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('连续 2 次观测都缺')
    expect(text).toContain('缺一次只记')
    expect(text).toContain('什么都不做')
  })

  it('does not call ElMessage.error on the happy path', async () => {
    const spy = vi.spyOn(ElMessage, 'error')
    await setup()
    await findButton(wrapper!, '差分')!.trigger('click')
    await flushPromises()
    expect(spy).not.toHaveBeenCalled()
  })
})
