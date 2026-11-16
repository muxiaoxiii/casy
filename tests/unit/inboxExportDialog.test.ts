// @vitest-environment jsdom
/**
 * 多目标非终结「另存」对话框（V2 规格 §5.3）
 *
 * 守住的边界：
 *   1. **只有 export_inbox_item 一个写入口**。这个对话框不许调 confirm_inbox_action /
 *      file_inbox_item——那是「完成整理」，终态。它只做非终结的另存。
 *   2. **每次用户意图明确的另存都带新 operationId**。复用同一个 ID 会让
 *      "另存到另一个案件"被判成参数冲突。幂等键不是目标键。
 *   3. **重放要单独说**。后端返回 replayed 表示没有创建第二个目标，
 *      界面不能又弹一个"已保存"让用户去找不存在的东西。
 *   4. **任务标题/日程日期没填就不发请求**（规格 §5.3 最后一条）。
 *   5. **不能转成真 PNG 的资产提前挡住**，不让用户填完表单才撞错。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus, { ElMessage } from 'element-plus'
import { createRouter, createMemoryHistory } from 'vue-router'
import InboxExportDialog from '../../src/modules/inbox/components/InboxExportDialog.vue'

const calls = vi.hoisted(() => ({
  exportItem: vi.fn(),
  listExports: vi.fn(),
  listAll: vi.fn(),
  info: vi.fn(),
  /** 终态动作。这个对话框一次都不该碰它——放进桩里就是为了能断言"没被调用"。 */
  confirmAction: vi.fn(),
}))
vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    inbox: {
      exportItem: calls.exportItem,
      listExports: calls.listExports,
      confirmAction: calls.confirmAction,
      file: calls.confirmAction,
    },
    cases: { listAll: calls.listAll },
    capture: { info: calls.info },
    emit: vi.fn(),
  },
}))

let wrapper: VueWrapper | undefined
afterEach(() => { wrapper?.unmount(); vi.restoreAllMocks(); vi.resetAllMocks() })

function receipt(overrides = {}) {
  return {
    receiptId: 'op-1',
    inboxItemId: 'i1',
    targetKind: 'knowledge',
    targetId: 'n1',
    targetAssetId: 'sha.png',
    targetLabel: '截图沉淀',
    targetPath: null,
    state: 'committed',
    error: null,
    createdAt: '',
    updatedAt: '',
    ...overrides,
  }
}

interface SetupOptions {
  receipts?: unknown[]
  mediaType?: string
  exportResult?: { ok: boolean; data?: unknown; error?: string }
  item?: Record<string, unknown>
}

async function setup(options: SetupOptions = {}) {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/knowledge', name: 'knowledge', component: { template: '<div />' } },
      { path: '/cases/:id', name: 'case-detail', component: { template: '<div />' } },
      { path: '/tasks', name: 'tasks', component: { template: '<div />' } },
      { path: '/calendar', name: 'calendar', component: { template: '<div />' } },
    ],
  })
  await router.push('/knowledge')
  await router.isReady()
  calls.listExports.mockResolvedValue({ ok: true, data: options.receipts ?? [] })
  calls.listAll.mockResolvedValue({ ok: true, data: [{ id: 'c1', caseName: '测试案件', caseNo: '(2026)测01号' }] })
  calls.info.mockResolvedValue({
    ok: true,
    data: { id: 'a1', mediaType: options.mediaType ?? 'image/png', originalName: '截图.png' },
  })
  calls.exportItem.mockResolvedValue(options.exportResult ?? { ok: true, data: receipt() })
  wrapper = mount(InboxExportDialog, {
    props: {
      modelValue: true,
      item: {
        id: 'i1',
        title: '一张截图',
        contentText: '截图里的文字',
        assetId: 'a1',
        status: 'pending',
        ...(options.item ?? {}),
      },
    },
    global: {
      plugins: [router, ElementPlus],
      stubs: {
        InboxAssetPreview: true,
        // ElDialog 默认 teleport 到 body；换成同步渲染的壳，让断言留在组件自身。
        ElDialog: {
          props: ['modelValue', 'title'],
          template: '<section v-if="modelValue" role="dialog" :aria-label="title"><slot /><slot name="footer" /></section>',
        },
      },
    },
  })
  await flushPromises()
  return { wrapper, router }
}

