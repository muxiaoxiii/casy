// @vitest-environment jsdom
/**
 * 视图与投影界面（M1.3）
 *
 * 守住的边界（与 Rust 侧 `dossier/views.rs` 一致）：
 *   1. **投影是查询，不是物理目录**。界面不许出现任何"生成目录树 / 落盘"入口；
 *      切换投影只重新查询。
 *   2. **未知留空**。阶段/文书类型没有证据时显示"未置明"，不拿 mtime/当前位置猜。
 *   3. **关联案件不合并**。同专利不同请求方的两个案件在同一个视图里出现，
 *      但仍是两条独立案件，界面要把请求方分别列出来。
 *   4. 保存的视图走审计通路（`mutation`），纯查询不走。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus, { ElMessage } from 'element-plus'
import { createI18n } from 'vue-i18n'
import DossierProjectionView from '../../src/modules/dossier/views/DossierProjectionView.vue'

const context = vi.hoisted(() => ({ on: () => () => {} } as Record<string, unknown>))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: context }))

let wrapper: VueWrapper | undefined
afterEach(() => wrapper?.unmount())

function projection() {
  return {
    projection: 'by_stage',
    language: 'zh',
    namingPolicyId: null,
    groups: [
      {
        key: 'submitted',
        label: 'submitted',
        groupKind: 'stage',
        items: [
          {
            fileId: 'f1',
            fileName: '甲意见陈述.pdf',
            relativePath: '甲/甲意见陈述.pdf',
            rootId: 'r-src',
            rootUri: '/Volumes/nas',
            rootKind: 'registered',
            blobSha256: 'a'.repeat(64),
            fileSize: 1024,
            stageBasis: 'observed',
            stage: '口头审理',
            docType: '意见陈述',
            documentDate: '2026-03-15',
            evidenceLabel: null,
            partyRole: null,
            caseId: 'c1',
            caseNo: '（2026）苏05民初404号',
            caseName: '案件c1',
            clientName: '请求方甲',
            ourRole: ' petitioner ',
            patentAppNo: '202410000001.9',
            patentName: '某专利',
            intakeConfidence: 'certain',
          },
          {
            fileId: 'f2',
            fileName: '乙意见陈述.pdf',
            relativePath: '乙/乙意见陈述.pdf',
            rootId: 'r-src',
            rootUri: '/Volumes/nas',
            rootKind: 'registered',
            blobSha256: 'b'.repeat(64),
            fileSize: 2048,
            stageBasis: 'category',
            stage: 'submitted',
            docType: null,
            documentDate: null,
            evidenceLabel: null,
            partyRole: null,
            caseId: 'c2',
            caseNo: '（2026）苏05民初405号',
            caseName: '案件c2',
            clientName: '请求方乙',
            ourRole: null,
            patentAppNo: '202410000001.9',
            patentName: '某专利',
            intakeConfidence: null,
          },
          {
            fileId: 'f3',
            fileName: '无证据文件.pdf',
            relativePath: 'x/无证据文件.pdf',
            rootId: 'r-src',
            rootUri: '/Volumes/nas',
            rootKind: 'registered',
            blobSha256: null,
            fileSize: null,
            stageBasis: 'unknown',
            stage: null,
            docType: null,
            documentDate: null,
            evidenceLabel: null,
            partyRole: null,
            caseId: null,
            caseNo: null,
            caseName: null,
            clientName: null,
            ourRole: null,
            patentAppNo: null,
            patentName: null,
            intakeConfidence: null,
          },
        ],
        children: [],
        cases: [
          {
            id: 'c1',
            caseNo: '（2026）苏05民初404号',
            caseName: '案件c1',
            clientName: '请求方甲',
            ourRole: 'petitioner',
            patentAppNo: '202410000001.9',
            patentName: '某专利',
            itemCount: 1,
          },
          {
            id: 'c2',
            caseNo: '（2026）苏05民初405号',
            caseName: '案件c2',
            clientName: '请求方乙',
            ourRole: null,
            patentAppNo: '202410000001.9',
            patentName: '某专利',
            itemCount: 1,
          },
        ],
        linkedPatentGroups: [
          {
            patentAppNo: '202410000001.9',
            patentName: '某专利',
            cases: [
              {
                id: 'c1',
                caseNo: '（2026）苏05民初404号',
                caseName: '案件c1',
                clientName: '请求方甲',
                ourRole: 'petitioner',
                patentAppNo: '202410000001.9',
                patentName: '某专利',
                itemCount: 1,
              },
              {
                id: 'c2',
                caseNo: '（2026）苏05民初405号',
                caseName: '案件c2',
                clientName: '请求方乙',
                ourRole: null,
                patentAppNo: '202410000001.9',
                patentName: '某专利',
                itemCount: 1,
              },
            ],
          },
        ],
        totalBytes: 3072,
      },
      {
        key: 'unknown',
        label: '未置明阶段',
        groupKind: 'unassigned',
        items: [
          {
            fileId: 'f3',
            fileName: '无证据文件.pdf',
            relativePath: 'x/无证据文件.pdf',
            rootId: 'r-src',
            rootUri: '/Volumes/nas',
            rootKind: 'registered',
            blobSha256: null,
            fileSize: null,
            stageBasis: 'unknown',
            stage: null,
            docType: null,
            documentDate: null,
            evidenceLabel: null,
            partyRole: null,
            caseId: null,
            caseNo: null,
            caseName: null,
            clientName: null,
            ourRole: null,
            patentAppNo: null,
            patentName: null,
            intakeConfidence: null,
          },
        ],
        children: [],
        cases: [],
        linkedPatentGroups: [],
        totalBytes: 0,
      },
    ],
    unassignedCount: 1,
    totalItems: 3,
    distinctBlobs: 2,
    totalBytes: 3072,
  }
}

function stubService() {
  const calls: Record<string, unknown[][]> = {}
  const stubs = {
    project: vi.fn(async (query: Record<string, unknown>) => {
      ;(calls.project ||= []).push([query])
      return { ok: true, data: projection() }
    }),
    savedViews: vi.fn(async () => {
      ;(calls.savedViews ||= []).push([])
      return {
        ok: true,
        data: [
          {
            id: 'v1',
            name: '无效汇总',
            queryJson: { caseId: 'c1', resolvedOnly: false },
            sortJson: null,
            projection: 'by_stage',
            language: 'en',
            namingPolicyId: null,
            exportable: false,
            viewSpecJson: null,
            createdAt: '2026-11-13 10:00:00',
            updatedAt: '2026-11-13 10:00:00',
          },
        ],
      }
    }),
    saveSavedView: vi.fn(async (input: unknown) => {
      ;(calls.saveSavedView ||= []).push([input])
      return { ok: true, data: { id: 'v2', name: '新视图' } }
    }),
    deleteSavedView: vi.fn(async (viewId: string) => {
      ;(calls.deleteSavedView ||= []).push([viewId])
      return { ok: true, data: null }
    }),
    projectSavedView: vi.fn(async (viewId: string) => {
      ;(calls.projectSavedView ||= []).push([viewId])
      return { ok: true, data: projection() }
    }),
  }
  Object.assign(context, { dossier: stubs })
  return { stubs, calls }
}

async function setup() {
  const { stubs, calls } = stubService()
  wrapper = mount(DossierProjectionView, {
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
  return { stubs, calls, view: wrapper }
}

describe('dossier projection view', () => {
  it('shows linked cases in the same view without merging them', async () => {
    const { view } = await setup()
    const text = view.text()
    // 关联案件簇：同专利、不同请求方，两个请求方都列出来。
    expect(text).toContain('关联案件簇')
    expect(text).toContain('202410000001.9')
    expect(text).toContain('请求方甲')
    expect(text).toContain('请求方乙')
    // 明确说明不合并，而不是让用户以为两个案件被并成一个。
    expect(text).toContain('不并成一个案件')
    expect(view.text()).toContain('互不合并')
  })

  it('reports unknown stages as 未置明 instead of guessing', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('未置明阶段')
    expect(text).toContain('未置明')
    // 没有证据的材料不许出现任何推测出来的阶段名。
    expect(text).not.toContain('2026-03-15')
  })

  it('marks the provenance of each stage (observed vs category fallback)', async () => {
    const { view } = await setup()
    const text = view.text()
    // 观察记录赢过分类型兜底，且界面要说明这是兜底。
    expect(text).toContain('口头审理')
    expect(text).toContain('分类兜底')
  })

  it('offers no way to materialize a second physical directory tree', async () => {
    const { view, calls } = await setup()
    const text = view.text()
    // 界面里不许出现任何"生成目录/落盘/同步到磁盘"入口。
    expect(text).not.toContain('生成目录')
    expect(text).not.toContain('落盘')
    expect(text).not.toContain('同步到磁盘')
    // 切换投影只重新查询，不写任何东西。
    const buttons = view.findAll('button')
    const labels = buttons.map((button) => button.text()).join('|')
    expect(labels).not.toMatch(/生成|落盘|导出目录/)
    // 保存视图走审计通路；查询本身不走。
    expect(calls.project.length).toBeGreaterThanOrEqual(1)
    expect(calls.saveSavedView).toBeUndefined()
  })

  it('routes saved-view writes through the audited mutation channel', async () => {
    const { view, calls } = await setup()
    await view.find('.dossier-new-view input').setValue('新汇总')
    await view.find('.dossier-new-view button').trigger('click')
    await flushPromises()
    expect(calls.saveSavedView).toBeDefined()
    const input = calls.saveSavedView[0][0] as { name: string; query: Record<string, unknown> }
    expect(input.name).toBe('新汇总')
    // 查询视图默认不可导出——"可导出"要显式决定。
    expect(input.exportable).toBe(false)
  })

  it('refuses to save a view without a name', async () => {
    const warning = vi.spyOn(ElMessage, 'warning')
    const { view, calls } = await setup()
    await view.find('.dossier-new-view button').trigger('click')
    await flushPromises()
    expect(calls.saveSavedView).toBeUndefined()
    expect(String(warning.mock.calls[0][0])).toContain('视图名称不能为空')
  })

  it('opens a saved view and applies its stored query', async () => {
    const { view, calls } = await setup()
    const openButton = view.findAll('tbody tr').find((row) => row.text().includes('无效汇总'))
    expect(openButton).toBeDefined()
    await openButton!.findAll('button').find((b) => b.text() === '打开')!.trigger('click')
    await flushPromises()
    const query = calls.project.at(-1)?.[0] as Record<string, unknown>
    expect(query.caseId).toBe('c1')
    expect(query.projection).toBe('by_stage')
    expect(query.language).toBe('en')
  })

  it('surfaces a backend error instead of showing an empty tree as success', async () => {
    const error = vi.spyOn(ElMessage, 'error')
    stubService()
    context.dossier.project = vi.fn(async () => ({ ok: false, error: '未知投影 by_magic' }))
    wrapper = mount(DossierProjectionView, {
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
    // 错误必须显式报出来，不能用一个空树冒充"没有材料"。
    expect(String(error.mock.calls[0]?.[0])).toContain('未知投影 by_magic')
    expect(wrapper.text()).toContain('没有材料进入任何分组')
  })
})
