# Casy 案卷管理插件实施计划

日期：2026-11-13
状态：待实施
依据：
- [案卷管理升级调研报告](DOSSIER_UPGRADE_RESEARCH_2026-11-13.md)
- [案卷管理插件项目设计](DOSSIER_PLUGIN_DESIGN_2026-11-13.md)
- 三份外部调研：法律 DMS（iManage/NetDocuments/Worldox/Relativity/Everlaw/Mayan/LogicalDOC/OpenKM/SeedDMS）、二进制版本管理（Perforce/git-lfs/SharePoint/Dropbox/Syncthing/Restic/Borg/DITA/Plastic/Mercurial）、一份内容多处呈现（git-annex/DVC/DEVONthink/Calibre/Zotero/Seafile/Nextcloud/Immich/Bup/Restic/Borg/Perforce/Syncthing/Rclone/Perkeep/Nix/SVN）

当前代码基线：`src-tauri/src/db/schema.rs` 的 `CURRENT_SCHEMA_VERSION = 51`，git 工作区干净，分支上只有两份未提交的设计文档。

---

## 0. 本计划要解决的问题

按用户原话归纳的六个需求：

1. **中英文双卷**——同一批文件，两套目录结构和命名规则。结论：这是**导出**问题，不是双卷维护问题。
2. **汇总/个案两种投影**——按文件类型或阶段跨案汇总（关联案件放一处看），以及按案件分类的传统放置。结论：两者都是同一批 blob 的不同投影参数。
3. **版本管理**——修改过程中多少版、记录修改者；内容定稿后有 Word/PDF/扫描等多种形态。
4. **新增文件不能拒绝**——文件该放去哪里，怎么高效建立初始案卷库。
5. **目录结构的 git 化 + 远程同步**——本地变更更新 WebDAV/SMB 远程目录并记录变更。
6. **一处材料多处出现**——不复制物理文件。

---

## 1. 与现有两份设计文档的关系

### 保留

- 六层对象模型（Root → File Instance → Blob → Document → Revision → Representation）
- `dossier_*` 表前缀与插件边界
- §11 操作状态机与恢复协议
- §9 OCR 产物复用
- §10 四路检索
- §14 迁移原则（原地登记、原貌保护、不推倒重来）
- 全部 12 条现有不变量

### 修订

| 设计文档位置 | 现状 | 修订为 |
|---|---|---|
| §3.1 "六个层次 + 四个正交维度" | 集合维度已由 Kimi 补充 | 增加第五维度：**呈现与导出**（语言/命名/目录模板/输出形态） |
| §3.3 `dossier_saved_views` | `query_json + sort_json`，纯界面查询 | 增加 `projection`、`language`、`naming_policy_id`、`view_spec_json`；区分「查询视图」与「可导出视图」 |
| §5.1 根模式 | 四种 | 增加第五种 `remote`（WebDAV/SMB 远程镜像根） |
| §6.5 命名策略包 | 按材料类型分策略 | 增加**语言维度**：同一策略可有 zh/en 两套术语与模板 |
| §7.1 三层检测 | 已加集合预检 | 保留 |
| §12.1 界面 | 8 个内置视图 | 增加集合级视图（见 M1） |
| §16.2 测试矩阵 | 12 类 | 增加集合/导出/版本保护/同步四类（见 M1/M2/M3） |

### 废弃（原设计文档写错或已过时的表述）

1. **§6.1 Calibre 观察未落成功能** → 本计划 M1 把它落成功能。
2. **§7.2 "可变的日常工作稿不能用硬链接连接多个路径"作为绝对禁令** → 精确化：原地写 hardlink 才破坏权威内容；rename-over 只是丢失去重属性且可检测可修复。但本计划仍**不使用链接做呈现**，理由是更硬的边界（见 §2 不变量 15），不是因为链接坏。
3. **§8.1 ZIP 只作为证据对象** → 增加 ZIP 作为导出产出格式。
4. **§5.2 "原地登记"与本地权威的潜在冲突** → 由根模式解决：NAS = `protected`，本地 = `managed`，各自记自己的 blob 集合与路径映射，不决定谁赢。

---

## 2. 修订后的不变量（完整清单）

以下 20 条优先于任何自动化规则和任何里程碑进度。原 12 条保留并重新编号，新增 8 条。

### 原有（重新编号）

1. **原件不被 OCR、校订、重命名或 AI 改写其内容。** 文件内容变化就产生新 blob；派生件另存。
2. **文件 ID 不随路径改变。** 路径、文件名和案件归属都可变化，来源引用仍有效。
3. **SHA-256 只证明字节相同。** 它既不证明是同一法律材料，也不证明可以删除。
4. **哈希不同只证明字节不同。** Word/PDF/扫描/OCR 是否属于同材料必须由关系和证据确定。
5. **未知就是未知。** 不用当前年份、mtime、文件位置或模型常识补齐文书日期、版本和提交状态。
6. **原名和原路径永久保留为历史。** 管理名可以变，原名映射不能因再次整理而丢失。
7. **先提案，后执行。** AI 和规则都只写候选；所有物理变更经 Rust 操作计划执行。
8. **不覆盖。** 同名、同路径、大小写或 Unicode 规范化冲突必须在发布前解决。
9. **离线不是删除。** 整个根不可用、挂载点变化和单文件缺失是不同状态。
10. **索引是派生物。** 必须能按源哈希、处理管线和模型指纹完整重建，不反向污染原件。
11. **共享不等于复制。** 多案件、虚拟视图和提交批次通过链接表达。
12. **每个自动结论都能回答"为什么"。** 保存规则版本、模型/提示词版本、输入哈希、原文出处和用户裁决。

