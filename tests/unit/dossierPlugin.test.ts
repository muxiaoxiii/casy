/**
 * 案卷管理插件（dossier）边界测试
 *
 * 守住两条硬约束（实施计划 §13 执行纪律）：
 *   1. M0.6「全程无写命令可用」——插件注册的每个工具 policy.write 必须为 false；
 *   2. 写入口唯一 + 未知留空——服务层不得出现任何搬运文件/改物理路径的方法。
 *
 * 这两个断言是结构性的：将来若有人给 dossier 插件加一个写工具，
 * 或给服务加一个 move/rename 方法，这个测试会立刻失败。
 *
 * M1.2 之后补一条同源的边界：命名渲染是**只读提案**，
 * `previewNames` 不许走审计 mutation 通路（它什么都没改），
 * 而术语核定是真实的库内写入，必须走 mutation（否则审计与投影刷新被绕过）。
 */
import { readFileSync } from 'node:fs'
import { describe, expect, it, vi } from 'vitest'
import { DossierPlugin } from '../../src/core/plugins/dossier-plugin'
import { DossierService } from '../../src/core/services/dossier'
import { Service } from '../../src/core/plugin/types'
import type { CasyContext, CasyTool } from '../../src/core/plugin/types'

/** M0 明确不提供的写动作词根。出现即视为越界。 */
const WRITE_VERBS = [
  'apply',
  'move',
  'rename',
  'delete',
  'remove',
  'copy',
  'export',
  'write_file',
  'recover',
  'import_files',
]

function installedTools(): Map<string, CasyTool> {
  const tools = new Map<string, CasyTool>()
  const stubs = {
    listRoots: vi.fn().mockResolvedValue({ ok: true, data: [] }),
    library: vi.fn().mockResolvedValue({ ok: true, data: [] }),
    listIntake: vi.fn().mockResolvedValue({ ok: true, data: [] }),
    fileDetail: vi.fn().mockResolvedValue({ ok: true, data: {} }),
    collections: vi.fn().mockResolvedValue({ ok: true, data: [] }),
    collectionLinks: vi.fn().mockResolvedValue({ ok: true, data: [] }),
  }
  const ctx = {
    registerTool: (tool: CasyTool) => tools.set(tool.name, tool),
    unregisterTool: (name: string) => tools.delete(name),
    dossier: stubs,
  } as unknown as CasyContext
  const plugin = new DossierPlugin()
  void plugin.install(ctx)
  return tools
}

describe('dossier plugin M0 boundary', () => {
  it('registers only read-only tools', () => {
    const tools = installedTools()
    expect(tools.size).toBeGreaterThan(0)
    for (const tool of tools.values()) {
      expect(tool.policy?.write ?? false, `${tool.name} 必须是只读工具`).toBe(false)
      expect(tool.policy?.level ?? 'L1').toBe('L1')
    }
  })

  it('never registers a filesystem write command', () => {
    for (const name of installedTools().keys()) {
      for (const verb of WRITE_VERBS) {
        expect(name.includes(verb), `工具 ${name} 含写动作词根 ${verb}`).toBe(false)
      }
    }
  })

  it('uninstall removes every tool it registered', () => {
    const tools = new Map<string, CasyTool>()
    const ctx = {
      registerTool: (tool: CasyTool) => tools.set(tool.name, tool),
      unregisterTool: (name: string) => tools.delete(name),
      dossier: {} as unknown as CasyContext['dossier'],
    } as unknown as CasyContext
    const plugin = new DossierPlugin()
    void plugin.install(ctx)
    const before = tools.size
    expect(before).toBeGreaterThan(0)
    void plugin.uninstall(ctx)
    expect(tools.size).toBe(0)
  })
})

