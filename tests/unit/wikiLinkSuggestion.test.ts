import { describe, expect, it, vi } from 'vitest'
import WikiLinkSuggestion, { type WikiLinkSuggestionOptions } from '../../src/modules/docs/extensions/WikiLinkSuggestion'

/**
 * 驱动插件内部状态机的最小桩。
 *
 * 直接测 extension 而不是挂整个 DocumentEditor——这个插件的问题从来不在渲染，
 * 而在它从来不去搜索：`pos` 只有 init 里那个 null，`scheduleSearch` 的第一个
 * 判断就是 `pos === null` 直接返回，于是 items 永远是 []，`decorations()` 的
 * `items.length === 0` 提前返回永远成立，`[[` 补全浮层在所有挂载 DocumentEditor
 * 的编辑器里从来就不出现。挂编辑器只能看到"没反应"，直接驱状态机才能钉住
 * "必须去搜索、必须记下 pos、不能在 apply 里 dispatch"。
 *
 * 搜索触发点在修好后是 `plugin.spec.view().update()`，所以这个桩必须把
 * `apply` 和 `view.update` 都驱起来，并把推进后的插件状态按 PluginKey 写回
 * `view.state`——`PluginKey.getState(state)` 读的就是 `state[keyName]`
 * （prosemirror-state dist/index.js:999）。
 *
 * 事务桩按 PM 的真实形状建模：`Transaction.getMeta(key)` 读的是
 * `meta[keyName(key)]`（同文件 661-663），而 `setMeta(key, value)` 也是按
 * **key 名**写入的。所以插件自己的 payload 必须挂在 PluginKey 名下，
 * `wikiLinkSelect` 那种字符串 meta 挂在字符串名下——两者互不重叠。
 */
type PluginState = {
  active: boolean
  query: string
  items: Array<{ id: string; title: string; category?: string }>
  pos: number | null
  selectedIndex: number
  loading: boolean
}

const INITIAL_STATE: PluginState = {
  active: false,
  query: '',
  items: [],
  pos: null,
  selectedIndex: 0,
  loading: false,
}

/** 与 Transaction.getMeta 同样的 key 归一 */
function keyName(key: unknown): string {
  return typeof key === 'string' ? key : (key as { key: string }).key
}

type FakeTr = {
  metas: Record<string, unknown>
  getMeta: (key: unknown) => unknown
  setMeta: (key: unknown, value: unknown) => FakeTr
  docChanged: boolean
  selection: Record<string, unknown>
  doc?: { textBetween: (from: number, to: number) => string }
}