### 新增

13. **哈希 + 定位即管理。** 一个文件被计算 sha256 并记录一条位置的那一刻，它就已经被管理。归属、命名、归档是可选的后置步骤，可以永远不做，但不会因此丢掉这个文件。**系统不得以任何理由拒绝接管一个文件**；"待归类"是合法终态，不是错误状态。
14. **物理一份 + 多处可写，无人做到，因此本系统不尝试。** 外部调研覆盖 14 个系统，没有任何一个同时做到这两点（Seafile 最接近，其文档化故障正是 merge 失败）。本系统的选择是：权威字节在一处；界面视图是 DB 过滤；交付是导出（拷贝）。**不使用 symlink/hardlink/reflink 作为多路径呈现机制。**
15. **权威的是文件本身，不是来源。** 同步不解决冲突，只做集合差分。同哈希不同路径 = 两条位置记录；同路径不同哈希 = 同一材料族的两个 revision，各自记归属。不存在"本地赢"或"远程赢"。
16. **删除默认不传播。** 本地删除不产生远程删除。远程删除只进入隔离区，由单独的、权限更高的归档回收流程处理。
17. **不可篡改与不可删除是两个独立开关。** Worldox 的 F-Lock 锁内容不锁删除，是明确的教训。定稿件必须同时可选：可继续编辑但不可删（record-unlocked）、完全不可变（regulatory record）。
18. **审计比文档活得久。** 删除一个文档必须额外产生一条审计记录并永久保留。访问史必须标注起始监控日期，不得冒充全史。
19. **归因不得虚构。** 通过 casy 的变更有完整归属；NAS 上手改的只能记 `actor = unknown` 加可观测证据（mtime、owner、检测时间）。权限模型必须显式说明管理员可见性边界。
20. **导出是披露事件。** 每次导出生成一条 process event，并永久保留导出时的 manifest（文件名、路径、blob 哈希、规格版本、术语表版本）。字节可按保留策略清理，manifest 不可。

---

## 3. 领域模型终版

### 3.1 五个正交维度

| 维度 | 内容 |
|---|---|
| 集合与目录语境 | 物理目录、工作快照、汇总视图、客户分发集合、原始包、邮件话题 |
| 案件/程序/证据分配 | 多案关系；证据编号只在 案件+提交方+批次 作用域内有意义 |
| 流程事件 | 起草/内部确认/发客户/拟提交/实际提交/法院收件 |
| 字段观察与内容谱系 | 路径/文件名/正文/AI 的字段候选与冲突；节选、合并、翻译、签署、扫描、OCR 的来源映射 |
| **呈现与导出（新增）** | 语言、命名策略、目录模板、投影维度、输出形态、排除规则、附加生成物 |

### 3.2 表清单

#### M0 建立（身份与登记地基）

| 表 | 关键字段 | 说明 |
|---|---|---|
| `dossier_blobs` | `sha256` PK, `size`, `first_seen_at`, `last_verified_at` | 内容身份；不要求物理集中存储 |
| `dossier_roots` | `id`, `workspace_id`, `uri`, `kind`, `online_state`, `fingerprint`, `protection_policy`, `sync_policy_json` | `kind` ∈ registered/managed/intake/protected/**remote** |
| `case_files` 扩展 | `root_id`, `relative_path`, `blob_sha256`, `original_name`, `original_path`, `management_mode`, `path_state` | 继续作为 file instance 权威表，保留现有 ID |
| `dossier_documents` | `id`, `workspace_id`, `display_title`, `doc_type`, `document_date`, `metadata_status` | 逻辑材料族 |
| `dossier_collections` | `id`, `workspace_id`, `kind`, `source_path`, `parent_id`, `captured_at`, `protection_policy`, `view_spec_json` | `kind` ∈ directory/snapshot/summary/distribution/mail_topic/package/**export**/**rendered_view** |
| `dossier_collection_items` | `collection_id`, `file_id`, `entry_path`, `blob_sha256`, `role` | 集合成员及当时路径/角色 |
| `dossier_collection_links` | `source_collection_id`, `target_collection_id`, `type`, `coverage_json`, `evidence_json` | mirror/snapshot/distribution/unpacked/summary |
| `dossier_field_observations` | `id`, `file_id`, `field`, `raw_value`, `normalized_value`, `source_type`, `source_locator`, `extractor`, `status` | 字段候选与冲突，不直接冒充事实 |
| `dossier_evidence_assignments` | `id`, `case_id`, `process_event_id`, `party_role`, `evidence_label`, `document_id`, `file_id`, `evidence_json` | 证据/附件编号，带作用域 |
| `dossier_derivations` | `source_representation_id`, `derived_representation_id`, `kind`, `mapping_json`, `status`, `evidence_json` | 节选/合并/翻译/签署/扫描/OCR 谱系 |
| `dossier_intake` | `id`, `file_id`, `source_kind`, `source_uri`, `observed_at`, `candidates_json`, `confidence`, `resolution`, `resolved_by`, `resolved_at` | 新增文件 triage；`resolved_at` 可为 NULL 且这是正常状态 |
| `dossier_proposals` | `id`, `kind`, `target_id`, `payload_json`, `evidence_json`, `field_confidence_json`, `input_fingerprint`, `status` | 提案 |
| `dossier_operations` / `dossier_operation_items` | 见设计文档 §3.3 | 操作批次与逐项恢复 |

