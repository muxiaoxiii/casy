/**
 * 案卷管理（dossier）服务：ctx.dossier
 *
 * 设计依据：docs/DOSSIER_PLUGIN_DESIGN_2026-11-13.md §4.1 / §13。
 *
 * M0 边界（实施计划 §5 M0.6）：
 * - 只读资料库界面。本服务**不暴露任何文件写方法**；
 * - 唯一的两个「写」是数据库内的逻辑裁决（triage resolution / defer），
 *   两者都不移动文件、不改物理路径，且都经由 `this.mutation()` 走审计通路；
 * - 未知留空：DTO 里没有证据的字段就是 null，前端不得用 mtime/当前路径补齐。
 */

import { Service } from '../plugin/types'
import { tauriCallSafe } from '../tauriBridge'
import type { CommandMap } from '../../types/commandMap'

type DossierRoot = CommandMap['list_dossier_roots']['result'][number]
type IntakeItem = CommandMap['list_dossier_intake']['result'][number]
type LibraryView = CommandMap['get_dossier_library']['result'][number]

/** 登记根时选择的模式（设计文档 §5.1）。 */
export type DossierRootKind = 'registered' | 'managed' | 'intake' | 'protected' | 'remote'
/** 保护策略。`protected` 根只允许读取和校验，任何写命令都会被 Rust 拒绝。 */
export type DossierProtectionPolicy = 'readonly' | 'append_only' | 'managed' | 'custom'
export type DossierOnlineState = 'unknown' | 'online' | 'offline' | 'unmounted' | 'degraded'
export type DossierScanMode = 'quick' | 'full'

export interface DossierImportReport {
  rootId: string
  manifestPath: string
  /** manifest 应有的条目数 */
  expected: number
  imported: number
  skippedExisting: number
  rejected: number
  blobsCreated: number
  spotChecked: number
  /** 抽检不一致而未采用外部哈希的条目数 */
  mismatched: number
  mismatches: Array<{
    relativePath: string
    expectedSha256: string | null
    actualSha256: string | null
    expectedSize: number | null
    actualSize: number | null
    reason: string
  }>
  extraInDb: string[]
  missingInDb: string[]
  nextCursor: string | null
  manifestSha256: string | null
  durationMs: number
  /** 恒为 0：M0 硬退出条件，导入不得对 NAS 产生任何写入 */
  nasWrites: number
}

export interface DossierScanReport {
  rootId: string
  mode: string
  scannedFiles: number
  scannedDirs: number
  excludedDirs: number
  symlinksSkipped: number
  unreadable: number
  newlyRegistered: number
  stabilized: number
  stagingDeferred: number
  markedMissing: number
  needsRehash: number
  contentChanged: number
  movesResolved: number
  moveCandidates: number
  proposalsCreated: number
  inodeReliability: string
  inodeNote: string | null
  collectionsTouched: number
  durationMs: number
  /** 恒为 0：M0 硬退出条件，扫描不得对 NAS 产生任何写入 */
  nasWrites: number
  errors: string[]
}

export interface DossierTriageReport {
  scanned: number
  resolved: number
  leftUnclassified: number
  duplicates: number
  multipleCandidates: number
  noEvidence: number
  proposalsCreated: number
  /** 恒为 0：M0 只用确定性规则，不调用 AI */
  aiCalls: number
}

/** 六种 resolution（实施计划 M0.5）。`unclassified` 是默认且永远合法。 */
export type DossierResolution =
  | 'unclassified'
  | 'case_stage'
  | 'existing_document'
  | 'existing_collection'
  | 'new_document'
  | 'duplicate'

/** 案卷管理服务。M0：只读查询 + 根登记 + 逻辑裁决，无文件写入口。 */
export class DossierService extends Service {
  static inject: string[] = []

  // ── 根（M0.2）──

  /**
   * 登记或更新一个存储根。
   *
   * 只做 `stat` / `read_dir` 级能力探测：不创建目录、不写探针文件、不试 rename
   * （一次真实的 rename 试探就是一次写入，在 NAS 上会改 ctime）。
   */
  async registerRoot(
    uri: string,
    kind: DossierRootKind,
    protectionPolicy: DossierProtectionPolicy,
  ): Promise<{ ok: boolean; data?: DossierRoot; error?: string }> {
    return tauriCallSafe('register_dossier_root', {
      uri,
      kind,
      protectionPolicy,
    })
  }

  async listRoots(): Promise<{ ok: boolean; data?: DossierRoot[]; error?: string }> {
    return tauriCallSafe('list_dossier_roots', {})
  }

  async setRootOnlineState(
    rootId: string,
    onlineState: DossierOnlineState,
  ): Promise<{ ok: boolean; data?: DossierRoot; error?: string }> {
    return tauriCallSafe('set_dossier_root_online_state', { rootId, onlineState })
  }

  /**
   * 写许可检查。M0 没有任何根级写命令，这个调用给界面提供
   * 「全程无写命令可用」的判断依据；对 protected / readonly 根返回 allowed=false。
   */
  async checkRootWritable(rootId: string): Promise<{
    ok: boolean
    data?: { rootId: string; allowed: boolean; reason: string | null }
    error?: string
  }> {
    return tauriCallSafe('check_dossier_root_writable', { rootId })
  }

  // ── 清单导入与扫描（M0.3 / M0.4）──

  /**
   * 导入 manifest。Perforce `p4 flush` 模式：只更新元数据，
   * 不复制、不移动、不读取文件内容（抽检例外，且只读少量字节）。
   */
  async importManifest(
    rootId: string,
    jsonlPath: string,
    afterRelativePath?: string | null,
  ): Promise<{ ok: boolean; data?: DossierImportReport; error?: string }> {
    return tauriCallSafe('import_dossier_manifest', {
      rootId,
      jsonlPath,
      afterRelativePath: afterRelativePath ?? null,
    })
  }

  /** `quick` 用 size+mtime+inode，`full` 重算 SHA-256。两者都不写 NAS。 */
  async scanRoot(
    rootId: string,
    mode: DossierScanMode,
    subPath?: string | null,
    excludedDirs?: string[] | null,
  ): Promise<{ ok: boolean; data?: DossierScanReport; error?: string }> {
    return tauriCallSafe('scan_dossier_root', {
      rootId,
      options: {
        mode,
        subPath: subPath ?? null,
        excludedDirs: excludedDirs ?? null,
      },
    })
  }

  // ── triage（M0.5）──

  /** 待归类列表（默认视图）。resolution 省略 = 尚未裁决 + 已判未归类。 */
  async listIntake(
    resolution?: DossierResolution | null,
    limit?: number | null,
  ): Promise<{ ok: boolean; data?: IntakeItem[]; error?: string }> {
    return tauriCallSafe('list_dossier_intake', {
      resolution: resolution ?? null,
      limit: limit ?? null,
    })
  }

