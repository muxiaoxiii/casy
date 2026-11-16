// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import ProjectsView from '../../src/modules/projects/views/ProjectsView.vue'

/**
 * ProjectsView 的三处缺陷：
 *
 * 1. **P1 数据丢失**：改名会把描述和领域一起清掉。后端
 *    `update_personal_project` 的 SQL 里 `description = ?2` / `area_id = ?4`
 *    是直接赋值（name/status/color 才是 COALESCE 保留语义），值取自
 *    `data["description"].as_str()`——视图原来只发 `{ name }`，
 *    缺 key → Value::Null → None → 绑定成 SQL NULL。
 *    收件箱创建的项目的描述就是邮件正文（inbox_actions.rs:140-145），
 *    所以第一次改名整段正文就没了，没有提示也没有撤销。
 * 2. **加载失败没有出口**：load() 没有 try/catch，而 main.js 不等
 *    插件系统初始化完就 mount。窗口期内深链到本页时
 *    `casyContext.projects` 是 undefined → TypeError → loading 永真，
 *    SkeletonCard 一直转，DegradedBanner 要等 loadError 才渲染。
 * 3. **每敲一次键就是一次 IPC**，且后端没有 kind 过滤，legal 镜像行
 *    序列化过来立刻被前端丢掉。
 */
const mocks = vi.hoisted(() => ({
  list: vi.fn(),
  create: vi.fn(),
  update: vi.fn(),
  remove: vi.fn(),
}))

vi.mock('../../src/core/plugin/context', () => ({
  casyContext: {
    projects: {
      list: mocks.list,
      createPersonal: mocks.create,
      updatePersonal: mocks.update,
      remove: mocks.remove,
    },
  },
}))

const PROJECT = {
  id: 'p1',
  name: '常年顾问',
  kind: 'personal',
  description: '每季度合规复查一次',
  status: 'active',
  areaId: null,
  color: null,
  sortOrder: 0,
  createdAt: '2026-01-01',
  updatedAt: '2026-01-01',
}

let view: ReturnType<typeof mount> | undefined

function render() {
  view = mount(ProjectsView, {
    attachTo: document.body,
    global: {
      plugins: [ElementPlus],
      // 不 stub UiToolbar/UiTruncate/UiPill：搜索框在工具栏的 #actions 插槽里，
      // 项目名在 UiTruncate 里——stub 掉它们就等于把要断言的内容也删了
      stubs: { ContextMenu: true, SkeletonCard: true },
    },
  })
  return view
}

beforeEach(() => {
  vi.clearAllMocks()
  mocks.list.mockResolvedValue({ ok: true, data: [PROJECT] })
  mocks.create.mockResolvedValue({ ok: true, data: PROJECT })
  mocks.update.mockResolvedValue({ ok: true })
  mocks.remove.mockResolvedValue({ ok: true })
})

afterEach(() => {
  document.body.innerHTML = ''
  view?.unmount()
  view = undefined
  vi.useRealTimers()
})

describe('ProjectsView · 改名不擦掉描述', () => {
  it('保存时整组提交，description/areaId/status/color 都不丢', async () => {
    const wrapper = render()
    await flushPromises()

    // 进入行内编辑
    await wrapper.findAll('.proj-row button')[0].trigger('click')
    await flushPromises()
    const input = wrapper.find('.proj-row input')
    await input.setValue('常年顾问（续）')
    const save = wrapper.findAll('.proj-row button').find(b => b.text().includes('保存'))
    expect(save, '进入编辑态后要有"保存"按钮').toBeTruthy()
    await save!.trigger('click')
    await flushPromises()

    expect(mocks.update).toHaveBeenCalledTimes(1)
    const [id, payload] = mocks.update.mock.calls[0]
    expect(id).toBe('p1')
    // 关键断言：不能只发 name
    expect(payload).toEqual({
      name: '常年顾问（续）',
      description: '每季度合规复查一次',
      status: 'active',
      areaId: null,
      color: null,
    })
    expect(payload.description).not.toBeNull()
  })

  it('描述为空的项目改名后描述仍是 null，不会变成 undefined', async () => {
    mocks.list.mockResolvedValue({ ok: true, data: [{ ...PROJECT, description: null }] })
    const wrapper = render()
    await flushPromises()

    await wrapper.findAll('.proj-row button')[0].trigger('click')
    await flushPromises()
    await wrapper.find('.proj-row input').setValue('换个名字')
    const save = wrapper.findAll('.proj-row button').find(b => b.text().includes('保存'))
    await save!.trigger('click')
    await flushPromises()

    const [, payload] = mocks.update.mock.calls[0]
    expect(payload.description).toBeNull()
    expect(Object.keys(payload)).toContain('description')
  })
})