#### M1 建立（呈现与导出）

| 表 | 关键字段 | 说明 |
|---|---|---|
| `dossier_naming_policies` | `id`, `name`, `language`, `filename_template`, `directory_template`, `glossary_version`, `is_builtin` | 每语言一套 |
| `dossier_term_glossary` | `id`, `policy_id`, `source_term`, `target_term`, `domain`, `confirmed_by`, `confirmed_at` | 中英文术语对照，人工核定 |
| `dossier_export_specs` | `id`, `name`, `scope_query_json`, `projection`, `language`, `naming_policy_id`, `form_filter_json`, `exclusion_rules_json`, `attachments_json`, `output_format`, `target_path_template`, `conflict_policy` | 导出规格 |
| `dossier_exports` | `id`, `spec_id`, `spec_version`, `state`, `target_path`, `manifest_json`, `blob_set_fingerprint`, `coverage_json`, `process_event_id`, `actor`, `created_at`, `completed_at` | 导出批次与回执 |

#### M2 建立（版本与保护）

| 表 | 关键字段 | 说明 |
|---|---|---|
| `dossier_revisions` 扩展 | 增加 `author`, `change_note`, `source`, `protection`, `metadata_version` | `source` ∈ manual/auto/export/revert；`protection` ∈ none/final/regulatory |
| `dossier_locks` | `id`, `file_id`, `holder`, `acquired_at`, `expires_at`, `released_at`, `forced_by`, `forced_reason` | 文件级锁，**必须有过期时间** |
| `dossier_retention_policies` | `id`, `name`, `scope_query_json`, `curve_json`, `action`, `enabled` | 分层衰减曲线 |
| `dossier_retention_pins` | `id`, `target_type`, `target_id`, `reason`, `pinned_by`, `pinned_at`, `released_by`, `released_at` | 按对象 pin，任何清理策略不得触碰 |
| `dossier_retention_holds` | `id`, `name`, `scope_query_json`, `reason`, `created_by`, `released_by`, `released_at` | 覆盖层：到期也不销毁 |

#### M3 建立（远程同步）

| 表 | 关键字段 | 说明 |
|---|---|---|
| `dossier_remote_state` | `root_id`, `path`, `blob_sha256`, `size`, `observed_at` | 远程树最后一次已知状态；PK(root_id, path) |
| `dossier_sync_jobs` | `id`, `remote_root_id`, `direction`, `state`, `plan_hash`, `actor`, `created_at`, `completed_at` | 同步批次 |
| `dossier_sync_items` | `job_id`, `blob_sha256`, `source`, `destination`, `phase`, `error` | 逐项，可恢复 |

### 3.3 关键约束

- 一个 file instance 恰好指向一个当前 blob；内容变化后更新指针并保留历史。
- 一个 document 可有多个 revision；一个 revision 可有多个 representation。
- `V2` 不证明范围不变。版本比较必须展示关联案件、专利、样品、证据和页范围差异（`scope_hash`）。
- 证据编号、附件编号、目录序号都是**分配关系**，不得写成 blob/document 的全局固有属性。
- 一个编号命中只是关联线索，不能全部合并为同一 document。
- 物理目录不是逻辑分类的唯一事实源；目录角色作为上下文观察保存。
- 提交批次和目录快照只引用当时的 representation/file instance 与 blob 哈希。
- 材料族或集合合并不是删除：保留全部实例、成员关系、标签、引用、流程事件和操作历史，允许撤销。
- **导出产物不得落在任何登记根之内**，否则下次扫描会把导出物当成新材料。
- **`dossier_collections.protection_policy` 的继承是单向只读的**：成员继承集合保护，但修改集合策略不得静默覆盖成员各自的保护状态（iManage refile 陷阱）。

---

## 4. 里程碑总览