  /** 跑确定性规则。不调用 AI（aiCalls 恒为 0）。 */
  async triageIntake(
    rootId?: string | null,
    limit?: number | null,
  ): Promise<{ ok: boolean; data?: DossierTriageReport; error?: string }> {
    return tauriCallSafe('triage_dossier_intake', {
      rootId: rootId ?? null,
      limit: limit ?? null,
    })
  }

  /**
   * 用户裁决。只改逻辑归属记录，不移动文件、不改物理路径。
   * `candidateIndex` 是用户在并列候选里显式选中的那一条（必须由用户点选）。
   */
  async resolveIntake(
    intakeId: string,
    resolution: DossierResolution,
    resolvedBy?: string | null,
    candidateIndex?: number | null,
  ): Promise<{ ok: boolean; data?: IntakeItem; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('resolve_dossier_intake', {
      intakeId,
      resolution,
      resolvedBy: resolvedBy ?? null,
      candidateIndex: candidateIndex ?? null,
    }))
  }

  /** 「先放着」：显式置回 unclassified，不设期限。 */
  async deferIntake(intakeId: string): Promise<{ ok: boolean; data?: IntakeItem; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('defer_dossier_intake', { intakeId }))
  }

  // ── 只读资料库（M0.6）──

  /** 五个内置视图：待归类 / 未登记 / 哈希不一致 / 根离线 / 待恢复操作。 */
  async library(): Promise<{ ok: boolean; data?: LibraryView[]; error?: string }> {
    return tauriCallSafe('get_dossier_library', {})
  }

  /** 材料详情：全部位置、同字节实例、字段观察（含冲突）、证据编号分配。 */
  async fileDetail(fileId: string): Promise<{ ok: boolean; data?: Record<string, unknown>; error?: string }> {
    return tauriCallSafe('get_dossier_file_detail', { fileId })
  }

  async collections(): Promise<{ ok: boolean; data?: Array<Record<string, unknown>>; error?: string }> {
    return tauriCallSafe('list_dossier_collections', {})
  }

  async collectionLinks(): Promise<{ ok: boolean; data?: Array<Record<string, unknown>>; error?: string }> {
    return tauriCallSafe('list_dossier_collection_links', {})
  }

  // ── M1.2 命名策略与术语表 ────────────────────────────────────────────────
  // 只读渲染 + 术语核定。没有任何方法改文件名或移动文件：预览只是提案，
  // 物理执行归 M1.4 的 dossier_operations 状态机。

  async namingPolicies(): Promise<{ ok: boolean; data?: NamingPolicy[]; error?: string }> {
    return tauriCallSafe('list_dossier_naming_policies', {})
  }

  async glossary(
    policyId: string,
    unconfirmedOnly = false,
  ): Promise<{ ok: boolean; data?: GlossaryTerm[]; error?: string }> {
    return tauriCallSafe('list_dossier_glossary', { policyId, unconfirmedOnly })
  }

  /** 新增或更新一条术语。不触碰核定状态——改译名是修订，不是重新提名。 */
  async upsertGlossaryTerm(input: {
    policyId: string
    sourceTerm: string
    targetTerm: string
    domain?: string | null
    notes?: string | null
  }): Promise<{ ok: boolean; data?: string; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('upsert_dossier_glossary_term', input))
  }

  /** 人工核定一条术语。核定即升 glossary_version。 */
  async confirmGlossaryTerm(
    termId: string,
    confirmedBy: string,
  ): Promise<{ ok: boolean; data?: GlossaryTerm; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('confirm_dossier_glossary_term', { termId, confirmedBy }),
    )
  }

  async unconfirmGlossaryTerm(termId: string): Promise<{ ok: boolean; data?: null; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('unconfirm_dossier_glossary_term', { termId }))
  }

  /** 命名预览：新名 + 信息保留警告 + 预检问题。只读。 */
  async previewNames(
    policyId: string,
    fileIds: string[],
  ): Promise<{ ok: boolean; data?: NamePreview[]; error?: string }> {
    return tauriCallSafe('preview_dossier_names', { policyId, fileIds })
  }

  // ── M1.3 视图规格与投影 ──────────────────────────────────────────────────

  /**
   * 跑一次投影。**纯查询**：不复制文件、不改路径、不生成第二套物理目录树。
   * 四种投影（by_case / by_stage / by_evidence / by_batch）在 SQL 里算完，
   * 界面内即时切换。
   */
  async project(
    query: ProjectionQuery,
  ): Promise<{ ok: boolean; data?: Projection; error?: string }> {
    return tauriCallSafe('project_dossier', query)
  }

  async savedViews(): Promise<{ ok: boolean; data?: SavedView[]; error?: string }> {
    return tauriCallSafe('list_dossier_saved_views', {})
  }

  /** 保存视图。同名即覆盖，不产生第二份。 */
  async saveSavedView(input: {
    viewId?: string | null
    name: string
    query: ProjectionQuery
    exportable?: boolean
  }): Promise<{ ok: boolean; data?: SavedView; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('save_dossier_saved_view', input))
  }

  async deleteSavedView(viewId: string): Promise<{ ok: boolean; data?: null; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('delete_dossier_saved_view', { viewId }))
  }

  async projectSavedView(viewId: string): Promise<{ ok: boolean; data?: Projection; error?: string }> {
    return tauriCallSafe('project_dossier_saved_view', { viewId })
  }

  // ── M1.4 导出引擎 ────────────────────────────────────────────────────────

  async exportDimensions(): Promise<{ ok: boolean; data?: Record<string, unknown>; error?: string }> {
    return tauriCallSafe('list_dossier_export_dimensions', {})
  }

  async exportSpecs(): Promise<{ ok: boolean; data?: ExportSpec[]; error?: string }> {
    return tauriCallSafe('list_dossier_export_specs', {})
  }

  /** 保存导出规格。校验全过才落库；不支持的维度在这里就被拒。 */
  async saveExportSpec(input: {
    specId?: string | null
    input: ExportSpecInput
  }): Promise<{ ok: boolean; data?: ExportSpec; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('save_dossier_export_spec', input))
  }

  async deleteExportSpec(specId: string): Promise<{ ok: boolean; data?: null; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('delete_dossier_export_spec', { specId }))
  }

  /** 计划一次导出：只写库，不碰文件系统。 */
  async planExport(
    specId: string,
    actor?: string | null,
  ): Promise<{ ok: boolean; data?: ExportPlan; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('plan_dossier_export', { specId, actor }))
  }

  /** 驱动一次导出，走完 §11 状态机。中途中断后重跑会从当前阶段接着走。 */
  async runExport(exportId: string): Promise<{ ok: boolean; data?: ExportRun; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('run_dossier_export', { exportId }))
  }

  async exports(specId?: string | null): Promise<{ ok: boolean; data?: ExportBatch[]; error?: string }> {
    return tauriCallSafe('list_dossier_exports', { specId })
  }

  /** 覆盖证明（只读回写入那一刻的事实，不重算）。 */
  async exportCoverage(exportId: string): Promise<{ ok: boolean; data?: ExportCoverage; error?: string }> {
    return tauriCallSafe('get_dossier_export_coverage', { exportId })
  }

  /**
   * 恢复协议。**不自动调用**：前端在启动时展示"有 N 个导出未完成"，
   * 由人决定跑不跑。
   */
  async recoverExports(): Promise<{ ok: boolean; data?: ExportRecovery[]; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('recover_dossier_exports', {}))
  }

  /** 回滚一次导出：只删本批自己写的文件与本批建出来的空目录。 */
  async rollbackExport(exportId: string): Promise<{ ok: boolean; data?: number; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('rollback_dossier_export', { exportId }))
  }

  // ── M1.5 披露事件 ────────────────────────────────────────────────────────

  /**
   * 披露历史：什么时间把哪些文件的哪些版本发给了谁。
   * **纯查询**——manifest 由数据库触发器永久保留，保留策略清不掉它。
   */
  async disclosureEvents(
    query: Partial<DisclosureQuery> = {},
  ): Promise<{ ok: boolean; data?: DisclosureEvent[]; error?: string }> {
    // Rust 侧 `DossierDisclosureQuery` 每个字段都可空且容器带 `#[serde(default)]`，
    // 所以这里把缺省字段显式补成 null——比让调用方每次写六个 null 好用。
    const full: DisclosureQuery = {
      eventType: query.eventType ?? null,
      recipientKind: query.recipientKind ?? null,
      caseId: query.caseId ?? null,
      fileId: query.fileId ?? null,
      blobSha256: query.blobSha256 ?? null,
      limit: query.limit ?? null,
    }
    return tauriCallSafe('list_dossier_disclosure_events', { query: full })
  }

  /** 一条披露事件的详情（含逐项）。 */
  async disclosureEvent(
    eventId: string,
  ): Promise<{ ok: boolean; data?: DisclosureEvent; error?: string }> {
    return tauriCallSafe('get_dossier_disclosure_event', { eventId })
  }

  /** 某个文件实例发出过哪些版本、发给过谁。 */
  async disclosuresForFile(
    fileId: string,
  ): Promise<{ ok: boolean; data?: DisclosureEvent[]; error?: string }> {
    return tauriCallSafe('list_dossier_disclosures_for_file', { fileId })
  }

  async disclosureDimensions(): Promise<{ ok: boolean; data?: Record<string, unknown>; error?: string }> {
    return tauriCallSafe('list_dossier_disclosure_dimensions', {})
  }

  // ── M1.7 集合级视图 ──────────────────────────────────────────────────────

  /**
   * 四个集合级内置视图（设计文档 §12.1）：集合镜像候选 / 快照关系 / 分发集合 / 节选谱系。
   * **纯查询**：不写库、不碰文件系统，也不给任何删除入口。
   */
  async collectionViews(
    mirrorThreshold?: number | null,
  ): Promise<{ ok: boolean; data?: CollectionViews; error?: string }> {
    return tauriCallSafe('get_dossier_collection_views', { mirrorThreshold })
  }

  /** 记录人对一条集合关系的裁决。**不是删除**：只记"是/不是这种关系"与理由。 */
  async setCollectionLinkStatus(input: {
    sourceCollectionId: string
    targetCollectionId: string
    type: string
    status: string
    reason: string
  }): Promise<{ ok: boolean; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('set_dossier_collection_link_status', { input }))
  }

  // ── M2.2 版本四分离 ──────────────────────────────────────────────────────

  /**
   * 版本链。默认只给当前链（不含被取代的旧版）——"这一版还在不在"
   * 不该由界面重算。
   */
  async revisions(
    query: Partial<RevisionQuery> = {},
  ): Promise<{ ok: boolean; data?: Revision[]; error?: string }> {
    const full: RevisionQuery = {
      documentId: query.documentId ?? null,
      fileId: query.fileId ?? null,
      blobSha256: query.blobSha256 ?? null,
      protection: query.protection ?? null,
      source: query.source ?? null,
      includeSuperseded: query.includeSuperseded ?? null,
      limit: query.limit ?? null,
    }
    return tauriCallSafe('list_dossier_revisions', { query: full })
  }

  async revision(revisionId: string): Promise<{ ok: boolean; data?: Revision; error?: string }> {
    return tauriCallSafe('get_dossier_revision', { revisionId })
  }

  /** 某个文件实例的当前版本。NULL = 还没有任何版本。 */
  async headRevision(fileId: string): Promise<{ ok: boolean; data?: Revision | null; error?: string }> {
    return tauriCallSafe('get_dossier_head_revision', { fileId })
  }

  /** 某个文件实例的全部回滚事件。**再次回滚不会让这个列表变小。** */
  async reverts(fileId: string): Promise<{ ok: boolean; data?: Revision[]; error?: string }> {
    return tauriCallSafe('list_dossier_reverts', { fileId })
  }

  /** 版本链完整性。`danglingPointers` / `cyclicPointers` 都必须为空。 */
  async revisionChain(fileId: string): Promise<{ ok: boolean; data?: RevisionChain; error?: string }> {
    return tauriCallSafe('get_dossier_revision_chain', { fileId })
  }

  /**
   * 显式「存为新版本」。**major/minor 由用户选**，系统不补默认值——
   *  自动决定的版本号会把编辑历史变成猜谜。
   */
  async checkInRevision(
    input: CheckInInput,
    actor?: string,
  ): Promise<{ ok: boolean; data?: Revision; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('check_in_dossier_revision', { input, actor }))
  }

  /**
   * 原地保存。**不产生新 revision，不升文件版本号**（NetDocuments 模式）。
   * 只把当前版本的内容指针改到新 blob，并把 `metadataVersion` +1。
   */
  async saveRevisionInPlace(
    input: InPlaceSaveInput,
    actor?: string,
  ): Promise<{ ok: boolean; data?: Revision; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('save_dossier_revision_in_place', { input, actor }))
  }

  /**
   * 只改元数据：`metadata_version` 递增，文件版本号**不变**，也不产生新 revision。
   * 少了这一条，"只改个案号，文件版本号就从 3 跳到 4"。
   */
  async patchRevisionMetadata(
    revisionId: string,
    patch: MetadataPatch,
    actor?: string,
  ): Promise<{ ok: boolean; data?: Revision; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('patch_dossier_revision_metadata', { revisionId, patch, actor }),
    )
  }

  /**
   * 回滚：产生**新 revision**，`supersedesId` 指向被回滚到的版本，
   * `revertedFromId` 记下回滚前的那一版。回滚动作本身不可被再次回滚抹掉。
   */
  async revertRevision(
    input: RevertInput,
    actor?: string,
  ): Promise<{ ok: boolean; data?: Revision; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('revert_dossier_revision', { input, actor }))
  }

  /** 改保护档位。反向放松必须显式且带说明；regulatory 连自己档位都不许改。 */
  async setRevisionProtection(
    revisionId: string,
    protection: string,
    reason: string,
    actor?: string,
  ): Promise<{ ok: boolean; data?: Revision; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('set_dossier_revision_protection', { revisionId, protection, reason, actor }),
    )
  }

  /** 删除一条版本。定稿两档被拒。 */
  async deleteRevision(revisionId: string): Promise<{ ok: boolean; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('delete_dossier_revision', { revisionId }))
  }

  /** 文件能否改名。`regulatory` 版本**连改名都被拒**。只回答"能不能"。 */
  async checkFileRenamable(fileId: string): Promise<{ ok: boolean; error?: string }> {
    return tauriCallSafe('check_dossier_file_renamable', { fileId })
  }

  async revisionDimensions(): Promise<{ ok: boolean; data?: Record<string, unknown>; error?: string }> {
    return tauriCallSafe('list_dossier_revision_dimensions', {})
  }

  // ── M2.4 锁 ──────────────────────────────────────────────────────────────

  /**
   * 列出锁。"谁在改什么"就靠这个（全局可见）。
   *
   * 默认只给生效中的；`includeReleased` 才连已释放的一起给。已释放的锁是历史，
   * 混在生效列表里会让人以为那些文件还被锁着。
   */
  async locks(
    query: Partial<LockQuery> = {},
  ): Promise<{ ok: boolean; data?: Lock[]; error?: string }> {
    const full: LockQuery = {
      fileId: query.fileId ?? null,
      holder: query.holder ?? null,
      rootId: query.rootId ?? null,
      includeReleased: query.includeReleased ?? null,
      expiringWithinSeconds: query.expiringWithinSeconds ?? null,
      limit: query.limit ?? null,
    }
    return tauriCallSafe('list_dossier_locks', { query: full })
  }

  /** 一个文件的锁状态。**这句话是给第二个人的**：谁持着、还有多久。 */
  async lockStatus(fileId: string): Promise<{ ok: boolean; data?: LockStatus; error?: string }> {
    return tauriCallSafe('get_dossier_lock_status', { fileId })
  }

  /** 按扩展名的默认锁策略。 */
  async lockPolicy(fileId: string): Promise<{ ok: boolean; data?: LockPolicy; error?: string }> {
    return tauriCallSafe('get_dossier_lock_policy', { fileId })
  }

  /**
   * 取锁。**绝不做无超时的锁**——TTL 有上下限（30 秒到 24 小时），
   * 到期自动释放。结构化数据（markdown / json / csv）默认不锁，
   * 此时必须显式指定锁类型，否则拒绝。
   */
  async acquireLock(input: AcquireLockInput): Promise<{ ok: boolean; data?: Lock; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('acquire_dossier_lock', { input }))
  }

  /** 自己解自己的锁。持有人对不上就拒。 */
  async releaseLock(lockId: string, holder: string): Promise<{ ok: boolean; data?: Lock; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('release_dossier_lock', { lockId, holder }))
  }

  /**
   * 强制解锁一把锁。要理由、要一条**当事人不是持锁人**的操作批次。
   * 三者缺一个都会被拒——这不是建议。
   */
  async forceReleaseLock(
    lockId: string,
    actor: string,
    reason: string,
    operationId: string,
  ): Promise<{ ok: boolean; data?: Lock; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('force_release_dossier_lock', { lockId, actor, reason, operationId }),
    )
  }

  /** 按持有者批量强制解锁（这个人离职了/休假了）。 */
  async forceReleaseByHolder(
    holder: string,
    actor: string,
    reason: string,
    operationId: string,
  ): Promise<{ ok: boolean; data?: ForceUnlockReport; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('force_release_dossier_locks_by_holder', {
        holder,
        actor,
        reason,
        operationId,
      }),
    )
  }

  /** 按根批量强制解锁（整台设备搬走/整个项目暂停）。 */
  async forceReleaseByRoot(
    rootId: string,
    actor: string,
    reason: string,
    operationId: string,
  ): Promise<{ ok: boolean; data?: ForceUnlockReport; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('force_release_dossier_locks_by_root', {
        rootId,
        actor,
        reason,
        operationId,
      }),
    )
  }

  /** 还有 N 秒内就要过期的锁。界面用来提示"该续期了"。 */
  async expiringLocks(withinSeconds: number): Promise<{ ok: boolean; data?: Lock[]; error?: string }> {
    return tauriCallSafe('list_dossier_expiring_locks', { withinSeconds })
  }

  // ── M2.5 保留 ────────────────────────────────────────────────────────────

  async retentionPolicies(): Promise<{ ok: boolean; data?: RetentionPolicy[]; error?: string }> {
    return tauriCallSafe('list_dossier_retention_policies', {})
  }

  /** 建或改一条保留策略。`policyId` 为空 = 新建。 */
  async saveRetentionPolicy(
    policyId: string | null,
    input: RetentionPolicyInput,
    actor: string,
  ): Promise<{ ok: boolean; data?: RetentionPolicy; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('save_dossier_retention_policy', { policyId, input, actor }),
    )
  }

  /** pin 一个对象。**任何清理策略都不得触碰。** */
  async pinObject(
    targetType: string,
    targetId: string,
    reason: string,
    actor: string,
  ): Promise<{ ok: boolean; data?: RetentionPin; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('pin_dossier_object', { targetType, targetId, reason, actor }),
    )
  }

  /** 释放 pin。也要理由——"什么时候不 pin 了"同样是要回答的问题。 */
  async releasePin(
    pinId: string,
    reason: string,
    actor: string,
  ): Promise<{ ok: boolean; data?: RetentionPin; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('release_dossier_pin', { pinId, reason, actor }))
  }

  async retentionPins(
    targetType?: string | null,
    includeReleased = false,
  ): Promise<{ ok: boolean; data?: RetentionPin[]; error?: string }> {
    return tauriCallSafe('list_dossier_retention_pins', { targetType, includeReleased })
  }

  /** 建一条 hold。生效期间，到期任务照常生成、照常可审批，但不执行。 */
  async createRetentionHold(
    name: string,
    scopeQueryJson: string | null,
    reason: string,
    actor: string,
  ): Promise<{ ok: boolean; data?: RetentionHold; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('create_dossier_retention_hold', { name, scopeQueryJson, reason, actor }),
    )
  }

  /** 释放 hold。释放之后，之前被挡住的到期任务要能继续跑。 */
  async releaseRetentionHold(
    holdId: string,
    actor: string,
  ): Promise<{ ok: boolean; data?: RetentionHold; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('release_dossier_retention_hold', { holdId, actor }))
  }

  async retentionHolds(
    includeReleased = false,
  ): Promise<{ ok: boolean; data?: RetentionHold[]; error?: string }> {
    return tauriCallSafe('list_dossier_retention_holds', { includeReleased })
  }

  /** 跑一条策略，出候选清单。**不删任何东西。** */
  async previewDestruction(policyId: string): Promise<{ ok: boolean; data?: DestructionPlan; error?: string }> {
    return tauriCallSafe('preview_dossier_destruction', { policyId })
  }

  /** 把候选清单落成一个操作批次（NetDocuments 模式：策略只标记候选）。 */
  async generateDestructionOperation(
    policyId: string,
    actor: string,
  ): Promise<{ ok: boolean; data?: DestructionPlan; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('generate_dossier_destruction_operation', { policyId, actor }),
    )
  }

  /** 读回一个批次（含候选与阻挡清单）。 */
  async destructionPlan(operationId: string): Promise<{ ok: boolean; data?: DestructionPlan; error?: string }> {
    return tauriCallSafe('load_dossier_destruction_plan', { operationId })
  }

  /** 审批一个销毁批次。**审批人不能是提出人。** */
  async approveDestructionOperation(
    operationId: string,
    approver: string,
  ): Promise<{ ok: boolean; data?: DestructionPlan; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('approve_dossier_destruction_operation', { operationId, approver }),
    )
  }

  /**
   * 执行一个已审批的批次。**逻辑执行，不做物理删除**——不删任何文件本身，
   * 也不删任何版本行。报告里会说明挡住了几条、为什么。
   */
  async runDestructionOperation(
    operationId: string,
    actor: string,
  ): Promise<{ ok: boolean; data?: DestructionRunReport; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('run_dossier_destruction_operation', { operationId, actor }),
    )
  }

  /**
   * 物理回收一个已归档内容。**权限更高的独立路径**：要审批过的批次、
   * 执行者不能是批次提出人、没有生效 pin、根没挂 append_only。
   * 这个调用只跑边界并留痕，不删任何文件本身。
   */
  async purgeArchivedBlob(
    blobSha256: string,
    rootId: string,
    actor: string,
    operationId: string,
  ): Promise<{ ok: boolean; data?: string; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('purge_dossier_archived_blob', { blobSha256, rootId, actor, operationId }),
    )
  }

  async retentionDimensions(): Promise<{ ok: boolean; data?: Record<string, unknown>; error?: string }> {
    return tauriCallSafe('list_dossier_retention_dimensions', {})
  }

  // ── M2.6 变更摘要 ────────────────────────────────────────────────────────

  /**
   * 对比两份文件。扫描件 / 不支持的类型 / 文件不在，都变成**明确的降级说明**
   * （`comparable = false` + `degradations`），不是一份看起来正常的空差异。
   */
  async diffFiles(
    mode: string,
    baselinePath: string,
    targetPath: string,
  ): Promise<{ ok: boolean; data?: DiffResult; error?: string }> {
    return tauriCallSafe('diff_dossier_files', { mode, baselinePath, targetPath })
  }

  // ── M3.1–M3.3 远程同步 ────────────────────────────────────────────────────

  /**
   * 给一个本地根登记远程根。**配对是显式的**，不按 kind 猜——
   * 多镜像环境下猜错根最难发现。
   */
  async pairRemoteRoot(
    rootId: string,
    remoteRootId: string,
  ): Promise<{ ok: boolean; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('pair_dossier_remote_root', { rootId, remoteRootId }),
    )
  }

  /**
   * 刷新远程状态缓存。**按路径增量，绝不全量重扫内容**：size+mtime 没变的
   * 路径直接复用库里那份哈希，一个字节都不读。
   *
   * 根离线时后端整体空操作并回 `rootOffline: true`——离线不是删除（不变量 9）。
   * 所以这个返回值的 `observed: 0` **不能**读成"远程空了"。
   */
  async refreshRemoteState(
    rootId: string,
    options: SyncObserveOptions = {},
  ): Promise<{ ok: boolean; data?: RemoteRefreshReport; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('refresh_dossier_remote_state', {
        rootId,
        options: {
          subPath: options.subPath ?? null,
          excludedDirs: options.excludedDirs ?? null,
          forceRehash: options.forceRehash ?? false,
        },
      }),
    )
  }

  async listRemoteState(
    rootId: string,
    state?: string | null,
  ): Promise<{ ok: boolean; data?: RemoteStateRow[]; error?: string }> {
    return tauriCallSafe('list_dossier_remote_state', { rootId, state: state ?? null })
  }

  /**
   * 建一个同步批次。**同步 = 集合差分 + 传输 + 日志，不做冲突解决**
   * （不变量 15）：不存在「本地赢」或「远程赢」。
   */
  async planSync(
    rootId: string,
    actor: string,
    direction: SyncDirection,
  ): Promise<{ ok: boolean; data?: DossierSyncPlan; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('plan_dossier_sync', { rootId, actor, direction }),
    )
  }

  /**
   * 执行一个已计划的批次。只处理 `phase='planned'` 的项，所以中断后重跑是续传。
   *
   * **本地删除不传播**（不变量 16）：这一批不删任何远程文件，
   * 报告里的 `localDeletionsNotPropagated` 就是"我们故意没做什么"的计数。
   */
  async runSync(
    jobId: string,
    actor: string,
  ): Promise<{ ok: boolean; data?: DossierSyncRunReport; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('run_dossier_sync', { jobId, actor }))
  }

  async listSyncJobs(rootId: string): Promise<{ ok: boolean; data?: DossierSyncJob[]; error?: string }> {
    return tauriCallSafe('list_dossier_sync_jobs', { rootId })
  }

  async listQuarantine(rootId: string): Promise<{ ok: boolean; data?: QuarantinedRemote[]; error?: string }> {
    return tauriCallSafe('list_dossier_quarantine', { rootId })
  }

  async restoreQuarantined(
    rootId: string,
    path: string,
    actor: string,
  ): Promise<{ ok: boolean; data?: QuarantinedRemote; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('restore_dossier_quarantined', { rootId, path, actor }),
    )
  }

  /**
   * 回收隔离区记录。**权限更高的独立路径**：要审批过的批次、执行者不能是
   * 批次提出人、没有生效 pin、两侧根都没挂 append_only。
   */
  async reclaimQuarantined(
    rootId: string,
    paths: string[],
    actor: string,
    operationId: string,
  ): Promise<{ ok: boolean; data?: number; error?: string }> {
    return this.mutation(
      'dossier',
      tauriCallSafe('reclaim_dossier_quarantined', { rootId, paths, actor, operationId }),
    )
  }

  async recoverSync(rootId: string): Promise<{ ok: boolean; data?: SyncRecoveryReport; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('recover_dossier_sync', { rootId }))
  }

  async getAutoSync(rootId: string): Promise<{ ok: boolean; data?: AutoSyncState; error?: string }> {
    return tauriCallSafe('get_dossier_auto_sync', { rootId })
  }

  /** 暂停**自动**同步。显式的人发起的同步不受影响。 */
  async pauseAutoSync(
    rootId: string,
    reason: string,
  ): Promise<{ ok: boolean; data?: AutoSyncState; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('pause_dossier_auto_sync', { rootId, reason }))
  }

  async resumeAutoSync(
    rootId: string,
    reason: string,
  ): Promise<{ ok: boolean; data?: AutoSyncState; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('resume_dossier_auto_sync', { rootId, reason }))
  }

  async syncDimensions(): Promise<{ ok: boolean; data?: SyncDimensions; error?: string }> {
    return tauriCallSafe('list_dossier_sync_dimensions', {}) as Promise<{
      ok: boolean
      data?: SyncDimensions
      error?: string
    }>
  }

  // ── M3.4 结构快照 ─────────────────────────────────────────────────────────

  /** 拍一版结构快照（git 式：轻、频繁，可 diff、可回放）。 */
  async captureSnapshot(
    rootId: string,
    actor: string,
    note?: string,
  ): Promise<{ ok: boolean; data?: StructureSnapshot; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('capture_dossier_structure_snapshot', {
      rootId,
      actor,
      note: note ?? null,
    }))
  }

  async listSnapshots(rootId: string): Promise<{ ok: boolean; data?: StructureSnapshot[]; error?: string }> {
    return tauriCallSafe('list_dossier_structure_snapshots', { rootId })
  }

  async loadSnapshotEntries(
    snapshotId: string,
  ): Promise<{ ok: boolean; data?: SnapshotEntry[]; error?: string }> {
    return tauriCallSafe('load_dossier_snapshot_entries', { snapshotId })
  }

  /** 对比两版快照，回答「这次整理改了什么」。起点留空 = 与「空」比。 */
  async diffSnapshots(
    fromSnapshotId: string | null,
    toSnapshotId: string,
  ): Promise<{ ok: boolean; data?: SnapshotDiff; error?: string }> {
    return tauriCallSafe('diff_dossier_structure_snapshots', {
      fromSnapshotId: fromSnapshotId ?? null,
      toSnapshotId,
    })
  }

  // ── M3.4 归档副本 ────────────────────────────────────────────────────────

  async listArchiveCopies(rootId: string): Promise<{ ok: boolean; data?: ArchiveCopy[]; error?: string }> {
    return tauriCallSafe('list_dossier_archive_copies', { rootId })
  }

  /** 建归档副本。`sources` 是 `[blobSha256, 本地绝对路径]`。 */
  async createArchiveCopies(
    rootId: string,
    archiveRoot: string,
    sources: [string, string][],
    actor: string,
  ): Promise<{ ok: boolean; data?: ArchiveCopyReport; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('create_dossier_archive_copies', {
      rootId,
      archiveRoot,
      sources,
      actor,
    }))
  }

  /** 逻辑删除：**物理文件仍在**，只是记录标记为删。 */
  async logicallyDeleteArchiveCopy(
    rootId: string,
    location: string,
    actor: string,
    reason: string,
  ): Promise<{ ok: boolean; data?: null; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('logically_delete_dossier_archive_copy', {
      rootId,
      location,
      actor,
      reason,
    }))
  }

  /** 物理回收。**权限更高的独立路径**，不能与逻辑删除混在同一个按钮里。 */
  async reclaimArchiveCopy(
    rootId: string,
    location: string,
    actor: string,
    operationId: string,
  ): Promise<{ ok: boolean; data?: string; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('reclaim_dossier_archive_copy', {
      rootId,
      location,
      actor,
      operationId,
    }))
  }

  async snapshotDimensions(): Promise<{ ok: boolean; data?: SnapshotDimensions; error?: string }> {
    return tauriCallSafe('list_dossier_snapshot_dimensions', {}) as Promise<{
      ok: boolean
      data?: SnapshotDimensions
      error?: string
    }>
  }

  // ── 任务 09：文件夹拖入预整理与标准案卷核心骨架 ────────────────────────

  /**
   * 只读扫描一棵拖入的文件夹树。**不写任何东西**——不复制、不移动、不建目录。
   * 这一步存在的意义就是让人在按下「执行」之前看清会出什么。
   */
  async scanDroppedTree(
    sourceRoot: string,
    excludedDirs: string[] = [],
  ): Promise<{ ok: boolean; data?: SkeletonPlanPreview; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('scan_dossier_dropped_tree', {
      sourceRoot,
      excludedDirs,
    })) as Promise<{ ok: boolean; data?: SkeletonPlanPreview; error?: string }>
  }

  /**
   * 算一份阶段一执行计划。纯读：不建目录、不复制、不写库。
   * 与 scanDroppedTree 的分工：那个只回答「怎么分」，这个还回答
   * 「落到哪里、撞什么、警告什么」。
   */
  async planSkeleton(input: {
    sourceRoot: string
    skeletonRoot: string
    actor: string
    excludedDirs?: string[]
  }): Promise<{ ok: boolean; data?: SkeletonPlanPreview; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('plan_dossier_skeleton', {
      sourceRoot: input.sourceRoot,
      skeletonRoot: input.skeletonRoot,
      actor: input.actor,
      excludedDirs: input.excludedDirs ?? [],
    })) as Promise<{ ok: boolean; data?: SkeletonPlanPreview; error?: string }>
  }

  /** 建一条构建批次并执行。**唯一的物理写入口。** */
  async createSkeletonBuild(input: {
    sourceRoot: string
    skeletonRoot: string
    actor: string
    excludedDirs?: string[]
  }): Promise<{ ok: boolean; data?: SkeletonBuildReport; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('create_dossier_skeleton_build', {
      sourceRoot: input.sourceRoot,
      skeletonRoot: input.skeletonRoot,
      actor: input.actor,
      excludedDirs: input.excludedDirs ?? [],
    })) as Promise<{ ok: boolean; data?: SkeletonBuildReport; error?: string }>
  }

  /** 重跑一条中断的批次。中间态从下一个未完成阶段接着走。 */
  async runSkeletonBuild(
    buildId: string,
  ): Promise<{ ok: boolean; data?: SkeletonBuildReport; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('run_dossier_skeleton_build', {
      buildId,
    })) as Promise<{ ok: boolean; data?: SkeletonBuildReport; error?: string }>
  }

  async listSkeletonBuilds(): Promise<{ ok: boolean; data?: SkeletonBuild[]; error?: string }> {
    return tauriCallSafe('list_dossier_skeleton_builds', {}) as Promise<{
      ok: boolean
      data?: SkeletonBuild[]
      error?: string
    }>
  }

  async loadSkeletonBuild(
    buildId: string,
  ): Promise<{ ok: boolean; data?: SkeletonBuild | null; error?: string }> {
    return tauriCallSafe('load_dossier_skeleton_build', { buildId }) as Promise<{
      ok: boolean
      data?: SkeletonBuild | null
      error?: string
    }>
  }

  /** 从磁盘读回 `.dossier-skeleton.json`。阶段二派生唯一数据源。 */
  async readSkeletonManifest(
    skeletonRoot: string,
  ): Promise<{ ok: boolean; data?: SkeletonManifest; error?: string }> {
    return tauriCallSafe('read_dossier_skeleton_manifest', { skeletonRoot }) as Promise<{
      ok: boolean
      data?: SkeletonManifest
      error?: string
    }>
  }

  /** 虚拟投影。只算不写，不生成第二套物理目录树。 */
  async projectSkeleton(
    skeletonRoot: string,
    projection: string,
  ): Promise<{ ok: boolean; data?: SkeletonProjection; error?: string }> {
    return tauriCallSafe('project_dossier_skeleton', {
      skeletonRoot,
      projection,
    }) as Promise<{ ok: boolean; data?: SkeletonProjection; error?: string }>
  }

  /** 实体派生。目标必须在骨架根与所有已登记根之外。 */
  async materializeDerivation(input: {
    buildId: string
    projection: string
    targetRoot: string
    actor: string
  }): Promise<{ ok: boolean; data?: DerivationResult; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('materialize_dossier_derivation', {
      buildId: input.buildId,
      projection: input.projection,
      targetRoot: input.targetRoot,
      actor: input.actor,
    })) as Promise<{ ok: boolean; data?: DerivationResult; error?: string }>
  }

  /** 判定一次批量采纳走哪一档。界面在按下按钮之前就要问。 */
  async adoptionGuardrail(input: {
    levels: string[]
    caseCount: number
    hasInformationPreservationWarning: boolean
  }): Promise<{ ok: boolean; data?: GuardrailDecision; error?: string }> {
    return tauriCallSafe('dossier_adoption_guardrail', {
      levels: input.levels,
      caseCount: input.caseCount,
      hasInformationPreservationWarning: input.hasInformationPreservationWarning,
    }) as Promise<{ ok: boolean; data?: GuardrailDecision; error?: string }>
  }

  async guardrailMatrix(): Promise<{ ok: boolean; data?: GuardrailDecision[]; error?: string }> {
    return tauriCallSafe('list_dossier_guardrail_matrix', {}) as Promise<{
      ok: boolean
      data?: GuardrailDecision[]
      error?: string
    }>
  }

  async skeletonDimensions(): Promise<{ ok: boolean; data?: SkeletonDimensions; error?: string }> {
    return tauriCallSafe('list_dossier_skeleton_dimensions', {}) as Promise<{
      ok: boolean
      data?: SkeletonDimensions
      error?: string
    }>
  }

  /**
   * 第三类 AI 初筛。只取首页/关键片段，不整篇送。
   *
   * 追加规格 §4.3 路径 2 的硬约束：**初筛结果不得跳过人工确认直接落盘**。
   * 这个调用只写 `dossier_field_observations`（source_type='ai'），
   * 不动骨架。落盘是另一个动作，且必须由人触发。
   */
  async screenDoubtful(input: {
    buildId: string
    fileId: string
    actor: string
  }): Promise<{ ok: boolean; data?: DoubtfulScreenResult; error?: string }> {
    return this.mutation('dossier', tauriCallSafe('screen_dossier_doubtful', {
      buildId: input.buildId,
      fileId: input.fileId,
      actor: input.actor,
    })) as Promise<{ ok: boolean; data?: DoubtfulScreenResult; error?: string }>
  }
}

