// @vitest-environment jsdom
/**
 * 统一捕获弹窗的 V2 入口（规格 §3.2）
 *
 * 守住的边界：
 *   1. **compose 入口是 文字|截图|粘贴|文件 四个页签**，默认停在文字，
 *      不因为打开弹窗就擅自去截图或读剪贴板（规格 §1"不擅自启用"）。
 *   2. **截图/粘贴与 Inbox 页共用同一个 capture service**：这里不允许
 *      自己再实现一套持久化，否则同一张图两个入口落到两处目录。
 *   3. **每次用户动作一个新的 operationId**：后端据此幂等，重试不重复入库。
 *   4. **暂存卡可移除，但移除不动收件箱里那条记录**。
 *   5. **"内容已存但建议失败"与"捕获失败"是两回事**：前者要明说内容已入库、
 *      允许离开和重试；后者留在 compose 让用户改完再试。
 */
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, shallowMount } from '@vue/test-utils'
import ElementPlus, { ElMessage } from 'element-plus'
import UnifiedCaptureDialog from '../../src/shared/components/UnifiedCaptureDialog.vue'

const mock = vi.hoisted(() => ({
  add: vi.fn(),
  confirm: vi.fn(),
  judge: vi.fn(),
  importFile: vi.fn(),
  screen: vi.fn(),
  clipboard: vi.fn(),
}))
vi.mock('vue-router', () => ({ useRouter: () => ({ push: vi.fn() }) }))
vi.mock('../../src/core/mockData', () => ({ isTauriRuntime: () => true }))
vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    cases: { list: async () => ({ ok: true, data: { items: [] } }) },
    inbox: { add: mock.add, confirmAction: mock.confirm, quickJudge: mock.judge },
    capture: { importFile: mock.importFile, screen: mock.screen, clipboard: mock.clipboard },
  },
}))

async function open(initialAction = 'create_task') {
  const wrapper = shallowMount(UnifiedCaptureDialog, {
    props: { modelValue: false, initialAction: initialAction as 'create_task' },
    global: {
      plugins: [ElementPlus],
      renderStubDefaultSlot: true,
      stubs: { ElDialog: { template: '<section><slot name="header"/><slot/><slot name="footer"/></section>' } },
    },
  })
  await wrapper.setProps({ modelValue: true })
  await flushPromises()
  // shallowMount 会把 ElButton 换成 stub（renderStubDefaultSlot 让插槽文字照常渲染），
  // 所以按钮要用 findAllComponents({name:'ElButton'}) 找，不能用 querySelector('button')。
  const button = (name: string) => wrapper.findAllComponents({ name: 'ElButton' }).find((item) => item.text() === name)
  const buttonLike = (fragment: string) => wrapper.findAllComponents({ name: 'ElButton' }).find((item) => item.text().includes(fragment))
  const tab = (label: string) => wrapper.findAll('button[role="tab"]').find((item) => item.text().includes(label))
  return { wrapper, button, buttonLike, tab }
}

beforeEach(() => {
  vi.clearAllMocks()
  mock.add.mockResolvedValue({ ok: true, data: 'text-id' })
  mock.confirm.mockResolvedValue({ ok: true, data: { success: true, task: { id: 'task-id' } } })
  mock.importFile.mockResolvedValue({ ok: true, data: { inboxItemId: 'file-id', assetId: 'asset-id' } })
})