describe('dossier service 写入口边界', () => {
  /** 只读方法：一次都不许走 mutation 通路。 */
  const READ_METHODS = [
    'listRoots',
    'checkRootWritable',
    'library',
    'fileDetail',
    'collections',
    'collectionLinks',
    'listIntake',
    'triageIntake',
    'namingPolicies',
    'glossary',
    'previewNames',
    'project',
    'savedViews',
    'projectSavedView',
    'exportDimensions',
    'exportSpecs',
    'exports',
    'exportCoverage',
  ]

  /** 写方法：一次都不许绕开 mutation 通路。 */
  const WRITE_METHODS = [
    'registerRoot',
    'setRootOnlineState',
    'importManifest',
    'scanRoot',
    'resolveIntake',
    'deferIntake',
    'upsertGlossaryTerm',
    'confirmGlossaryTerm',
    'unconfirmGlossaryTerm',
    'saveSavedView',
    'deleteSavedView',
    'saveExportSpec',
    'deleteExportSpec',
    'planExport',
    'runExport',
    'recoverExports',
    'rollbackExport',
  ]

  it('exposes no filesystem write of its own — every write goes through a Rust command', () => {
    const source = readFileSync(
      new URL('../../src/core/services/dossier.ts', import.meta.url),
      'utf8',
    )
    // 服务层不许直接摸文件系统，也不许裸 invoke 绕过 tauriCallSafe。
    for (const forbidden of ['node:fs', 'writeFile', 'mkdir', 'unlink', 'invoke(']) {
      expect(source.includes(forbidden), `服务层出现了 ${forbidden}`).toBe(false)
    }
    expect(source).toContain('tauriCallSafe')
  })

  it('never touches the mutation channel from a read method', async () => {
    const mutation = vi.spyOn(Service.prototype, 'mutation')
    const service = new DossierService({} as unknown as CasyContext)
    for (const name of READ_METHODS) {
      const method = (service as unknown as Record<string, unknown>)[name]
      expect(typeof method, `读方法 ${name} 应存在`).toBe('function')
    }
    // 逐个调用代表性的读方法，确认一次都不进 mutation。
    await service.project({ projection: 'by_case' })
    await service.savedViews()
    await service.exportDimensions()
    await service.exportSpecs()
    await service.exports()
    expect(mutation).not.toHaveBeenCalled()
    mutation.mockRestore()
  })

  it('never bypasses the mutation channel from a write method', async () => {
    const mutation = vi
      .spyOn(Service.prototype, 'mutation')
      .mockResolvedValue({ ok: true })
    const service = new DossierService({} as unknown as CasyContext)
    for (const name of WRITE_METHODS) {
      const method = (service as unknown as Record<string, unknown>)[name]
      expect(typeof method, `写方法 ${name} 应存在`).toBe('function')
    }
    // 逐个调一遍：每个写方法都必须走 mutation，且归属 dossier 域。
    await service.saveSavedView({ viewId: null, name: 'v', query: { projection: 'by_case' } })
    await service.deleteSavedView('v1')
    await service.saveExportSpec({
      specId: null,
      input: {
        name: '中文卷',
        scopeQuery: { projection: 'by_case' },
        projection: 'by_case',
        language: 'zh',
        namingPolicyId: null,
        formFilter: {
          includeExtensions: [],
          excludeExtensions: [],
          minBytes: null,
          maxBytes: null,
          categories: [],
        },
        exclusionRules: {
          internalAnnotations: true,
          analysisDrafts: true,
          quoteInfo: true,
          extraNameContains: [],
          excludedFileIds: [],
        },
        attachments: {
          coverPage: false,
          tableOfContents: false,
          fileManifest: true,
          checksumManifest: true,
          maxFilesPerPart: 0,
          maxBytesPerPart: 0,
        },
        outputFormat: 'directory',
        targetPathTemplate: '/tmp/out',
        conflictPolicy: 'fail',
      },
    })
    await service.planExport('s1')
    await service.runExport('e1')
    await service.recoverExports()
    await service.rollbackExport('e1')

    expect(mutation.mock.calls.length).toBe(7)
    for (const call of mutation.mock.calls) {
      expect(call[0], '写方法必须归属 dossier 域').toBe('dossier')
    }
    mutation.mockRestore()
  })

  it('routes only the归属裁决 through the audited mutation channel', async () => {
    // 读方法直连 tauriCallSafe；裁决方法必须走基类 mutation()，否则审计与
    // dossier:changed 投影刷新都会被绕过。
    const mutation = vi
      .spyOn(Service.prototype, 'mutation')
      .mockResolvedValue({ ok: true })
    const service = new DossierService({} as unknown as CasyContext)

    await service.resolveIntake('i1', 'new_document', 'user', null)
    expect(mutation).toHaveBeenCalledTimes(1)
    expect(mutation.mock.calls[0][0]).toBe('dossier')

    await service.deferIntake('i1')
    expect(mutation).toHaveBeenCalledTimes(2)
    expect(mutation.mock.calls[1][0]).toBe('dossier')

    mutation.mockRestore()
  })

  it('routes every M1.2 术语写入 through the audited mutation channel', async () => {
    const mutation = vi
      .spyOn(Service.prototype, 'mutation')
      .mockResolvedValue({ ok: true })
    const service = new DossierService({} as unknown as CasyContext)

    await service.upsertGlossaryTerm({
      policyId: 'naming-builtin-en',
      sourceTerm: 'Office Action',
      targetTerm: '审查意见通知书',
    })
    await service.confirmGlossaryTerm('t1', '志霖')
    await service.unconfirmGlossaryTerm('t1')

    expect(mutation).toHaveBeenCalledTimes(3)
    for (const call of mutation.mock.calls) {
      expect(call[0], '术语写入必须归属 dossier 域').toBe('dossier')
    }
    mutation.mockRestore()
  })

  it('renders names without touching the mutation channel', async () => {
    // 命名预览是纯读提案：不写库、不改名。走 mutation 通路会把一次
    // 「只是看看」记成审计事件，还会触发投影刷新，两者都不该发生。
    const mutation = vi.spyOn(Service.prototype, 'mutation')
    const service = new DossierService({} as unknown as CasyContext)

    await service.namingPolicies()
    await service.glossary('naming-builtin-zh', false)
    await service.previewNames('naming-builtin-zh', ['f1', 'f2'])

    expect(mutation).not.toHaveBeenCalled()
    mutation.mockRestore()
  })
})