// ── 任务 09 类型 ─────────────────────────────────────────────────────────────

export type SkeletonPlanPreview = CommandMap['scan_dossier_dropped_tree']['result']
export type SkeletonWarning = SkeletonPlanPreview['warnings'][number]
export type SkeletonPreviewGroup = SkeletonPlanPreview['groups'][number]
export type SkeletonBuild = CommandMap['list_dossier_skeleton_builds']['result'][number]
export type SkeletonBuildReport = CommandMap['run_dossier_skeleton_build']['result']
export type SkeletonManifest = CommandMap['read_dossier_skeleton_manifest']['result']
export type SkeletonManifestEntry = SkeletonManifest['entries'][number]
export type SkeletonSummary = SkeletonManifest['summary']
export type SkeletonProjection = CommandMap['project_dossier_skeleton']['result']
export type SkeletonProjectionGroup = SkeletonProjection['groups'][number]
export type DerivationResult = CommandMap['materialize_dossier_derivation']['result']
export type DoubtfulScreenRequest = CommandMap['screen_dossier_doubtful']['params']
export type DoubtfulScreenResult = CommandMap['screen_dossier_doubtful']['result']
export type GuardrailDecision = CommandMap['dossier_adoption_guardrail']['result']

/** 两档护栏。轻档不强制 change_note；重档六种情形一律完整确认。 */
export type GuardrailTier = GuardrailDecision['tier']
/** 重档的六种情形。 */
export type HeavyGuardCase =
  | 'conflicting_overwrite'
  | 'cross_case_merge'
  | 'information_preservation_warning'
  | 'finalize'
  | 'external_export'
  | 'delete'

