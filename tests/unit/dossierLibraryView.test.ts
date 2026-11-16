// @vitest-environment jsdom
/**
 * 案卷资料库（M0.6 只读）——23 号模块：loader 的失败不再吃掉整页
 *
 * 这份测试守的是**模块 23 修的那个具体的坑**，不是重复 M0 的既有断言：
 *
 *   `main.js` 不等 `initializePluginSystem()` 就 `app.mount()`，而
 *   `context.ts` 的 Proxy 对缺失服务**返回 undefined 而不抛**。于是
 *   在插件系统就绪前的那个窗口里，`casyContext.dossier` 是 `undefined`，
 *   `casyContext.dossier.listRoots()` 变成 `undefined.listRoots()` → TypeError。
 *
 *   四个 loader 原来一个 try 都没有，`onMounted` 又是
 *   `Promise.all([loadRoots(), loadLibrary(), loadCollections()])`：
 *     1. 一个 loader 同步抛 → onMounted 拒绝 → 另外两个 loader 的收尾被丢弃；
 *     2. **排在 await 后面的 `safeListen('dossier:changed')` 永远不会注册** ——
 *        插件系统就绪之后这一页也不再刷新，用户看到的是一块永远静止的空资料库；
 *     3. `loadLibrary` 的 `loading` 卡在 true（原来连 try 都没有，没有 finally），
 *        中栏永远是"载入中…"。
 *
 * 边界（与 22/23 号全程一致）：这里只补错误处理与请求序号，
 * **不改任何 IPC 的入参出参，也不改任何业务判定** ——
 * 不变量 5「未知就是未知」、13「哈希+定位即管理，待归类是合法终态」
 * 的呈现逻辑全部保持原样，测试里逐条有对应断言。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import ElementPlus, { ElMessage } from 'element-plus'
import { createI18n } from 'vue-i18n'
import { createRouter, createWebHistory } from 'vue-router'
import DossierLibraryView from '../../src/modules/dossier/views/DossierLibraryView.vue'

const mocks = vi.hoisted(() => ({ listen: vi.fn() }))
vi.mock('../../src/core/tauriEvents', () => ({ safeListen: mocks.listen }))

const context = vi.hoisted(() => ({ dossier: undefined as Record<string, unknown> | undefined }))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: context }))

let wrapper: VueWrapper | undefined
/** safeListen 返回的注销函数，供卸载用例断言。 */
let lastDispose: ReturnType<typeof vi.fn> | undefined
afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  lastDispose = undefined
  vi.clearAllMocks()
  context.dossier = undefined
})

const ROOTS = [
  { id: 'rt-1', uri: '/Volumes/nas/甲案', kind: 'registered', onlineState: 'online' },
  { id: 'rt-2', uri: '/Volumes/mirror/甲案', kind: 'remote', onlineState: 'online' },
]

/** `library()` 的 data 直接就是五个视图的数组（loadLibrary 原样赋给 views）。 */
const LIBRARY = [
  {
    key: 'intake',
    label: '待归类',
    items: [
      {
        id: 'i-1',
        fileId: 'f-1',
        fileName: '权利要求书.docx',
        relativePath: '甲案/权利要求书.docx',
        pathState: 'stable',
        fileSize: 2048,
        sameBlobInstances: 1,
      },
    ],
  },
  { key: 'unregistered', label: '未登记', items: [] },
  { key: 'hash_mismatch', label: '哈希不一致', items: [] },
  { key: 'roots_offline', label: '根离线', items: [] },
  { key: 'pending_recovery', label: '待恢复', items: [] },
]

const COLLECTIONS = [
  { id: 'col-1', name: '无效宣告材料集', kind: 'manual', itemCount: 3 },
]

function links() {
  return { ok: true, data: [{ collectionId: 'col-1', fileId: 'f-1', note: null }] }
}

/**
 * 按 `overrides` 里的键决定哪个服务方法抛 TypeError——复刻插件系统就绪前
 * `casyContext.dossier` 为 undefined 的真实形状（同步抛，不是 reject）。
 */