| 里程碑 | 主题 | 依赖 | 退出条件 |
|---|---|---|---|
| **M0** | 身份、根、登记、案卷库可读 | 无 | 11,385 项对账闭合；不读任何正文即可用库；未对 NAS 产生任何写入 |
| **M1** | 视图与导出 | M0 | 能从同一库导出中文卷/英文卷/汇总卷/个案卷，blob 集合指纹校验通过 |
| **M2** | 版本与定稿保护 | M0 | 版本链完整；定稿不可删；锁可超时；保留曲线与 pin 生效 |
| **M3** | 远程同步与结构快照 | M1 | 本地变更可推远程；删除不传播；崩溃可恢复 |
| **M4** | 内容索引与检索 | M0 | 同 blob 同指纹只处理一次；节选页码映射可回原卷 |
| **M5** | 权限、期限、治理 | M0–M4 | matter 级权限；期限联动；审计不可改 |

M2/M3/M4 在 M1 之后可并行，但**必须各自独立可交付、独立可验收**。

---

## 5. M0 详细任务

### M0.1 Schema v52：身份与集合地基

**文件**：`src-tauri/src/db/schema.rs`

**做**：
- 新增 `MIGRATION_V52_SQL`，建 §3.2 M0 列表的全部表
- `CURRENT_SCHEMA_VERSION` 51 → 52
- `dossier_roots.kind` 用 CHECK 约束限定五种取值
- `dossier_collections.kind` 用 CHECK 约束限定七种取值（预留 export/rendered_view，M1 才使用）
- `dossier_intake.resolved_at` 可空，**加注释说明 NULL 是正常状态**
- 索引：`dossier_blobs(size)`、`case_files(root_id, relative_path)`、`case_files(blob_sha256)`、`dossier_collection_items(collection_id)`、`dossier_field_observations(file_id, field)`、`dossier_intake(resolution)` where resolution is null

**不做**：
- 不动 `case_files` 现有列
- 不建 migrations/ 目录，继续内联在 schema.rs
- 不写任何业务逻辑

**完成判据**：`cargo test` 通过；新建的迁移测试验证升级前后 `PRAGMA user_version` 与表存在性。

### M0.2 `dossier_roots` 与根登记

**文件**：`src-tauri/src/dossier/roots.rs`（新建）、`src-tauri/src/commands/dossier.rs`（新建）

**做**：
- `register_dossier_root(uri, kind, protection_policy)`：登记根，探测能力（可写？支持 rename？同卷？），写入 `fingerprint`
- `list_dossier_roots()` / `set_dossier_root_online_state()`
- 根路径变化只更新根记录，**不批量制造失踪文件**（不变量 9）
- `protected` 根默认拒绝所有写操作

**不做**：
- 不自动创建目录
- 不修改 casy 现有的 `ensure_case_folder`

**完成判据**：能登记 NAS 路径为 `protected`、本地工作区为 `managed`；对 `protected` 根发起的写命令返回明确错误。

### M0.3 Manifest 导入（元数据先行，不搬字节）

**文件**：`src-tauri/src/dossier/inventory.rs`

**做**：
- `import_dossier_manifest(root_id, jsonl_path)`：读 `.卷宗控制/manifest.jsonl`，为每条记录建 `case_files` 行（`root_id` + `relative_path` + `blob_sha256` + `file_size`）+ `dossier_blobs` 行
- **不复制、不移动、不读取文件内容**（Perforce `p4 flush` 模式：只更新元数据）
- 抽检：默认 5% 随机 + 全部 >100MB + 全部被 `dossier_retention_pins` 或用户标记重要的；抽检不一致记 `path_state = 'hash_mismatch'`，**不静默采用外部哈希**
- 可中断可续跑：按 `relative_path` 排序分批，每批一个事务，记录进度
- 导入完成输出对账报告：应有 N 条、实有 M 条、缺失清单、多余清单

**不做**：
- 不全量重算 92 GB 哈希
- 不自动归类（全部进"待归类"）
- 不删除或修改 manifest 原文件

**完成判据**：11,385 条导入；对账报告缺失/多余均为 0 或均有明确解释；NAS 目录 mtime 无变化（证明只读）。

### M0.4 扫描与"哈希+定位即管理"

**文件**：`src-tauri/src/dossier/inventory.rs`

**做**：
- `scan_dossier_root(root_id, mode)`：`mode` ∈ quick（size+mtime）/ full（重算哈希）
- 新文件流程：发现 → 记 `path_state='unstable'` → 稳定期过后（连续两次 size/mtime 不变，排除 `.tmp/.part/.crdownload`）→ 算哈希 → 建 blob + case_files 行 + `dossier_intake` 行（resolution=NULL）→ 发 `dossier:changed`
- **关键：不稳定也登记**，只是 `path_state` 不同。文件不会"不存在"
- 已有文件哈希变化：保留旧 blob，建新 blob，更新指针，产生新处理任务
- 移动协调：仅当"旧路径缺失 + 新路径同哈希 + 全库唯一"时自动更新路径；多份同哈希只生成候选提案
- 变更检测用 `size + mtime + inode`（inode 在网络文件系统上不可靠时降级并记录）