/** 归属三级。第一类可批量采纳，第三类必须核查。 */
export type AttributionLevel = 'confirmed' | 'inferred_likely' | 'doubtful'
/** 时间类型。unknown 是合法终态——不用 mtime 猜。 */
export type TimeType = 'drafted' | 'received' | 'submitted' | 'unknown'

export interface SkeletonDimensions {
  caseCategories: string[]
  timeTypes: TimeType[]
  attributionLevels: AttributionLevel[]
  projections: string[]
  skeletonVersion: number
  skeletonParts: string[]
  heavyGuardCases: HeavyGuardCase[]
  unsupportedContainers: string[]
  unsupportedContainerNotice: string
  unknownPeriod: string
}

// ── M1.3 / M1.4 类型 ────────────────────────────────────────────────────────

export type ProjectionQuery = CommandMap['project_dossier']['params']
export type Projection = CommandMap['project_dossier']['result']
export type ProjectionGroup = Projection['groups'][number]
export type ProjectionItem = ProjectionGroup['items'][number]
export type ProjectionCase = ProjectionGroup['cases'][number]
export type LinkedPatentGroup = ProjectionGroup['linkedPatentGroups'][number]
export type SavedView = CommandMap['list_dossier_saved_views']['result'][number]

/** 输出格式。M1.4 只支持 directory；zip / both 由后端显式拒绝。 */
export type ExportOutputFormat = 'directory' | 'zip' | 'both'
/** 冲突策略。schema 层只允许 'fail'——不覆盖、不改名（铁律 4）。 */
export type ExportConflictPolicy = 'fail'

