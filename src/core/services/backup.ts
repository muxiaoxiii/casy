import { Service } from '../plugin/types'
import { tauriCallSafe } from '../tauriBridge'
import type { BackupFile } from '../../types/bindings'

// 直接用 bindings 里的 BackupFile：这里原来是手抄的三个字段子集，
// 把后端认真返回的 sha256 / verified 从类型上抹掉了——于是"这份快照从没被
// 校验过"这件事在前端根本传不过来。
export type BackupFileDto = BackupFile

/** 数据备份服务（R-5）：VACUUM INTO 一致性快照 + 覆盖式恢复（需重启） */
export class BackupService extends Service {
  static inject: string[] = []

  async exportFull(destination: string, password: string) {
    return tauriCallSafe('export_full_backup', { destination, password })
  }

  async importFull(source: string, password: string) {
    return tauriCallSafe('import_full_backup', { source, password })
  }

  async create(): Promise<{ ok: boolean; data?: BackupFileDto; error?: string }> {
    return tauriCallSafe('create_backup', {})
  }

  async list(): Promise<{ ok: boolean; data?: BackupFileDto[]; error?: string }> {
    return tauriCallSafe('list_backups', {})
  }

  /** 恢复前单独校验某份快照：解密 + PRAGMA quick_check（只读，不动活动库） */
  async verify(filename: string): Promise<{ ok: boolean; data?: boolean; error?: string }> {
    return tauriCallSafe('verify_backup_integrity', { filename })
  }

  /** 恢复后必须重启应用；UI 层负责确认与提示 */
  async restore(filename: string): Promise<{ ok: boolean; data?: boolean; error?: string }> {
    return tauriCallSafe('restore_backup', { filename })
  }
}
