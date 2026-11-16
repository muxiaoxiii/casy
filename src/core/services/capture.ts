import { Service } from '../plugin/types'
import { tauriCallSafe } from '../tauriBridge'
import type { CommandMap } from '../../types/commandMap'

type CaptureScreenResult = CommandMap['capture_screen']['result']
type CaptureClipboardResult = CommandMap['capture_clipboard_item']['result']
type CaptureOutcome = CommandMap['import_capture_file']['result']
type CaptureAssetInfo = CommandMap['get_capture_asset_info']['result']
type ReadCaptureAssetResult = CommandMap['read_capture_asset']['result']
type EntityAssetLinkDto = CommandMap['list_entity_asset_links']['result'][number]
type AnnotationOutcome = CommandMap['save_capture_annotation']['result']
type ShelfItem = CommandMap['list_capture_shelf']['result'][number]
type CaptureTextRecognition = CommandMap['recognize_capture_text']['result']

/**
 * 统一捕获服务：ctx.capture
 *
 * 三条纪律（V2 规格 §5.1 / §5.2）：
 *   · **operationId 由前端生成、每次用户动作一个**。后端按它做幂等：
 *     重试同一 ID 返回同一结果，参数不同报冲突。断网/超时后重试不会多一条 Inbox。
 *   · **取消不是错误**。`captureScreen()` 返回 `{ok:true, data:{status:'cancelled'}}`
 *     时不要弹错误框——用户按了 Esc。
 *   · **不要在前端拼路径**。截图落点由后端持有；要显示图片就调 `readAsset()`。
 */
export class CaptureService extends Service {
  static inject: string[] = ['inbox']

  /**
   * 区域截图（默认）/ 窗口截图 → Inbox。
   * `mode` 默认 `region`。
   */
  async screen(
    operationId: string,
    mode?: 'region' | 'window',
  ): Promise<{ ok: boolean; data?: CaptureScreenResult; error?: string }> {
    return tauriCallSafe('capture_screen', { operationId, mode: mode ?? 'region' })
  }

  /**
   * 剪贴板导入。`preferred:'auto'` 时若剪贴板同时有文字和图片，
   * 后端返回一个明确的"请选择"错误——不替用户猜。
   */
  async clipboard(
    operationId: string,
    preferred?: 'auto' | 'text' | 'image',
  ): Promise<{ ok: boolean; data?: CaptureClipboardResult; error?: string }> {
    return tauriCallSafe('capture_clipboard_item', {
      operationId,
      preferred: preferred ?? 'auto',
    })
  }

  /** 用户主动选择的文件 → Inbox。源文件只读。 */
  async importFile(
    operationId: string,
    sourcePath: string,
  ): Promise<{ ok: boolean; data?: CaptureOutcome; error?: string }> {
    return tauriCallSafe('import_capture_file', { operationId, sourcePath })
  }

  /** 资产元信息。`present:false` 表示文件已缺失，界面要显示"可重新捕获"。 */
  async info(assetId: string): Promise<{ ok: boolean; data?: CaptureAssetInfo; error?: string }> {
    return tauriCallSafe('get_capture_asset_info', { assetId })
  }

  /** 受控读取：返回 base64 字节 + MIME。绝不接受路径参数。 */
  async read(
    assetId: string,
    variant?: 'original',
  ): Promise<{ ok: boolean; data?: ReadCaptureAssetResult; error?: string }> {
    return tauriCallSafe('read_capture_asset', { assetId, variant: variant ?? 'original' })
  }

  /**
   * 某个实体上挂着的资产（任务/日程/案件文件/知识条目/便签）。
   *
   * 只回元数据；要看图另调 `read`。把 base64 塞进这个响应会让"展开任务详情"
   * 这种轻操作背上几兆 IPC。
   */
  /**
   * 保存一份标注派生图（V2 规格 §7）。后端另存一个新资产并记
   * `originalAssetId`；**原图的一个字节都不动**。`png` 必须是真 PNG 字节。
   */
  async saveAnnotation(options: {
    operationId: string
    originalAssetId: string
    png: Uint8Array
  }): Promise<{ ok: boolean; data?: AnnotationOutcome; error?: string }> {
    // 契约里 png 是 number[]（specta 对 Vec<u8> 的映射）。标注窗手里是
    // Uint8Array，这里显式展开——直接传会因类型不匹配被 typecheck 拦下来，
    // 而 Tauri 的 invoke 又不做运行时校验，问题只会在标注保存时以
    // "参数解析失败" 的形式冒出来。
    return tauriCallSafe('save_capture_annotation', {
      operationId: options.operationId,
      originalAssetId: options.originalAssetId,
      png: Array.from(options.png),
    })
  }

  /** 打开/聚焦贴图窗口。label 由后端按 `pin-<asset id>` 拼。 */
  async openPinWindow(
    assetId: string,
    alwaysOnTop = true,
  ): Promise<{ ok: boolean; data?: string; error?: string }> {
    return tauriCallSafe('open_pin_window', { assetId, alwaysOnTop })
  }

  /** 摆进暂存架（角落堆栈）。 */
  async addToShelf(assetId: string): Promise<{ ok: boolean; data?: ShelfItem[]; error?: string }> {
    return tauriCallSafe('add_to_capture_shelf', { assetId })
  }

  /** 从暂存架取出。只删这一行，不删资产。 */
  async removeFromShelf(assetId: string): Promise<{ ok: boolean; data?: ShelfItem[]; error?: string }> {
    return tauriCallSafe('remove_from_capture_shelf', { assetId })
  }

  async listShelf(): Promise<{ ok: boolean; data?: ShelfItem[]; error?: string }> {
    return tauriCallSafe('list_capture_shelf', {})
  }

  /** 打开暂存架窗口。label 固定 `capture-shelf`，全局只有一扇。 */
  async openShelfWindow(): Promise<{ ok: boolean; data?: string; error?: string }> {
    return tauriCallSafe('open_capture_shelf_window', {})
  }

  /**
   * 识别截图里的文字。`engine` 必填，没有默认值：
   * 'local' = 本机引擎（不联网）；'api' = 外部 provider（会联网，
   * 返回的 `endpoint` 要**在执行前**给用户看）。
   */
  async recognizeText(
    assetId: string,
    engine: 'local' | 'api',
  ): Promise<{ ok: boolean; data?: CaptureTextRecognition; error?: string }> {
    return tauriCallSafe('recognize_capture_text', { assetId, engine })
  }

  async entityLinks(
    entityType: 'task' | 'event' | 'case_file' | 'knowledge_item' | 'sticky_note',
    entityId: string,
  ): Promise<{ ok: boolean; data?: EntityAssetLinkDto[]; error?: string }> {
    return tauriCallSafe('list_entity_asset_links', { entityType, entityId })
  }
}

/** 生成一次用户动作的唯一操作 ID（幂等键）。 */
export function newOperationId(prefix = 'cap'): string {
  const random =
    typeof crypto !== 'undefined' && 'randomUUID' in crypto
      ? crypto.randomUUID().replace(/-/g, '')
      : Math.random().toString(36).slice(2) + Date.now().toString(36)
  return `${prefix}-${random}`
}