export interface ExportDimensions {
  outputFormats: ExportOutputFormat[]
  conflictPolicies: ExportConflictPolicy[]
  formatUnifications: string[]
  unsupportedFormatUnifications: string[]
  attachmentKinds: string[]
  exclusionKinds: string[]
  states: string[]
  projections: string[]
  languages: string[]
}

// 形态 / 排除 / 附加生成物直接复用 specta 生成的类型：它们与 Rust 侧
// DossierFormFilter / DossierExclusionRules / DossierAttachments 一一对应，
// 在前端重抄一遍只会两边漂移。
export type ExportExclusionRules = import('../../types/bindings').DossierExclusionRules
export type ExportFormFilter = import('../../types/bindings').DossierFormFilter
export type ExportAttachments = import('../../types/bindings').DossierAttachments
export type ExportSpecInput = import('../../types/bindings').DossierExportSpecInput

export type ExportSpec = CommandMap['list_dossier_export_specs']['result'][number]
export type ExportPlan = CommandMap['plan_dossier_export']['result']
export type ExportPlanItem = ExportPlan['items'][number]
export type ExportRun = CommandMap['run_dossier_export']['result']
export type ExportBatch = CommandMap['list_dossier_exports']['result'][number]
export type ExportCoverage = CommandMap['get_dossier_export_coverage']['result']
export type ExportRecovery = CommandMap['recover_dossier_exports']['result'][number]

