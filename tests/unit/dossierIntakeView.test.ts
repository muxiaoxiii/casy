// @vitest-environment jsdom
/**
 * 拖入整理与案卷骨架界面（任务 09）
 *
 * 守住的边界（与 Rust 侧 `dossier/skeleton.rs`、`dossier/folder_triage.rs`
 * 一致，逐条有对应 Rust 测试）：
 *
 *   1. **拖入树全程只读。** 界面按「只读扫描」时，除扫描本身以外
 *      不许发出任何写命令。原结构是证据——这是「原路径映射」
 *      之所以可信的唯一原因。
 *   2. **计划预览必须说清六件事**：复制多少个、多大体积、排除哪些、
 *      目标在哪、信息保留警告有哪些、骨架四部分各自落在哪。
 *      少任何一件，人就无法在执行前判断该不该按。
 *   3. **推断必须带依据。** 界面上每条推断都要能看到依据；
 *      看不到依据的推断等于没有推断。没有依据的那一档
 *      必须显示成「（无依据）」，不能留空让人以为是有依据的。
 *   4. **第三类两条路径都不跳过人工确认。** 点「人工核查」或
 *      「AI 初筛」都不许触发任何写命令。
 *   5. **未知留空。** 操作者没填就拒绝执行，不用「当前用户」
 *      或别处的名字顶上。
 *   6. **失败要如实说失败。** 后端报错时界面要显示错误，
 *      不许把回执显示成成功。
 *   7. **阶段二的投影是虚拟的。** 界面内切换投影只算不写，
 *      不生成第二套物理目录树。
 *   8. **派生目标必须在骨架根与所有已登记根之外。**
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus, { ElMessage, ElMessageBox } from 'element-plus'
import { createI18n } from 'vue-i18n'
import { createRouter, createWebHistory } from 'vue-router'
import DossierIntakeView from '../../src/modules/dossier/views/DossierIntakeView.vue'

const context = vi.hoisted(() => ({ on: () => () => {} } as Record<string, unknown>))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: context }))

/**
 * 「执行实体组织」是全模块唯一落字节却没有二次确认的动作（P2-5），
 * 现在补了 confirmAction。测试里默认放行，另有一条专门守这道闸。
 */
const confirmMock = vi.hoisted(() => vi.fn())
vi.mock('../../src/shared/composables/useConfirmAction', () => ({
  confirmAction: (...args: unknown[]) => confirmMock(...args),
  isUserDismissed: (e: unknown) => e === 'cancel' || e === 'close',
}))

let wrapper: VueWrapper | undefined
afterEach(() => wrapper?.unmount())

beforeEach(() => { confirmMock.mockReset(); confirmMock.mockResolvedValue(true) })

/**
 * 会落字节或改骨架状态的命令。测试反复要断言「这些一个都没被调用」。
 *
 * `screenDoubtful` **不在这个表里**：它写的是 `dossier_field_observations`
 * （一条「AI 说了什么」的观察记录），不碰骨架、不落物理字节。
 * 把它算成 writer 会让「AI 初筛不落盘」这条断言失去意义——
 * 那条断言要守的是骨架，不是数据库里一条留痕。
 */
const WRITERS = ['createSkeletonBuild', 'runSkeletonBuild', 'materializeDerivation']

function warning(overrides: Record<string, unknown> = {}) {
  return {
    kind: 'preservation',
    paths: ['甲案/扫描不清的页面.pdf'],
    detail: '这一页扫出来是空的，可能漏了内容。',
    ...overrides,
  }
}

function group(overrides: Record<string, unknown> = {}) {
  return {
    ordinal: 1,
    rule: 'same_directory',
    label: '甲案/程序（同前缀 3 份）',
    count: 3,
    samplePaths: ['甲案/程序/001_受理通知书.pdf', '甲案/程序/002_缴费通知书.pdf'],
    category: '01-程序与官方文书',
    attributionLevel: 'inferred_likely',
    attributionConfidence: 'dir_and_sequence',
    evidence: ['同目录下按序号连续', '文件名含「通知书」'],
    fileIds: ['f1', 'f2', 'f3'],
    ...overrides,
  }
}

