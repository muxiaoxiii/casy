// @vitest-environment jsdom
/**
 * 命名策略与术语表界面（M1.2）
 *
 * 守住的边界（与 Rust 侧 `dossier/naming.rs` 一致）：
 *   1. **未核定的术语不得进入文件名**：界面必须把未核定条目标出来，
 *      且渲染预览里要显式说明"术语未核定、回退原词"。
 *   2. **信息保留警告必须显眼**：原名里的案号/专利号要丢时，逐条列出
 *      将丢失的片段，而不是只显示一个"新旧名不相似"。
 *   3. **只生成提案**：界面里不许出现任何"应用改名"入口——物理改名
 *      走 M1.4 的 dossier_operations 状态机。
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import ElementPlus, { ElMessage } from 'element-plus'
import { createI18n } from 'vue-i18n'
import DossierNamingView from '../../src/modules/dossier/views/DossierNamingView.vue'

const context = vi.hoisted(() => ({ on: () => () => {} } as Record<string, unknown>))
vi.mock('../../src/core/plugin/context', () => ({ casyContext: context }))

let wrapper: VueWrapper | undefined
afterEach(() => wrapper?.unmount())

const POLICY_ZH = {
  id: 'naming-builtin-zh',
  name: '中文案卷命名',
  language: 'zh',
  filenameTemplate: '{case_no}_{doc_date}_{doc_type}_{subject}_{version}_{original_name}',
  directoryTemplate: '{case_short}/{stage}',
  glossaryVersion: 3,
  isBuiltin: true,
}

const POLICY_EN = {
  ...POLICY_ZH,
  id: 'naming-builtin-en',
  name: 'English Dossier Naming',
  language: 'en',
  filenameTemplate: '{doc_date}_{case_no}_{doc_type}_{subject}_{version}_{original_name}',
}

/** 一条已核定 + 一条待核定：界面必须把两者区分开。 */
function terms() {
  return [
    {
      id: 't-confirmed',
      policyId: 'naming-builtin-en',
      sourceTerm: 'Office Action',
      targetTerm: '审查意见通知书',
      domain: '美国专利实践',
      confirmedBy: '志霖',
      confirmedAt: '2026-11-01 10:00:00',
      confirmed: true,
      notes: null,
    },
    {
      id: 't-pending',
      policyId: 'naming-builtin-en',
      sourceTerm: 'Restriction Requirement',
      targetTerm: '限制要求',
      domain: null,
      confirmedBy: null,
      confirmedAt: null,
      confirmed: false,
      notes: null,
    },
  ]
}

/** 一条带信息保留警告 + 一条干净的预览。 */
function previews() {
  return [
    {
      fileId: 'f-lossy',
      fileName: '扫描件.pdf',
      relativePath: '02/扫描件.pdf',
      rendered: {
        filename: '（2026）苏05民初404号_20260315_民事起诉状_张三诉李四_v1.pdf',
        directory: '张三诉李四/起诉',
        tokensUsed: ['case_no', 'doc_date', 'doc_type', 'subject', 'version', 'ext'],
        tokensOmitted: ['evidence_no'],
        glossaryFallbacks: ['stage'],
        lostFragments: [
          {
            kind: 'patent_number',
            fragment: 'ZL201580010470.X',
            offset: 12,
            reason: '新名模板未包含 {patent_no}，而原名中出现了专利号',
          },
        ],
        issues: [],
        numberConflicts: [],
      },
      error: null,
    },
    {
      fileId: 'f-clean',
      fileName: '说明书.pdf',
      relativePath: '02/说明书.pdf',
      rendered: {
        filename: '（2026）苏05民初404号_20260315_说明书_v1.pdf',
        directory: '张三诉李四/起诉',
        tokensUsed: ['case_no', 'doc_date', 'doc_type', 'version', 'ext'],
        tokensOmitted: ['subject'],
        glossaryFallbacks: [],
        lostFragments: [],
        issues: [],
        numberConflicts: [],
      },
      error: null,
    },
  ]
}

function stubService() {
  const calls: Record<string, unknown[][]> = {}
  const stubs = {
    namingPolicies: vi.fn(async () => {
      calls.namingPolicies = []
      return { ok: true, data: [POLICY_ZH, POLICY_EN] }
    }),
    glossary: vi.fn(async (policyId: string, unconfirmedOnly: boolean) => {
      ;(calls.glossary ||= []).push([policyId, unconfirmedOnly])
      if (unconfirmedOnly) return { ok: true, data: terms().filter((t) => !t.confirmed) }
      return { ok: true, data: terms() }
    }),
    upsertGlossaryTerm: vi.fn(async (input: unknown) => {
      ;(calls.upsertGlossaryTerm ||= []).push([input])
      return { ok: true, data: 't-new' }
    }),
    confirmGlossaryTerm: vi.fn(async (termId: string, confirmedBy: string) => {
      ;(calls.confirmGlossaryTerm ||= []).push([termId, confirmedBy])
      return { ok: true, data: null }
    }),
    unconfirmGlossaryTerm: vi.fn(async (termId: string) => {
      ;(calls.unconfirmGlossaryTerm ||= []).push([termId])
      return { ok: true, data: null }
    }),
    previewNames: vi.fn(async (policyId: string, fileIds: string[]) => {
      ;(calls.previewNames ||= []).push([policyId, fileIds])
      return { ok: true, data: previews() }
    }),
  }
  Object.assign(context, { dossier: stubs })
  return { stubs, calls }
}

