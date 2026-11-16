import { Service } from '../plugin/types'
import { tauriCallSafe } from '../tauriBridge'
import type { ProjectRow } from '../../types/commandMap'

/**
 * 项目服务（A1-1/D-9 垂直拆表阶段一）
 *
 * kind='personal' 直写 projects；kind='legal' 由 cases 触发器镜像、
 * 本阶段只读透出（增删改走案件管理路径）。
 */
export class ProjectsService extends Service {
  static inject: string[] = []

  async list(query?: string): Promise<{ ok: boolean; data?: ProjectRow[]; error?: string }> {
    return tauriCallSafe('list_projects', query ? { query } : {})
  }

  async createPersonal(data: {
    name: string
    description?: string | null
    areaId?: string | null
    color?: string | null
  }): Promise<{ ok: boolean; data?: ProjectRow; error?: string }> {
    return this.mutation('project', tauriCallSafe('create_personal_project', { data }))
  }

  /**
   * 更新个人项目字段。
   *
   * ⚠️ 与 `updateArea` 同一套语义（见 commands/areas.rs:47-49）：
   * 后端 `name`/`status`/`color` 用 `COALESCE(?n, col)`——不传即保留；
   * 而 `description`/`area_id` 是**直接赋值**——不传就是 SQL NULL，即清空。
   * 所以调用方必须**整组提交**当前值，只发想改的那一个字段会把其余两个擦掉。
   * ProjectsView.saveEdit 就是这么做的（它因此要先把当前行取出来）。
   */
  async updatePersonal(
    id: string,
    data: { name?: string; description?: string | null; status?: string; areaId?: string | null; color?: string | null }
  ): Promise<{ ok: boolean; error?: string }> {
    return this.mutation('project', tauriCallSafe('update_personal_project', { id, data }))
  }

  async remove(id: string): Promise<{ ok: boolean; error?: string }> {
    return this.mutation('project', tauriCallSafe('delete_project', { id }))
  }
}
