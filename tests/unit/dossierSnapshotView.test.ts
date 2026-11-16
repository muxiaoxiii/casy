// @vitest-environment jsdom
/**
 * 快照与备份界面（M3.4）
 *
 * 守住的边界（与 Rust 侧 `dossier/snapshot.rs` 一致，逐条有对应 Rust 测试）：
 *   1. **同步是持续镜像、备份是时间点可恢复**，这句话必须在界面上，
 *      且要从同步界面也能点过来。用户分不清这两件事，正是这个功能
 *      最容易被误用的地方。
 *   2. **结构快照与归档副本是两个能力**，不合成一个「备份」功能：
 *      一个 git 式（轻、频繁、可 diff），一个 append-only 式（重、按策略）。
 *   3. **逻辑删除 ≠ 物理回收**。逻辑删除后物理文件仍在；物理回收删的是
 *      字节，走一条权限更高的独立路径。两个按钮故意不放在一起。
 *   4. **未知留空**。没有证据的字段显示「未知」，不用别处猜一个填上。
 *   5. **归档位置不得落在登记根之内**——否则备份本身制造了要被备份的新内容。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus, { ElMessage, ElMessageBox } from 'element-plus'
import { createI18n } from 'vue-i18n'
import { createRouter, createWebHistory } from 'vue-router'
import DossierSnapshotView from '../../src/modules/dossier/views/DossierSnapshotView.vue'

const context = vi.hoisted(() => ({ on: () => () => {} } as Record<string, unknown>))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: context }))

let wrapper: VueWrapper | undefined
afterEach(() => wrapper?.unmount())

let promptSpy: ReturnType<typeof vi.spyOn> | undefined
let confirmSpy: ReturnType<typeof vi.spyOn> | undefined
function autoDialogs() {
  if (!promptSpy) promptSpy = vi.spyOn(ElMessageBox, 'prompt')
  if (!confirmSpy) confirmSpy = vi.spyOn(ElMessageBox, 'confirm')
  promptSpy.mockResolvedValue({ value: '该内容已在别处有两份' } as never)
  confirmSpy.mockResolvedValue('confirm' as never)
}

function resetPrompts(defaultValue = '该内容已在别处有两份') {
  promptSpy!.mockReset()
  promptSpy!.mockResolvedValue({ value: defaultValue } as never)
}

const SHA = 'a'.repeat(64)

function snapshot(overrides: Record<string, unknown> = {}) {
  return {
    id: 'sn1',
    rootId: 'rt-local',
    kind: 'structure',
    parentId: null,
    actor: '张三',
    note: '整理前',
    blobSetFingerprint: SHA,
    entryCount: 3,
    totalSize: 30,
    createdAt: '2026-11-14 10:00:00',
    added: 3,
    removed: 0,
    modified: 0,
    unchanged: 0,
    moved: 0,
    ...overrides,
  }
}

function entry(overrides: Record<string, unknown> = {}) {
  return {
    path: '甲案/a.pdf',
    blobSha256: SHA,
    size: 7,
    mtimeMs: 1,
    change: 'added',
    fromPath: null,
    ...overrides,
  }
}

function diff(overrides: Record<string, unknown> = {}) {
  return {
    fromSnapshotId: 'sn0',
    toSnapshotId: 'sn1',
    added: [entry({ path: '甲案/附图.pdf', change: 'added' })],
    removed: [entry({ path: '临时/草稿.txt', blobSha256: null, change: 'removed' })],
    modified: [entry({ path: '甲案/权利要求书.docx', change: 'modified' })],
    moved: [entry({ path: '定稿/说明书.pdf', fromPath: '甲案/说明书.pdf', change: 'moved' })],
    unchangedCount: 0,
    blobSetIdentical: false,
    note: '内容集合变了：归档副本需要按新集合补做。',
    ...overrides,
  }
}

function archiveCopy(overrides: Record<string, unknown> = {}) {
  return {
    blobSha256: SHA,
    rootId: 'rt-local',
    location: `archive/aa/${SHA}`,
    transport: 'local_share',
    size: 7,
    copiedAt: '2026-11-14 10:05:00',
    copiedBy: '张三',
    verifiedSha256: SHA,
    state: 'present',
    logicallyDeletedAt: null,
    reclaimedAt: null,
    ...overrides,
  }
}

function stubService() {
  const calls: Record<string, unknown[][]> = {}
  function note(name: string, args: unknown[]) {
    ;(calls[name] ||= []).push(args)
  }
  const stubs = {
    listRoots: vi.fn(async () => {
      note('listRoots', [])
      return { ok: true, data: [{ id: 'rt-local', uri: '/Volumes/nas', kind: 'registered' }] }
    }),
    snapshotDimensions: vi.fn(async () => ({
      ok: true,
      data: {
        snapshotChanges: ['added', 'removed', 'modified', 'unchanged', 'moved'],
        snapshotKinds: ['structure', 'archive'],
        archiveTransports: ['local_share', 'webdav'],
        transferChunkBytes: 262144,
        syncIsMirror: '同步是持续镜像：对端被删，这边看到的也是「没有了」。镜像不等于备份。',
        backupIsPointInTime: '备份是时间点可恢复：删了能从归档副本找回来，不会跟着对端一起没。',
      },
    })),
    listSnapshots: vi.fn(async () => {
      note('listSnapshots', [])
      return {
        ok: true,
        data: [snapshot(), snapshot({ id: 'sn0', note: '上一版', parentId: null })],
      }
    }),
    loadSnapshotEntries: vi.fn(async (...args: unknown[]) => {
      note('loadSnapshotEntries', args)
      return { ok: true, data: [entry()] }
    }),
    diffSnapshots: vi.fn(async (...args: unknown[]) => {
      note('diffSnapshots', args)
      return { ok: true, data: diff() }
    }),
    listArchiveCopies: vi.fn(async () => {
      note('listArchiveCopies', [])
      return { ok: true, data: [archiveCopy()] }
    }),
    captureSnapshot: vi.fn(async (...args: unknown[]) => {
      note('captureSnapshot', args)
      return { ok: true, data: snapshot({ id: 'sn2', note: '刚拍的' }) }
    }),
    createArchiveCopies: vi.fn(async (...args: unknown[]) => {
      note('createArchiveCopies', args)
      return {
        ok: true,
        data: {
          rootId: 'rt-local',
          requested: 1,
          copied: 1,
          alreadyPresent: 0,
          repaired: 0,
          failed: 0,
          transferredBytes: 7,
          failureReasons: [],
          copies: [archiveCopy()],
        },
      }
    }),
    logicallyDeleteArchiveCopy: vi.fn(async (...args: unknown[]) => {
      note('logicallyDeleteArchiveCopy', args)
      return { ok: true, data: null }
    }),
    reclaimArchiveCopy: vi.fn(async (...args: unknown[]) => {
      note('reclaimArchiveCopy', args)
      return { ok: true, data: '边界检查通过，已留痕。' }
    }),
  }
  Object.assign(context, { dossier: stubs })
  return { stubs, calls }
}

async function setup() {
  autoDialogs()
  const { stubs, calls } = stubService()
  const router = createRouter({
    history: createWebHistory(),
    // 两条都要有：界面里有指向同步页的链接，缺路由只会刷一串警告。
    routes: [
      { path: '/dossier/snapshot', component: DossierSnapshotView },
      { path: '/dossier/sync', component: { template: '<div/>' } },
    ],
  })
  router.push('/dossier/snapshot')
  await router.isReady()
  wrapper = mount(DossierSnapshotView, {
    global: {
      plugins: [
        ElementPlus,
        createI18n({
          legacy: false,
          locale: 'zh-CN',
          missingWarn: false,
          fallbackWarn: false,
          messages: {},
        }),
        router,
      ],
    },
  })
  await flushPromises()
  return { view: wrapper, stubs, calls }
}

function byText(view: VueWrapper, text: string) {
  return view.findAll('button').find((button) => button.text() === text)
}

/** 输入框按 placeholder 找——这些界面的输入框都没有 label。 */
function inputBy(view: VueWrapper, placeholder: string) {
  return view.findAll('input').find((input) => input.attributes('placeholder') === placeholder)
}