describe('ProjectsView · 读取失败有出口', () => {
  it('服务抛异常时显示错误条并解除 loading，而不是永久转圈', async () => {
    // 模拟 main.js 不等初始化就 mount：casyContext.projects 是 undefined
    mocks.list.mockImplementation(() => {
      throw new TypeError("Cannot read properties of undefined (reading 'list')")
    })
    const wrapper = render()
    await flushPromises()

    expect(wrapper.findComponent({ name: 'DegradedBanner' }).exists()).toBe(true)
    expect(wrapper.text()).toContain('Cannot read properties of undefined')
    // 重试要能用：换成能用的 mock 后点重试，列表出来
    mocks.list.mockResolvedValue({ ok: true, data: [PROJECT] })
    await wrapper.findComponent({ name: 'DegradedBanner' }).vm.$emit('retry')
    await flushPromises()
    expect(wrapper.text()).toContain('常年顾问')
  })

  it('后端报错时透出原因', async () => {
    mocks.list.mockResolvedValue({ ok: false, error: '数据库被锁' })
    const wrapper = render()
    await flushPromises()

    expect(wrapper.text()).toContain('数据库被锁')
  })
})

describe('ProjectsView · 搜索防抖', () => {
  it('连续输入只发出一次 IPC', async () => {
    vi.useFakeTimers()
    const wrapper = render()
    await flushPromises()
    expect(mocks.list).toHaveBeenCalledTimes(1)

    const search = wrapper.find('input[placeholder="搜索项目…"]')
    for (const value of ['年', '常年', '常年顾']) {
      await search.setValue(value)
    }
    // 200ms 内连敲三次，一次都不该发
    expect(mocks.list).toHaveBeenCalledTimes(1)

    await vi.advanceTimersByTimeAsync(250)
    await flushPromises()
    expect(mocks.list).toHaveBeenCalledTimes(2)
    expect(mocks.list).toHaveBeenLastCalledWith('常年顾')
  })
})

describe('ProjectsView · 新建表单', () => {
  it('取消后重新打开是空表单，不残留上一次的名字', async () => {
    const wrapper = render()
    await flushPromises()

    const newButton = wrapper.findAll('button').find(b => b.text().includes('新建'))
    await newButton!.trigger('click')
    await flushPromises()
    await wrapper.find('.proj-create input').setValue('草稿一半')
    const cancel = wrapper.findAll('.proj-create button').find(b => b.text().includes('取消'))
    await cancel!.trigger('click')
    await flushPromises()

    await newButton!.trigger('click')
    await flushPromises()
    expect((wrapper.find('.proj-create input').element as HTMLInputElement).value).toBe('')
  })

  it('描述输入框是真的接上了 createForm.description', async () => {
    const wrapper = render()
    await flushPromises()
    const newButton = wrapper.findAll('button').find(b => b.text().includes('新建'))
    await newButton!.trigger('click')
    await flushPromises()

    const desc = wrapper.find('.proj-create textarea')
    expect(desc.exists(), '新建行要有备注输入框').toBe(true)
    await wrapper.find('.proj-create input').setValue('专利组合')
    await desc.setValue('这个项目要达成什么')
    const create = wrapper.findAll('.proj-create button').find(b => b.text().includes('创建'))
    await create!.trigger('click')
    await flushPromises()

    expect(mocks.create).toHaveBeenCalledWith({ name: '专利组合', description: '这个项目要达成什么' })
  })
})