async function setup() {
  const { stubs, calls } = stubService()
  wrapper = mount(DossierNamingView, {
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

describe('dossier naming view', () => {
  it('lists the seeded zh/en policies with their templates', async () => {
    const { view } = await setup()
    const text = view.text()
    expect(text).toContain('中文案卷命名')
    expect(text).toContain('English Dossier Naming')
    // 模板必须原样展示，不许改写或截断。
    expect(text).toContain(POLICY_ZH.filenameTemplate)
    expect(text).toContain(POLICY_ZH.directoryTemplate)
  })

  it('separates 待核定 from 已核定 terms and reports the pending count', async () => {
    const { view } = await setup()
    expect(view.text()).toContain('1 条待核定')
    const rows = view.findAll('tbody tr')
    expect(rows.length).toBeGreaterThanOrEqual(2)
    // 未核定那条必须排在前面（等你核定），且标注核定人可追溯。
    const first = rows[0].text()
    expect(first).toContain('Restriction Requirement')
    expect(first).toContain('未核定')
    expect(view.text()).toContain('志霖')
  })

  it('refuses to confirm a term without a named confirmer', async () => {
    const warning = vi.spyOn(ElMessage, 'warning')
    const { view, calls } = await setup()
    await view.findAll('tbody tr')[0].find('button').trigger('click')
    await flushPromises()
    // 没核定人就不发命令，并把理由说清楚：术语必须能追溯到是谁核准的。
    expect(calls.confirmGlossaryTerm).toBeUndefined()
    expect(warning).toHaveBeenCalled()
    expect(String(warning.mock.calls[0][0])).toContain('核定人不能为空')
    warning.mockRestore()
  })

  it('confirms a term through the audited mutation channel', async () => {
    const { view, calls } = await setup()
    const inputs = view.findAll('.dossier-new-term .el-input input')
    await inputs[3].setValue('志霖')
    await view.findAll('tbody tr')[0].find('button').trigger('click')
    await flushPromises()
    expect(calls.confirmGlossaryTerm).toEqual([['t-pending', '志霖']])
  })

  it('saves a new term without touching its confirmation state', async () => {
    const { view, calls } = await setup()
    const inputs = view.findAll('.dossier-new-term .el-input input')
    await inputs[0].setValue('Interview Summary')
    await inputs[1].setValue('会晤纪要')
    await inputs[2].setValue('美国专利实践')
    await view.findAll('.dossier-new-term button').slice(-1)[0].trigger('click')
    await flushPromises()
    expect(calls.upsertGlossaryTerm).toEqual([
      [
        {
          policyId: 'naming-builtin-zh',
          sourceTerm: 'Interview Summary',
          targetTerm: '会晤纪要',
          domain: '美国专利实践',
          notes: null,
        },
      ],
    ])
  })

  it('shows every 将丢失片段 instead of a vague "name changed" warning', async () => {
    const { view } = await setup()
    await view.findAll('.dossier-preview-bar input')[0].setValue('f-lossy, f-clean')
    await view.findAll('.dossier-preview-bar button')[0].trigger('click')
    await flushPromises()

    const text = view.text()
    expect(text).toContain('信息保留警告')
    expect(text).toContain('ZL201580010470.X')
    expect(text).toContain('专利号')
    // 未核定术语回退与无证据 token 省略都要明说，不许静默。
    expect(text).toContain('术语未核定、回退原词')
    expect(text).toContain('省略的无证据 token')
    expect(text).toContain('evidence_no')
  })

  it('passes the active policy and the parsed file ids to the renderer', async () => {
    const { view, calls } = await setup()
    await view.findAll('.dossier-preview-bar input')[0].setValue('f-lossy f-clean')
    await view.findAll('.dossier-preview-bar button')[0].trigger('click')
    await flushPromises()
    expect(calls.previewNames).toEqual([['naming-builtin-zh', ['f-lossy', 'f-clean']]])
  })

  it('offers no apply-rename entry point: 提案只到这里', async () => {
    const { view } = await setup()
    const buttons = view.findAll('button, .el-button').map((node) => node.text())
    expect(buttons.length).toBeGreaterThan(0)
    for (const label of buttons) {
      expect(label.includes('应用改名')).toBe(false)
      expect(label.includes('执行改名')).toBe(false)
      expect(label.includes('移动')).toBe(false)
    }
  })
})
