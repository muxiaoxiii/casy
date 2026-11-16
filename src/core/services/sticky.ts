import { Service } from '../plugin/types'
import { tauriCallSafe } from '../tauriBridge'
import type { CommandMap } from '../../types/commandMap'

type StickyNoteSummary = CommandMap['list_sticky_notes']['result'][number]
type StickyNoteDetail = CommandMap['get_sticky_note']['result']
type StickyUpdateResult = CommandMap['update_sticky_note']['result']
type StickyWindowState = CommandMap['set_sticky_window_state']['result']
type StickyDeliveryReceipt = CommandMap['list_sticky_deliveries']['result'][number]
type StickyDeliveryTarget = CommandMap['deliver_sticky_note']['params']['target']

/**
 * 桌面便签服务：ctx.sticky
 *
 * 三条纪律（V2 规格 §6.2）：
 *   · **每次保存都带自己读到的那一版 revision**。后端是 CAS
 *     （`UPDATE ... WHERE revision=?`），版本对不上会回 `status:'conflict'`
 *     并把当前版本带回来。前端拿到冲突**不许自动重试覆盖**——那正是 CAS
 *     要防的事：要显示"此便签已在别处修改"，让用户决定保留哪边。
 *   · **窗口几何不走 updateStickyNote**。位置/置顶单独调 `setWindowState`，
 *     否则拖一下窗口就会把 revision 顶上去，正在打字的那个窗立刻撞冲突。
 *   · **IME 合成中不发保存**。`compositionstart` 到 `compositionend` 之间
 *     提交的是半截拼音，存进去用户看到的是乱码。防抖定时器也要在这期间挂起。
 */
export class StickyService extends Service {
  static inject: string[] = ['capture']

  /** 列表/搜索。`query` 命中标题或正文；默认不含已归档。 */
  async list(
    query?: string,
    includeDeleted = false,
  ): Promise<{ ok: boolean; data?: StickyNoteSummary[]; error?: string }> {
    return tauriCallSafe('list_sticky_notes', { query: query ?? null, includeDeleted })
  }

  /** 新建。`operationId` 由前端生成：连点两下只会有一张便签。 */
  async create(
    operationId: string,
    title?: string,
    body?: string,
  ): Promise<{ ok: boolean; data?: StickyNoteDetail; error?: string }> {
    return tauriCallSafe('create_sticky_note', {
      operationId,
      title: title ?? null,
      body: body ?? null,
    })
  }

  async get(id: string): Promise<{ ok: boolean; data?: StickyNoteDetail; error?: string }> {
    return tauriCallSafe('get_sticky_note', { id })
  }

  /**
   * CAS 更新。`assetIds` 传 `null` 表示这一版不动附件；传数组则是整体替换
   * （用户刚删了一张图）。后端会校验每个 ID 真的存在——悬空引用要让用户
   * 当场看见，而不是保存成功之后点开一张永远打不开的图。
   */
  async update(options: {
    id: string
    expectedRevision: number
    title?: string | null
    bodyMarkdown?: string | null
    color?: string | null
    assetIds?: string[] | null
  }): Promise<{ ok: boolean; data?: StickyUpdateResult; error?: string }> {
    return tauriCallSafe('update_sticky_note', {
      id: options.id,
      expectedRevision: options.expectedRevision,
      title: options.title ?? null,
      bodyMarkdown: options.bodyMarkdown ?? null,
      color: options.color ?? null,
      assetIds: options.assetIds ?? null,
    })
  }

  /** 归档（软删除）。同样带 expectedRevision。 */
  async archive(
    id: string,
    expectedRevision: number,
  ): Promise<{ ok: boolean; data?: StickyUpdateResult; error?: string }> {
    return tauriCallSafe('archive_sticky_note', { id, expectedRevision })
  }

  /**
   * 窗口几何。单独一条命令，**不** revision：
   * 拖动中每帧都调是允许的（后端只是 UPDATE 一行），但它绝不能顶正文版本。
   */
  async setWindowState(options: {
    noteId: string
    x?: number | null
    y?: number | null
    width?: number | null
    height?: number | null
    displayId?: string | null
    isOpen?: boolean | null
    alwaysOnTop?: boolean | null
  }): Promise<{ ok: boolean; data?: StickyWindowState; error?: string }> {
    return tauriCallSafe('set_sticky_window_state', {
      noteId: options.noteId,
      x: options.x ?? null,
      y: options.y ?? null,
      width: options.width ?? null,
      height: options.height ?? null,
      displayId: options.displayId ?? null,
      isOpen: options.isOpen ?? null,
      alwaysOnTop: options.alwaysOnTop ?? null,
    })
  }

  /** 启动时恢复用：上次还开着的窗口（只含本机）。 */
  async openWindows(): Promise<{ ok: boolean; data?: StickyWindowState[]; error?: string }> {
    return tauriCallSafe('list_open_sticky_windows', {})
  }

  /** 打开/聚焦便签窗口。已存在则聚焦，不会开出第二个同 note 的窗。 */
  async openWindow(id: string): Promise<{ ok: boolean; data?: string; error?: string }> {
    return tauriCallSafe('open_sticky_window', { id })
  }

  /** 窗口真的关闭了（用户在 unload 里调）。只标状态，不删便签。 */
  async closeWindow(id: string): Promise<{ ok: boolean; data?: void; error?: string }> {
    return tauriCallSafe('close_sticky_window', { id })
  }

  /**
   * §6.4 投递：送入 Inbox / 知识库 / 任务 / 日程。
   * 同一个 `operationId` 重试不会产生第二份（后端幂等）。
   */
  async deliver(
    operationId: string,
    noteId: string,
    target: StickyDeliveryTarget,
  ): Promise<{ ok: boolean; data?: StickyDeliveryReceipt; error?: string }> {
    return tauriCallSafe('deliver_sticky_note', { operationId, noteId, target })
  }

  async deliveries(
    noteId: string,
  ): Promise<{ ok: boolean; data?: StickyDeliveryReceipt[]; error?: string }> {
    return tauriCallSafe('list_sticky_deliveries', { noteId })
  }
}
