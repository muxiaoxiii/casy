// @vitest-environment jsdom
/**
 * 导出界面（M1.4 / M1.5 / M1.6）
 *
 * 守住的边界（与 Rust 侧 `dossier/export.rs` 一致，逐条有对应 Rust 测试）：
 *   1. **目标位置硬检查**：界面必须把这个约束说在最显眼处——选了登记根内的目标
 *      会被 Rust 直接拒绝，不是警告。
 *   2. **冲突即停**：不许出现任何"覆盖 / 重命名 -1 / 跳过"选项。
 *   3. **排除规则默认全开**：内部批注、分析稿、报价信息三项默认排除；
 *      关掉必须是显式动作。
 *   4. **未支持的维度不许假装支持**：统一转 PDF / Word→PDF 在 M1.4 未实现，
 *      界面不提供这些选项，并说明缺什么。ZIP 从 M1.6 起是真支持的产出。
 *   5. **计划预览先于一切写入**：预计体积、排除清单、目标路径、
 *      以及信息保留检查的警告清单，都必须在执行前看得见。
 *   6. **披露意图必填**：不收件方种类就不建披露事件，界面要在保存前拦住。
 *   7. **覆盖证明必须显眼**：不是 100% 覆盖的批次标失败并给回滚入口，
 *      不许报喜不报忧。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus, { ElMessage, ElMessageBox } from 'element-plus'
import { createI18n } from 'vue-i18n'
import DossierExportView from '../../src/modules/dossier/views/DossierExportView.vue'

const context = vi.hoisted(() => ({ on: () => () => {} } as Record<string, unknown>))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: context }))

let wrapper: VueWrapper | undefined
afterEach(() => wrapper?.unmount())

/**
 * 默认放行所有确认框。计划里带信息保留警告时，执行前会问一次——
 * 那是必须问的，测试里默认回答"确认"，需要验证"拒绝"的用例自己覆盖。
 */
let confirmSpy: ReturnType<typeof vi.spyOn> | undefined
function autoConfirm() {
  if (!confirmSpy) confirmSpy = vi.spyOn(ElMessageBox, 'confirm')
  confirmSpy.mockResolvedValue(undefined as never)
  return confirmSpy
}

function dimensions() {
  return {
    outputFormats: ['directory', 'zip', 'both'],
    conflictPolicies: ['fail'],
    formatUnifications: ['original', 'unified_pdf', 'word_to_pdf'],
    unsupportedFormatUnifications: ['unified_pdf', 'word_to_pdf'],
    attachmentKinds: ['cover_page', 'table_of_contents', 'file_manifest', 'checksum_manifest'],
    exclusionKinds: ['internal_annotations', 'analysis_drafts', 'quote_info'],
    states: ['draft', 'planned', 'validating', 'fs_prepared', 'fs_moved', 'db_committed', 'verified', 'completed'],
    projections: ['by_case', 'by_stage', 'by_evidence', 'by_batch'],
    languages: ['zh', 'en', 'other'],
  }
}

function spec() {
  return {
    id: 's1',
    name: '中文卷',
    scopeQueryJson: {},
    projection: 'by_case',
    language: 'zh',
    namingPolicyId: null,
    formFilterJson: {},
    exclusionRulesJson: {
      internalAnnotations: true,
      analysisDrafts: true,
      quoteInfo: true,
      extraNameContains: [],
      excludedFileIds: [],
    },
    attachmentsJson: {
      coverPage: true,
      tableOfContents: true,
      fileManifest: true,
      checksumManifest: true,
      maxFilesPerPart: 0,
      maxBytesPerPart: 0,
    },
    outputFormat: 'directory',
    targetPathTemplate: '/Users/me/Exports/甲案-中文卷',
    conflictPolicy: 'fail',
    disclosureJson: {
      recipient: '请求方甲',
      recipientKind: 'client',
      channel: 'mail',
      note: '',
    },
    outputOptionsJson: { compressionLevel: null, includeManifest: true },
    createdAt: '2026-11-13 10:00:00',
    updatedAt: '2026-11-13 10:00:00',
  }
}