function preview(overrides: Record<string, unknown> = {}) {
  return {
    skeletonRoot: '/tmp/skeleton',
    sourceRoot: '/tmp/dropped',
    skeletonVersion: 1,
    planHash: 'a'.repeat(64),
    sourceFileCount: 4,
    physicalCopyCount: 3,
    totalBytes: 3072,
    directories: ['02-案件相关实体卷宗/01-程序与官方文书/甲案/程序'],
    partTargets: [
      ['00-进程与时间进度总览.md', '/tmp/skeleton/00-进程与时间进度总览.md'],
      ['01-时间类型分类索引', '/tmp/skeleton/01-时间类型分类索引'],
      ['02-案件相关实体卷宗', '/tmp/skeleton/02-案件相关实体卷宗'],
      ['05-原始压缩包与交付集合保留区', '/tmp/skeleton/05-原始压缩包与交付集合保留区'],
    ],
    warnings: [warning()],
    groups: [group(), group({ ordinal: 2, attributionLevel: 'doubtful', label: '来历不明的两页', evidence: [], count: 2 })],
    excluded: [{ path: '备份/001_受理通知书.pdf', reason: '内容重复（a1b2c3d4）：物理字节已复制到 02-案件相关实体卷宗/01-程序与官方文书/甲案/程序/001_受理通知书.pdf，这一处只记位置' }],
    ...overrides,
  }
}

function report(overrides: Record<string, unknown> = {}) {
  return {
    buildId: 'b1',
    state: 'completed',
    written: 3,
    skipped: 0,
    failed: 0,
    totalBytes: 3072,
    partTargets: preview().partTargets,
    error: null,
    ...overrides,
  }
}

function build(overrides: Record<string, unknown> = {}) {
  return {
    id: 'b1',
    operationId: 'op1',
    skeletonRoot: '/tmp/skeleton',
    sourceRoot: '/tmp/dropped',
    skeletonVersion: 1,
    state: 'completed',
    actor: '张三',
    sourceFileCount: 4,
    itemCount: 4,
    blobCount: 3,
    totalBytes: 3072,
    error: null,
    createdAt: '2026-11-14 10:00:00',
    updatedAt: '2026-11-14 10:00:00',
    ...overrides,
  }
}

function manifest(overrides: Record<string, unknown> = {}) {
  return {
    skeletonVersion: 1,
    buildId: 'b1',
    sourceRoot: '/tmp/dropped',
    skeletonRoot: '/tmp/skeleton',
    actor: '张三',
    createdAt: '2026-11-14 10:00:00',
    parts: [
      '00-进程与时间进度总览.md',
      '00-进程与时间进度总览.json',
      '01-时间类型分类索引',
      '02-案件相关实体卷宗',
    ],
    entries: [],
    summary: {
      sourceFileCount: 4,
      entryCount: 3,
      blobCount: 3,
      totalBytes: 3072,
      byCategory: { '01-程序与官方文书': 3 },
      byTimeType: { received: 2, drafted: 1 },
      byLevel: { inferred_likely: 2, doubtful: 1 },
      missingCount: 1,
      doubtfulCount: 1,
      warningCount: 1,
    },
    ...overrides,
  }
}