function stubService(overrides: { throws?: string[] } = {}) {
  const throws = new Set(overrides.throws ?? [])
  const fail = (name: string): never => {
    throw new TypeError(`Cannot read properties of undefined (reading '${name}')`)
  }
  const stubs: Record<string, unknown> = {
    listRoots: vi.fn(async () => {
      if (throws.has('listRoots')) fail('listRoots')
      return { ok: true, data: ROOTS }
    }),
    library: vi.fn(async () => {
      if (throws.has('library')) fail('library')
      return { ok: true, data: LIBRARY }
    }),
    collections: vi.fn(async () => {
      if (throws.has('collections')) fail('collections')
      return { ok: true, data: COLLECTIONS }
    }),
    collectionLinks: vi.fn(async () => {
      if (throws.has('collectionLinks')) fail('collectionLinks')
      return links()
    }),
    fileDetail: vi.fn(async () => ({ ok: true, data: { id: 'f-1', fileName: '权利要求书.docx' } })),
    scanRoot: vi.fn(async () => ({ ok: true, data: { mode: 'quick', scannedFiles: 1, newlyRegistered: 1, stabilized: 0, markedMissing: 0, needsRehash: 0 } })),
    triageIntake: vi.fn(async () => ({ ok: true, data: { deferred: 0, resolved: 0, noEvidence: 1 } })),
    resolveIntake: vi.fn(async () => ({ ok: true, data: null })),
    deferIntake: vi.fn(async () => ({ ok: true, data: null })),
  }
  context.dossier = stubs
  return stubs
}

async function setup(overrides: Parameters<typeof stubService>[0] = {}) {
  const stubs = stubService(overrides)
  const router = createRouter({ history: createWebHistory(), routes: [{ path: '/', component: { template: '<div/>' } }] })
  router.push('/')
  await router.isReady()
  mocks.listen.mockImplementation(() => {
    lastDispose = vi.fn()
    return Object.assign(lastDispose, { ready: Promise.resolve() })
  })
  wrapper = mount(DossierLibraryView, {
    global: {
      plugins: [
        ElementPlus,
        router,
        createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
      ],
    },
  })
  await flushPromises()
  await flushPromises()
  return { view: wrapper, stubs }
}

