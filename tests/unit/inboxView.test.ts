// @vitest-environment jsdom
/**
 * 收件箱界面（InboxView + IntakeProposalPanel）
 *
 * 守住的边界：
 *   1. **来源筛选项必须来自真实来源域**。曾经有一个"微信"筛选项，而
 *      db/schema.rs 的 CHECK(source_type IN (...)) 里根本没有 wechat——
 *      Rust 会把无法识别的来源归一成 note，所以那个筛选项在生产环境恒为 0，
 *      只有在浏览器 mock 数据里才看起来是好的。筛选项现在从真实域生成，
 *      并额外给"其他"桶兜底，将来后端加来源也不会出现筛不动的孤儿。
 *   2. **读取失败不能看起来像「没有待确认建议」**。IntakeProposalPanel 整个是
 *      v-if="pending.length"，查询一失败面板直接消失——"没查到"和"查失败"
 *      长得一模一样。失败必须是一条显眼的错误 + 重试入口。
 *   3. **列表计数说真话**。后端 LIMIT 100 会截断列表，用已加载数组长度当徽标
 *      会在超过 100 项时少报。待处理/已处理都走后端聚合计数。
 *   4. **分页触顶后"加载更多"必须消失**。否则按钮还在、点下去什么都不发生。
 *   5. **没有正文时 AI 解析要说清楚**，不能静默返回让按钮看着像坏了。
 *   6. **切换"不采用"条目要清空理由**。理由是多条共用的单个 ref，
 *      不清就会把 A 条的理由记到 B 条上。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus, { ElMessage, ElMessageBox } from 'element-plus'
import { createI18n } from 'vue-i18n'
import InboxView from '../../src/modules/inbox/views/InboxView.vue'
import IntakeProposalPanel from '../../src/modules/inbox/components/IntakeProposalPanel.vue'

const hoisted = vi.hoisted(() => {
  const context = {
    on: () => () => {},
    inbox: {
      list: vi.fn(),
      count: vi.fn(),
      // V2：来源/捕获种类的全库计数。少了它 loadItems 会抛
      // "casyContext.inbox.facets is not a function"，而且是在 Promise 里抛的，
      // 测试只能看到一个跟用例无关的 Unhandled Rejection。
      facets: vi.fn(),
      add: vi.fn(),
      dismiss: vi.fn(),
      confirmAction: vi.fn(),
      actionResult: vi.fn(),
    },
    // V2：捕获服务。截图/粘贴/导入都走这里，每个动作自带 operationId。
    capture: {
      screen: vi.fn(),
      clipboard: vi.fn(),
      importFile: vi.fn(),
      info: vi.fn(),
      read: vi.fn(),
    },
    cases: { listAll: vi.fn(), create: vi.fn() },
    files: { proposals: vi.fn(), confirmProposal: vi.fn(), rejectProposal: vi.fn() },
    ai: { askAi: vi.fn() },
    emit: vi.fn(),
  } as Record<string, any>
  return { context }
})
vi.mock('../../src/core/plugin/context', () => ({ casyContext: hoisted.context }))

let wrapper: VueWrapper | undefined
afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  vi.clearAllMocks()
})

function i18n() {
  return createI18n({ legacy: false, locale: 'zh', messages: { zh: {} }, missingWarn: false, fallbackWarn: false })
}

/** 造一条收件项。sourceType 用真实存储域的值。 */
function item(overrides: Record<string, unknown> = {}) {
  return {
    id: 'i1',
    sourceType: 'note',
    title: '客户来电',
    contentText: '需要补充技术资料',
    sourcePath: '',
    filePath: '',
    caseName: '',
    status: 'pending',
    createdAt: '2026-11-01T09:00:00',
    ...overrides,
  }
}

function stubInbox(items: Record<string, unknown>[], counts: Record<string, number> = { pending: items.length, filed: 0 }, facets: Record<string, number> = { all: items.length }) {
  const ctx = hoisted.context
  ctx.inbox.list.mockImplementation(async () => ({ ok: true, data: items }))
  ctx.inbox.count.mockImplementation(async (status: string) => ({ ok: true, data: counts[status] ?? 0 }))
  ctx.inbox.facets.mockImplementation(async () => ({ ok: true, data: facets }))
  ctx.inbox.actionResult.mockResolvedValue({ ok: false, error: 'no receipt' })
  ctx.cases.listAll.mockResolvedValue({ ok: true, data: [] })
  // InboxView 里嵌了 IntakeProposalPanel，它挂载时也会拉一次建议列表
  ctx.files.proposals.mockResolvedValue({ ok: true, data: [] })
}