**不做**：
- 不跟随 symlink（沿用 `files.rs:671-674` 的既有策略）
- 不删除任何文件
- 不在 SMB 上做全量定时哈希（默认 quick，full 仅显式触发）

**完成判据**：在本地合成目录（含新建、修改、移动、删除、symlink、暂存文件各若干）上通过测试；NAS 实测一次 quick 扫描不产生写入。

### M0.5 新增文件 triage

**文件**：`src-tauri/src/dossier/intake.rs`、`src/modules/dossier/`

**做**：
- 六种 resolution：`unclassified`（默认）/ `case_stage` / `existing_document` / `existing_collection` / `new_document` / `duplicate`
- 置信度四级：`certain` / `likely` / `multiple_candidates` / `no_evidence`
- `multiple_candidates` 必须把所有候选并存入 `candidates_json`，**UI 必须全部展示，不得自动挑一个**
- duplicate 判定：blob 已存在 → 只加位置记录，不新建任何对象
- 来源分流：易变来源（下载目录/邮件附件/剪贴板）→ 复制进 `intake` 根；稳定来源（NAS/已登记目录）→ 原地登记
- 界面：待归类列表（默认视图）、候选并列选择、批量确认（仅限同一低风险规则且无冲突）、"先放着"（不设期限）

**不做**：
- 不调用 AI（M0 只用确定性规则：路径、文件名、兄弟节点、既有案件规则）
- 不自动落盘任何归属（不变量 7）
- 不因为无法归类而拒绝或隐藏文件

**完成判据**：往登记目录丢一个文件，quick 扫描后它出现在待归类列表且可打开；把它归入某案后路径不变（只改逻辑归属）。

### M0.6 只读资料库界面

**文件**：`src/modules/dossier/`、`src/core/services/dossier.ts`、`src/core/plugins/dossier-plugin.ts`

**做**：
- 按设计文档 §4.1 的落点建插件与服务，注册只读工具
- 资料库首页：左侧案件/程序/集合/保存视图，中部材料族列表（可切换文件实例），右侧材料详情
- 内置视图（M0 版本）：`待归类`、`未登记`、`哈希不一致`、`根离线`、`待恢复操作`
- 集合视图：按 `dossier_collections` 展示，含覆盖率（复用 §5.4 的 blob 集合指纹计算）
- 材料详情：全部位置、同字节实例、字段观察（含冲突）、证据编号分配

**不做**：
- 不重写 `CaseFilesView.vue`（保留为单案文件视图，链接到 dossier）
- 不做任何写操作入口

**完成判据**：能浏览 11,385 项；点击任一文件能看到它的全部位置和字段观察；全程无写命令可用。

### M0.7 Kimi 未完成的三处文档修订

**文件**：`docs/DOSSIER_PLUGIN_DESIGN_2026-11-13.md`

**做**：
- §10.1 补节选页码映射：索引定位链增加 `excerpt_of` 表达，说明"节选第 N 页 = 原卷第 M 页"如何存入 `dossier_derivations.mapping_json`
- §12.1 补集合级内置视图：`集合镜像候选`、`快照关系`、`分发集合`、`节选谱系`
- §16.2 测试矩阵增加集合类必过场景

**完成判据**：三处均已落稿；相对链接与代码块检查通过。

---

## 6. M1 详细任务

### M1.1 Schema v53：命名策略与导出规格

**做**：建 `dossier_naming_policies`、`dossier_term_glossary`、`dossier_export_specs`、`dossier_exports`；`dossier_collections.kind` 的 CHECK 已预留 export/rendered_view，本任务开始使用。

**种子数据**：内置 zh / en 两套命名策略，术语表为空但结构就绪（**不预填翻译，由人工核定**）。

### M1.2 命名策略与术语表

**文件**：`src-tauri/src/dossier/naming.rs`

**做**：
- 模板引擎：token 引用元数据字段 + 术语表查找 + 数字序列
- **信息保留检查**：渲染前比对原名，若原名中的案号、专利号、证据编号、作者标记、版本标签未进入新名，显示将丢失哪些片段，要求明确确认或存入可检索别名
- 术语表人工核定界面；未核定的术语**不用**，回退到原词
- 长度/非法字符/Windows 保留名/NFC 碰撞预检

**不做**：
- 不让 AI 直接返回最终文件名。AI 只出文书类型与术语候选，带证据；模板渲染是确定性的
- 不静默把 `405` 纠正成 `404`（历史名称作为冲突观察保留）

**完成判据**：同一材料用 zh/en 两套策略渲染出两套文件名；信息丢失有警告；基准集上无截断专利号、无虚构年份。

### M1.3 视图规格与三种投影

**文件**：`src-tauri/src/dossier/views.rs`

**做**：
- `dossier_saved_views` 增加 `projection`（by_case / by_stage / by_evidence / by_batch）、`language`、`naming_policy_id`
- 三种投影统一实现：
  - **by_case（个案）**：按案件分组，传统目录放置
  - **by_stage（汇总）**：按阶段/文件类型跨案分组，关联案件的材料出现在同一视图
  - **by_evidence / by_batch**：按证据编号或提交批次