function plan() {
  return {
    exportId: 'e1',
    specId: 's1',
    targetPath: '/Users/me/Exports/甲案-中文卷',
    projection: 'by_case',
    language: 'zh',
    namingPolicyId: null,
    glossaryVersion: 0,
    excludedCount: 3,
    blobSetFingerprint: 'c'.repeat(64),
    attachments: {
      coverPage: true,
      tableOfContents: true,
      fileManifest: true,
      checksumManifest: true,
      maxFilesPerPart: 0,
      maxBytesPerPart: 0,
    },
    zipOptions: { compressionLevel: null, includeManifest: true },
    zipBaseName: '中文卷',
    items: [
      {
        fileId: 'f1',
        sourcePath: '/Volumes/nas/甲/甲意见陈述.pdf',
        destination: '404号/甲意见陈述.pdf',
        expectedSha256: 'a'.repeat(64),
        fileSize: 1024,
        excludedBecause: null,
        groupPath: '404号',
        renderedFilename: '甲意见陈述.pdf',
        // §6.5：原名里的案号没进新名。计划预览必须把它列出来。
        lostFragments: [
          {
            kind: 'case_number',
            fragment: '404号',
            offset: 0,
            reason: '案号未进入渲染后的文件名',
          },
        ],
      },
      {
        fileId: 'f3',
        sourcePath: '/Volumes/nas/甲/内部批注.txt',
        destination: '',
        expectedSha256: 'b'.repeat(64),
        fileSize: 12,
        excludedBecause: '内部批注（category=internal）',
        groupPath: '404号',
        renderedFilename: '内部批注.txt',
      },
      {
        fileId: 'f4',
        sourcePath: '/Volumes/nas/甲/代理费报价.pdf',
        destination: '',
        expectedSha256: 'd'.repeat(64),
        fileSize: 12,
        excludedBecause: '报价/费用信息（命中「报价」）',
        groupPath: '404号',
        renderedFilename: '代理费报价.pdf',
      },
      {
        fileId: 'f5',
        sourcePath: '/Volumes/nas/甲/分析草稿.docx',
        destination: '',
        expectedSha256: 'e'.repeat(64),
        fileSize: 12,
        excludedBecause: '分析稿/过程稿（命中「草稿」）',
        groupPath: '404号',
        renderedFilename: '分析草稿.docx',
      },
    ],
  }
}

function coverage(full: boolean) {
  return {
    sourceFingerprint: 'c'.repeat(64),
    productFingerprint: full ? 'c'.repeat(64) : 'f'.repeat(64),
    sourceBlobCount: 1,
    productBlobCount: full ? 1 : 0,
    coveredCount: full ? 1 : 0,
    missing: full ? [] : ['a'.repeat(64)],
    extra: [],
    coverageRatio: full ? 1 : 0,
    fullCoverage: full,
    failures: full ? [] : ['字节不一致：/Users/me/Exports/404号/甲意见陈述.pdf'],
  }
}

function stubService(full = true) {
  const calls: Record<string, unknown[][]> = {}
  const stubs = {
    exportDimensions: vi.fn(async () => {
      ;(calls.exportDimensions ||= []).push([])
      return { ok: true, data: dimensions() }
    }),
    namingPolicies: vi.fn(async () => ({ ok: true, data: [] })),
    exportSpecs: vi.fn(async () => {
      ;(calls.exportSpecs ||= []).push([])
      return { ok: true, data: [spec()] }
    }),
    saveExportSpec: vi.fn(async (input: unknown) => {
      ;(calls.saveExportSpec ||= []).push([input])
      return { ok: true, data: spec() }
    }),
    deleteExportSpec: vi.fn(async (specId: string) => {
      ;(calls.deleteExportSpec ||= []).push([specId])
      return { ok: true, data: null }
    }),
    planExport: vi.fn(async (specId: string) => {
      ;(calls.planExport ||= []).push([specId])
      return { ok: true, data: plan() }
    }),
    runExport: vi.fn(async (exportId: string) => {
      ;(calls.runExport ||= []).push([exportId])
      return {
        ok: true,
        data: {
          exportId,
          state: full ? 'completed' : 'failed',
          targetPath: '/Users/me/Exports/甲案-中文卷',
          written: 1,
          skipped: 3,
          failed: full ? 0 : 1,
          coverage: coverage(full),
          attachmentsWritten: ['00-文件清单.md'],
          disclosureEventId: full ? 'p1' : null,
          disclosureNote: full ? null : '规格未声明收件方种类，本次不建披露事件',
        },
      }
    }),
    exports: vi.fn(async () => {
      ;(calls.exports ||= []).push([])
      return {
        ok: true,
        data: [
          {
            id: 'e1',
            specId: 's1',
            specVersion: 1,
            state: full ? 'completed' : 'failed',
            targetPath: '/Users/me/Exports/甲案-中文卷',
            manifestJson: plan(),
            blobSetFingerprint: 'c'.repeat(64),
            coverageJson: coverage(full),
            processEventId: null,
            actor: '界面操作',
            createdAt: '2026-11-13 10:00:00',
            completedAt: full ? '2026-11-13 10:01:00' : null,
            error: full ? null : '导出未全覆盖：覆盖 0/1，缺失 1 项，失败 1 项',
            createdTargetDir: true,
          },
        ],
      }
    }),
    exportCoverage: vi.fn(async (exportId: string) => {
      ;(calls.exportCoverage ||= []).push([exportId])
      return { ok: true, data: coverage(full) }
    }),
    recoverExports: vi.fn(async () => ({ ok: true, data: [] })),
    rollbackExport: vi.fn(async (exportId: string) => {
      ;(calls.rollbackExport ||= []).push([exportId])
      return { ok: true, data: 1 }
    }),
  }
  Object.assign(context, { dossier: stubs })
  return { stubs, calls }
}

