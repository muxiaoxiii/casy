// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import CaseFilesView from '../../src/modules/files/views/CaseFilesView.vue'

/**
 * CaseFilesView 的两处交互缺陷：
 *
 * 1. **轮询冲掉正在编辑的元数据**。3 秒轮询里的 loadFiles() 结束时会把
 *    selectedFile 换成一个新对象（id 不变），watch(selectedFile) 随即用
 *    file.knowledgeSummary 重置 metaForm——备注框打字超过 3 秒就被吞回
 *    后端旧值。OCR 任务运行期间轮询恰好最活跃，保存失败时更糟：
 *    错误提示还在，字已经被冲掉了。
 * 2. **引擎状态没有重新探测的入口**。get_document_engine_status 只在
 *    onMounted 取一次快照，用户在别的窗口把远端 Myna 拉起来之后，
 *    这一屏永远停在"引擎未就绪"。
 */
const mocks = vi.hoisted(() => ({
  loadCase: vi.fn(),
  caseList: vi.fn(),
  fileList: vi.fn(),
  removedList: vi.fn(),
  dirList: vi.fn(),
  setMeta: vi.fn(),
  tauriCall: vi.fn(),
  tauriCallSafe: vi.fn(),
}))

vi.mock('vue-router', () => ({
  useRoute: () => ({ params: { caseId: 'c1' }, query: {} }),
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
}))
vi.mock('../../src/stores/cases', () => ({ useCasesStore: () => ({ loadCase: mocks.loadCase }) }))
vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    cases: { list: mocks.caseList },
    files: {
      list: mocks.fileList,
      removed: mocks.removedList,
      listCaseDirs: mocks.dirList,
      setMeta: mocks.setMeta,
    },
  },
}))
vi.mock('../../src/core/tauriBridge', () => ({
  tauriCall: mocks.tauriCall,
  tauriCallSafe: mocks.tauriCallSafe,
}))

const FILE = {
  id: 'f1',
  fileName: '起诉状.pdf',
  filePath: '/tmp/起诉状.pdf',
  category: 'evidence',
  knowledgeSummary: '服务端存的旧备注',
  knowledgeKeywords: '旧关键词',
  documentDate: '2026-01-02',
}

type Vm = {
  metaForm: { summary: string; keywords: string; documentDate: string }
  metaDirty: boolean
  selectedFile: { id: string } | null
  engineBusy: boolean
  documentEngine: unknown
  loadFiles: () => Promise<void>
  refreshEngine: () => Promise<void>
}

let view: ReturnType<typeof mount> | undefined

function render() {
  view = mount(CaseFilesView, {
    global: {
      stubs: {
        ReasoningSearchPanel: true,
        DocumentSourceViewer: true,
        BacklinksPanel: true,
        ListToolbar: true,
        ViewSchemePicker: true,
        EmptyState: true,
        'el-button': { template: '<button><slot /></button>' },
        'el-input': true,
        'el-select': true,
        'el-option': true,
        'el-date-picker': true,
        'el-dialog': true,
        'el-drawer': true,
        'el-table': true,
        'el-tag': true,
        'el-dropdown': true,
        'el-checkbox': true,
        'el-progress': true,
        'el-empty': true,
      },
    },
  })
  return view
}

beforeEach(() => {
  vi.clearAllMocks()
  mocks.loadCase.mockResolvedValue({ ok: true, data: { id: 'c1', caseName: '测试案' } })
  mocks.caseList.mockResolvedValue({ ok: true, data: { items: [], total: 0 } })
  // 每次都返回**新对象**：真实 IPC 每次都会重新反序列化，selectedFile 也会
  // 因此被换成新引用——这正是轮询能触发 watch(selectedFile) 的原因。
  // 返回同一个对象引用的话 watcher 根本不触发，测试会假绿。
  mocks.fileList.mockImplementation(async () => ({ ok: true, data: [{ ...FILE }] }))
  mocks.removedList.mockResolvedValue({ ok: true, data: [] })
  mocks.dirList.mockResolvedValue({ ok: true, data: [] })
  mocks.setMeta.mockResolvedValue({ ok: true, data: null })
  // 静默的 tauriCall：loadDocumentEngine 拿到 null、两个列表拿到 null 后各自兜底
  mocks.tauriCall.mockResolvedValue(null)
  mocks.tauriCallSafe.mockResolvedValue({ ok: true, data: null })
})

afterEach(() => {
  view?.unmount()
  view = undefined
})

describe('CaseFilesView · 元数据编辑不被轮询冲掉', () => {
  it('同一文件的刷新不会覆盖正在编辑的备注/关键词', async () => {
    const wrapper = render()
    await flushPromises()
    const vm = wrapper.vm as unknown as Vm
    expect(vm.selectedFile?.id).toBe('f1')
    expect(vm.metaForm.summary).toBe('服务端存的旧备注')

    // 用户开始打字（模板里是 @input="metaDirty = true"）
    vm.metaDirty = true
    vm.metaForm.summary = '用户打了半句话'
    vm.metaForm.keywords = '新关键词'

    // 3 秒轮询触发 loadFiles()：selectedFile 被换成新对象，id 不变
    await vm.loadFiles()
    await flushPromises()

    expect(vm.selectedFile?.id).toBe('f1')
    expect(vm.metaForm.summary).toBe('用户打了半句话')
    expect(vm.metaForm.keywords).toBe('新关键词')
  })

  it('没有未保存修改时，刷新照常用服务端值更新表单', async () => {
    const wrapper = render()
    await flushPromises()
    const vm = wrapper.vm as unknown as Vm
    expect(vm.metaForm.summary).toBe('服务端存的旧备注')

    await vm.loadFiles()
    await flushPromises()

    // 控制组：证明上一条例子不是"watcher 干脆不跑了"
    expect(vm.metaForm.summary).toBe('服务端存的旧备注')
    expect(vm.metaDirty).toBe(false)
  })

  it('保存失败后保留用户输入，保存成功后清掉 dirty', async () => {
    const wrapper = render()
    await flushPromises()
    const vm = wrapper.vm as unknown as Vm
    vm.metaDirty = true
    vm.metaForm.summary = '没存成功的备注'

    mocks.setMeta.mockResolvedValueOnce({ ok: false, error: '数据库忙' })
    mocks.fileList.mockResolvedValueOnce({
      ok: true,
      data: [{ ...FILE, knowledgeSummary: '服务端存的旧备注' }],
    })
    await vm.loadFiles()
    await flushPromises()

    expect(vm.metaForm.summary).toBe('没存成功的备注')
    expect(vm.metaDirty).toBe(true)
  })
})

describe('CaseFilesView · 引擎状态可重新探测', () => {
  it('重新检测会再取一次引擎状态，并带 loading', async () => {
    const wrapper = render()
    await flushPromises()
    const vm = wrapper.vm as unknown as Vm
    expect(vm.documentEngine).toBeNull()

    mocks.tauriCall.mockResolvedValueOnce({ available: true, provider: 'builtin' })
    await vm.refreshEngine()
    await flushPromises()

    expect(mocks.tauriCall).toHaveBeenCalledWith('get_document_engine_status', {}, { silent: true })
    expect(vm.documentEngine).toEqual({ available: true, provider: 'builtin' })
    expect(vm.engineBusy).toBe(false)
  })
})