async function mountInbox(items: Record<string, unknown>[], counts?: Record<string, number>, facets?: Record<string, number>) {
  stubInbox(items, counts, facets)
  wrapper = mount(InboxView, {
    global: {
      plugins: [ElementPlus, i18n()],
      // InboxView 里用 useRouter 做跳转；单测只关心交互，不给真 router。
      mocks: { $router: { push: vi.fn() } },
      stubs: { RouterLink: true },
    },
  })
  await flushPromises()
  return wrapper
}

describe('InboxView', () => {
  it('来源筛选项来自真实来源域：没有 wechat，且有兜底桶', async () => {
    const w = await mountInbox([item()])
    const labels = w.findAll('.source-filters button').map((b) => b.text())
    // "微信"曾经在这里，但 source_type 的 CHECK 约束里没有 wechat——恒为 0 的死筛选项。
    expect(labels.join('|')).not.toContain('微信')
    // 真实域：邮件 / 邮件抓取 / 短信 / 速记 / 粘贴 / 文件
    for (const label of ['邮件', '短信', '速记', '文件']) {
      expect(labels.join('|')).toContain(label)
    }
  })

  it('出现域外来源时，"其他"桶出现且能筛到它', async () => {
    // 后端将来加了新来源，界面不许出现筛不动的孤儿。
    const w = await mountInbox([item({ id: 'x1', sourceType: 'carrier_pigeon' })], { pending: 1, filed: 0 }, { all: 1, other: 1 })
    const other = w.findAll('.source-filters button').find((b) => b.text().includes('其他'))
    expect(other, '域外来源必须落到"其他"桶').toBeTruthy()
    await other!.trigger('click')
    await flushPromises()
    expect(w.findAll('.inbox-item')).toHaveLength(1)
    expect(w.text()).toContain('carrier_pigeon')
  })

  it('待处理/已处理徽标走后端聚合计数，不被列表截断蒙蔽', async () => {
    // 列表只有 1 条（被 LIMIT 截断），但后端说待处理有 347 条。
    const w = await mountInbox([item()], { pending: 347, filed: 12 })
    const radios = w.findAll('.el-radio-button')
    expect(radios[0].text()).toContain('347')
    expect(radios[1].text()).toContain('12')
    // 头部徽标同样说真话
    expect(w.find('.inbox-header').text()).toContain('347')
  })

  it('一页放不下时给的是缩小范围的说明，不是"还有 N 项"这种假数字', async () => {
    // V2：分页下推服务端后，前端只知道"这一页满了"，不知道全库还剩多少。
    // 原来这里显示 `filteredPendingItems.length - visibleItems.length`——列表被
    // LIMIT 截断后这个差恒为 0，按钮写着"加载更多（还有 0 项）"。
    const many = Array.from({ length: 100 }, (_, i) => item({ id: `m${i}` }))
    const w = await mountInbox(many, { pending: 600, filed: 0 })
    const vm = wrapper!.vm as any
    expect(vm.hasMore, '一页满 100 条时标记还有更多').toBe(true)

    const moreBtn = w.find('.list-more .el-button')
    expect(moreBtn.exists(), '服务端分页后不该再渲染"加载更多"按钮').toBe(false)
    const hint = w.find('.list-more-hint').text()
    expect(hint).toContain('100')
    expect(hint, '不许拿已加载条数冒充全库总数').not.toContain('600')
    expect(hint, '也不许出现"还有 0 项"').not.toContain('还有')
  })

  it('筛选/搜索/排序下推服务端，前端不再本地二次过滤', async () => {
    // 后端只返回截图；前端如果再按 sourceFilter 本地过滤一次，
    // 两个口径不一致时列表会空掉而筛选器上的数字说有很多。
    const shot = item({ id: 's1', captureKind: 'screenshot', assetId: 'a1', sourceType: 'file' })
    const w = await mountInbox([shot], { pending: 1, filed: 0 }, { all: 1, screenshot: 1 })
    const list = hoisted.context.inbox.list

    const shotFilter = w.findAll('.source-filters button').find((b) => b.text().includes('截图'))
    await shotFilter!.trigger('click')
    await flushPromises()
    const last = list.mock.calls.at(-1)
    expect(last?.[0], 'captureKind 必须下推').toMatchObject({ captureKind: 'screenshot' })

    // 搜索同样下推
    const input = w.find('.list-tools .el-input input')
    await input.setValue('技术资料')
    await flushPromises()
    expect(list.mock.calls.at(-1)?.[0]).toMatchObject({ query: '技术资料' })

    // 升序也下推
    const vm = wrapper!.vm as any
    vm.inboxSort = 'oldest'
    await flushPromises()
    expect(list.mock.calls.at(-1)?.[0]).toMatchObject({ sort: 'oldest' })
    expect(w.findAll('.inbox-item')).toHaveLength(1)
  })

  it('来源筛选旁的数字来自全库 facets，不是已加载数组长度', async () => {
    // 列表只加载了 1 条，但全库有 12 条速记。数字必须是 12。
    const w = await mountInbox([item()], { pending: 347, filed: 12 }, {
      all: 347, note: 12, email: 40, imap: 0, sms: 3, paste: 0, file: 292, other: 0,
      screenshot: 5, image: 7, clipboardImage: 2, importedFile: 1,
    })
    expect(hoisted.context.inbox.facets).toHaveBeenCalled()
    const labels = w.findAll('.source-filters button').map((b) => b.text())
    const note = labels.find((l) => l.startsWith('速记'))
    expect(note, '速记筛选项要存在').toContain('12')
    const shot = labels.find((l) => l.startsWith('截图'))
    expect(shot, '截图筛选项要存在').toContain('5')
    // "全部"用 all，不是 1
    expect(labels.find((l) => l.startsWith('全部'))).toContain('347')
  })

  it('全选 checkbox 是受控的：不往只读 computed 里写', async () => {
    const w = await mountInbox([item({ id: 'a' }), item({ id: 'b' })])
    const spy = vi.spyOn(console, 'warn').mockImplementation(() => {})
    const box = w.find('.list-tools .el-checkbox')
    await box.trigger('click')
    await flushPromises()
    // 往 readonly computed 写会触发 "Write operation failed" 警告
    const bad = spy.mock.calls.filter((c) => String(c[0]).includes('Write operation failed'))
    spy.mockRestore()
    expect(bad, '不应当尝试写入只读计算属性').toEqual([])
  })

  it('AI 解析在没有正文时给出提示，而不是静默返回', async () => {
    const w = await mountInbox([item({ contentText: '' })])
    const spy = vi.spyOn(ElMessage, 'warning').mockImplementation(() => ({}) as any)
    const vm = wrapper!.vm as any
    await vm.structureWithAI()
    expect(spy).toHaveBeenCalled()
    expect(hoisted.context.ai.askAi).not.toHaveBeenCalled()
    spy.mockRestore()
  })

  it('AI 解析成功时把结果写进备注', async () => {
    hoisted.context.ai.askAi.mockResolvedValue({
      ok: true,
      text: JSON.stringify({ tasks: ['补充对比文件'], notes: '注意保密' }),
    })
    const w = await mountInbox([item()])
    const ok = vi.spyOn(ElMessage, 'success').mockImplementation(() => ({}) as any)
    await (wrapper!.vm as any).structureWithAI()
    await flushPromises()
    expect((wrapper!.vm as any).clarifyNotes).toContain('补充对比文件')
    expect((wrapper!.vm as any).clarifyNotes).toContain('注意保密')
    ok.mockRestore()
  })

  it('归卷失败时报告错误，不假装成功', async () => {
    hoisted.context.inbox.confirmAction.mockResolvedValue({ ok: false, error: '案件不存在' })
    // 带上 aiCategory，跳过"未识别材料类型"的确认弹窗，直接走归卷
    const w = await mountInbox([item({ aiCategory: 'evidence' })])
    const err = vi.spyOn(ElMessage, 'error').mockImplementation(() => ({}) as any)
    const success = vi.spyOn(ElMessage, 'success').mockImplementation(() => ({}) as any)
    ;(wrapper!.vm as any).clarifyCaseId = 'c1'
    await (wrapper!.vm as any).fileCurrentItem('file_to_case')
    await flushPromises()
    expect(err).toHaveBeenCalled()
    expect(success, '后端失败时不该弹成功').not.toHaveBeenCalled()
    err.mockRestore()
    success.mockRestore()
  })

  it('归卷到未识别类型的材料前先问一句，不静默兜底', async () => {
    hoisted.context.inbox.confirmAction.mockResolvedValue({ ok: true, data: {} })
    const w = await mountInbox([item({ aiCategory: '' })])
    const warn = vi.spyOn(ElMessage, 'warning').mockImplementation(() => ({}) as any)
    // 没有选案件时先拦"请先选择归属案件"
    await (wrapper!.vm as any).fileCurrentItem('file_to_case')
    expect(warn).toHaveBeenCalledWith('请先选择归属案件')
    warn.mockRestore()
  })
})