describe('UnifiedCaptureDialog 四入口', () => {
  it('入口是 文字|截图|粘贴|文件，默认停在文字', async () => {
    const { wrapper, tab } = await open()
    const labels = wrapper.findAll('button[role="tab"]').map((item) => item.text())
    expect(labels.join('|')).toBe('文字|截图|粘贴|文件')
    expect(wrapper.find('textarea').exists(), '默认停在文字页签').toBe(true)
    // 打开弹窗不擅自截图/读剪贴板
    expect(mock.screen).not.toHaveBeenCalled()
    expect(mock.clipboard).not.toHaveBeenCalled()
    expect(tab('文字')!.attributes('aria-selected')).toBe('true')
  })

  it('截图取消是正常结果：不弹错误，也不留一张空卡', async () => {
    mock.screen.mockResolvedValue({ ok: true, data: { status: 'cancelled' } })
    const { wrapper, tab, buttonLike } = await open()
    const info = vi.spyOn(ElMessage, 'info').mockImplementation(() => ({}) as never)
    const err = vi.spyOn(ElMessage, 'error').mockImplementation(() => ({}) as never)
    await tab('截图')!.trigger('click')
    await flushPromises()
    await buttonLike('区域截图')!.trigger('click')
    await flushPromises()
    expect(err, '用户按 Esc 不是错误').not.toHaveBeenCalled()
    expect(info).toHaveBeenCalled()
    expect(wrapper.findAll('.capture-chip')).toHaveLength(0)
    info.mockRestore(); err.mockRestore()
  })

  it('截图成功后进暂存清单，可移除；移除不动收件箱里那条', async () => {
    mock.screen.mockResolvedValue({ ok: true, data: { status: 'captured', inboxItemId: 'shot-1', assetId: 'asset-1' } })
    const { wrapper, tab, buttonLike, button } = await open()
    await tab('截图')!.trigger('click')
    await flushPromises()
    await buttonLike('区域截图')!.trigger('click')
    await flushPromises()

    const chips = wrapper.findAll('.capture-chip')
    expect(chips).toHaveLength(1)
    expect(wrapper.text()).toContain('区域截图')
    // 提交按钮此时应该可用：暂存的内容就是一批要处理的内容
    expect(button('继续'), '暂存了内容就该能直接继续').toBeTruthy()

    await chips[0].findComponent({ name: 'ElButton' }).trigger('click')
    await flushPromises()
    expect(wrapper.findAll('.capture-chip.removed')).toHaveLength(1)
    expect(wrapper.text()).toContain('已移出本次')
    // 移除只是"这批不处理了"，收件箱里那条还在（没有删除调用）
    expect(mock.add).not.toHaveBeenCalled()
  })

  it('每次捕获动作一个新的 operationId，后端据此幂等', async () => {
    mock.screen.mockResolvedValue({ ok: true, data: { status: 'captured', inboxItemId: 'shot-1', assetId: 'a1' } })
    const { wrapper, tab, buttonLike } = await open()
    await tab('截图')!.trigger('click')
    await flushPromises()
    const region = () => buttonLike('区域截图')!
    await region().trigger('click')
    await flushPromises()
    await region().trigger('click')
    await flushPromises()
    const ids = mock.screen.mock.calls.map((call) => call[0])
    expect(ids).toHaveLength(2)
    expect(new Set(ids).size, '两次用户动作必须是两个 ID').toBe(2)
    // 同一个 ID 重试才会命中幂等；换 ID 是用户明确要再存一份
    expect(ids[0]).toMatch(/^dlg-shot-/)
  })

  it('文件走统一捕获协议，不再走 inbox.add(file)', async () => {
    const { wrapper } = await open()
    await wrapper.find('textarea').setValue('整理材料')
    window.dispatchEvent(new CustomEvent('casy:file-drop', { detail: { paths: ['/tmp/传票.pdf'] } }))
    await flushPromises()
    expect(mock.add.mock.calls.some((call) => call[0] === 'file'), '文件不该再走 add(file)').toBe(false)
    await wrapper.findAllComponents({ name: 'ElButton' }).find((item) => item.text() === '继续')!.trigger('click')
    await flushPromises()
    expect(mock.importFile).toHaveBeenCalledWith(expect.stringMatching(/^dlg-imp-/), '/tmp/传票.pdf')
  })

  it('完成页逐条报告每一项，而不是只有一个总数', async () => {
    mock.screen.mockResolvedValue({ ok: true, data: { status: 'captured', inboxItemId: 'shot-1', assetId: 'a1' } })
    mock.importFile.mockResolvedValue({ ok: true, data: { inboxItemId: 'file-1', assetId: 'f1' } })
    const { wrapper, tab, buttonLike, button } = await open()
    await wrapper.find('textarea').setValue('补充技术资料')
    await tab('截图')!.trigger('click')
    await flushPromises()
    await buttonLike('区域截图')!.trigger('click')
    await flushPromises()
    window.dispatchEvent(new CustomEvent('casy:file-drop', { detail: { paths: ['/tmp/对比文件.pdf'] } }))
    await flushPromises()

    // 没有文字之外的正文要走建议分支，这里手动走到 review → done
    await wrapper.findAllComponents({ name: 'ElButton' }).find((item) => item.text() === '继续')!.trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('确认处理')
    await wrapper.findAllComponents({ name: 'ElButton' }).find((item) => item.text() === '确认处理')!.trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('处理完成')
    const items = wrapper.findAll('.done-stage__items li').map((item) => item.text())
    expect(items).toHaveLength(3)
    expect(items.join('|')).toContain('文字记录')
    expect(items.join('|')).toContain('区域截图')
    expect(items.join('|')).toContain('对比文件.pdf')
  })

  it('内容已存但建议失败：明说"已存入 Inbox"，允许直接离开', async () => {
    mock.judge.mockResolvedValue({ ok: false, error: 'AI 未配置' })
    const { wrapper } = await open('auto')
    await wrapper.find('textarea').setValue('明天下午三点提交材料')
    await wrapper.findAllComponents({ name: 'ElButton' }).find((item) => item.text() === '存入收件箱')!.trigger('click')
    await flushPromises()
    expect(mock.add, '内容必须真的存进去了').toHaveBeenCalled()
    expect(wrapper.text()).toContain('已存入 Inbox，建议生成失败')
    expect(wrapper.text()).toContain('已经安全存进收件箱')
    // 允许离开：关闭按钮可用
    const close = wrapper.findAllComponents({ name: 'ElButton' }).find((item) => item.text() === '关闭')
    expect(close!.props('disabled')).toBeFalsy()
  })

  it('捕获阶段失败时留在 compose，输入不丢，可重试', async () => {
    mock.importFile.mockResolvedValueOnce({ ok: false, error: '磁盘空间不足' })
    const { wrapper } = await open()
    await wrapper.find('textarea').setValue('明天下午三点半提交材料')
    window.dispatchEvent(new CustomEvent('casy:file-drop', { detail: { paths: ['/tmp/a.pdf'] } }))
    await flushPromises()
    await wrapper.findAllComponents({ name: 'ElButton' }).find((item) => item.text() === '继续')!.trigger('click')
    await flushPromises()
    expect(wrapper.find('textarea').exists(), '失败后必须留在 compose').toBe(true)
    expect(wrapper.find('textarea').element).toHaveProperty('value', '明天下午三点半提交材料')
    expect(wrapper.text()).toContain('a.pdf')
    expect(wrapper.text()).not.toContain('已存入 Inbox，建议生成失败')
  })
})