// ── M1.5 披露事件 ───────────────────────────────────────────────────────────

export type DisclosureEvent = CommandMap['list_dossier_disclosure_events']['result'][number]
export type DisclosureItem = NonNullable<DisclosureEvent['items']>[number]
export type DisclosureQuery = CommandMap['list_dossier_disclosure_events']['params']['query']

// ── M1.7 集合级视图 ─────────────────────────────────────────────────────────

export type CollectionViews = CommandMap['get_dossier_collection_views']['result']
export type MirrorCandidate = CollectionViews['mirrorCandidates'][number]
export type SnapshotRelation = CollectionViews['snapshotRelations'][number]
export type DistributionSet = CollectionViews['distributionSets'][number]
export type ExcerptLineage = CollectionViews['excerptLineage'][number]

// ── M2.2 / M2.3 版本与定稿保护 ──────────────────────────────────────────────

export type Revision = CommandMap['list_dossier_revisions']['result'][number]
export type RevisionQuery = CommandMap['list_dossier_revisions']['params']['query']
export type RevisionChain = CommandMap['get_dossier_revision_chain']['result']
export type CheckInInput = CommandMap['check_in_dossier_revision']['params']['input']
export type InPlaceSaveInput = CommandMap['save_dossier_revision_in_place']['params']['input']
export type MetadataPatch = CommandMap['patch_dossier_revision_metadata']['params']['patch']
export type RevertInput = CommandMap['revert_dossier_revision']['params']['input']