- 投影是**查询**，不是物理目录；界面内即时切换

**不做**：
- 不生成第二套物理目录树（那不就是要消除的 56 GB 冗余）

**完成判据**：同一库在 by_case 与 by_stage 间切换，文件不复制、路径不变；关联案件（同专利多请求方）的材料在 by_stage 下出现在一起。

### M1.4 导出引擎

**文件**：`src-tauri/src/dossier/export.rs`

**做**：
- 导出规格全维度：范围查询 / 投影 / 语言 / 命名策略 / 形态取舍 / 排除规则 / 附加生成物 / 输出格式 / 目标位置 / 冲突策略
- **排除规则**：内部批注、分析稿、报价信息可配置排除（律所保密义务）
- **附加生成物**：封面页、目录页（带页码）、文件清单、SHA-256 校验清单
- 输出格式：目录 / ZIP / 两者；支持分包
- 格式统一：原样 / 统一转 PDF / Word→PDF
- **目标位置强制检查**：不得落在任何登记根之内，否则拒绝执行
- **冲突策略**：目标已存在即报错，**不自动追加 `-1`**
- 全程走 §11 操作状态机，逐项可恢复
- 完成后计算导出产物的 blob 集合指纹，与源选择集比对，输出 `coverage_json`

**不做**：
- 不用 symlink/hardlink 做导出物（不变量 14）
- 不删除源文件
- 不自动执行；必须先生成计划供确认

**完成判据**：从同一库导出中文卷与英文卷两份目录树，文件名与目录结构各按其语言策略，字节内容一致（指纹校验 100% 覆盖）；导出中途 kill -9 后重启能恢复或明确报失败。

### M1.5 导出即披露事件

**做**：
- 每次导出完成自动建一条 `dossier_process_events`，type ∈ export_client / export_court / export_opposing / export_internal
- 永久保留 manifest（文件名、路径、blob 哈希、spec_id、spec_version、glossary_version、actor、时间）
- 字节可按保留策略清理；**manifest 不可清理**
- 界面：披露历史（什么时间把哪些文件的哪些版本发给了谁）

**完成判据**：导出一条披露记录；清理导出字节后记录仍在且可查。

### M1.6 ZIP 作为产出

**做**：
- 导出为 ZIP：可配置压缩级别、分包规则、是否含 manifest
- **与 §8.1 的 ZIP-as-evidence 完全分离**：那是读，这是写；不复用同一代码路径的假设
- 大导出（>4GB）流式写入，不全量载入内存

**完成判据**：导出 5 GB 级 ZIP 不内存爆炸；包内清单与 manifest 一致。

### M1.7 界面补强

**做**：§12.1 增加集合级视图；导出工作台（规格编辑 → 计划预览 → 执行 → 回执）；披露历史视图。

---

## 7. M2 详细任务

### M2.1 Schema v54：版本与保护

**做**：`dossier_revisions` 加 `author`、`change_note`、`source`、`protection`、`metadata_version`；建 `dossier_locks`、`dossier_retention_policies`、`dossier_retention_pins`、`dossier_retention_holds`。

### M2.2 版本四分离

**做**：
- **原地保存 vs 打快照**：默认原地保存不升文件版本号（NetDocuments 模式）；显式"存为新版本"才打快照
- **major/minor 由用户在 check-in 时选**（LogicalDOC / OpenKM 模式）
- **元数据双计数器**：`metadata_version` 任何变更递增；文件版本仅新文件时递增
- **版本来源**：`source` ∈ manual / auto / export / revert
- **回滚建模为新 revision**：回滚产生新 revision 并记录 `supersedes_id` 指向被回滚到的版本，同时保留"谁在什么时候回滚的"（Flare Online 模式），回滚动作本身不可被回滚抹掉
- **修改说明**：定稿类操作强制填写，不允许默认占位文本（Perforce 模式）

**完成判据**：只改个案号不升文件版本号；回滚后版本链完整且回滚事件可查。

### M2.3 定稿三档保护

**做**：
- `protection` ∈ none / final / regulatory
  - `final`：内容可继续编辑（产生新版本），**该版本不可删除**
  - `regulatory`：内容与元数据均不可改，不可删除，不可改名
- 独立开关：`不可篡改` 与 `不可删除` 分开实现（Worldox F-Lock 教训）
- 界面明确提示：Word 的"标记为最终版"不是安全特性

**完成判据**：final 版本在尝试删除时被拒且有明确错误；regulatory 版本连改名都被拒。

### M2.4 文件类型驱动的锁

**做**：
- 锁策略按扩展名配置（Perforce `+l` + typemap 模式）：Word/PDF/扫描件默认独占锁；结构化数据默认不锁
- `dossier_locks` 必须有 `expires_at`；到期自动释放
- 孤儿锁清理：`p4 unlock -x` 式的按持有者/按根批量清理
- 全局可见：谁在改什么
- 强制解锁有权限边界，且记审计