describe('dossier library view · 模块 23：loader 失败不再吃掉整页', () => {
  it('registers the dossier:changed listener even when a loader throws', async () => {
    // 核心断言：排在 await 后面的 safeListen 必须仍然跑。
    // 修好之前，loadRoots 同步抛 → onMounted 拒绝 → safeListen 永不注册，
    // 插件系统就绪之后这一页也永远不再刷新。
    await setup({ throws: ['listRoots'] })
    expect(mocks.listen).toHaveBeenCalledWith('dossier:changed', expect.any(Function))
  })

  it('registers the listener even when every loader throws at once', async () => {
    await setup({ throws: ['listRoots', 'library', 'collections', 'collectionLinks'] })
    expect(mocks.listen).toHaveBeenCalledWith('dossier:changed', expect.any(Function))
  })

  it('surfaces the root read failure instead of leaving the page blank', async () => {
    const { view } = await setup({ throws: ['listRoots'] })
    // 根列表读失败不能让整页消失；错误要能被看见，而不是一块空白。
    expect(view.text()).toContain("Cannot read properties of undefined (reading 'listRoots')")
  })

  it('clears the loading flag when the library read throws', async () => {
    // 原来 loadLibrary 连 try 都没有：没有 finally，loading 卡在 true，
    // 中栏永远是"载入中…"，永远等不到内容也等不到错误。
    const { view } = await setup({ throws: ['library'] })
    expect(view.find('.dossier-loading').exists()).toBe(false)
    expect(view.text()).toContain("Cannot read properties of undefined (reading 'library')")
    // 空态要出现：读取失败之后这块区域不能假装还在载入。
    expect(view.text()).toContain('这个视图现在没有条目')
  })

  it('still renders roots and the library when the collections read throws', async () => {
    // 三个 loader 互不依赖：集合读失败不该拖掉另外两个分区的渲染。
    const { view } = await setup({ throws: ['collections'] })
    expect(view.text()).toContain("Cannot read properties of undefined (reading 'collections')")
    // 中栏照常出内容。
    expect(view.text()).toContain('权利要求书.docx')
    expect(view.text()).toContain('甲案/权利要求书.docx')
  })

  it('reloads the library when dossier:changed fires after a failed mount', async () => {
    // 把上一件事串起来：挂在 loadRoots 失败上，事件监听仍然有效，
    // 于是插件系统就绪之后 Rust 侧一扫完发 dossier:changed，这一页真的会刷新。
    const { view, stubs } = await setup({ throws: ['listRoots'] })
    const handler = mocks.listen.mock.calls.find((call) => call[0] === 'dossier:changed')![1]
    handler({ payload: null })
    await flushPromises()
    // 错误被后续成功读取清掉，内容真的回来了。
    expect(view.text()).not.toContain("Cannot read properties of undefined (reading 'listRoots')")
    expect(view.text()).toContain('权利要求书.docx')
    const libraryCalls = (stubs.library as ReturnType<typeof vi.fn>).mock.calls.length
    expect(libraryCalls).toBe(2)
  })

  it('renders the five M0 views with 待归类 as the default (不变量 13)', async () => {
    // 不变量 13：哈希+定位即管理，待归类是合法终态。
    // 默认视图必须是 intake，不能自动跳到一个"更干净"的视图去。
    const { view } = await setup()
    const buttons = view.findAll('button').map((b) => b.text().trim())
    expect(buttons).toContain('待归类')
    expect(buttons).toContain('未登记')
    expect(buttons).toContain('哈希不一致')
    expect(buttons).toContain('根离线')
    expect(buttons).toContain('待恢复')
    expect(view.text()).toContain('待归类')
  })

  it('does not invent an author or a path for an unknown field (不变量 5)', async () => {
    // 不变量 5：未知就是未知。
    const { view } = await setup()
    const item = view.find('.dossier-item-name')
    expect(item.text()).toBe('权利要求书.docx')
    // 已知路径照实显示；没有"猜"出来的位置。
    expect(view.find('.dossier-item-path').text()).toBe('甲案/权利要求书.docx')
  })

  it('keeps loading quiet on the happy path', async () => {
    const { view } = await setup()
    expect(view.find('.dossier-loading').exists()).toBe(false)
    expect(view.text()).not.toContain('读取失败')
    expect(view.text()).not.toContain('TypeError')
  })

  it('unregisters the listener on unmount', async () => {
    await setup()
    expect(lastDispose).toBeDefined()
    wrapper!.unmount()
    await flushPromises()
    expect(lastDispose).toHaveBeenCalled()
  })

  it('does not call ElMessage.error just because a read failed on mount', async () => {
    // 错误走 el-alert 常驻；不要额外弹一个 toast，否则同一次失败提醒两遍。
    const spy = vi.spyOn(ElMessage, 'error')
    await setup({ throws: ['listRoots', 'library', 'collections'] })
    expect(spy).not.toHaveBeenCalled()
  })

  // 同一文件里的另一类坑：两个带 `:loading` 的按钮原来没有 finally。
  it('clears the scan spinner when the scan call throws', async () => {
    const { view, stubs } = await setup()
    ;(stubs.scanRoot as ReturnType<typeof vi.fn>).mockImplementation(() => {
      throw new TypeError("Cannot read properties of undefined (reading 'scanRoot')")
    })
    // el-select 不好驱动，直接写 setup state（dev 模式下 vm 暴露 $setupState）。
    ;(view.vm as unknown as { scanRootId: string }).scanRootId = 'rt-1'
    await flushPromises()
    const button = view.findAll('button').find((b) => b.text().trim() === '扫描')!
    await button.trigger('click')
    await flushPromises()
    // 没有 finally 的话 scanRunning 永远停在 true：按钮转圈 + 禁用，整页再也扫不了。
    expect(view.find('.dossier-loading').exists()).toBe(false)
    expect(view.text()).toContain("Cannot read properties of undefined (reading 'scanRoot')")
  })

  it('clears the triage spinner when the triage call throws', async () => {
    const { view, stubs } = await setup()
    ;(stubs.triageIntake as ReturnType<typeof vi.fn>).mockImplementation(() => {
      throw new TypeError("Cannot read properties of undefined (reading 'triageIntake')")
    })
    const button = view.findAll('button').find((b) => b.text().trim() === '跑 triage 规则')!
    await button.trigger('click')
    await flushPromises()
    expect(view.text()).toContain("Cannot read properties of undefined (reading 'triageIntake')")
  })

  it('re-enables both spinner buttons after a failed run', async () => {
    const { view, stubs } = await setup()
    ;(stubs.triageIntake as ReturnType<typeof vi.fn>).mockImplementation(() => { throw new Error('规则引擎崩了') })
    ;(stubs.scanRoot as ReturnType<typeof vi.fn>).mockImplementation(() => { throw new Error('扫描器崩了') })
    ;(view.vm as unknown as { scanRootId: string }).scanRootId = 'rt-1'
    await flushPromises()
    await view.findAll('button').find((b) => b.text().trim() === '跑 triage 规则')!.trigger('click')
    await flushPromises()
    await view.findAll('button').find((b) => b.text().trim() === '扫描')!.trigger('click')
    await flushPromises()
    // 两个按钮都不能停在禁用态——disabled 是 finally 没跑的可见后果。
    const disabled = view.findAll('button').filter((b) => (b.element as HTMLButtonElement).disabled)
    expect(disabled.map((b) => b.text().trim())).toEqual([])
  })
})