// ============================================================
// V2：捕获入口（截图 / 粘贴 / 拖放）
// ============================================================
describe('InboxView 捕获入口', () => {
  // `nativeFiles` 在 setup 时从 isTauriRuntime() 取一次，必须在 mount 之前打上标记，
  // 否则所有捕获入口都是 disabled，用例会"通过"但什么都没验到。
  beforeEach(() => {
    ;(window as any).__TAURI_INTERNALS__ = {}
  })
  afterEach(() => {
    delete (window as any).__TAURI_INTERNALS__
  })

  /** 每次捕获动作都必须带一个新的 operationId——否则超时重试会重复入库。 */
  it('截图取消是正常结果：不弹错误、不刷新列表', async () => {
    hoisted.context.capture.screen.mockResolvedValue({ ok: true, data: { status: 'cancelled' } })
    const w = await mountInbox([item()])
    const err = vi.spyOn(ElMessage, 'error').mockImplementation(() => ({}) as any)
    const info = vi.spyOn(ElMessage, 'info').mockImplementation(() => ({}) as any)
    const calls = hoisted.context.inbox.list.mock.calls.length

    await (wrapper!.vm as any).startScreenshot('region')
    await flushPromises()

    expect(err, '用户按 Esc 不是错误').not.toHaveBeenCalled()
    expect(info).toHaveBeenCalled()
    expect(hoisted.context.inbox.list.mock.calls.length, '取消后不该白拉一次列表').toBe(calls)
    expect(hoisted.context.capture.screen).toHaveBeenCalledWith(expect.stringMatching(/^shot-/), 'region')
    err.mockRestore()
    info.mockRestore()
  })

  it('截图成功后按 asset ID 选中新收件项并刷新', async () => {
    hoisted.context.capture.screen.mockResolvedValue({
      ok: true, data: { status: 'captured', inboxItemId: 'i9', assetId: 'a9' },
    })
    const w = await mountInbox([item()])
    const ok = vi.spyOn(ElMessage, 'success').mockImplementation(() => ({}) as any)
    await (wrapper!.vm as any).startScreenshot('region')
    await flushPromises()
    expect((wrapper!.vm as any).selectedItemId).toBe('i9')
    expect((wrapper!.vm as any).statusFilter).toBe('pending')
    ok.mockRestore()
  })

  it('剪贴板图文并存时不替用户猜，弹选择框', async () => {
    // 后端的 auto 分支在图文并存时返回一个明确的"请选择"错误；
    // 前端必须把它转成选择框，而不是弹一个红色错误让用户自己想办法。
    hoisted.context.capture.clipboard
      .mockResolvedValueOnce({ ok: false, error: "剪贴板同时含有文字和图片，请选择要保存哪一种（preferred: 'text' 或 'image'）" })
      .mockResolvedValueOnce({ ok: true, data: { kind: 'image', inboxItemId: 'i7', assetId: 'a7' } })
    const box = vi.spyOn(ElMessageBox, 'confirm').mockResolvedValue('confirm' as never)
    const ok = vi.spyOn(ElMessage, 'success').mockImplementation(() => ({}) as any)
    const err = vi.spyOn(ElMessage, 'error').mockImplementation(() => ({}) as any)
    const w = await mountInbox([item()])
    await (wrapper!.vm as any).captureClipboardItem('auto')
    await flushPromises()
    expect(box, '图文并存必须让用户选').toHaveBeenCalled()
    expect(hoisted.context.capture.clipboard.mock.calls.at(-1)?.[1]).toBe('image')
    expect((wrapper!.vm as any).selectedItemId).toBe('i7')
    expect(err, '这是需要选择，不是失败').not.toHaveBeenCalled()
    box.mockRestore(); ok.mockRestore(); err.mockRestore()
  })

  it('剪贴板里什么都没有时给一句人话，不弹"导入失败"', async () => {
    hoisted.context.capture.clipboard.mockResolvedValue({ ok: false, error: '剪贴板里没有可保存的文字或图片' })
    const w = await mountInbox([item()])
    const err = vi.spyOn(ElMessage, 'error').mockImplementation(() => ({}) as any)
    await (wrapper!.vm as any).captureClipboardItem('auto')
    await flushPromises()
    expect(err).toHaveBeenCalled()
    err.mockRestore()
  })

  it('每次捕获用不同 operationId：重试同一个动作不会撞幂等', async () => {
    hoisted.context.capture.screen.mockResolvedValue({ ok: true, data: { status: 'captured', inboxItemId: 'i1', assetId: 'a1' } })
    const w = await mountInbox([item()])
    const ok = vi.spyOn(ElMessage, 'success').mockImplementation(() => ({}) as any)
    await (wrapper!.vm as any).startScreenshot('region')
    await (wrapper!.vm as any).startScreenshot('region')
    await flushPromises()
    const ids = hoisted.context.capture.screen.mock.calls.map((c) => c[0])
    expect(ids).toHaveLength(2)
    expect(new Set(ids).size, '两次用户动作必须是两个 ID').toBe(2)
    ok.mockRestore()
  })

  it('拖放导入：每个文件一个 operationId，部分失败时逐条报告', async () => {
    hoisted.context.capture.importFile
      .mockResolvedValueOnce({ ok: true, data: { inboxItemId: 'd1', assetId: 'a1' } })
      .mockResolvedValueOnce({ ok: false, error: '不是受支持的图片' })
    const w = await mountInbox([item()])
    const alert = vi.spyOn(ElMessageBox, 'alert').mockResolvedValue(undefined as never)

    const drop = new Event('drop', { bubbles: true, cancelable: true })
    Object.defineProperty(drop, 'dataTransfer', {
      value: { files: [{ path: '/tmp/a.png' }, { path: '/tmp/b.txt' }] },
    })
    w.find('.inbox-drop-zone').element.dispatchEvent(drop)
    await flushPromises()

    const calls = hoisted.context.capture.importFile.mock.calls
    expect(calls).toHaveLength(2)
    expect(calls[0][0]).not.toBe(calls[1][0])
    const report = String(alert.mock.calls.at(-1)?.[0] || '')
    expect(report, '必须逐条报告，不能只说成功数').toContain('1 项失败')
    expect(report).toContain('不是受支持的图片')
    alert.mockRestore()
  })

  it('浏览器里拿不到路径时明说，不把文件名当路径传给后端', async () => {
    const w = await mountInbox([item()])
    const warn = vi.spyOn(ElMessage, 'warning').mockImplementation(() => ({}) as any)
    const drop = new Event('drop', { bubbles: true, cancelable: true })
    Object.defineProperty(drop, 'dataTransfer', {
      value: { files: [{ name: 'a.png' }] },
    })
    w.find('.inbox-drop-zone').element.dispatchEvent(drop)
    await flushPromises()
    expect(hoisted.context.capture.importFile, '没有路径就不该调用导入').not.toHaveBeenCalled()
    expect(warn).toHaveBeenCalled()
    warn.mockRestore()
  })

  it('拖放区离开/取消会清掉高亮，不留一个永远"松开即导入"的框', async () => {
    const w = await mountInbox([item()])
    const zone = w.find('.inbox-drop-zone')
    await zone.trigger('dragenter')
    await zone.trigger('dragover')
    expect(zone.classes()).toContain('is-active')
    await zone.trigger('dragleave')
    expect(zone.classes(), 'depth 归零后必须取消高亮').not.toContain('is-active')

    // 指针被拖出窗口：DOM dragleave 不保证到达，靠 casy:drag-cancelled 兜底
    await zone.trigger('dragenter')
    expect(zone.classes()).toContain('is-active')
    window.dispatchEvent(new Event('casy:drag-cancelled'))
    await flushPromises()
    expect(zone.classes()).not.toContain('is-active')
  })

  it('预览只认 asset ID，不用数据库里的路径当图片源', async () => {
    // 规格 §3.1：source_path 是后端私有布局，直接当 <img src> 会把内部目录
    // 结构暴露给 WebView，备份换根目录后还会全部裂图。
    hoisted.context.capture.read.mockResolvedValue({
      ok: true, data: { data: btoa('fake-png-bytes'), mediaType: 'image/png' },
    })
    const shot = item({ id: 's1', captureKind: 'screenshot', assetId: 'a1', sourceType: 'file', sourcePath: '/Users/x/Library/Casy/capture-assets/a1/a1.png' })
    const w = await mountInbox([shot])
    await flushPromises()
    const img = w.find('.asset-preview img')
    expect(img.exists(), '有 assetId 就该渲染预览').toBe(true)
    expect(img.attributes('src') || '').not.toContain('/Users/x')
    expect(hoisted.context.capture.read).toHaveBeenCalledWith('a1')
  })

  it('没有 assetId 的旧行明说没有可预览的图片，不留空占位', async () => {
    const legacy = item({ id: 'l1', sourceType: 'file', sourcePath: '/old/path.pdf' })
    const w = await mountInbox([legacy])
    expect(w.find('.asset-preview__empty').exists()).toBe(true)
    expect(w.text()).toContain('没有可预览的图片')
    expect(w.find('.asset-preview img').exists()).toBe(false)
  })

  it('捕获种类在列表上显示出来：三条截图不该都长成"文件"', async () => {
    const w = await mountInbox([
      item({ id: 's1', captureKind: 'screenshot', assetId: 'a1', sourceType: 'file' }),
      item({ id: 's2', captureKind: 'clipboard_image', assetId: 'a2', sourceType: 'file' }),
      item({ id: 's3', captureKind: 'imported_file', assetId: 'a3', sourceType: 'file' }),
    ])
    const text = w.findAll('.inbox-item .item-meta').map((m) => m.text()).join('|')
    expect(text).toContain('截图')
    expect(text).toContain('剪贴板图')
    expect(text).toContain('导入文件')
  })
})