async function setup(full = true) {
  autoConfirm()
  const { stubs, calls } = stubService(full)
  wrapper = mount(DossierExportView, {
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

/** 走到"已计划"状态。 */
async function planned(full = true) {
  const setup_ = await setup(full)
  await setup_.view.findAll('button').find((b) => b.text() === '计划（只写库，不碰文件）')!.trigger('click')
  await flushPromises()
  return setup_
}

describe('dossier export view', () => {
  it('states the hard target check and the no-dash-one rule up front', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('不得落在任何登记根之内')
    expect(text).toContain('硬检查，不是警告')
    expect(text).toContain('绝不自动追加')
    expect(text).toContain('-1')
  })

  it('offers no overwrite / rename / skip conflict option', async () => {
    const { view } = await setup()
    const text = view.text()
    // 铁律 4：不覆盖、不改名。界面里连选项都不该有。
    expect(text).not.toContain('覆盖已存在')
    expect(text).not.toContain('自动改名')
    expect(text).not.toContain('跳过冲突')
    const selects = view.findAll('.el-select')
    for (const select of selects) {
      expect(select.text()).not.toMatch(/overwrite|rename|skip/)
    }
  })

  it('defaults every confidentiality exclusion to on and labels it as an obligation', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('律所保密义务')
    expect(text).toContain('不是可选功能')
    // 三项默认排除都必须处于勾选状态。
    const checkboxes = view.findAll('.dossier-switches .el-checkbox')
    const labels = checkboxes.map((box) => box.text())
    expect(labels).toContain('排除内部批注')
    expect(labels).toContain('排除分析稿 / 过程稿')
    expect(labels).toContain('排除报价与费用信息')
    const checked = view.findAll('.dossier-switches input[type="checkbox"]')
    expect(checked.length).toBe(3)
    for (const box of checked) {
      expect((box.element as HTMLInputElement).checked).toBe(true)
    }
  })

  it('says which format unifications are unsupported and why', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('格式统一在 M1.4 未实现')
    expect(text).toContain('unified_pdf')
    expect(text).toContain('word_to_pdf')
    expect(text).toContain('只出 markdown')
    // 不静默按"原样"导出。
    expect(text).toContain('不静默按')
  })

  it('offers zip as a real output and keeps it separate from zip-as-evidence', async () => {
    const { view } = await setup()
    const text = view.text()
    // M1.6：ZIP 是产出。但它与 §8.1 的"ZIP 作为凭据"是两件事，不共用代码路径。
    expect(text).toContain('ZIP 是产出')
    expect(text).toContain('不共用代码路径')
    // 大包流式写入这条约束要说出来，否则没人知道 5 GB 会不会炸内存。
    expect(text).toContain('不全量载入内存')
  })

  it('plans without touching the filesystem and separates selected from excluded', async () => {
    const { view, calls } = await planned()
    const text = view.text()
    expect(calls.planExport).toBeDefined()
    expect(text).toContain('入选 1 项')
    expect(text).toContain('排除 3 项')
    // 排除项必须带原因，"少了文件"与"规则排掉了"才分得开。
    expect(text).toContain('内部批注（category=internal）')
    expect(text).toContain('报价/费用信息')
    expect(text).toContain('分析稿/过程稿')
    // 计划阶段不许调 runExport。
    expect(calls.runExport).toBeUndefined()
  })

  it('runs the export and reports full coverage with both fingerprints', async () => {
    const { view, calls } = await planned()
    await view.findAll('button').find((b) => b.text() === '执行导出')!.trigger('click')
    await flushPromises()
    expect(calls.runExport).toBeDefined()
    const text = view.text()
    expect(text).toContain('源选择集指纹')
    expect(text).toContain('导出产物指纹')
    expect(text).toContain('100.00%')
    expect(text).toContain('全覆盖')
    expect(text).toContain('completed')
  })

  it('reports partial coverage as a failure with a rollback entry point', async () => {
    const { view, calls } = await planned(false)
    await view.findAll('button').find((b) => b.text() === '执行导出')!.trigger('click')
    await flushPromises()
    const text = view.text()
    // 不报喜不报忧：未全覆盖就是失败，原因逐条列出。
    expect(text).toContain('未全覆盖')
    expect(text).toContain('缺失的 blob')
    expect(text).toContain('逐项失败原因')
    expect(text).toContain('回滚本批写入')
    expect(text).toContain('导出未全覆盖')
  })

  it('asks before rolling back and only then deletes the batch writes', async () => {
    const { view, calls } = await planned()
    await view.findAll('button').find((b) => b.text() === '执行导出')!.trigger('click')
    await flushPromises()
    expect(calls.runExport).toBeDefined()
    confirmSpy!.mockResolvedValueOnce(undefined as never)
    await view.findAll('button').find((b) => b.text() === '回滚本批写入')!.trigger('click')
    await flushPromises()
    expect(calls.rollbackExport).toBeDefined()
  })

  it('does not roll back when the user declines the confirmation', async () => {
    const { view, calls } = await planned()
    await view.findAll('button').find((b) => b.text() === '执行导出')!.trigger('click')
    await flushPromises()
    expect(calls.runExport).toBeDefined()
    // 只拒绝"回滚"这一次确认。
    confirmSpy!.mockRejectedValueOnce(new Error('cancel'))
    await view.findAll('button').find((b) => b.text() === '回滚本批写入')!.trigger('click')
    await flushPromises()
    expect(calls.rollbackExport).toBeUndefined()
  })

  it('surfaces a rejected target instead of pretending the export succeeded', async () => {
    const error = vi.spyOn(ElMessage, 'error')
    autoConfirm()
    stubService()
    context.dossier.planExport = vi.fn(async () => ({
      ok: false,
      error: '导出目标 /Volumes/nas/甲 落在登记根之内（根 r-src，kind=registered）。导出物不得写入任何登记根；请选一个独立位置。',
    }))
    wrapper = mount(DossierExportView, {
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
    await wrapper.findAll('button').find((b) => b.text() === '计划（只写库，不碰文件）')!.trigger('click')
    await flushPromises()
    expect(String(error.mock.calls.at(-1)?.[0])).toContain('落在登记根之内')
  })

  it('refuses to plan without a saved spec', async () => {
    const warning = vi.spyOn(ElMessage, 'warning')
    const { view, calls } = await setup()
    await view.findAll('button').find((b) => b.text() === '新建')!.trigger('click')
    await flushPromises()
    await view.findAll('button').find((b) => b.text() === '计划（只写库，不碰文件）')!.trigger('click')
    await flushPromises()
    expect(calls.planExport).toBeUndefined()
    expect(String(warning.mock.calls[0][0])).toContain('请先保存规格')
  })

  it('routes spec writes through the audited mutation channel', async () => {
    const { view, calls } = await setup()
    await view.findAll('button').find((b) => b.text() === '保存规格')!.trigger('click')
    await flushPromises()
    expect(calls.saveExportSpec).toBeDefined()
    const input = (calls.saveExportSpec[0][0] as { input: Record<string, unknown> }).input
    // 冲突策略只能是一个值；输出格式只能是 directory。
    expect(input.conflictPolicy).toBe('fail')
    expect(input.outputFormat).toBe('directory')
  })

  // ── M1.7 自检 5：计划预览先于一切写入 ────────────────────────────────────

  it('shows file count, estimated size, target path and exclusions before any write', async () => {
    const { view, calls } = await planned()
    const text = view.text()
    // 四个必答项：多少个文件、多大、排掉了谁、写到哪里。
    expect(text).toContain('入选 1 项')
    expect(text).toContain('排除 3 项')
    expect(text).toContain('预计体积')
    expect(text).toContain('目标路径')
    expect(text).toContain('/Users/me/Exports/甲案-中文卷')
    expect(text).toContain('内部批注（category=internal）')
    // 计划阶段不许调 runExport，也不许碰文件。
    expect(calls.runExport).toBeUndefined()
    expect(text).toContain('写任何文件之前')
  })

  it('lists every information-retention warning and requires an explicit go-ahead', async () => {
    const { view, calls } = await planned()
    const text = view.text()
    // §6.5：不是相似度比较，是逐片段比对。
    expect(text).toContain('信息保留检查')
    expect(text).toContain('case_number')
    expect(text).toContain('404号')
    expect(text).toContain('案号未进入渲染后的文件名')
    expect(text).toContain('信息保留警告 1 处')
    // 不确认就不许执行。
    confirmSpy!.mockRejectedValueOnce(new Error('cancel'))
    await view.findAll('button').find((b) => b.text() === '执行导出')!.trigger('click')
    await flushPromises()
    expect(calls.runExport).toBeUndefined()
  })

  it('says the estimated size is a floor when some files have no registered size', async () => {
    autoConfirm()
    stubService()
    context.dossier.planExport = vi.fn(async () => ({
      ok: true,
      data: {
        ...plan(),
        items: plan().items.map((item, index) =>
          index === 0 ? { ...item, fileSize: null } : item,
        ),
      },
    }))
    wrapper = mount(DossierExportView, {
      global: {
        plugins: [
          ElementPlus,
          createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
        ],
      },
    })
    await flushPromises()
    await wrapper.findAll('button').find((b) => b.text() === '计划（只写库，不碰文件）')!.trigger('click')
    await flushPromises()
    const text = wrapper.text()
    expect(text).toContain('没有登记体积')
    expect(text).toContain('下限')
    expect(text).toContain('不是承诺')
  })

  // ── M1.5：导出即披露 ──────────────────────────────────────────────────────

  it('requires a declared recipient kind before saving a spec', async () => {
    const warning = vi.spyOn(ElMessage, 'warning')
    autoConfirm()
    stubService()
    context.dossier.exportSpecs = vi.fn(async () => ({
      ok: true,
      data: [{ ...spec(), disclosureJson: { recipient: '', recipientKind: '', channel: '', note: '' } }],
    }))
    wrapper = mount(DossierExportView, {
      global: {
        plugins: [
          ElementPlus,
          createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
        ],
      },
    })
    await flushPromises()
    await wrapper.findAll('button').find((b) => b.text() === '保存规格')!.trigger('click')
    await flushPromises()
    expect(warning.mock.calls.some((call) => String(call[0]).includes('发给谁的'))).toBe(true)
    expect(context.dossier.saveExportSpec).not.toHaveBeenCalled()
  })

  it('refuses a compression level outside 0-9 before reaching the backend', async () => {
    const warning = vi.spyOn(ElMessage, 'warning')
    stubService()
    // 规格本身就是 zip，ZIP 选项面板一挂载就可见，不必去点下拉。
    context.dossier.exportSpecs = vi.fn(async () => ({
      ok: true,
      data: [{ ...spec(), outputFormat: 'zip' }],
    }))
    wrapper = mount(DossierExportView, {
      global: {
        plugins: [
          ElementPlus,
          createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
        ],
      },
    })
    await flushPromises()
    const level = wrapper.findAll('input[placeholder="留空 = 库默认档"]').at(-1)
    await level.setValue('42')
    await flushPromises()
    await wrapper.findAll('button').find((b) => b.text() === '保存规格')!.trigger('click')
    await flushPromises()
    expect(warning.mock.calls.some((call) => String(call[0]).includes('0–9'))).toBe(true)
    expect(context.dossier.saveExportSpec).not.toHaveBeenCalled()
  })

  it('reports the disclosure event a completed export recorded', async () => {
    const { view } = await planned()
    await view.findAll('button').find((b) => b.text() === '执行导出')!.trigger('click')
    await flushPromises()
    const text = view.text()
    expect(text).toContain('已记一条披露事件')
  })

  it('says out loud when no disclosure event was recorded', async () => {
    autoConfirm()
    stubService()
    context.dossier.runExport = vi.fn(async (exportId: string) => ({
      ok: true,
      data: {
        exportId,
        state: 'completed',
        targetPath: '/Users/me/Exports/甲案-中文卷',
        written: 1,
        skipped: 3,
        failed: 0,
        coverage: coverage(true),
        attachmentsWritten: [],
        disclosureEventId: null,
        disclosureNote: '规格未声明收件方种类，本次不建披露事件',
      },
    }))
    wrapper = mount(DossierExportView, {
      global: {
        plugins: [
          ElementPlus,
          createI18n({ legacy: false, locale: 'zh-CN', missingWarn: false, fallbackWarn: false, messages: {} }),
        ],
      },
    })
    await flushPromises()
    await wrapper.findAll('button').find((b) => b.text() === '计划（只写库，不碰文件）')!.trigger('click')
    await flushPromises()
    await wrapper.findAll('button').find((b) => b.text() === '执行导出')!.trigger('click')
    await flushPromises()
    const text = wrapper.text()
    // 不静默：没有披露记录必须说出来。
    expect(text).toContain('没有建披露事件')
    expect(text).toContain('未声明收件方种类')
  })
})
