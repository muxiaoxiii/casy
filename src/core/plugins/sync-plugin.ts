/**
 * 同步插件
 * 
 * 将同步功能封装为插件
 */

import type { CasyPlugin, CasyContext, CasyTool, DecisionContext } from '../plugin/types'
import { defineTool } from '../plugin/defineTool'
import { softRead } from '../ai/decisionContracts'

/** get_sync_status 的返回形状（Rust sync::SyncStatus，camelCase） */
interface SyncStatusView {
  configured?: boolean
  connectionState?: string
  lastError?: string | null
  lastSyncAt?: string | null
}

/**
 * 推送/拉取的公共前置检查。
 *
 * 两件事只有在这里做才有意义：工具自己也是在 execute 里才看凭据，
 * 于是"未配置 WebDAV"原本要等用户按完确认才弹出来——让用户对一张
 * 注定失败的卡片按确认，是这一轮要消掉的体验。
 * 读不到状态（工具被禁用/IPC 失败）时不阻断，交给执行阶段报错。
 */
async function checkSyncReady(
  ctx: DecisionContext,
  params: Record<string, unknown>,
  action: 'push' | 'pull',
): Promise<{ conflict?: string; notes: string[] }> {
  const status = await softRead<SyncStatusView>(ctx, 'get_sync_status')
  if (status && status.configured === false) {
    return {
      conflict: '未配置 WebDAV（请在设置中填写 URL/用户名/密码），无法同步',
      notes: [],
    }
  }
  const notes: string[] = []
  if (status?.connectionState === 'failed') {
    notes.push(`上次连接失败：${status.lastError || '未知原因'}，本次可能同样失败`)
  }
  if (status?.lastSyncAt) notes.push(`上次同步时间：${status.lastSyncAt}`)
  else if (action === 'pull') notes.push('尚未成功同步过，远程可能没有可拉取的快照')
  return { notes }
}

export class SyncPlugin implements CasyPlugin {
  name = 'sync'
  version = '1.0.0'
  description = '同步模块（WebDAV/飞书）'
  
  async install(ctx: CasyContext): Promise<void> {
    ctx.registerTool(this.createGetSyncStatusTool(ctx))
    ctx.registerTool(this.createTestWebdavConnectionTool(ctx))
    ctx.registerTool(this.createManualSyncPushTool(ctx))
    ctx.registerTool(this.createManualSyncPullTool(ctx))
    
    console.log('SyncPlugin installed')
  }
  
  async uninstall(ctx: CasyContext): Promise<void> {
    ctx.unregisterTool('get_sync_status')
    ctx.unregisterTool('test_webdav_connection')
    ctx.unregisterTool('manual_sync_push')
    ctx.unregisterTool('manual_sync_pull')
    console.log('SyncPlugin uninstalled')
  }
  
  private createGetSyncStatusTool(ctx: CasyContext): CasyTool {
    return defineTool<{}>({
      name: 'get_sync_status',
      policy: { write: false, level: 'L1' },
      description: '获取同步状态（WebDAV/飞书）',
      category: 'sync',
      parameters: { type: 'object', properties: {} },
      execute: async () => {
        const result = await ctx.sync.status()
        return result
      },
    })
  }
  
  private createTestWebdavConnectionTool(ctx: CasyContext): CasyTool {
    return defineTool<{}>({
      name: 'test_webdav_connection',
      policy: { write: false, level: 'L1' },
      description: '测试 WebDAV 连接',
      category: 'sync',
      parameters: { type: 'object', properties: {} },
      execute: async () => {
        const creds = await ctx.settings.webdavCredentials()
        if (!creds) return { ok: false, error: '未配置 WebDAV（请在设置中填写 URL/用户名/密码）' }
        const result = await ctx.sync.testWebdav(creds.url, creds.username, creds.password)
        return result
      },
    })
  }
  
  private createManualSyncPushTool(ctx: CasyContext): CasyTool {
    return defineTool<{}>({
      name: 'manual_sync_push',
      description: '手动推送同步',
      category: 'sync',
      parameters: { type: 'object', properties: {} },
      // 需要 L2 确认（策略声明，由 executeTool 统一强制执行）
      policy: {
        write: true,
        level: 'L2',
        title: '确认推送同步',
        message: () => '确定要将本地数据推送到远程吗？',
      },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        standardize: async (params, decisionCtx) => {
          const ready = await checkSyncReady(decisionCtx, params, 'push')
          if (ready.conflict) return { params, conflict: ready.conflict }
          return {
            params,
            notes: [
              ...ready.notes,
              '推送的是整库加密快照（VACUUM INTO），不是逐条记录',
            ],
            fieldDiffs: [{ field: '远程快照 casy.db', before: '上一份远程快照', after: '本地当前快照' }],
          }
        },
        validateRule: () => [
          '有远程 ETag 基线时走条件上传（If-Match），远程已被其他设备修改会报冲突而不是覆盖',
          '服务器不返回 ETag 时冲突保护失效，本次推送会直接覆盖远程',
        ],
        describeProposal: () => ({
          goal: '把本地资料库推送到 WebDAV 远程快照',
          ruleBasis: [
            '推送走 manual_sync_push，与设置页「立即同步」同一条写入口',
            '上传的是加密快照，绝不包含数据库密钥',
          ],
          impactSummary: '远程 casy.db 被本地副本覆盖；其他设备此后推送的变更不会保留',
          reversible: false,
        }),
      },
      execute: async () => {
        const creds = await ctx.settings.webdavCredentials()
        if (!creds) return { ok: false, error: '未配置 WebDAV（请在设置中填写 URL/用户名/密码）' }
        const result = await ctx.sync.push(creds.url, creds.username, creds.password)
        return result
      },
    })
  }

  private createManualSyncPullTool(ctx: CasyContext): CasyTool {
    return defineTool<{}>({
      name: 'manual_sync_pull',
      description: '手动拉取同步',
      category: 'sync',
      parameters: { type: 'object', properties: {} },
      // 需要 L2 确认（策略声明，由 executeTool 统一强制执行）
      policy: {
        write: true,
        level: 'L2',
        title: '确认拉取同步',
        message: () => '确定要从远程拉取数据吗？这会覆盖本地数据。',
      },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        standardize: async (params, decisionCtx) => {
          const ready = await checkSyncReady(decisionCtx, params, 'pull')
          if (ready.conflict) return { params, conflict: ready.conflict }
          return {
            params,
            notes: [
              ...ready.notes,
              '拉取会替换本地资料库，未同步的本地修改将丢失',
            ],
            fieldDiffs: [{ field: '本地资料库', before: '本地当前数据', after: '远程快照数据' }],
          }
        },
        validateRule: () => [
          '拉取 = 下载远程快照并恢复为本地资料库，本地未推送的修改不回滚保留',
          '远程快照损坏或密钥不匹配时本地数据不变，应用提示改用完整加密备份迁移',
        ],
        describeProposal: () => ({
          goal: '从 WebDAV 远程快照恢复本地资料库',
          ruleBasis: [
            '拉取走 manual_sync_pull → restore_backup，与设置页「立即同步」同一条写入口',
            '恢复前会校验快照完整性与密钥，校验不过不动本地数据',
          ],
          impactSummary: '本地资料库被远程快照替换，需重启应用刷新；此前未推送的本地修改丢失',
          reversible: false,
        }),
      },
      execute: async () => {
        const creds = await ctx.settings.webdavCredentials()
        if (!creds) return { ok: false, error: '未配置 WebDAV（请在设置中填写 URL/用户名/密码）' }
        const result = await ctx.sync.pull(creds.url, creds.username, creds.password)
        return result
      },
    })
  }
}