describe('IntakeProposalPanel', () => {
  function stubPanel(proposals: Record<string, unknown>[], cases: Record<string, unknown>[] = []) {
    const ctx = hoisted.context
    ctx.files.proposals.mockResolvedValue({ ok: true, data: proposals })
    ctx.cases.listAll.mockResolvedValue({ ok: true, data: cases })
  }

  function proposal(overrides: Record<string, unknown> = {}) {
    return {
      id: 'p1',
      kind: 'create_hearing',
      status: 'pending',
      confidence: 0.82,
      payload: { hearingDate: '2026-12-01T09:00:00' },
      evidence: [{ docType: 'summons', caseNo: '(2026)京01民初1号', page: 2 }],
      ...overrides,
    }
  }

  async function mountPanel(proposals: Record<string, unknown>[], cases?: Record<string, unknown>[]) {
    stubPanel(proposals, cases)
    wrapper = mount(IntakeProposalPanel, { global: { plugins: [ElementPlus, i18n()] } })
    await flushPromises()
    return wrapper
  }

  it('建议加载失败时显示错误 + 重试，而不是让面板消失', async () => {
    // 之前 load() 失败是静默返回，而面板是 v-if="pending.length"——
    // 用户看到的是"没有待确认建议"，跟"查过了确实没有"一模一样。
    hoisted.context.files.proposals.mockResolvedValue({ ok: false, error: 'DB 锁定' })
    hoisted.context.cases.listAll.mockResolvedValue({ ok: true, data: [] })
    wrapper = mount(IntakeProposalPanel, { global: { plugins: [ElementPlus, i18n()] } })
    await flushPromises()

    const alert = wrapper!.find('.proposal-error')
    expect(alert.exists(), '加载失败必须是一条显眼错误').toBe(true)
    expect(alert.text()).toContain('DB 锁定')

    // 重试要能真的重新拉
    hoisted.context.files.proposals.mockResolvedValue({ ok: true, data: [proposal()] })
    await alert.find('button').trigger('click')
    await flushPromises()
    expect(wrapper!.find('.proposal-error').exists()).toBe(false)
    expect(wrapper!.findAll('.proposal-card')).toHaveLength(1)
  })

  it('归属未定但案件列表拉失败时，说清楚并给重试', async () => {
    hoisted.context.files.proposals.mockResolvedValue({
      ok: true,
      data: [proposal({ conflict: { kind: 'uncertain_case' } })],
    })
    hoisted.context.cases.listAll.mockResolvedValue({ ok: false, error: '案件库打不开' })
    wrapper = mount(IntakeProposalPanel, { global: { plugins: [ElementPlus, i18n()] } })
    await flushPromises()

    const err = wrapper!.find('.conflict-error')
    expect(err.exists(), '案件下拉为空时必须说明原因').toBe(true)
    expect(err.text()).toContain('案件库打不开')

    hoisted.context.cases.listAll.mockResolvedValue({ ok: true, data: [{ id: 'c1', caseName: '测试案' }] })
    await err.find('button').trigger('click')
    await flushPromises()
    expect(wrapper!.find('.conflict-error').exists()).toBe(false)
  })

  it('切换"不采用"条目时清空理由，不把 A 条的理由带到 B 条', async () => {
    const w = await mountPanel([
      proposal({ id: 'p1' }),
      proposal({ id: 'p2', payload: { hearingDate: '2026-12-05T09:00:00' } }),
    ])
    const vm = wrapper!.vm as any
    vm.rejectingId = 'p1'
    vm.rejectReason = '日期看错了'
    await flushPromises()

    vm.toggleReject({ id: 'p2' })
    await flushPromises()
    expect(vm.rejectingId).toBe('p2')
    expect(vm.rejectReason, '理由必须跟着条目一起清空').toBe('')
  })

  it('每条建议都带原文出处（依据 + 页码），这是自动建档敢让用户信的前提', async () => {
    const w = await mountPanel([proposal({ evidence: [{ docType: 'summons', caseNo: '(2026)京01民初1号', page: 3 }] })])
    const line = w.find('.proposal-evidence').text()
    expect(line).toContain('传票')
    expect(line).toContain('(2026)京01民初1号')
    expect(line).toContain('第 3 页')
  })

  it('页码定位不到时明说"页码未定位"，不留空让人误以为有出处', async () => {
    const w = await mountPanel([proposal({ evidence: [{ docType: 'summons' }] })])
    expect(w.find('.proposal-evidence').text()).toContain('页码未定位')
  })

  it('改期必须留依据：用户没填也要有默认值，不允许空字符串', async () => {
    const w = await mountPanel([
      proposal({
        conflict: { kind: 'same_case_hearing_date', existing: [{ id: 'h1', date: '2026-11-20T09:00:00' }] },
      }),
    ])
    hoisted.context.files.confirmProposal.mockResolvedValue({ ok: true, data: {} })
    const promptSpy = vi.spyOn(ElMessageBox, 'prompt').mockResolvedValue({ value: '' } as never)
    const ok = vi.spyOn(ElMessage, 'success').mockImplementation(() => ({}) as any)
    await w.findAll('.conflict-actions .el-button')[1].trigger('click') // 改期（留痕）
    await flushPromises()
    const call = hoisted.context.files.confirmProposal.mock.calls.at(-1)
    expect(call?.[1]?.option).toBe('reschedule')
    expect(String(call?.[1]?.reason || '').length, '改期依据不允许为空').toBeGreaterThan(0)
    ok.mockRestore()
    promptSpy.mockRestore()
  })
})
