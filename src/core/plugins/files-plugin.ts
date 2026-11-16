/**
 * 文件管理插件
 *
 * 将文件管理功能封装为插件。K-5 起写工具全部声明标准化决策契约：
 * 重命名先按 Casy 命名规范跑一遍规则引擎 + 冲突预检，再把「原名 → 规范新名」
 * 的对比写进提案卡片；移动/分类/导入同理，用户确认后才落库落盘。
 */

import type { CasyPlugin, CasyContext, CasyTool } from '../plugin/types'
import { defineTool } from '../plugin/defineTool'
import { previewText, requireTexts, softRead } from '../ai/decisionContracts'
import {
  CASE_FILE_CATEGORIES,
  findLeafNameViolation,
  planCaseFileRenames,
  type RenameCandidate,
} from '../ai/namingRules'

/** list_case_files 的返回形状（CaseFile，camelCase） */
interface CaseFileView {
  id?: string
  fileName?: string
  category?: string
}

export class FilesPlugin implements CasyPlugin {
  name = 'files'
  version = '1.1.0'
  description = '文件管理模块'

  async install(ctx: CasyContext): Promise<void> {
    ctx.registerTool(this.createListCaseFilesTool(ctx))
    ctx.registerTool(this.createListCaseDirsTool(ctx))
    ctx.registerTool(this.createAddCaseFileTool(ctx))
    ctx.registerTool(this.createDeleteCaseFileTool(ctx))
    ctx.registerTool(this.createRenameCaseFilesTool(ctx))
    ctx.registerTool(this.createMoveCaseFilesTool(ctx))
    ctx.registerTool(this.createSetCaseFileCategoryTool(ctx))
    ctx.registerTool(this.createImportFilesToCaseTool(ctx))
    ctx.registerTool(this.createRegisterCaseFilesTool(ctx))

    console.log('FilesPlugin installed')
  }

  async uninstall(ctx: CasyContext): Promise<void> {
    for (const name of [
      'list_case_files',
      'list_case_dirs',
      'add_case_file',
      'delete_case_file',
      'rename_case_files',
      'move_case_files',
      'set_case_file_category',
      'import_files_to_case',
      'register_case_files',
    ]) {
      ctx.unregisterTool(name)
    }
    console.log('FilesPlugin uninstalled')
  }

  private createListCaseFilesTool(ctx: CasyContext): CasyTool {
    return defineTool<{ caseId: string }>({
      name: 'list_case_files',
      policy: { write: false, level: 'L1' },
      description: '获取案件文件列表',
      category: 'files',
      parameters: {
        type: 'object',
        properties: {
          caseId: { type: 'string', description: '案件ID' },
        },
        required: ['caseId'],
      },
      execute: async (params) => {
        const result = await ctx.files.list(params.caseId)
        return result
      },
    })
  }

  /** 案件目录树（移动/导入提案的目标目录来源；只读） */
  private createListCaseDirsTool(ctx: CasyContext): CasyTool {
    return defineTool<{ caseId: string }>({
      name: 'list_case_dirs',
      policy: { write: false, level: 'L1' },
      description: '列出案件目录下的子目录（移动/导入文件时先确认目标目录存在）',
      category: 'files',
      parameters: {
        type: 'object',
        properties: {
          caseId: { type: 'string', description: '案件ID' },
        },
        required: ['caseId'],
      },
      execute: async (params) => {
        const result = await ctx.files.listCaseDirs(params.caseId)
        return result
      },
    })
  }
  