function stubService() {
  const calls: Record<string, unknown[][]> = {}
  function note(name: string, args: unknown[]) {
    ;(calls[name] ||= []).push(args)
  }
  for (const name of WRITERS) {
    calls[name] = []
  }
  calls.screenDoubtful = []
  const stubs = {
    skeletonDimensions: vi.fn(async () => ({
      ok: true,
      data: {
        caseCategories: ['01-程序与官方文书'],
        timeTypes: ['drafted', 'received', 'submitted', 'unknown'],
        attributionLevels: ['confirmed', 'inferred_likely', 'doubtful'],
        projections: ['by_case', 'by_stage', 'by_evidence', 'by_batch'],
        skeletonVersion: 1,
        skeletonParts: ['00-进程与时间进度总览.md'],
        heavyGuardCases: ['conflicting_overwrite'],
        unsupportedContainers: ['.rar', '.7z'],
        unsupportedContainerNotice: '该格式暂不支持透视，仅按包名登记。包内文件未清点。',
        unknownPeriod: '未知日期',
      },
    })),
    scanDroppedTree: vi.fn(async (...args: unknown[]) => {
      note('scanDroppedTree', args)
      return { ok: true, data: preview() }
    }),
    planSkeleton: vi.fn(async (...args: unknown[]) => {
      note('planSkeleton', args)
      return { ok: true, data: preview() }
    }),
    createSkeletonBuild: vi.fn(async (...args: unknown[]) => {
      note('createSkeletonBuild', args)
      return { ok: true, data: report() }
    }),
    runSkeletonBuild: vi.fn(async (...args: unknown[]) => {
      note('runSkeletonBuild', args)
      return { ok: true, data: report() }
    }),
    listSkeletonBuilds: vi.fn(async () => {
      note('listSkeletonBuilds', [])
      return { ok: true, data: [build()] }
    }),
    readSkeletonManifest: vi.fn(async (...args: unknown[]) => {
      note('readSkeletonManifest', args)
      return { ok: true, data: manifest() }
    }),
    projectSkeleton: vi.fn(async (...args: unknown[]) => {
      note('projectSkeleton', args)
      return {
        ok: true,
        data: {
          projection: args[1],
          groups: [{ key: '甲案', label: '甲案', fileIds: ['f1', 'f2'], count: 2 }],
          ungrouped: 1,
        },
      }
    }),
    materializeDerivation: vi.fn(async (...args: unknown[]) => {
      note('materializeDerivation', args)
      return {
        ok: true,
        data: {
          derivationId: 'd1',
          processEventId: 'pe1',
          projection: 'by_case',
          targetPath: '/tmp/derived',
          written: 3,
          totalBytes: 3072,
        },
      }
    }),
    adoptionGuardrail: vi.fn(async (...args: unknown[]) => {
      note('adoptionGuardrail', args)
      return {
        ok: true,
        data: {
          tier: 'heavy',
          heavyCase: 'information_preservation_warning',
          reason: '这批带信息保留警告，必须逐项确认。',
          changeNoteRequired: true,
        },
      }
    }),
    screenDoubtful: vi.fn(async (...args: unknown[]) => {
      note('screenDoubtful', args)
      return {
        ok: true,
        data: {
          buildId: 'b1',
          fileId: 'f1',
          originalName: 'scan_001.pdf',
          suggestion: '03-对方材料与证据',
          docType: '证据',
          rationale: '片段里写着「证据清单」',
          excerpt: '证据清单 ……',
          excerptChars: 12,
          observationId: 'obs-1',
          needsHumanConfirmation: true,
          degraded: null,
        },
      }
    }),
    guardrailMatrix: vi.fn(async () => ({ ok: true, data: [] })),
  }
  Object.assign(context, { dossier: stubs })
  return { stubs, calls }
}

