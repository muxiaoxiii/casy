// @vitest-environment jsdom
/**
 * 披露历史界面（M1.5 / 不变量 20）
 *
 * 守住的边界（与 Rust 侧 `dossier/disclosure.rs` 一致，逐条有对应 Rust 测试）：
 *   1. **只读**。没有任何写入口——手补一条披露事件就是伪造交付历史。
 *   2. **四要素齐全**：时间、哪些文件、哪个版本（blob）、发给谁。少一个都答不出问题。
 *   3. **manifest 永久保留，字节可以清**：这个判据必须写在界面上，
 *      否则没人知道产物删了之后还能不能查。
 *   4. **没有披露记录必须说出来**，不静默跳过。
 *   5. **未知留空**：收件人、渠道、时间没登记就显示"未登记"，不猜。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus, { ElMessage } from 'element-plus'
import { createI18n } from 'vue-i18n'
import DossierDisclosureView from '../../src/modules/dossier/views/DossierDisclosureView.vue'

const context = vi.hoisted(() => ({ on: () => () => {} } as Record<string, unknown>))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: context }))

let wrapper: VueWrapper | undefined
afterEach(() => wrapper?.unmount())

function event(overrides: Record<string, unknown> = {}) {
  return {
    id: 'p1',
    type: 'export_client',
    exportId: 'e1',
    specId: 's1',
    specName: '中文卷',
    recipient: '请求方甲',
    recipientKind: 'client',
    channel: 'mail',
    occurredAt: '2026-11-14 10:00:00',
    actor: '界面操作',
    subject: '中文卷 发给 请求方甲',
    payload: { specVersion: 3, glossaryVersion: 1 },
    itemCount: 2,
    createdBy: null,
    items: [
      {
        fileId: 'f1',
        fileName: '甲意见陈述.pdf',
        relativePath: '404号/甲意见陈述.pdf',
        blobSha256: 'a'.repeat(64),
        destination: '404号/甲意见陈述.pdf',
        fileSize: 1024,
      },
      {
        fileId: 'f2',
        fileName: '乙意见陈述.pdf',
        relativePath: '405号/乙意见陈述.pdf',
        blobSha256: 'b'.repeat(64),
        destination: '405号/乙意见陈述.pdf',
        fileSize: null,
      },
    ],
    ...overrides,
  }
}

function stubService(events: Record<string, unknown>[] = [event()]) {
  const calls: Record<string, unknown[][]> = {}
  const stubs = {
    disclosureEvents: vi.fn(async (query: unknown) => {
      ;(calls.disclosureEvents ||= []).push([query])
      return { ok: true, data: events }
    }),
    disclosureEvent: vi.fn(async (eventId: string) => {
      ;(calls.disclosureEvent ||= []).push([eventId])
      return { ok: true, data: events.find((item) => item.id === eventId) || null }
    }),
    disclosuresForFile: vi.fn(async (fileId: string) => {
      ;(calls.disclosuresForFile ||= []).push([fileId])
      return { ok: true, data: fileId ? events : [] }
    }),
    disclosureDimensions: vi.fn(async () => ({
      ok: true,
      data: { eventTypes: ['export_client'], recipientKinds: ['client'] },
    })),
  }
  Object.assign(context, { dossier: stubs })
  return { stubs, calls }
}

async function setup(events: Record<string, unknown>[] = [event()]) {
  const { stubs, calls } = stubService(events)
  wrapper = mount(DossierDisclosureView, {
    global: {
      plugins: [
        ElementPlus,
        createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
      ],
    },
  })
  await flushPromises()
  return { stubs, calls, view: wrapper }
}

describe('dossier disclosure view', () => {
  it('answers who got which version of which file when', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('什么时间')
    expect(text).toContain('哪个版本')
    expect(text).toContain('发给谁')
    // 四要素都要在列表里出现。
    expect(text).toContain('2026-11-14 10:00:00')
    expect(text).toContain('请求方甲')
    expect(text).toContain('导出给委托人')
    expect(text).toContain('mail')
    expect(text).toContain('中文卷')
  })

  it('offers no way to add, edit or delete a disclosure event', async () => {
    const { view } = await setup()
    const text = view.text()
    // 手补一条就是伪造交付历史。
    expect(text).toContain('只读')
    expect(text).toContain('手补一条就是伪造交付历史')
    // 没有任何写操作按钮。
    const buttons = view.findAll('button').map((button) => button.text())
    expect(buttons.some((label) => /新增|添加|编辑|删除|修改/.test(label))).toBe(false)
    // 也没有选择器去改事件的类型或收件方。
    const selects = view.findAll('.dossier-panel .el-select')
    for (const select of selects) {
      expect(select.text()).not.toMatch(/export_client|export_court|export_opposing|export_internal/)
    }
  })

  it('says the manifest outlives the exported bytes', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('manifest 永久保留')
    expect(text).toContain('字节可以清')
  })

  it('lists every item with its blob version', async () => {
    const { view } = await setup()
    // 默认选中第一行，逐项表随之展开。
    const text = view.text()
    expect(text).toContain('404号/甲意见陈述.pdf')
    expect(text).toContain('405号/乙意见陈述.pdf')
    // blob 是"哪个版本"的唯一凭据。
    expect(text).toContain('a'.repeat(16))
    expect(text).toContain('b'.repeat(16))
    // 没登记体积就说未知，不猜 0。
    expect(text).toContain('未知')
  })

  it('shows 未登记 instead of guessing when a fact is missing', async () => {
    const { view } = await setup([
      event({
        recipient: null,
        recipientKind: null,
        channel: null,
        occurredAt: null,
        subject: null,
        actor: null,
        payload: null,
        items: [],
      }),
    ])
    const text = view.text()
    expect(text).toContain('未登记')
    // 不得用当前时间、当前路径或模型知识把空格填上。
    expect(text).not.toMatch(/2026-11-1[0-9]|2027-/)
  })

  it('filters by blob so "which version went to whom" is answerable', async () => {
    const { view, calls } = await setup()
    const hash = view.findAll('input[placeholder="某个内容版本发给过谁"]').at(-1)
    await hash.setValue('a'.repeat(64))
    await flushPromises()
    // 取最后一次调用：第一次是挂载时的全量查询。
    const query = (calls.disclosureEvents.at(-1)![0] as { blobSha256?: string }).blobSha256
    expect(query).toBe('a'.repeat(64))
  })

  it('looks up every disclosure of one file instance', async () => {
    const { view, calls } = await setup()
    const input = view.findAll('input[placeholder*="这个文件实例发出过哪些版本"]').at(-1)
    await input.setValue('f1')
    await flushPromises()
    await view.findAll('button').find((b) => b.text() === '按文件实例反查')!.trigger('click')
    await flushPromises()
    expect(calls.disclosuresForFile).toBeDefined()
    expect(calls.disclosuresForFile[0][0]).toBe('f1')
  })

  it('surfaces a read failure instead of showing an empty history', async () => {
    const error = vi.spyOn(ElMessage, 'error')
    stubService()
    context.dossier.disclosureEvents = vi.fn(async () => ({
      ok: false,
      error: '读不到披露历史',
    }))
    wrapper = mount(DossierDisclosureView, {
      global: {
        plugins: [
          ElementPlus,
          createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
        ],
      },
    })
    await flushPromises()
    expect(error).toHaveBeenCalled()
    // 空列表看起来像"查过了，没有记录"，那是谎——错误必须留在界面上。
    expect(wrapper.text()).toContain('读不到披露历史')
    expect(wrapper.text()).toContain('不是「查过了，没有披露记录」')
  })
})
