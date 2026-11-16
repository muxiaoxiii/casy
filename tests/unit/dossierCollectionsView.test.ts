// @vitest-environment jsdom
/**
 * 集合级视图界面（M1.7 · 设计文档 §12.1）
 *
 * 守住的边界（与 Rust 侧 `dossier/collections.rs` 一致，逐条有对应 Rust 测试）：
 *   1. **没有删除入口**。§12.1 规则 1：高覆盖率只是候选，不是删除理由。
 *      覆盖率再好看，界面也不许长出"清理"按钮。
 *   2. **受保护就不许裁决**。任一侧受保护时裁决按钮必须禁用。
 *   3. **集合增减要给样例**，不能只给一个计数让人猜。
 *   4. **节选谱系空的时候要说为什么**。`dossier_representations` 还没建，
 *      空列表看起来像"查过了，没有节选"——那是谎。
 *   5. **裁决必须带理由**，且只改显示状态，不动任何文件。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus, { ElMessage, ElMessageBox } from 'element-plus'
import { createI18n } from 'vue-i18n'
import DossierCollectionsView from '../../src/modules/dossier/views/DossierCollectionsView.vue'

const context = vi.hoisted(() => ({ on: () => () => {} } as Record<string, unknown>))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: context }))

let wrapper: VueWrapper | undefined
afterEach(() => wrapper?.unmount())

function mirrorRow(overrides: Record<string, unknown> = {}) {
  return {
    sourceCollectionId: 'c-a',
    sourcePath: '/Volumes/nas/甲案',
    targetCollectionId: 'c-b',
    targetPath: '/Volumes/nas/甲案-镜像',
    commonBlobCount: 98,
    sourceCoverage: 0.98,
    targetCoverage: 0.98,
    pathConsistency: 0.95,
    nameChangeRate: 0.12,
    onlyInSourceCount: 2,
    onlyInTargetCount: 0,
    contentChangedAtSamePath: 1,
    onlyInSourceSamples: ['甲案/内部批注.txt', '甲案/代理费报价.pdf'],
    onlyInTargetSamples: [],
    protected: false,
    sourceProtectionPolicy: 'readonly',
    targetProtectionPolicy: 'readonly',
    deletable: false,
    status: 'candidate',
    ...overrides,
  }
}

function snapshotRow(overrides: Record<string, unknown> = {}) {
  return {
    snapshotCollectionId: 'c-snap',
    snapshotPath: '/Volumes/nas/甲案-20260101',
    coveredCollectionId: 'c-a',
    coveredPath: '/Volumes/nas/甲案',
    capturedAt: '2026-01-01 09:00:00',
    coverage: 0.98,
    addedInCovered: 3,
    contentChangedAtSamePath: 2,
    addedSamples: ['甲案/新意见陈述.pdf'],
    protected: false,
    deletable: false,
    status: 'candidate',
    ...overrides,
  }
}

function distributionRow(overrides: Record<string, unknown> = {}) {
  return {
    collectionId: 'c-a',
    collectionPath: '/Volumes/nas/甲案',
    protectionPolicy: 'readonly',
    eventId: 'p1',
    eventType: 'export_client',
    recipient: '请求方甲',
    recipientKind: 'client',
    occurredAt: '2026-11-14 10:00:00',
    exportId: 'e1',
    eventItemCount: 12,
    intersectionCount: 10,
    intersectionRatio: 0.8333,
    onlyInCollectionCount: 2,
    onlyInEventCount: 1,
    samples: ['甲案/甲意见陈述.pdf'],
    deletable: false,
    ...overrides,
  }
}

function views(overrides: Record<string, unknown> = {}) {
  return {
    mirrorCandidates: [mirrorRow()],
    snapshotRelations: [snapshotRow()],
    distributionSets: [distributionRow()],
    excerptLineage: [],
    excerptLineageNote:
      '节选谱系目前没有事实来源：dossier_representations 表尚未建立（M1 未建），因此这里返回的是说明而不是空列表。',
    mirrorThreshold: 0.9,
    collectionsConsidered: 2,
    collectionsTruncated: 0,
    notes: ['共比较 2 个集合。'],
    ...overrides,
  }
}

function stubService(data: Record<string, unknown> = views()) {
  const calls: Record<string, unknown[][]> = {}
  const stubs = {
    collectionViews: vi.fn(async (mirrorThreshold: unknown) => {
      ;(calls.collectionViews ||= []).push([mirrorThreshold])
      return { ok: true, data }
    }),
    setCollectionLinkStatus: vi.fn(async (input: unknown) => {
      ;(calls.setCollectionLinkStatus ||= []).push([input])
      return { ok: true }
    }),
  }
  Object.assign(context, { dossier: stubs })
  return { stubs, calls }
}

async function setup(data: Record<string, unknown> = views()) {
  stubService(data)
  wrapper = mount(DossierCollectionsView, {
    global: {
      plugins: [
        ElementPlus,
        createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
      ],
    },
  })
  await flushPromises()
  return { view: wrapper }
}

function calls() {
  return (context.dossier as unknown as { collectionViews: { mock: { calls: unknown[][] } } })
    .collectionViews.mock.calls
}

describe('dossier collections view', () => {
  it('shows all four §12.1 views with the numbers that back them up', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('集合镜像候选')
    expect(text).toContain('快照关系')
    expect(text).toContain('分发集合')
    expect(text).toContain('节选谱系')
    // 覆盖率要给数，路径要给样例。
    expect(text).toContain('98.0%')
    expect(text).toContain('甲案/内部批注.txt')
    expect(text).toContain('甲案/新意见陈述.pdf')
    expect(text).toContain('同路径换内容 1 个')
    expect(text).toContain('2026-01-01 09:00:00')
    expect(text).toContain('请求方甲')
  })

  it('offers no delete entry point no matter how high the coverage is', async () => {
    // 98% 双向覆盖，看起来最像"可以清理"的一种情况。
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('高覆盖率只是候选')
    expect(text).toContain('没有任何删除入口')
    const buttons = view.findAll('button').map((button) => button.text())
    for (const label of buttons) {
      expect(label).not.toMatch(/删除|清理|移除|归档/)
    }
    // 裁决按钮只有"是/不是"，没有"删除这一组"。
    expect(buttons).toContain('是镜像')
    expect(buttons).toContain('不是')
    expect(buttons).toContain('是快照')
  })

  it('disables adjudication when either side is protected', async () => {
    const { view } = await setup(
      views({
        mirrorCandidates: [mirrorRow({ protected: true, targetProtectionPolicy: 'protected' })],
      }),
    )
    const buttons = view.findAll('button').filter((button) => button.text() === '是镜像')
    expect(buttons.length).toBe(1)
    expect((buttons[0].element as HTMLButtonElement).disabled).toBe(true)
    expect(view.text()).toContain('受保护')
  })

  it('records a human adjudication only with a stated reason', async () => {
    const prompt = vi.spyOn(ElMessageBox, 'prompt').mockResolvedValue({ value: '两侧 blob 集合一致' } as never)
    const { view } = await setup()
    await view.findAll('button').find((button) => button.text() === '是镜像')!.trigger('click')
    await flushPromises()
    expect(prompt).toHaveBeenCalled()
    expect(context.dossier.setCollectionLinkStatus).toHaveBeenCalledTimes(1)
    const input = (context.dossier.setCollectionLinkStatus as unknown as { mock: { calls: unknown[][] } }).mock
      .calls[0][0] as Record<string, unknown>
    expect(input.type).toBe('mirror')
    expect(input.status).toBe('confirmed')
    expect(input.reason).toBe('两侧 blob 集合一致')
    expect(input.sourceCollectionId).toBe('c-a')
    expect(input.targetCollectionId).toBe('c-b')
  })

  it('refuses an adjudication with no reason', async () => {
    const warning = vi.spyOn(ElMessage, 'warning')
    vi.spyOn(ElMessageBox, 'prompt').mockResolvedValue({ value: '   ' } as never)
    const { view } = await setup()
    await view.findAll('button').find((button) => button.text() === '不是')!.trigger('click')
    await flushPromises()
    expect(warning.mock.calls.some((call) => String(call[0]).includes('理由不能为空'))).toBe(true)
    expect(context.dossier.setCollectionLinkStatus).not.toHaveBeenCalled()
  })

  it('explains why excerpt lineage is empty instead of showing an empty list', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('这个视图为什么是空的')
    expect(text).toContain('dossier_representations')
    expect(text).toContain('没有事实来源')
  })

  it('labels an unconfirmed page map as unconfirmed rather than hiding the row', async () => {
    const { view } = await setup(
      views({
        excerptLineage: [
          {
            derivationId: 'd1',
            kind: 'excerpt',
            sourceRepresentationId: 'rep-1',
            derivedRepresentationId: null,
            pageMap: null,
            pageMapConfirmed: false,
            status: 'candidate',
            evidence: null,
          },
        ],
      }),
    )
    const text = view.text()
    // 规则 4：不隐藏整行。
    expect(text).toContain('d1')
    expect(text).toContain('页码未确认')
  })

  it('shows the threshold actually used and flags it as a placeholder', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('本次阈值 90.0%')
    expect(text).toContain('占位值')
    expect(text).toContain('C-12')
  })

  it('says how many collections were compared and how many were truncated', async () => {
    const { view } = await setup(views({ collectionsConsidered: 7, collectionsTruncated: 3 }))
    const text = view.text()
    expect(text).toContain('参与比较的集合 7')
    expect(text).toContain('被上限截掉 3 个')
  })

  it('surfaces a read failure instead of showing four empty views', async () => {
    const error = vi.spyOn(ElMessage, 'error')
    stubService()
    context.dossier.collectionViews = vi.fn(async () => ({ ok: false, error: '读不到集合视图' }))
    wrapper = mount(DossierCollectionsView, {
      global: {
        plugins: [
          ElementPlus,
          createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
        ],
      },
    })
    await flushPromises()
    expect(error).toHaveBeenCalled()
    expect(wrapper.text()).toContain('读不到集合视图')
  })
})