**不做**：
- 不做无超时的锁（Perforce 的反面教材）
- 不做目录级锁（Plastic 是唯一先例，但不必要）

**完成判据**：锁到期自动释放；管理员可强制解锁且留痕；同一文件被两人打开第二人收到明确提示。

### M2.5 保留曲线与按版本 pin

**做**：
- 分层衰减曲线（Syncthing staggered / Borg keep-\* 模式）：近期细粒度 + 历史粗粒度，可配置
- `dossier_retention_pins`：按对象 pin，**任何清理策略都不得触碰**（Nix GC root 范式；十个版本管理系统都没有此机制，必须自建）
- `dossier_retention_holds`：覆盖层，到期也不销毁；销毁任务照常生成、照常可审批，但 hold 生效期间不执行（iManage 模式）
- **保留期 = 事件 + 期间**：保留日期取自案卷元数据字段（如结案日期），不是绝对日期（iManage Disposition Manager 模式）
- 大批量删除必须管理员二次确认 + 候选清单（NetDocuments 模式）
- **物理不可变层**：append-only 归档副本，逻辑删除可、物理回收需另一条更高权限连接（Borg 模式）

**完成判据**：曲线配置后中间版本按预期衰减；被 pin 的版本在任何曲线下都保留；hold 生效期间销毁任务不执行。

### M2.6 变更摘要文档

**做**：
- 版本对比产出双文档（FrameMaker 模式）：composite（修订标记）+ summary（变更清单）
- Word 用 legal blackline；PDF 用视觉/文本比对；扫描件依赖 OCR 文本层，无文本层时明确降级并说明
- 与导出集成：导出时可选附带

**完成判据**：两个 Word 版本对比产出一份可签收的变更清单；扫描件无文本层时给出明确降级提示而非静默失败。

---

## 8. M3 详细任务

### M3.1 Schema v55：远程同步

**做**：建 `dossier_remote_state`、`dossier_sync_jobs`、`dossier_sync_items`；`dossier_roots.kind` 的 `remote` 开始使用。

### M3.2 同步四记录模型

**做**：
- 同步 = **集合差分 + 传输 + 日志**，不做冲突解决（不变量 15）
- 每侧维护 blob 集合 + 路径映射（`dossier_remote_state`）
- 差分结果四类处理：
  - 仅本地有 → 传输
  - 仅远程有 → 记录，不自动拉取（除非显式 pull）
  - 两侧同哈希不同路径 → 两条位置记录
  - 同路径不同哈希 → 同一材料族的两个 revision，各自记归属
- 归属：casy 介入了的变更有完整 actor；远程手改的记 `actor=unknown` + mtime/owner/检测时间，**不虚构**（不变量 19）
- 走 §11 操作状态机，逐项可恢复

**不做**：
- 不做双向合并
- 不自动覆盖远程或本地任何一侧
- 不检测/不干预其他同步软件，但发现 `.sync-conflict-…` 等产物时**告警并暂停该根的自动同步**

**完成判据**：本地新增文件推送到远程；远程手改文件被检出并记 unknown actor；两侧同时改同一路径产生两个 revision 而非覆盖。

### M3.3 删除不传播

**做**：
- 本地删除 → 只记本地位置记录失效，**不产生远程删除**
- 远程删除 → 进隔离区（保留原路径与 blob 映射），可恢复
- 隔离区内容保留期后由单独的、权限更高的归档回收流程处理
- 批量删除必须管理员二次确认 + 候选清单

**完成判据**：本地删除 100 个文件后远程一个没少；隔离区可恢复；回收需单独权限。

### M3.4 结构快照与归档副本（两个能力，不混）

**做**：
- **结构快照（git 式）**：目录结构 + 元数据的可 diff、可回放、可输出快照。轻，频繁。
- **归档副本（append-only 式）**：字节的防销毁副本。重，按策略。
- 两者通过 blob 集合指纹关联；界面分别呈现
- 明确区分：同步是持续镜像，备份是时间点可恢复；**镜像被删就是没了，备份不会**

**不做**：
- 不把两者合成一个"备份"功能
- 不用同一个代码路径

**完成判据**：能导出一次结构快照并回放；归档副本在 append-only 模式下逻辑删除后物理仍在。

### M3.5 WebDAV / SMB 传输层

**做**：
- 传输层优先复用成熟组件（rclone 或等价），**不自研同步引擎**
- 流式传输、断点续传、失败重试
- 大文件（>1GB）不整份读入内存
- SMB 同共享移动仅在单写者、根在线、目标复核后执行服务器端 rename

**不做**：
- 不实现自己的冲突解决算法
- 不在数据库或索引放网络文件系统

**完成判据**：92 GB 首次推送可中断续传；断网后不误判删除。

---

## 9. M4 详细任务

（沿用设计文档 M3，仅列修订项）