/**
 * 切目标 tab。
 *
 * 点 `<label>` 在 jsdom 里不会转发到隐藏的 `<input>`（真实浏览器会），Element Plus 的
 * radio 又只认 input 的 change——所以直接对 original input setValue。踩过一次：
 * 点 label 之后四个 tab 看着都在，表单却纹丝不动。
 */
async function pickTab(w: VueWrapper, label: string) {
  const labels = w.findAll('label.el-radio-button')
  const index = labels.findIndex((node) => node.text().includes(label))
  expect(index, `未找到目标 tab：${label}`).toBeGreaterThanOrEqual(0)
  await labels[index].find('input[type="radio"]').setValue(true)
  await flushPromises()
}

const activeTab = (w: VueWrapper) =>
  w.findAll('label.el-radio-button').find((node) => node.classes().includes('is-active'))!

/** 提交按钮。不能按 `<footer>` 找——对话框的 #footer 是具名插槽，测试壳不造 footer 标签。 */
const submit = (w: VueWrapper) => w.findAll('button').find((node) => node.text() === '另存')!

/** 成功提示是全局 toast，不在 wrapper 里——按内容断言它说了什么。 */
function successSpy() {
  return vi.spyOn(ElMessage, 'success').mockImplementation(() => ({}) as any)
}