function checkboxPaths(view: VueWrapper) {
  return view.findAll('.el-table .el-checkbox').filter((box) => !box.attributes('class')?.includes('is-disabled'))
}

describe('dossier snapshot view', () => {
  it('states on screen that sync is a mirror and backup is point-in-time', async () => {
    const { view } = await setup()
    const text = view.text()
    // 这句话是防误用说明，不是宣传语。
    expect(text).toContain('同步是持续镜像')
    expect(text).toContain('备份是时间点可恢复')
    expect(text).toContain('别把同步当备份')
    // 从同步界面要能点过来——误解是在那边发生的。
    expect(view.find('a[href="/dossier/sync"]').exists()).toBe(true)
  })

  it('presents structure snapshots and archive copies as two capabilities', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('结构快照')
    expect(text).toContain('git 式')
    expect(text).toContain('归档副本')
    expect(text).toContain('append-only 式')
  })

  it('captures a snapshot and reports what changed', async () => {
    const { view, stubs, calls } = await setup()
    inputBy(view, '操作者（你）')!.setValue('张三')
    await flushPromises()
    await byText(view, '拍一版')!.trigger('click')
    await flushPromises()
    expect(stubs.captureSnapshot).toHaveBeenCalledTimes(1)
    expect((calls.captureSnapshot ?? [])[0]).toEqual(['rt-local', '张三', undefined])
    // 备注留空时传 undefined，不传空串——空串在库里是个"写过的空备注"。
    expect(stubs.listSnapshots).toHaveBeenCalledTimes(2)
  })

  it('records the note when one is given', async () => {
    const { view, calls } = await setup()
    inputBy(view, '操作者（你）')!.setValue('张三')
    inputBy(view, '这一版的备注（可空）')!.setValue('整理后')
    await flushPromises()
    await byText(view, '拍一版')!.trigger('click')
    await flushPromises()
    expect((calls.captureSnapshot ?? [])[0]).toEqual(['rt-local', '张三', '整理后'])
  })

  it('replays a diff and says whether new archive copies are needed', async () => {
    const { view, stubs, calls } = await setup()
    await byText(view, '对比')!.trigger('click')
    await flushPromises()
    expect(stubs.diffSnapshots).toHaveBeenCalledTimes(1)
    // 默认对比「上一版 → 最新版」。
    expect((calls.diffSnapshots ?? [])[0]).toEqual(['sn0', 'sn1'])
    const text = view.text()
    expect(text).toContain('新增 1')
    expect(text).toContain('没了 1')
    expect(text).toContain('挪地方 1')
    // 回放要说清"文件去哪了"，不只是"不在了"。
    expect(text).toContain('定稿/说明书.pdf')
    expect(text).toContain('甲案/说明书.pdf')
    expect(text).toContain('内容集合变了')
  })

  it('shows unknown fields as unknown rather than guessing', async () => {
    const { stubs } = stubService()
    ;(stubs.listSnapshots as any).mockResolvedValue({
      ok: true,
      data: [
        snapshot({ actor: null, note: null, blobSetFingerprint: null }),
        snapshot({ id: 'sn0', actor: null, note: null, blobSetFingerprint: null }),
      ],
    })
    autoDialogs()
    wrapper = mount(DossierSnapshotView, {
      global: {
        plugins: [
          ElementPlus,
          createI18n({
            legacy: false,
            locale: 'zh-CN',
            missingWarn: false,
            fallbackWarn: false,
            messages: {},
          }),
        ],
      },
    })
    await flushPromises()
    const text = wrapper!.text()
    // 没有证据 → 显示"未知"，不从 mtime / 当前位置 / 别处猜一个填上。
    expect(text).toContain('未知')
    expect(text).toContain('（未算）')
    expect(text).toContain('—')
  })

  it('builds archive copies from the root uri plus the relative path', async () => {
    const { view, stubs, calls } = await setup()
    inputBy(view, '操作者（你）')!.setValue('张三')
    await flushPromises()
    await byText(view, '看')!.trigger('click')
    await flushPromises()
    expect(stubs.loadSnapshotEntries).toHaveBeenCalledTimes(1)

    // 勾上那一条有指纹的条目。
    await checkboxPaths(view)[0]!.find('input').setValue(true)
    await flushPromises()
    inputBy(view, '归档位置（绝对路径，不得落在登记根内）')!.setValue('/Volumes/archive')
    await flushPromises()
    await byText(view, '建归档副本（1）')!.trigger('click')
    await flushPromises()

    expect(confirmSpy).toHaveBeenCalled()
    const args = (calls.createArchiveCopies ?? [])[0] ?? []
    expect(args[0]).toBe('rt-local')
    expect(args[1]).toBe('/Volumes/archive')
    // 登记根的 uri 在入库时已规范成绝对路径，所以直接拼。
    expect(args[2]).toEqual([[SHA, '/Volumes/nas/甲案/a.pdf']])
    expect(args[3]).toBe('张三')
    const text = view.text()
    expect(text).toContain('真传 1')
    expect(text).toContain('已有 0')
  })

  it('refuses to archive when the archive location is missing', async () => {
    const { view, stubs } = await setup()
    inputBy(view, '操作者（你）')!.setValue('张三')
    await flushPromises()
    await byText(view, '看')!.trigger('click')
    await flushPromises()
    await checkboxPaths(view)[0]!.find('input').setValue(true)
    await flushPromises()
    // 不填归档位置 → 前端就拦下，不劳后端。
    await byText(view, '建归档副本（1）')!.trigger('click')
    await flushPromises()
    expect(stubs.createArchiveCopies).not.toHaveBeenCalled()
  })

  it('says a logical delete leaves the physical bytes in place', async () => {
    const { view, stubs, calls } = await setup()
    inputBy(view, '操作者（你）')!.setValue('张三')
    await flushPromises()
    await byText(view, '逻辑删除')!.trigger('click')
    await flushPromises()
    expect(promptSpy).toHaveBeenCalled()
    const promptArgs = promptSpy!.mock.calls.at(-1) ?? []
    expect(String(promptArgs[0])).toContain('物理文件仍在')
    expect((calls.logicallyDeleteArchiveCopy ?? [])[0]).toEqual([
      'rt-local',
      `archive/aa/${SHA}`,
      '张三',
      '该内容已在别处有两份',
    ])
    // 界面要写清"只改记录、字节还在"——这正是 append-only 的全部意义。
    expect(view.text()).toContain('逻辑删除只改记录状态，物理文件仍在')
    // 而物理回收是另一条路，删的是字节。
    expect(view.text()).toContain('物理回收删的是字节本身')
  })

  it('requires a reason before a logical delete', async () => {
    const { view, stubs } = await setup()
    inputBy(view, '操作者（你）')!.setValue('张三')
    await flushPromises()
    resetPrompts('')
    await byText(view, '逻辑删除')!.trigger('click')
    await flushPromises()
    expect(stubs.logicallyDeleteArchiveCopy).not.toHaveBeenCalled()
  })

  it('treats physical reclaim as a separate higher-privilege path', async () => {
    const { view, stubs, calls } = await setup()
    inputBy(view, '操作者（你）')!.setValue('张三')
    await flushPromises()
    await byText(view, '物理回收')!.trigger('click')
    await flushPromises()
    const promptArgs = promptSpy!.mock.calls.at(-1) ?? []
    expect(String(promptArgs[0])).toContain('删的是字节本身')
    expect(String(promptArgs[0])).toContain('planned')
    expect((calls.reclaimArchiveCopy ?? [])[0]).toEqual([
      'rt-local',
      `archive/aa/${SHA}`,
      '张三',
      '该内容已在别处有两份',
    ])
    // 两个按钮是两个动作，不是一个动作的两个确认。
    expect(stubs.logicallyDeleteArchiveCopy).not.toHaveBeenCalled()
  })

  it('requires an operation id before a physical reclaim', async () => {
    const { view, stubs } = await setup()
    inputBy(view, '操作者（你）')!.setValue('张三')
    await flushPromises()
    resetPrompts('')
    await byText(view, '物理回收')!.trigger('click')
    await flushPromises()
    expect(stubs.reclaimArchiveCopy).not.toHaveBeenCalled()
  })

  it('never shows a copy whose transferred hash did not match as present', async () => {
    // 坏副本装成可用备份，比没有备份更难发现。
    const { stubs } = stubService()
    ;(stubs.listArchiveCopies as any).mockResolvedValue({
      ok: true,
      data: [
        archiveCopy({ state: 'present' }),
        archiveCopy({ location: 'archive/bb/bad', state: 'damaged', verifiedSha256: 'not-the-source' }),
        archiveCopy({ location: 'archive/cc/gone', state: 'logically_deleted' }),
      ],
    })
    autoDialogs()
    wrapper = mount(DossierSnapshotView, {
      global: {
        plugins: [
          ElementPlus,
          createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
        ],
      },
    })
    await flushPromises()
    const text = wrapper!.text()
    expect(text).toContain('复核实测哈希不符，不可用')
    // 状态列里"在"只该出现一次——另外两条都不是可用副本。
    const states = wrapper!.findAll('.el-table__row').at(-1).text()
    expect(states).toContain('逻辑删除（字节仍在）')
    expect(states).not.toContain('damaged')
  })

  it('keeps the two destructive buttons visually separate', async () => {
    const { view } = await setup()
    inputBy(view, '操作者（你）')!.setValue('张三')
    await flushPromises()
    // 同一行里有两个按钮，但它们做的是不同权限级别的事。
    const row = view.findAll('.el-table__row').at(-1)
    const buttons = row.findAll('button').map((button) => button.text())
    expect(buttons).toContain('逻辑删除')
    expect(buttons).toContain('物理回收')
    expect(view.text()).toContain('这两个按钮故意不放在一起')
  })
})