- 节选页码映射落地（`dossier_derivations.mapping_json` 消费方）
- 同 blob 同指纹只处理一次 OCR；不同案件只加轻量映射
- 两级处理：整理识别（partial）vs 全文索引（full），partial 不冒充 full
- 集合级检索：可按集合过滤，避免共享缓存导致越权
- API OCR 改流式上传，补取消与真实 A/B 验收

---

## 10. M5 详细任务

- **matter 级权限**：只给最高层容器显式授权，其余继承（iManage 模式）；Workspace Security Manager 式的 ethical walls
- **管理员可见性边界必须显式声明**（NetDocuments 的 No Access 对管理员仍可见是已知盲区）
- **审计不可改**：删除文档额外产审计记录；访问史标注起始监控日期；登录审计记录交互与 API 尝试、成败、来源地址
- **期限联动**：dossier 材料与 casy 现有 deadline 系统衔接
- **四态回收站**：`Archived` / `Archive` / `99-历史归档` / `99-回收站` 分别建模，不用一个 `archived=true` 覆盖
- **备份接通**：新表、外部根清单、原名映射、流程事件、派生件纳入 portable_backup 边界

---

## 11. 验收与测试

### 每个里程碑的必过项

| 类别 | 必过场景 |
|---|---|
| 迁移 | 逐项对账；原 ID/来源引用不断；未知字段保持未知 |
| 安全 | 未授权覆盖/删除为 0；`protected` 根写操作被拒；导出目标在登记根内被拒 |
| 集合 | 集合覆盖率计算正确；mirror/snapshot 候选不自动等同可删除；集合保护不覆盖成员保护 |
| 导出 | 指纹校验 100% 覆盖；中断可恢复；冲突不自动加 `-1`；manifest 永久保留 |
| 版本 | 元数据变更不升文件版本号；final 不可删；regulatory 不可改；锁可超时；pin 在任何曲线下保留 |
| 同步 | 删除不传播；远程手改记 unknown actor；断网不误判删除；`.sync-conflict` 触发暂停 |
| 崩溃 | 在计划、复制、rename、DB 提交、校验各阶段 SIGKILL/磁盘满后可恢复 |
| SMB | 断连、重挂载、慢写入、重复事件、外部修改 |

### 基准集

从浦项样本选择并保留真实边界：V1.2/V1.3/V4.2/RV、清洁版、修订版、定稿；Word/打印 PDF/签字扫描/可搜索 PDF 同族不同形态；404 文件残留 405 案号的冲突样本；同字节跨两案；名称相近但内容不同的 `_r2`；无日期、仅月日、韩文长名、NFC/NFD、超长路径、同步冲突件；零字节、加密包、损坏包、嵌套包、超大文件。

**基准答案由用户核定；模型输出不能自我充当标准答案。**

---

## 12. 明确不做的事

1. 不做双向实时同步、多主写入。
2. 不把全部文件强制复制到一个新的内容寻址仓库。
3. 不用 symlink/hardlink/reflink 做多路径呈现。
4. 不为追求"零重复"拆散原始 ZIP、邮件、客户分享集合或工作快照。
5. 不用 AI 生成的一串文件名替代可解释的元数据。
6. 不以向量问答代替全文检索。
7. 不让模型在无原文出处时回答。
8. 不做无超时的文件锁。
9. 不自动执行任何物理文件操作。
10. 不静默纠正历史名称错误（如 405→404）。
11. 不虚构修改者、日期、版本、提交状态。
12. 不新增第三方依赖，除非所属里程碑明确批准。

---

## 13. 执行纪律（给实施者的硬约束）

1. **命名空间隔离**：所有新代码在 `dossier` 命名空间内（`src-tauri/src/dossier/`、`src/core/services/dossier.ts`、`src/core/plugins/dossier-plugin.ts`、`src/modules/dossier/`、`src-tauri/src/commands/dossier.rs`）。不得以"顺手优化"为名修改 casy 现有文件行为；确需改动的必须在任务完成后单独列出并说明理由。
2. **写入口唯一**：任何文件系统写操作必须经由 Rust 命令，前端/AI 不得直接调用。MCP 与内置 AI 共用同一策略。
3. **未知留空**：任何字段没有证据就留空并置相应 `metadata_status`，不得用 mtime、当前位置、模型常识补齐。
4. **先生成计划**：所有物理变更先生成 `dossier_operations` 计划，经确认后执行。
5. **不覆盖**：目标已存在即停止该项并报错。
6. **迁移必须可逆可重放**：每个 migration 有对应测试，记录升级前后 `user_version`；升级前自动 `VACUUM INTO` 快照。
7. **每里程碑完成定义**：编译通过 + 相关测试通过 + `docs/README.md` 索引与 `Casy-STATUS.md` 已同步 + 该里程碑退出条件全部满足。四条缺一即未完成。
8. **文档漂移零容忍**：schema 版本号在 README/STATUS 中必须与 `schema.rs` 一致（当前已知漂移：文档写 45，实际 51）。
9. **禁止范围蔓延**：只做本计划所列任务。发现计划外问题，记入 `docs/DOSSIER_ISSUES.md`，不在当前里程碑解决。