function harness(overrides: Partial<WikiLinkSuggestionOptions> = {}) {
  /** 每条事务发出的插件 payload；断言都落在这里 */
  const dispatched: Array<Record<string, unknown>> = []
  const search = vi.fn(async () => [{ id: 'n1', title: '证据清单' }])
  const options: WikiLinkSuggestionOptions = {
    search,
    onSelect: () => {},
    trigger: '[[',
    minQueryLength: 1,
    ...overrides,
  }

  const holder: {
    plugin?: { spec: Record<string, any> }
    current?: PluginState
    pluginView?: { update: (view: unknown) => void }
  } = {}

  function makeTr(payload: Record<string, unknown>, extra: Partial<FakeTr> = {}): FakeTr {
    const pluginKeyName = holder.plugin!.spec.key.key as string
    const metas: Record<string, unknown> = { [pluginKeyName]: payload }
    const tr: FakeTr = {
      metas,
      getMeta: (key: unknown) => metas[keyName(key)],
      setMeta(key: unknown, value: unknown) {
        metas[keyName(key)] = value
        return tr
      },
      docChanged: false,
      selection: {},
      ...extra,
    }
    return tr
  }

  const view = {
    // 插件状态与 tr 工厂必须挂在**同一个** state 对象上：扩展内部走的是
    // `editor.view.state.tr.setMeta(...)`，读不到 tr 就什么都发不出去。
    // tr 用 getter，每次访问给一条新事务——真实 PM 也是这样。
    state: {
      get tr() {
        return makeTr({})
      },
    } as Record<string, unknown>,
    dispatch(tr: FakeTr) {
      dispatched.push((tr.metas[holder.plugin!.spec.key.key] as Record<string, unknown>) || {})
      // 真实 ProseMirror 会把这条 meta 喂回 apply，再调 view.update。
      // 这里手工推进同一套顺序，桩才与真实状态机同构。
      if (holder.current) {
        holder.current = holder.plugin!.spec.state.apply(tr, holder.current) as PluginState
        syncState()
        holder.pluginView?.update(view)
      }
    },
  }

  function syncState() {
    if (holder.plugin) view.state[holder.plugin.spec.key.key] = holder.current
  }

  const extension = WikiLinkSuggestion.configure(options) as unknown as {
    config: {
      addProseMirrorPlugins: () => Array<{
        spec: {
          key: { key: string }
          state: { init: () => unknown; apply: (tr: unknown, prev: unknown) => unknown }
          view?: () => { update: (view: unknown) => void }
          props?: Record<string, (...args: any[]) => unknown>
        }
      }>
    }
  }
  // addProseMirrorPlugins 内部读 this.options 与 this.editor
  const [plugin] = extension.config.addProseMirrorPlugins.call({ options, editor: { view } })
  holder.plugin = plugin
  holder.current = plugin.spec.state.init() as PluginState
  holder.pluginView = plugin.spec.view?.()
  syncState()

  /** 当纯函数驱动 apply（不触发 view.update，用于验证 apply 自身无副作用） */
  function applyWith(prev: PluginState, meta: Record<string, unknown>) {
    return plugin.spec.state.apply(makeTr(meta), prev) as PluginState
  }

  /** 走完整通路：apply → view.update → 可能的搜索 */
  function dispatchMeta(meta: Record<string, unknown>) {
    view.dispatch(makeTr(meta))
  }

  /** 一条**不带插件 meta** 的事务，用来驱 apply 的 docChanged 分支 */
  function bareTr(extra: Partial<FakeTr> = {}): FakeTr {
    const pluginKeyName = holder.plugin!.spec.key.key as string
    const metas: Record<string, unknown> = {}
    const tr: FakeTr = {
      metas,
      getMeta: (key: unknown) => metas[keyName(key)],
      setMeta(key: unknown, value: unknown) {
        metas[keyName(key)] = value
        return tr
      },
      docChanged: false,
      selection: {},
      ...extra,
    }
    void pluginKeyName
    return tr
  }

  /** 一条带插件 payload 的事务；extra 可补 docChanged / selection / doc */
  function trWith(meta: Record<string, unknown>, extra: Partial<FakeTr> = {}) {
    return makeTr(meta, extra)
  }

  return { plugin, initial: holder.current, dispatched, search, view, applyWith, dispatchMeta, bareTr, trWith }
}