// ── M2.4 锁 ─────────────────────────────────────────────────────────────────

export type Lock = CommandMap['list_dossier_locks']['result'][number]
export type LockQuery = CommandMap['list_dossier_locks']['params']['query']
export type LockStatus = CommandMap['get_dossier_lock_status']['result']
export type LockPolicy = CommandMap['get_dossier_lock_policy']['result']
export type AcquireLockInput = CommandMap['acquire_dossier_lock']['params']['input']
export type ForceUnlockReport = CommandMap['force_release_dossier_locks_by_holder']['result']

// ── M2.5 保留 ────────────────────────────────────────────────────────────────

export type RetentionPolicy = CommandMap['list_dossier_retention_policies']['result'][number]
export type RetentionPolicyInput = CommandMap['save_dossier_retention_policy']['params']['input']
export type RetentionPin = CommandMap['list_dossier_retention_pins']['result'][number]
export type RetentionHold = CommandMap['list_dossier_retention_holds']['result'][number]
export type DestructionPlan = CommandMap['preview_dossier_destruction']['result']
export type DestructionCandidate = DestructionPlan['candidates'][number]
export type DestructionRunReport = CommandMap['run_dossier_destruction_operation']['result']

// ── M2.6 变更摘要 ────────────────────────────────────────────────────────────