describe('multi-target export dialog', () => {
  it('opens on the knowledge target for an image item and only ever calls the export command', async () => {
    const { wrapper } = await setup()
    expect(activeTab(wrapper).text()).toContain('知识')

    const success = successSpy()
    await submit(wrapper).trigger('click')
    await flushPromises()
    expect(calls.exportItem).toHaveBeenCalledTimes(1)
    expect(calls.confirmAction).not.toHaveBeenCalled()
    const [payload] = calls.exportItem.mock.calls[0]
    expect(payload.inboxItemId).toBe('i1')
    expect(payload.target.kind).toBe('knowledge')
    expect(payload.target.title).toBe('一张截图')
    expect(payload.operationId).toMatch(/^exp-/)
    expect(success).toHaveBeenCalledWith('已另存到知识')
  })

  it('uses a fresh operation id for every explicit export, so a second target is not a conflict', async () => {
    const { wrapper } = await setup()
    await submit(wrapper).trigger('click')
    await flushPromises()
    await pickTab(wrapper, '任务')
    await submit(wrapper).trigger('click')
    await flushPromises()
    expect(calls.exportItem).toHaveBeenCalledTimes(2)
    const [first, second] = calls.exportItem.mock.calls
    expect(second[0].target.kind).toBe('task')
    expect(second[0].operationId).not.toBe(first[0].operationId)
  })

  it('blocks the knowledge target for an asset that cannot become a real PNG', async () => {
    const { wrapper } = await setup({ mediaType: 'image/heic' })
    const knowledgeTab = wrapper.findAll('label.el-radio-button').find((node) => node.text().includes('知识'))!
    expect(knowledgeTab.find('input[type="radio"]').attributes('disabled')).toBeDefined()

    // 挡住之后不能静默：要明说为什么知识不可用，而不是让用户点下去才撞错。
    expect(wrapper.get('[role="alert"]').text()).toContain('image/heic')
    expect(submit(wrapper).attributes('disabled')).toBeDefined()
  })

  it('requires a task name and an event date before it will submit', async () => {
    const { wrapper } = await setup()
    await pickTab(wrapper, '任务')
    // 标题预填了收件项标题，所以此刻可提交；清空后必须挡住。
    expect(submit(wrapper).attributes('disabled')).toBeUndefined()
    await wrapper.get('input[aria-label="任务标题"]').setValue('')
    await flushPromises()
    expect(submit(wrapper).attributes('disabled')).toBeDefined()
    expect(calls.exportItem).not.toHaveBeenCalled()

    await pickTab(wrapper, '日程')
    await wrapper.get('input[aria-label="日程日期"]').setValue('')
    await flushPromises()
    expect(submit(wrapper).attributes('disabled')).toBeDefined()
  })

  it('says "already saved" instead of a fresh success when the backend replays', async () => {
    const { wrapper } = await setup({ exportResult: { ok: true, data: receipt({ replayed: true }) } })
    const success = successSpy()
    await submit(wrapper).trigger('click')
    await flushPromises()
    expect(success).toHaveBeenCalledWith('这条收件项此前已另存到同一目标')
  })

  it('shows the backend conflict message instead of pretending it saved', async () => {
    const { wrapper } = await setup({
      exportResult: { ok: false, error: 'CAS-3004|这个操作标识已经用于另存到knowledge（参数不同）' },
    })
    await submit(wrapper).trigger('click')
    await flushPromises()
    expect(wrapper.get('[role="alert"]').text()).toContain('CAS-3004')
  })

  it('lists existing receipts and routes each target kind to its own view', async () => {
    const { wrapper, router } = await setup({
      receipts: [
        receipt({ receiptId: 'op-k', targetKind: 'knowledge', targetId: 'n1', targetLabel: '截图沉淀' }),
        receipt({ receiptId: 'op-c', targetKind: 'case', targetId: 'f1', targetAssetId: null, targetLabel: '测试案件 · 截图.png', targetPath: '/tmp/x.png' }),
        receipt({ receiptId: 'op-e', targetKind: 'event', targetId: 'e1', targetAssetId: null, targetLabel: '举证期限核对' }),
        receipt({ receiptId: 'op-f', targetKind: 'task', targetId: null, targetAssetId: null, targetLabel: '', state: 'failed', error: '案件不存在' }),
      ],
    })
    const list = wrapper.get('[aria-label="已另存目标"]')
    expect(list.text()).toContain('截图沉淀')
    expect(list.text()).toContain('测试案件')
    expect(list.text()).toContain('举证期限核对')
    expect(list.text()).toContain('上次失败')

    const openButtons = list.findAll('button').filter((node) => node.text() === '打开')
    expect(openButtons).toHaveLength(4)
    // 失败且没有目标 ID 的回执不给"打开"——点了只会跳到一个空的查询参数上。
    expect(openButtons[3].attributes('disabled')).toBeDefined()
    const openAt = (index: number) =>
      wrapper!.get('[aria-label="已另存目标"]').findAll('button').filter((node) => node.text() === '打开')[index]
    // 路由跳转是异步的；而且每次跳转后列表会重渲染，DOM 节点被换掉，必须重新取。
    await openAt(0).trigger('click'); await flushPromises()
    expect(router.currentRoute.value.path).toBe('/knowledge')
    await openAt(1).trigger('click'); await flushPromises()
    expect(router.currentRoute.value.name).toBe('case-detail')
    await openAt(2).trigger('click'); await flushPromises()
    expect(router.currentRoute.value.name).toBe('calendar')
  })

  it('每一类目标的"打开"都带上目标视图真的会读的参数', async () => {
    // 曾经这里写的是 `?focus=`，而 TasksView 读的是 `edit`、没有任何视图读 `focus`：
    // 四个"打开"里两个是死链，点完只是把 URL 换掉，页面停在原地。
    const { wrapper, router } = await setup({
      receipts: [
        receipt({ receiptId: 'op-k', targetKind: 'knowledge', targetId: 'n1' }),
        receipt({ receiptId: 'op-t', targetKind: 'task', targetId: 't1' }),
        receipt({ receiptId: 'op-e', targetKind: 'event', targetId: 'e1' }),
      ],
    })
    const openAt = (index: number) =>
      wrapper!.get('[aria-label="已另存目标"]').findAll('button').filter((node) => node.text() === '打开')[index]

    await openAt(0).trigger('click'); await flushPromises()
    expect(router.currentRoute.value.query.select).toBe('n1')
    await openAt(1).trigger('click'); await flushPromises()
    expect(router.currentRoute.value.query.edit).toBe('t1')
    await openAt(2).trigger('click'); await flushPromises()
    expect(router.currentRoute.value.query.event).toBe('e1')
  })

  it('offers the case target without requiring an asset, and says OCR is a separate step', async () => {
    const { wrapper } = await setup({ item: { assetId: null, linkedCaseId: 'c1' } })
    await pickTab(wrapper, '案件')
    expect(wrapper.text()).toContain('不会自动上传或排队 OCR')
    await submit(wrapper).trigger('click')
    await flushPromises()
    expect(calls.exportItem.mock.calls[0][0].target).toMatchObject({
      kind: 'case',
      caseId: 'c1',
      fileCategory: 'evidence',
    })
  })
})