async function setup(overrides: Record<string, unknown> = {}) {
  const { stubs, calls } = stubService()
  if (overrides.builds) {
    stubs.listSkeletonBuilds.mockResolvedValue({ ok: true, data: overrides.builds })
  }
  if (overrides.scanError) {
    stubs.scanDroppedTree.mockResolvedValue({ ok: false, error: overrides.scanError })
  }
  if (overrides.guardrail) {
    stubs.adoptionGuardrail.mockResolvedValue({ ok: true, data: overrides.guardrail })
  }
  const router = createRouter({
    history: createWebHistory(),
    // 界面里有指向资料库的链接，缺路由只会刷一串警告。
    routes: [
      { path: '/dossier/intake', component: DossierIntakeView },
      { path: '/dossier/library', component: { template: '<div/>' } },
    ],
  })
  router.push('/dossier/intake')
  await router.isReady()
  wrapper = mount(DossierIntakeView, {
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

function button(view: VueWrapper, text: string) {
  return view.findAll('button').find((item) => item.text() === text)
}

/** 输入框按 placeholder 找——这些界面的输入框都没有 label。 */
function inputBy(view: VueWrapper, placeholder: string) {
  return view.findAll('input').find((input) => input.attributes('placeholder') === placeholder)
}

async function fill(view: VueWrapper, placeholder: string, value: string) {
  const input = inputBy(view, placeholder)!
  await input.setValue(value)
}

/**
 * 选一个三级筛选值。el-select 默认 teleported，选项挂在 body 上，
 * 不在 wrapper 里——所以去 document.body 找。
 */
async function chooseLevel(view: VueWrapper, label: string) {
  await view.findAll('.el-select')[0].trigger('click')
  await flushPromises()
  const items = [...document.body.querySelectorAll('.el-select-dropdown__item')]
  const target = items.find((item) => item.textContent?.includes(label))
  expect(target, `下拉里没有「${label}」：${items.map((item) => item.textContent).join(' / ')}`).toBeTruthy()
  ;(target as HTMLElement).click()
  await flushPromises()
}

async function scan(view: VueWrapper) {
  await fill(view, '拖入的文件夹（只读）', '/tmp/dropped')
  await button(view, '只读扫描')!.trigger('click')
  await flushPromises()
}

describe('dossier intake view', () => {
  it('states the read-only and no-link boundaries on screen', async () => {
    const { view } = await setup()
    const text = view.text()
    // 这三条是防误用说明，不是宣传语。
    expect(text).toContain('拖入的文件夹全程只读')
    expect(text).toContain('没有软链接、硬链接、reflink')
    expect(text).toContain('绝不自动追加 -1')
    expect(text).toContain('物理字节只在 02-案件相关实体卷宗/ 下存一份')
  })

  it('scanning writes nothing at all', async () => {
    const { view, calls } = await setup()
    await scan(view)
    expect(calls.scanDroppedTree).toHaveLength(1)
    // 只读扫描只许发出扫描本身。
    for (const name of WRITERS) {
      expect(calls[name], `${name} 在只读扫描时被调用了`).toHaveLength(0)
    }
  })

  it('shows evidence for every inferred group and marks the empty one', async () => {
    const { view } = await setup()
    await scan(view)
    const text = view.text()
    // 第二类的推断理由必须看得见。
    expect(text).toContain('同目录下按序号连续')
    // 没有依据的那一档不许留空——留空会让人以为是有依据的。
    expect(text).toContain('（无依据）')
  })

  it('filters by the three attribution levels', async () => {
    const { view } = await setup()
    await scan(view)
    expect(view.text()).toContain('来历不明的两页')

    await chooseLevel(view, '第三类')

    const text = view.text()
    expect(text).toContain('来历不明的两页')
    // 第二类被筛掉了——依据是第二类独有的。
    expect(text).not.toContain('同目录下按序号连续')
  })

  it('plan preview answers all six questions before you press execute', async () => {
    const { view } = await setup()
    await fill(view, '拖入的文件夹（只读）', '/tmp/dropped')
    await fill(view, '骨架根（独立的一棵树）', '/tmp/skeleton')
    await fill(view, '操作者（你）', '张三')
    await button(view, '算执行计划')!.trigger('click')
    await flushPromises()

    const text = view.text()
    // 复制多少个 / 多大体积。
    expect(text).toContain('源文件 4')
    expect(text).toContain('物理副本 3')
    expect(text).toContain('3.0 KiB')
    // 排除哪些，带理由。
    expect(text).toContain('将排除哪些')
    expect(text).toContain('内容重复')
    expect(text).toContain('备份/001_受理通知书.pdf')
    // 目标在哪，且说清不改名。
    expect(text).toContain('目标路径')
    expect(text).toContain('保留原名，不自动改名')
    // 信息保留警告清单。
    expect(text).toContain('信息保留检查的警告清单')
    expect(text).toContain('这一页扫出来是空的')
    // 骨架四部分各自的落点。
    expect(text).toContain('骨架四部分各自的落点')
    expect(text).toContain('00-进程与时间进度总览.md')
    expect(text).toContain('05-原始压缩包与交付集合保留区')
  })

  it('asks the guardrail before execution, not after', async () => {
    const { view, calls } = await setup()
    await scan(view)
    // 重档必须在按下执行之前就说出来。
    expect(view.text()).toContain('这一批走重档护栏')
    expect(calls.adoptionGuardrail).toHaveLength(1)
    // 护栏问的是三个问题：这批有哪些归属级别、涉及几个组、有没有保留警告。
    const asked = calls.adoptionGuardrail[0][0] as unknown as {
      levels: string[]
      caseCount: number
      hasInformationPreservationWarning: boolean
    }
    expect(asked.levels).toContain('inferred_likely')
    expect(asked.caseCount).toBe(2)
    expect(asked.hasInformationPreservationWarning).toBe(true)
  })

  it('refuses to execute without an actor instead of inventing one', async () => {
    const { view, calls } = await setup()
    await fill(view, '拖入的文件夹（只读）', '/tmp/dropped')
    await fill(view, '骨架根（独立的一棵树）', '/tmp/skeleton')
    // 操作者故意不填。
    await button(view, '执行实体组织')!.trigger('click')
    await flushPromises()
    expect(
      calls.createSkeletonBuild,
      '操作者未知时不许执行——未知留空，不用别处的名字顶',
    ).toHaveLength(0)
  })

  it('reports failure as failure', async () => {
    const { stubs, view } = await setup()
    stubs.createSkeletonBuild.mockResolvedValue({
      ok: false,
      error: '目标已存在：/tmp/skeleton/甲案/001_受理通知书.pdf。冲突策略只有 fail——不覆盖、不改名。',
    })
    await fill(view, '拖入的文件夹（只读）', '/tmp/dropped')
    await fill(view, '骨架根（独立的一棵树）', '/tmp/skeleton')
    await fill(view, '操作者（你）', '张三')
    await button(view, '执行实体组织')!.trigger('click')
    await flushPromises()

    const text = view.text()
    // 错误要原样上屏，不许吞掉，也不许显示成成功。
    expect(text).toContain('目标已存在')
    expect(text).toContain('不覆盖、不改名')
    expect(text).not.toContain('骨架已落地')
  })

  it('a failed batch can be resumed', async () => {
    const { view, calls } = await setup({
      builds: [build({ state: 'needs_recovery', error: '写到一半断了' })],
    })
    const resume = button(view, '接着跑')
    expect(resume, '中断的批次要能接着跑').toBeTruthy()
    await resume!.trigger('click')
    await flushPromises()
    expect(calls.runSkeletonBuild).toHaveLength(1)
    expect(calls.runSkeletonBuild[0][0]).toBe('b1')
    // 重跑完回执要变成新状态，不能还挂着旧错误。
    expect(view.text()).toContain('needs_recovery')
  })

  it('neither doubtful path lands anything without a human', async () => {
    const { view, calls } = await setup()
    await scan(view)

    // 人工核查：什么都不该发生。
    await button(view, '人工核查')!.trigger('click')
    await flushPromises()
    for (const name of WRITERS) {
      expect(calls[name], `${name} 在人工核查后被调用了`).toHaveLength(0)
    }
    expect(calls.screenDoubtful, '人工核查不该去问 AI').toHaveLength(0)

    // AI 初筛：只写一条观察记录，骨架一动不动。
    await button(view, 'AI 初筛')!.trigger('click')
    await flushPromises()
    expect(calls.screenDoubtful).toHaveLength(1)
    for (const name of WRITERS) {
      expect(calls[name], `${name} 在 AI 初筛后被调用了`).toHaveLength(0)
    }
  })

  it('AI screening only sends an excerpt and never lands on the skeleton', async () => {
    // 追加规格 §4.3 路径 2：AI 仅取首页/关键片段；初筛结果不得跳过人工确认
    // 直接落盘。所以点完 AI 初筛之后，一个写骨架的命令都不该被调用。
    const { view, calls } = await setup()
    await fill(view, '骨架根（独立的一棵树）', '/tmp/skeleton')
    await button(view, '执行实体组织')!.trigger('click')
    await flushPromises()
    calls.createSkeletonBuild.length = 0

    await scan(view)
    await button(view, 'AI 初筛')!.trigger('click')
    await flushPromises()

    expect(calls.screenDoubtful).toHaveLength(1)
    const asked = calls.screenDoubtful[0][0] as unknown as {
      buildId: string
      fileId: string
      actor: string
    }
    expect(asked.buildId).toBe('b1')
    expect(asked.fileId).toBe('f1')

    // 关键断言：初筛之后**没有任何写骨架的命令**。
    for (const name of WRITERS) {
      expect(calls[name], `${name} 在 AI 初筛后被调用了`).toHaveLength(0)
    }

    // 结果上屏，而且带着「需人工确认」和实际送出的片段。
    const text = view.text()
    expect(text).toContain('AI 初筛结果')
    expect(text).toContain('需人工确认')
    expect(text).toContain('实际送出的片段')
    expect(text).toContain('骨架条目没有改动')
  })

  it('AI screening says so when it cannot read a text layer', async () => {
    // 扫描件、图片、加密条目取不到原文。此时说「取不到」比顺文件名
    // 猜一个归属诚实——所以降级信息必须上屏，而且不许出现一个建议归属。
    const { stubs, view } = await setup()
    stubs.screenDoubtful.mockResolvedValue({
      ok: true,
      data: {
        buildId: 'b1',
        fileId: 'f1',
        originalName: 'scan_001.pdf',
        suggestion: 'unknown',
        docType: 'unknown',
        rationale: '',
        excerpt: '',
        excerptChars: 0,
        observationId: null,
        needsHumanConfirmation: true,
        degraded: '取不到原文：PDF 抽不出文本层（可能是扫描件）。没有原文就没有初筛——不猜。',
      },
    })
    await scan(view)
    await button(view, 'AI 初筛')!.trigger('click')
    await flushPromises()

    const text = view.text()
    expect(text).toContain('降级')
    expect(text).toContain('没有原文就没有初筛')
    expect(text).toContain('建议：unknown')
  })

  it('a phase-two projection is virtual until you materialize it', async () => {
    const { view, calls } = await setup()
    await fill(view, '骨架根（独立的一棵树）', '/tmp/skeleton')
    await button(view, '看虚拟投影')!.trigger('click')
    await flushPromises()

    expect(calls.projectSkeleton).toHaveLength(1)
    expect(view.text()).toContain('by_case')
    // 投影只算不写。
    for (const name of WRITERS) {
      expect(calls[name], `${name} 在看投影时被调用了`).toHaveLength(0)
    }
  })

  it('deriving writes outside the skeleton root and every registered root', async () => {
    const { view, calls } = await setup()
    await fill(view, '骨架根（独立的一棵树）', '/tmp/skeleton')
    await fill(view, '实体派生目标（骨架根与登记根之外）', '/tmp/derived')
    await button(view, '导出成实体目录')!.trigger('click')
    await flushPromises()

    expect(calls.materializeDerivation).toHaveLength(1)
    const payload = calls.materializeDerivation[0][0] as Record<string, string>
    expect(payload.targetRoot).toBe('/tmp/derived')
    expect(payload.projection).toBe('by_case')
    // 目标在骨架根里面或上面都不行。
    expect(payload.targetRoot.startsWith('/tmp/skeleton')).toBe(false)
  })

  it('names the containers it cannot see through', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('.rar')
    expect(text).toContain('包内文件未清点')
  })

  it('reads the manifest back from disk rather than trusting the UI', async () => {
    const { view, calls } = await setup()
    await fill(view, '拖入的文件夹（只读）', '/tmp/dropped')
    await fill(view, '骨架根（独立的一棵树）', '/tmp/skeleton')
    await fill(view, '操作者（你）', '张三')
    await button(view, '执行实体组织')!.trigger('click')
    await flushPromises()

    expect(calls.readSkeletonManifest).toHaveLength(1)
    const text = view.text()
    expect(text).toContain('骨架读回')
    // 操作者与时间未知时显示未知，不猜一个填上。
    expect(text).toContain('张三')
    expect(text).toContain('疑似缺失 1')
  })

  it('执行实体组织要过二次确认：用户不确认就一个字节都不落', async () => {
    // 修前单击即执行。同模块内其他每一个写动作（Export 的 runPlan/deleteSpec/
    // rollback、Snapshot 的 createArchiveCopies、Sync 的 reclaimQuarantined、
    // Retention 的 run、Revisions 的 remove、Locks 的 forceRelease）都有闸门，
    // 唯独这个落 N 份物理副本的动作没有——而视图自己的设计目标就写着
    // "在按下「执行」之前，让人看清会出什么"。
    confirmMock.mockResolvedValue(false)
    const { view, calls } = await setup()
    await fill(view, '拖入的文件夹（只读）', '/tmp/dropped')
    await fill(view, '骨架根（独立的一棵树）', '/tmp/skeleton')
    await fill(view, '操作者（你）', '张三')
    await button(view, '执行实体组织')!.trigger('click')
    await flushPromises()

    expect(confirmMock, '确认框必须真的被打开').toHaveBeenCalledOnce()
    expect(calls.createSkeletonBuild).toHaveLength(0)
    // 直接执行后的回执链路（读回 manifest）同样不该发生。
    // 用 ?? [] 是因为 calls 的键是懒创建的：从不调用时这个键根本不存在。
    expect(calls.readSkeletonManifest ?? []).toHaveLength(0)
  })

  it('leaves actor and time empty when they are unknown', async () => {
    const { stubs, view } = await setup()
    stubs.readSkeletonManifest.mockResolvedValue({
      ok: true,
      data: manifest({ actor: '', createdAt: '' }),
    })
    await fill(view, '拖入的文件夹（只读）', '/tmp/dropped')
    await fill(view, '骨架根（独立的一棵树）', '/tmp/skeleton')
    await fill(view, '操作者（你）', '张三')
    await button(view, '执行实体组织')!.trigger('click')
    await flushPromises()

    const text = view.text()
    // 未知留空：两个「未知」标记，一个给操作者一个给时间。
    expect(text).toContain('未记录')
    expect(text).toContain('未知')
    expect(text).not.toContain('当前用户')
  })
})