describe('WikiLinkSuggestion', () => {
  it('searches when the query changes, so the popup can actually appear', async () => {
    const h = harness()
    h.dispatchMeta({ active: true, query: '证据', pos: 3 })
    await vi.waitFor(() => expect(h.search).toHaveBeenCalledWith('证据'))
    await vi.waitFor(() =>
      expect(
        h.dispatched.some(
          meta => Array.isArray(meta.items) && (meta.items as unknown[]).length > 0,
        ),
      ).toBe(true),
    )
  })

  it('records pos on the docChanged branch — without it scheduleSearch bails out', () => {
    const h = harness()
    // 走 docChanged 分支：一条改过文档、光标在 `[[证据` 之后、且不带插件 meta 的事务
    const next = h.plugin.spec.state.apply(
      h.bareTr({
        docChanged: true,
        selection: { empty: true, from: 5 },
        doc: { textBetween: () => '[[证据' },
      }),
      INITIAL_STATE,
    ) as PluginState
    expect(next.active).toBe(true)
    expect(next.query).toBe('证据')
    // 修前这里恒为 null，于是 scheduleSearch 第一个判断就返回，永远不搜索
    expect(next.pos).toBe(5)
    expect(next.selectedIndex).toBe(0)
  })

  it('never dispatches from inside apply (re-entrancy)', () => {
    const h = harness()
    // apply 是 PM 正在应用事务的过程中被调用的；在里面 view.dispatch 属于重入。
    h.applyWith(INITIAL_STATE, { active: true, query: '证据', pos: 3 })
    h.applyWith(INITIAL_STATE, { active: true, query: '别的', pos: 4 })
    expect(h.dispatched).toHaveLength(0)
    expect(h.search).not.toHaveBeenCalled()
  })

  it('does not search below minQueryLength and clears stale items instead of showing them', async () => {
    const h = harness({ minQueryLength: 2 })
    h.dispatchMeta({ active: true, query: '证', pos: 3 })
    await Promise.resolve()
    expect(h.search).not.toHaveBeenCalled()
    expect(
      h.dispatched.some(
        meta => Array.isArray(meta.items) && (meta.items as unknown[]).length === 0,
      ),
    ).toBe(true)
  })

  it('treats a search failure as no results rather than throwing out of the plugin', async () => {
    const h = harness({
      search: vi.fn(async () => {
        throw new Error('db down')
      }),
    })
    h.dispatchMeta({ active: true, query: '证据', pos: 3 })
    await vi.waitFor(() => expect(h.dispatched.some(meta => meta.loading === false)).toBe(true))
    expect(
      h.dispatched.some(
        meta => Array.isArray(meta.items) && (meta.items as unknown[]).length === 0,
      ),
    ).toBe(true)
  })

  it('drops a stale response that resolves after a newer one', async () => {
    let resolveFirst: (v: Array<{ id: string; title: string }>) => void = () => {}
    const search = vi
      .fn()
      .mockImplementationOnce(() => new Promise(res => { resolveFirst = res }))
      .mockImplementationOnce(async () => [{ id: 'n2', title: '新结果' }])
    const h = harness({ search })
    h.dispatchMeta({ active: true, query: '证据', pos: 3 })
    h.dispatchMeta({ active: true, query: '证据二', pos: 4 })
    await vi.waitFor(() => expect(search).toHaveBeenCalledTimes(2))
    resolveFirst([{ id: 'stale', title: '旧结果' }])
    await Promise.resolve()
    await Promise.resolve()
    const lastWithItems = [...h.dispatched].reverse().find(m => Array.isArray(m.items))
    expect((lastWithItems?.items as Array<{ id: string }>)[0].id).toBe('n2')
  })

  it('does not re-search when the query has not changed', async () => {
    const h = harness()
    h.dispatchMeta({ active: true, query: '证据', pos: 3 })
    await vi.waitFor(() => expect(h.search).toHaveBeenCalledTimes(1))
    h.dispatchMeta({ active: true, query: '证据', pos: 3 })
    h.dispatchMeta({ active: true, query: '证据', pos: 3 })
    await Promise.resolve()
    expect(h.search).toHaveBeenCalledTimes(1)
  })

  it('does not swallow Enter/Tab when there is nothing to select', () => {
    const h = harness()
    h.dispatchMeta({ active: true, query: '证', pos: 3 })
    const event = { key: 'Enter', preventDefault: vi.fn() } as unknown as KeyboardEvent
    const handled = h.plugin.spec.props?.handleKeyDown?.(h.view, event)
    // 修前无条件 preventDefault + return true：刚敲出 [[ 还没搜出结果时
    // 按回车，换行插不进去，Tab 也无法移出焦点，编辑器像卡住一样。
    expect(handled).toBe(false)
    expect((event as unknown as { preventDefault: ReturnType<typeof vi.fn> }).preventDefault).not.toHaveBeenCalled()
  })

  it('selects the item on Enter and closes the popup', () => {
    const onSelect = vi.fn()
    const h = harness({ onSelect })
    h.dispatchMeta({
      active: true,
      query: '证据',
      pos: 3,
      items: [{ id: 'a', title: '甲' }, { id: 'b', title: '乙' }],
      selectedIndex: 0,
    })
    const event = { key: 'Enter', preventDefault: vi.fn() } as unknown as KeyboardEvent
    expect(h.plugin.spec.props?.handleKeyDown?.(h.view, event)).toBe(true)
    expect(onSelect).toHaveBeenCalledWith({ id: 'a', title: '甲' })
    // 选中后必须收起浮层，否则 Enter 会连续插入
    expect(h.dispatched.at(-1)).toMatchObject({ active: false, items: [], query: '' })
  })

  it('ignores arrow keys when the list is empty instead of dispatching no-op transactions', () => {
    const h = harness()
    h.dispatchMeta({ active: true, query: '证', pos: 3 })
    const before = h.dispatched.length
    for (const key of ['ArrowDown', 'ArrowUp']) {
      const event = { key, preventDefault: vi.fn() } as unknown as KeyboardEvent
      expect(h.plugin.spec.props?.handleKeyDown?.(h.view, event)).toBe(false)
    }
    expect(h.dispatched).toHaveLength(before)
  })

  it('closes the suggestions on Escape', () => {
    const h = harness()
    h.dispatchMeta({ active: true, query: '证据', pos: 3, items: [{ id: 'a', title: '甲' }] })
    const event = { key: 'Escape', preventDefault: vi.fn() } as unknown as KeyboardEvent
    expect(h.plugin.spec.props?.handleKeyDown?.(h.view, event)).toBe(true)
    expect(h.dispatched.at(-1)).toMatchObject({ active: false, pos: null })
  })

  it('renders no decorations while the item list is empty', () => {
    const h = harness()
    h.dispatchMeta({ active: true, query: '证据', pos: 3, items: [] })
    expect(h.plugin.spec.props?.decorations?.(h.view.state)).toBeNull()
  })

  it('closes the popup once the cursor is no longer inside a [[ range', () => {
    const h = harness()
    const next = h.plugin.spec.state.apply(
      h.bareTr({
        docChanged: true,
        selection: { empty: true, from: 9 },
        // 插完 wikiLink 节点、或光标移出 `[[` 之后，前面不再有未闭合的 `[[`
        doc: { textBetween: () => '这是一段正文' },
      }),
      { ...INITIAL_STATE, active: true, query: '证据', pos: 5, items: [{ id: 'a', title: '甲' }] },
    ) as PluginState
    expect(next.active).toBe(false)
    expect(next.items).toHaveLength(0)
    expect(next.pos).toBeNull()
  })

  /**
   * 核心回归：**纯选区事务**（点了文档别处、方向键、拖蓝）也必须重新校验
   * 触发区。修前 apply 只看 `tr.docChanged`，于是敲出 `[[` 之后点别处：
   * 选区事务 docChanged 是 false，apply 原样放行，浮层挂着上一次的候选项
   * 不走——按 Enter/Tab 会把旧建议插到新光标处，而且按键被吃掉。
   */
  it('re-validates the trigger range on a selection-only transaction', () => {
    const h = harness()
    const prev: PluginState = {
      ...INITIAL_STATE,
      active: true,
      query: '证据',
      pos: 5,
      items: [{ id: 'a', title: '甲' }],
      loading: false,
    }
    const next = h.plugin.spec.state.apply(
      h.bareTr({
        selectionSet: true,
        selection: { empty: true, from: 9 },
        doc: { textBetween: () => '这是一段正文' },
      }),
      prev,
    ) as PluginState
    expect(next.active).toBe(false)
    expect(next.items).toHaveLength(0)
    expect(next.query).toBe('')
    expect(next.pos).toBeNull()
    expect(next.selectedIndex).toBe(0)
    expect(next.loading).toBe(false)
  })

  /** 光标仍在 `[[` 后面时，纯选区事务必须原样返回同一个对象——
   *  每次点一下编辑器都重建状态会让浮层抖动、搜索重发。 */
  it('leaves the state untouched when the cursor stays inside the [[ range', () => {
    const h = harness()
    const prev: PluginState = { ...INITIAL_STATE, active: true, query: '证据', pos: 5 }
    expect(
      h.plugin.spec.state.apply(
        h.bareTr({
          selectionSet: true,
          selection: { empty: true, from: 5 },
          doc: { textBetween: () => '[[证据' },
        }),
        prev,
      ),
    ).toBe(prev)
    // 同一查询词、同一位置重复触发也不该给新对象
    expect(
      h.plugin.spec.state.apply(
        h.bareTr({
          selectionSet: true,
          selection: { empty: true, from: 5 },
          doc: { textBetween: () => '[[证据' },
        }),
        prev,
      ),
    ).toBe(prev)
    // 光标真的挪了（pos 变了）才给新状态——上面那个 from=6 的用例说的就是这件事
    expect(
      h.plugin.spec.state.apply(
        h.bareTr({
          selectionSet: true,
          selection: { empty: true, from: 6 },
          doc: { textBetween: () => '[[证据' },
        }),
        prev,
      ),
    ).not.toBe(prev)
  })

  /** 拖蓝时不可能在输入查询词，必须收起。 */
  it('closes the popup when the selection is not empty', () => {
    const h = harness()
    const next = h.plugin.spec.state.apply(
      h.bareTr({
        selectionSet: true,
        selection: { empty: false, from: 5, to: 9 },
        doc: { textBetween: () => '[[证据' },
      }),
      { ...INITIAL_STATE, active: true, query: '证据', pos: 5, items: [{ id: 'a', title: '甲' }] },
    ) as PluginState
    expect(next.active).toBe(false)
    expect(next.items).toHaveLength(0)
  })

  /** 本来就不活跃时，选区事务不该无端造出一条关闭状态。 */
  it('does not fabricate a close when the popup was already closed', () => {
    const h = harness()
    expect(
      h.plugin.spec.state.apply(
        h.bareTr({ selectionSet: true, selection: { empty: true, from: 3 }, doc: { textBetween: () => '正文' } }),
        INITIAL_STATE,
      ),
    ).toBe(INITIAL_STATE)
  })

  /**
   * 核心回归：关弹窗时要作废还没回来的搜索。
   *
   * 修前 `searchSeq` 只在发起新搜索时推进，关弹窗不推进。于是光标移走之后，
   * 上一轮的响应晚回来仍会 `setItems({items})`——items 落在一个已关闭的弹窗
   * 状态里，用户再敲一次 `[[` 时会先看到上一轮的旧候选，按 Enter 插进去的
   * 就是那份旧建议。
   */
  it('invalidates an outstanding search when the cursor leaves the trigger zone', async () => {
    let resolveFirst: (v: Array<{ id: string; title: string }>) => void = () => {}
    const search = vi
      .fn()
      .mockImplementationOnce(() => new Promise(res => { resolveFirst = res }))
    const h = harness({ search })
    h.dispatchMeta({ active: true, query: '证据', pos: 5 })
    // 光标移出触发区（纯选区事务）：走完整通路 apply → view.update
    h.view.dispatch(
      h.bareTr({
        selectionSet: true,
        selection: { empty: true, from: 9 },
        doc: { textBetween: () => '这是一段正文' },
      }),
    )
    // 旧搜索这会儿才回来
    resolveFirst([{ id: 'stale', title: '旧结果' }])
    await Promise.resolve()
    await Promise.resolve()
    expect(
      h.dispatched.some(
        meta => Array.isArray(meta.items) && (meta.items as unknown[]).length > 0,
      ),
    ).toBe(false, '关弹窗后旧搜索的结果不许再落回插件状态')
  })

  /** Enter/Tab 在弹窗关闭后不截获按键——handleKeyDown 第一道闸就是 active。 */
  it('does not swallow Enter or Tab once the popup has been closed', () => {
    const h = harness()
    h.dispatchMeta({
      active: true,
      query: '证据',
      pos: 5,
      items: [{ id: 'a', title: '甲' }],
    })
    h.view.dispatch(
      h.bareTr({
        selectionSet: true,
        selection: { empty: true, from: 9 },
        doc: { textBetween: () => '这是一段正文' },
      }),
    )
    for (const key of ['Enter', 'Tab']) {
      const event = { key, preventDefault: vi.fn() } as unknown as KeyboardEvent
      expect(h.plugin.spec.props?.handleKeyDown?.(h.view, event)).toBe(false)
      expect(
        (event as unknown as { preventDefault: ReturnType<typeof vi.fn> }).preventDefault,
      ).not.toHaveBeenCalled()
    }
  })
})