export type DiffResult = CommandMap['diff_dossier_files']['result']
export type DiffOp = DiffResult['ops'][number]

// ── M3.1–M3.3 远程同步 ──────────────────────────────────────────────────────

export type SyncDirection = 'push' | 'pull' | 'both'
export type SyncKind =
  | 'push_only_local'
  | 'pull_candidate'
  | 'same_blob_two_paths'
  | 'same_path_two_blobs'
export type SyncAttribution = 'casy' | 'remote_unknown' | 'none'
export type RemoteStateName = 'present' | 'missing' | 'quarantined'

export type SyncObserveOptions = {
  /** 只遍历这个相对子目录及其子树。空串等于不设。 */
  subPath?: string | null
  /** 跳过的目录名。 */
  excludedDirs?: string[] | null
  /** 强制重算所有哈希（mode=full）。默认只重算 stat 变了的。 */
  forceRehash?: boolean
}

export type RemoteRefreshReport = CommandMap['refresh_dossier_remote_state']['result']
export type RemoteStateRow = CommandMap['list_dossier_remote_state']['result'][number]
export type DossierSyncPlan = CommandMap['plan_dossier_sync']['result']
export type DossierSyncItem = DossierSyncPlan['items'][number]
export type DossierSyncRunReport = CommandMap['run_dossier_sync']['result']
export type DossierSyncJob = CommandMap['list_dossier_sync_jobs']['result'][number]
export type QuarantinedRemote = CommandMap['list_dossier_quarantine']['result'][number]
export type SyncRecoveryReport = CommandMap['recover_dossier_sync']['result']
export type AutoSyncState = CommandMap['get_dossier_auto_sync']['result']

export interface SyncDimensions {
  kinds: string[]
  directions: string[]
  remoteStates: string[]
  attributions: string[]
  remoteMissConfirmations: number
  transferChunkBytes: number
  foreignSyncMarkers: { marker: string; meaning: string }[]
}

// ── M3.4 结构快照与归档副本的类型 ──────────────────────────────────────────

export type StructureSnapshot = CommandMap['capture_dossier_structure_snapshot']['result']
export type SnapshotEntry = CommandMap['load_dossier_snapshot_entries']['result'][number]
export type SnapshotDiff = CommandMap['diff_dossier_structure_snapshots']['result']
export type SnapshotChange = 'added' | 'removed' | 'modified' | 'unchanged' | 'moved'
export type ArchiveCopy = CommandMap['list_dossier_archive_copies']['result'][number]
export type ArchiveCopyReport = CommandMap['create_dossier_archive_copies']['result']

export interface SnapshotDimensions {
  snapshotChanges: string[]
  snapshotKinds: string[]
  archiveTransports: string[]
  transferChunkBytes: number
  /** 「同步是持续镜像，镜像被删就是没了」——界面原样显示，不让用户自己悟。 */
  syncIsMirror: string
  /** 「备份是时间点可恢复，不会」——同上。 */
  backupIsPointInTime: string
}

/** 一条术语（含核定状态）。`confirmed` 为 false 时渲染引擎不会用它。 */
export type GlossaryTerm = CommandMap['list_dossier_glossary']['result'][number]

/** 一条命名策略（模板 + 术语表版本）。 */
export type NamingPolicy = CommandMap['list_dossier_naming_policies']['result'][number]

/** 一条材料的命名预览：提案 + 它自带的所有警告。 */
export type NamePreview = CommandMap['preview_dossier_names']['result'][number]