  private createAddCaseFileTool(ctx: CasyContext): CasyTool {
    return defineTool<{ caseId: string; filePath: string; category?: string }>({
      name: 'add_case_file',
      policy: { write: true, level: 'L2' },
      description: '上传文件到案件',
      category: 'files',
      parameters: {
        type: 'object',
        properties: {
          caseId: { type: 'string', description: '案件ID' },
          filePath: { type: 'string', description: '文件路径' },
          category: { type: 'string', description: '文件分类' },
        },
        required: ['caseId', 'filePath'],
      },
      decision: {
        access: 'write',
        riskLevel: 'low',
        entityType: 'file',
        standardize: (params) => {
          const caseId = String(params.caseId || '').trim()
          const filePath = String(params.filePath || '').trim()
          if (!caseId) return { params, conflict: '缺少 caseId（文件要加入哪个案件）' }
          if (!filePath) return { params, conflict: '缺少 filePath（要加入案件的文件路径）' }
          const category = params.category ? String(params.category).trim() : ''
          if (category && !(CASE_FILE_CATEGORIES as readonly string[]).includes(category)) {
            return {
              params,
              conflict: `分类「${category}」不在案件文件分类内（${CASE_FILE_CATEGORIES.join(' / ')}）`,
            }
          }
          // 叶子名先按 Rust validate_leaf_name 过一遍：不合法的话落库那一刻才会
          // 被拒，卡片上先说出来，并指向 rename_case_files 这条修复路径。
          const leaf = filePath.split(/[\\/]/).pop() || filePath
          const violation = findLeafNameViolation(leaf)
          return {
            params: { ...params, caseId, filePath, ...(category ? { category } : {}) },
            notes: violation ? [`文件名不符合命名规范（${violation}），可随后用 rename_case_files 规范化`] : [],
            fieldDiffs: [
              { field: '文件名', before: null, after: leaf },
              { field: '所属案件', before: null, after: caseId },
              { field: '分类', before: null, after: category || 'other（服务端默认）' },
            ],
          }
        },
        describeProposal: (params) => ({
          goal: `把文件「${String(params.filePath).split(/[\\/]/).pop() || params.filePath}」加入案件 #${String(params.caseId)}`,
          ruleBasis: [
            `文件分类受 CHECK 约束：${CASE_FILE_CATEGORIES.join(' / ')}`,
            '文件名不得包含 / \\ : * ? " < > | 与控制字符，且 ≤240 字节',
          ],
          impactSummary: '案件文件列表新增一条登记记录，磁盘上的文件不移动',
          reversible: true,
        }),
      },
      execute: async (params) => {
        const result = await ctx.files.add(
          params.caseId,
          params.filePath,
          params.category
        )
        return result
      },
    })
  }

  private createDeleteCaseFileTool(ctx: CasyContext): CasyTool {
    return defineTool<{ caseId: string; fileId: string }>({
      name: 'delete_case_file',
      description: '删除案件文件',
      category: 'files',
      parameters: {
        type: 'object',
        properties: {
          caseId: { type: 'string', description: '案件ID' },
          fileId: { type: 'string', description: '文件ID' },
        },
        required: ['caseId', 'fileId'],
      },
      // 需要 L2 确认（策略声明，由 executeTool 统一强制执行）
      policy: {
        write: true,
        level: 'L2',
        title: '确认删除文件',
        message: (p) => `确定要删除文件 ${String(p.fileId)} 吗？`,
      },
      decision: {
        access: 'write',
        // 软删除：deleted_at 打标 + 解链，磁盘文件不动，可在"已移除"里恢复。
        riskLevel: 'medium',
        entityType: 'file',
        // 目标 id 在 fileId 上，不是 id：不声明的话后端拿不到实体 id，
        // 卡片就退化成"摊开 payload"，没有字段级对比。
        entityIdParam: 'fileId',
        standardize: async (params, decisionCtx) => {
          const missing = requireTexts(params, [
            ['caseId', '案件ID'],
            ['fileId', '文件ID'],
          ])
          if (missing) return missing
          const caseId = String(params.caseId).trim()
          const fileId = String(params.fileId).trim()
          // list_case_files 只回未删除的行且不带分页，所以"没找到"是确定结论：
          // 文件不存在或已被移除。这一步挡在提案前，用户不用对一张
          // 注定执行失败的卡片按确认。
          const files = await softRead<CaseFileView[]>(decisionCtx, 'list_case_files', { caseId })
          const target = Array.isArray(files) ? files.find((f) => String(f?.id) === fileId) : undefined
          if (Array.isArray(files) && !target) {
            return { params, conflict: `案件 ${caseId} 下没有文件 ${fileId}（不存在或已被移除）` }
          }
          return {
            params: { caseId, fileId },
            notes: target ? [] : ['未能读到案件文件列表，无法确认文件是否存在'],
            fieldDiffs: [
              { field: '文件名', before: previewText(target?.fileName, 40) || fileId, after: '（移除）' },
              ...(target?.category
                ? [{ field: '分类', before: target.category, after: '（移除）' }]
                : []),
            ],
          }
        },
        validateRule: () => [
          '软删除：只打 deleted_at 并解掉资产链接，磁盘文件保持原位',
          '可在案件文件的「已移除」列表中恢复；恢复时要求原文件仍在磁盘上',
        ],
        describeProposal: (params) => ({
          goal: `把案件 #${String(params.caseId)} 下的文件 #${String(params.fileId)} 移入已移除`,
          ruleBasis: [
            '删除走 delete_case_file，与文件列表的手动移除同一条写入口',
            '资产只解链不删除：同一张图若还挂在知识条目/任务上则保留',
          ],
          impactSummary: '文件从案件文件列表消失（可恢复），磁盘文件不动',
          reversible: true,
        }),
      },
      execute: async (params) => {
        const result = await ctx.files.remove(params.fileId)
        return result
      },
    })
  }

