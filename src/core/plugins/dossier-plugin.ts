/**
 * 案卷管理插件（dossier）
 *
 * 设计依据：docs/DOSSIER_PLUGIN_DESIGN_2026-11-13.md §4.1 / §13。
 *
 * M0 边界（实施计划 §5 M0.6）：
 * - **只读工具**。本插件注册的全部工具 `policy.write` 均为 false；
 * - 不注册任何文件执行工具（`apply_dossier_operation` 属于 M1+，Rust 侧也未实现）；
 * - AI 工具默认只开放查询与预览（§13），物理执行即使被调用也必须经用户确认。
 */

import type { CasyPlugin, CasyContext, CasyTool } from '../plugin/types'
import type { DossierResolution } from '../../types/commandMap'
import { defineTool } from '../plugin/defineTool'

export class DossierPlugin implements CasyPlugin {
  name = 'dossier'
  version = '0.1.0'
  description = '案卷管理（M0：只读资料库 + 根登记）'

  async install(ctx: CasyContext): Promise<void> {
    ctx.registerTool(this.createListRootsTool(ctx))
    ctx.registerTool(this.createLibraryTool(ctx))
    ctx.registerTool(this.createListIntakeTool(ctx))
    ctx.registerTool(this.createFileDetailTool(ctx))
    ctx.registerTool(this.createCollectionsTool(ctx))
    ctx.registerTool(this.createCollectionLinksTool(ctx))
    ctx.registerTool(this.createScanModesTool(ctx))
    console.log('DossierPlugin installed (read-only)')
  }

  async uninstall(ctx: CasyContext): Promise<void> {
    for (const name of [
      'list_dossier_roots',
      'get_dossier_library',
      'list_dossier_intake',
      'get_dossier_file_detail',
      'list_dossier_collections',
      'list_dossier_collection_links',
      'list_dossier_scan_modes',
    ]) {
      ctx.unregisterTool(name)
    }
    console.log('DossierPlugin uninstalled')
  }

  // ── 只读工具 ───────────────────────────────────────────────────────────────

  private createListRootsTool(ctx: CasyContext): CasyTool {
    return defineTool<Record<string, never>>({
      name: 'list_dossier_roots',
      policy: { write: false, level: 'L1' },
      description: '列出全部存储根及其在线状态、保护策略与能力探测结论（只读）',
      category: 'dossier',
      parameters: { type: 'object', properties: {} },
      execute: async () => ctx.dossier.listRoots(),
    })
  }

  private createLibraryTool(ctx: CasyContext): CasyTool {
    return defineTool<Record<string, never>>({
      name: 'get_dossier_library',
      policy: { write: false, level: 'L1' },
      description:
        '资料库内置视图：待归类 / 未登记 / 哈希不一致 / 根离线 / 待恢复操作（只读）',
      category: 'dossier',
      parameters: { type: 'object', properties: {} },
      execute: async () => ctx.dossier.library(),
    })
  }

  private createListIntakeTool(ctx: CasyContext): CasyTool {
    return defineTool<{ resolution?: string | null; limit?: number | null }>({
      name: 'list_dossier_intake',
      policy: { write: false, level: 'L1' },
      description:
        '待归类列表。多候选时所有候选并列返回，调用方必须全部展示，不得自动挑一个',
      category: 'dossier',
      parameters: {
        type: 'object',
        properties: {
          resolution: {
            type: 'string',
            description:
              '过滤 resolution：unclassified / case_stage / existing_document / existing_collection / new_document / duplicate；省略返回默认视图',
          },
          limit: { type: 'number', description: '返回条数上限（默认 500，最大 5000）' },
        },
      },
      execute: async (params) =>
        ctx.dossier.listIntake(
          (params.resolution as DossierResolution | null) ?? null,
          params.limit ?? null,
        ),
    })
  }

  private createFileDetailTool(ctx: CasyContext): CasyTool {
    return defineTool<{ fileId: string }>({
      name: 'get_dossier_file_detail',
      policy: { write: false, level: 'L1' },
      description: '材料详情：全部位置、同字节实例、字段观察（含冲突）、证据编号分配（只读）',
      category: 'dossier',
      parameters: {
        type: 'object',
        properties: { fileId: { type: 'string', description: '文件实例 ID' } },
        required: ['fileId'],
      },
      execute: async (params) => ctx.dossier.fileDetail(params.fileId),
    })
  }

  private createCollectionsTool(ctx: CasyContext): CasyTool {
    return defineTool<Record<string, never>>({
      name: 'list_dossier_collections',
      policy: { write: false, level: 'L1' },
      description: '目录/快照等集合列表，含 blob 集合指纹与成员数（只读）',
      category: 'dossier',
      parameters: { type: 'object', properties: {} },
      execute: async () => ctx.dossier.collections(),
    })
  }

  private createCollectionLinksTool(ctx: CasyContext): CasyTool {
    return defineTool<Record<string, never>>({
      name: 'list_dossier_collection_links',
      policy: { write: false, level: 'L1' },
      description:
        '集合间关系候选（mirror/snapshot/distribution/unpacked/summary）。高覆盖率只是候选，不等于可删除',
      category: 'dossier',
      parameters: { type: 'object', properties: {} },
      execute: async () => ctx.dossier.collectionLinks(),
    })
  }

  private createScanModesTool(ctx: CasyContext): CasyTool {
    return defineTool<Record<string, never>>({
      name: 'list_dossier_scan_modes',
      policy: { write: false, level: 'L1' },
      description: '扫描模式可用取值（quick / full），避免前端硬编码字符串漂移',
      category: 'dossier',
      parameters: { type: 'object', properties: {} },
      execute: async () => tauriScanModes(),
    })
  }
}

/** 扫描模式取值与 Rust 侧 `ScanMode` 同名枚举保持同步。 */
async function tauriScanModes(): Promise<{ ok: boolean; data?: string[]; error?: string }> {
  const { tauriCallSafe } = await import('../tauriBridge')
  return tauriCallSafe('list_dossier_scan_modes', {})
}