  // ============================================================
  // K-5 标准化写工具
  // ============================================================

  /**
   * 按 Casy 命名规范重命名案件文件。
   *
   * 这是用户点名的核心场景，因此它把标准化决策契约用满了：
   * - standardize 先调只读工具取当前文件列表，跑命名规则引擎（日期 + 文档类型 +
   *   噪声清理），再做冲突预检（撞本批/撞现有文件 → 按服务端 `-n` 方案预解）
   * - fieldDiffs 直接给出「原名 → 规范新名」，用户在看板上逐条核对
   * - 风险标 high：这是**物理落盘**改名，服务端不提供撤销
   *
   * 落库出口只有 apply_case_file_renames 一个（commands/files.rs:931，
   * relocate_files），它自己还会再校验扩展名、处理中任务与冲突——本工具的
   * 预检是为了让卡片好看，不是替代服务端校验。
   */
  private createRenameCaseFilesTool(ctx: CasyContext): CasyTool {
    return defineTool<{
      caseId: string
      /** 要重命名的文件 id；省略表示对案件内全部文件跑一遍规范建议 */
      fileIds?: string[]
      /** 是否连"已符合规范"的文件也一起提交（默认否：只提交有变化的） */
      includeUnchanged?: boolean
      /** standardize 产出的最终重命名清单（AI 不填，由规范化阶段算出） */
      renames?: Array<{ id: string; newName: string }>
    }>({
      name: 'rename_case_files',
      description:
        '按 Casy 命名规范（日期_文档类型_清洗后主体）建议并重命名案件文件。会先预检命名规范与目标名冲突，生成包含原名→规范新名对比的变更提案，经用户确认后才改磁盘与数据库。',
      category: 'files',
      policy: {
        write: true,
        level: 'L3',
        title: 'AI 重命名案件文件',
        message: (p) => `确定由 AI 按 Casy 命名规范重命名案件 #${String(p.caseId)} 下的文件吗？`,
      },
      decision: {
        access: 'write',
        riskLevel: 'high',
        entityType: 'file',
        standardize: async (params, decisionCtx) => {
          const caseId = String(params.caseId || '').trim()
          if (!caseId) return { params, conflict: '缺少 caseId' }
          const files = await decisionCtx.read<Array<{ id: string; fileName: string }>>(
            'list_case_files',
            { caseId },
          )
          if (!Array.isArray(files) || files.length === 0) {
            return { params, conflict: `案件 ${caseId} 下没有文件，无需重命名` }
          }
          const wanted = Array.isArray(params.fileIds)
            ? new Set((params.fileIds as unknown[]).map((x) => String(x)))
            : null
          const candidates: RenameCandidate[] = files
            .filter((f) => !wanted || wanted.has(f.id))
            .map((f) => ({ id: f.id, fileName: String(f.fileName || '') }))
            .filter((f) => !!f.fileName)
          if (candidates.length === 0) {
            return { params, conflict: '指定的 fileIds 在案件内没有对应文件' }
          }

          // 案号用于规范提示（Casy 建议文件名含案号）；取不到不影响主流程
          let caseNo: string | null = null
          try {
            const detail = await decisionCtx.read<{ caseNo?: string | null }>('get_case', { id: caseId })
            caseNo = detail?.caseNo ?? null
          } catch {
            caseNo = null
          }

          const plan = planCaseFileRenames(candidates, { caseNo })
          const includeUnchanged = params.includeUnchanged === true
          const rows = plan.rows.filter((r) => includeUnchanged || r.changed)
          if (rows.length === 0) {
            return { params, conflict: '这些文件的名称已符合 Casy 命名规范，无需重命名' }
          }
          const notes = [...plan.notes]
          for (const row of rows) notes.push(...row.notes)
          return {
            params: {
              caseId,
              renames: rows.map((r) => ({ id: r.id, newName: r.suggestedName })),
            },
            notes,
            fieldDiffs: rows.map((r) => ({
              field: r.originalName,
              before: r.originalName,
              after: r.suggestedName,
            })),
          }
        },
        validateRule: (params) => {
          const renames = Array.isArray(params.renames) ? params.renames : []
          if (renames.length === 0) return ['没有需要重命名的文件']
          if (renames.length > 500) return [`一次最多 500 个文件（当前 ${renames.length}）`]
          return []
        },
        describeProposal: (params) => {
          const renames = Array.isArray(params.renames) ? params.renames : []
          return {
            goal: `按 Casy 命名规范重命名 ${renames.length} 个案件文件`,
            ruleBasis: [
              '命名规则：日期_文档类型_清洗后主体（与智能重命名工作台同一套规则）',
              '扩展名必须与原文件一致，服务端拒绝改扩展名',
              '同名冲突由服务端追加 -1/-2 序号，不覆盖他人文件',
            ],
            impactSummary:
              renames.length > 1
                ? `磁盘上 ${renames.length} 个文件将改名，数据库 file_name/file_path 同步更新`
                : '磁盘上 1 个文件将改名，数据库 file_name/file_path 同步更新',
            reversible: false,
          }
        },
      },
      parameters: {
        type: 'object',
        properties: {
          caseId: { type: 'string', description: '案件ID' },
          fileIds: {
            type: 'array',
            items: { type: 'string' },
            description: '要重命名的文件ID；省略表示对案件内全部文件跑规范建议',
          },
          includeUnchanged: {
            type: 'boolean',
            description: '是否连已符合规范的文件也提交（默认 false）',
          },
        },
        required: ['caseId'],
      },
      execute: async (params) => {
        const result = await ctx.files.applyRenames(
          params.caseId,
          (params.renames as Array<{ id: string; newName: string }>) || [],
        )
        if (!result.ok) return result
        const outcomes = result.data || []
        const warnings = outcomes.filter((o) => o.warning).map((o) => `${o.oldName} → ${o.newName}: ${o.warning}`)
        // 服务端返回的是**最终**文件名（冲突时已追加序号）。把它回给调用方，
        // AI 才能如实汇报"实际改成了什么"，而不是复述它自己建议的名字。
        return {
          ok: true,
          data: {
            renamed: outcomes.map((o) => ({ id: o.id, from: o.oldName, to: o.newName })),
            warnings,
          },
        }
      },
    })
  }

  /** 移动案件文件到指定目录（归档/分层） */
  private createMoveCaseFilesTool(ctx: CasyContext): CasyTool {
    return defineTool<{ caseId: string; fileIds: string[]; dirRel: string | null }>({
      name: 'move_case_files',
      description: '把案件文件移动到案件目录下的指定子目录（归档/分层）。dirRel 传 null 表示移回案件根目录。',
      category: 'files',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 移动案件文件',
        message: (p) => `确定由 AI 移动案件 #${String(p.caseId)} 下的 ${(p.fileIds as unknown[])?.length ?? 0} 个文件吗？`,
      },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        entityType: 'file',
        standardize: async (params, decisionCtx) => {
          const caseId = String(params.caseId || '').trim()
          const fileIds = Array.isArray(params.fileIds)
            ? (params.fileIds as unknown[]).map((x) => String(x)).filter(Boolean)
            : []
          if (!caseId) return { params, conflict: '缺少 caseId' }
          if (fileIds.length === 0) return { params, conflict: '缺少 fileIds（要移动哪些文件）' }
          if (fileIds.length > 500) return { params, conflict: `一次最多 500 个文件（当前 ${fileIds.length}）` }
          const dirRel =
            params.dirRel === null || params.dirRel === undefined
              ? null
              : String(params.dirRel).trim() || null
          // 目录是否存在由服务端 canonical_dir_in_case 把关；这里只把可见的
          // 目录清单带回提示，避免模型凭记忆编一个不存在的目录名。
          let available: string[] = []
          try {
            const dirs = await decisionCtx.read<Array<{ relPath?: string; path?: string }>>(
              'list_case_dirs',
              { caseId },
            )
            available = (Array.isArray(dirs) ? dirs : []).map((d) => String(d.relPath ?? d.path ?? '')).filter(Boolean)
          } catch {
            available = []
          }
          const notes: string[] = []
          if (dirRel && available.length > 0 && !available.includes(dirRel)) {
            notes.push(`目录「${dirRel}」不在当前可见目录列表中（${available.join('、')}），服务端可能拒绝`)
          }
          return {
            params: { caseId, fileIds, dirRel },
            notes,
            fieldDiffs: fileIds.map((id) => ({ field: `文件 ${id}`, before: '原目录', after: dirRel || '案件根目录' })),
          }
        },
        describeProposal: (params) => {
          const fileIds = Array.isArray(params.fileIds) ? params.fileIds : []
          const dirRel = params.dirRel ? String(params.dirRel) : '案件根目录'
          return {
            goal: `把 ${fileIds.length} 个案件文件移动到「${dirRel}」`,
            ruleBasis: ['移动走 move_case_files → relocate_files，与手动操作同一条写入口'],
            impactSummary: '磁盘位置与数据库 file_path 同步更新，文件内容不变',
            reversible: true,
          }
        },
      },
      parameters: {
        type: 'object',
        properties: {
          caseId: { type: 'string', description: '案件ID' },
          fileIds: { type: 'array', items: { type: 'string' }, description: '文件ID列表' },
          dirRel: { type: 'string', description: '目标子目录相对路径；null 表示案件根目录' },
        },
        required: ['caseId', 'fileIds'],
      },
      execute: async (params) => {
        const result = await ctx.files.move(
          params.caseId,
          params.fileIds as string[],
          (params.dirRel as string | null) ?? null,
        )
        if (!result.ok) return result
        const outcomes = result.data || []
        return {
          ok: true,
          data: {
            moved: outcomes.map((o) => ({ id: o.id, name: o.newName })),
            warnings: outcomes.filter((o) => o.warning).map((o) => `${o.oldName}: ${o.warning}`),
          },
        }
      },
    })
  }

  /** 设置案件文件分类 */
  private createSetCaseFileCategoryTool(ctx: CasyContext): CasyTool {
    return defineTool<{ fileId: string; category: string }>({
      name: 'set_case_file_category',
      description: '设置案件文件的分类（传票/证据/交文/收文/内部/通信/其他）。',
      category: 'files',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 修改文件分类',
        message: (p) => `确定由 AI 把文件 #${String(p.fileId)} 的分类改为「${String(p.category)}」吗？`,
      },
      decision: {
        access: 'write',
        riskLevel: 'low',
        entityType: 'file',
        entityIdParam: 'fileId',
        standardize: (params) => {
          const category = String(params.category || '').trim()
          if (!category) return { params, conflict: '缺少 category' }
          if (!(CASE_FILE_CATEGORIES as readonly string[]).includes(category)) {
            return {
              params,
              conflict: `分类「${category}」不在 Casy 允许的取值内：${CASE_FILE_CATEGORIES.join(' / ')}`,
            }
          }
          return { params: { fileId: String(params.fileId || ''), category } }
        },
        describeProposal: (params) => ({
          goal: `把文件分类改为「${String(params.category)}」`,
          ruleBasis: ['case_files.category 受 CHECK 约束，仅七个取值'],
          impactSummary: '仅更新分类字段，不影响磁盘文件',
          reversible: true,
        }),
      },
      parameters: {
        type: 'object',
        properties: {
          fileId: { type: 'string', description: '文件ID' },
          category: {
            type: 'string',
            enum: [...CASE_FILE_CATEGORIES],
            description: '文件分类',
          },
        },
        required: ['fileId', 'category'],
      },
      execute: async (params) => ctx.files.setCategory(params.fileId, params.category),
    })
  }

  /** 导入外部文件到案件（复制进案件目录并登记） */
  private createImportFilesToCaseTool(ctx: CasyContext): CasyTool {
    return defineTool<{ caseId: string; paths: string[]; dirRel?: string | null; category?: string }>({
      name: 'import_files_to_case',
      description: '把磁盘上的文件导入案件（复制进案件目录并登记入库），可指定目标子目录与分类。',
      category: 'files',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 导入文件到案件',
        message: (p) => `确定由 AI 导入 ${(p.paths as unknown[])?.length ?? 0} 个文件到案件 #${String(p.caseId)} 吗？`,
      },
      decision: {
        access: 'write',
        riskLevel: 'medium',
        standardize: (params) => {
          const paths = Array.isArray(params.paths)
            ? (params.paths as unknown[]).map((x) => String(x)).filter(Boolean)
            : []
          if (paths.length === 0) return { params, conflict: '缺少 paths（要导入哪些文件）' }
          if (paths.length > 500) return { params, conflict: `一次最多 500 个文件（当前 ${paths.length}）` }
          const category = params.category ? String(params.category).trim() : ''
          if (category && !(CASE_FILE_CATEGORIES as readonly string[]).includes(category)) {
            return {
              params,
              conflict: `分类「${category}」不在允许取值内：${CASE_FILE_CATEGORIES.join(' / ')}`,
            }
          }
          return {
            params: {
              caseId: String(params.caseId || ''),
              paths,
              dirRel: params.dirRel ? String(params.dirRel) : null,
              category: category || null,
            },
            notes: ['导入会在案件目录内做副本并校验 sha256，不会改动源文件'],
          }
        },
        describeProposal: (params) => {
          const paths = Array.isArray(params.paths) ? params.paths : []
          return {
            goal: `导入 ${paths.length} 个文件到案件`,
            ruleBasis: ['导入走 import_files_to_case → import_batch：sha256 校验 + 冲突去重'],
            impactSummary: '在案件目录生成副本并登记入库，源文件保持原位',
            reversible: true,
          }
        },
      },
      parameters: {
        type: 'object',
        properties: {
          caseId: { type: 'string', description: '案件ID' },
          paths: { type: 'array', items: { type: 'string' }, description: '源文件绝对路径' },
          dirRel: { type: 'string', description: '目标子目录相对路径（可空）' },
          category: { type: 'string', enum: [...CASE_FILE_CATEGORIES], description: '文件分类（可空）' },
        },
        required: ['caseId', 'paths'],
      },
      execute: async (params) =>
        ctx.files.importToCase(
          params.caseId,
          (params.dirRel as string | null) ?? null,
          params.paths as string[],
          (params.category as string | undefined) ?? undefined,
        ),
    })
  }

  /** 登记案件目录里已存在但未入库的文件 */
  private createRegisterCaseFilesTool(ctx: CasyContext): CasyTool {
    return defineTool<{ caseId: string; paths: string[] }>({
      name: 'register_case_files',
      description: '把已经在案件目录里、但尚未登记入库的文件登记进来（不复制、不改名）。',
      category: 'files',
      policy: {
        write: true,
        level: 'L2',
        title: 'AI 登记案件文件',
        message: (p) => `确定由 AI 登记 ${(p.paths as unknown[])?.length ?? 0} 个案件文件吗？`,
      },
      decision: {
        access: 'write',
        riskLevel: 'low',
        standardize: (params) => {
          const paths = Array.isArray(params.paths)
            ? (params.paths as unknown[]).map((x) => String(x)).filter(Boolean)
            : []
          if (paths.length === 0) return { params, conflict: '缺少 paths' }
          return {
            params: { caseId: String(params.caseId || ''), paths },
            notes: ['登记不复制文件，只写入注册表；分类固定为 other，可用 set_case_file_category 再改'],
          }
        },
        describeProposal: (params) => {
          const paths = Array.isArray(params.paths) ? params.paths : []
          return {
            goal: `登记 ${paths.length} 个已在案件目录内的文件`,
            ruleBasis: ['register_existing_files 只做 containment 校验后插入注册表'],
            impactSummary: '仅写入注册表，磁盘文件原地不动',
            reversible: true,
          }
        },
      },
      parameters: {
        type: 'object',
        properties: {
          caseId: { type: 'string', description: '案件ID' },
          paths: { type: 'array', items: { type: 'string' }, description: '文件绝对路径' },
        },
        required: ['caseId', 'paths'],
      },
      execute: async (params) => ctx.files.registerExisting(params.caseId, params.paths as string[]),
    })
  }
}
