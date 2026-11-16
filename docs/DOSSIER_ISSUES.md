# 案卷插件（dossier）计划外问题与偏差登记

登记日期：2026-11-13（M0 落地时发现）；2026-11-13 同日追加 C-6 的验收发现与修复；2026-11-14 追加 C-7 ~ C-9 与 F 节（任务 02 / 03）；2026-11-14 追加 G 节（任务 04）；2026-11-14 追加 H / I / J / K 节（任务 05 ~ 08）。
依据：`docs/DOSSIER_IMPLEMENTATION_PLAN_2026-11-13.md` §13「发现计划外问题记入本文件，不在本次解决」。

本文件只登记**偏差与计划外问题**，不在这里做设计决策。每条给出：
- 计划原文要求（哪一节）
- M0 实际怎么做的
- 为什么这么做（约束冲突时哪条约束优先）
- 建议在哪个里程碑处理

M0 落地时**没有解决**下面任何一条。带 `[阻塞后续]` 的条目会在对应里程碑开工时第一时间复核。

---

## A. 文档与计划自身的不一致

### A-1 `dossier_collections.kind` 的取值数量：计划写「七种」，设计文档 §3.2 列八种

- 计划 §5 M0.1：「`dossier_collections.kind` 用 CHECK 约束限定**七种**取值（预留 export/rendered_view，M1 才使用）」。
- 设计文档 §3.2 与 M1.1：`kind` 枚举共**八种**，`export` / `rendered_view` 为 M1 预留。

两句话对「预留」的理解不同：计划似乎把预留的两种也算进了「七种」的总数，设计文档则明确说 CHECK 已预留、M1.1 才开始使用。

**M0 实际**：CHECK 写了全部八种（`directory,snapshot,summary,distribution,mail_topic,package,export,rendered_view`），但**代码路径只产生前六种**——`ensure_directory_collection` 只建 `kind='directory'`。预留值不进 CHECK 之外的任何逻辑。
**理由**：如果按「七种」砍掉一个，就无法判断该砍 `mail_topic` 还是 `package`；二者都是 §3.2 明列的真实集合类型。少写一个值意味着将来 M1 要么改 CHECK（SQLite 无 DROP CONSTRAINT，要重建表），要么临时放宽。多写两个不被代码使用的预留值没有运行时代价。
**建议**：M1.1 开工时确认最终枚举，若决定砍值需连同 `idx_dossier_collections_kind` 一并重建表。

### A-2 计划内 M0.3 引用了一张 M0 不创建的表

- 计划 §5 M0.3 抽检范围：「默认 5% 随机 + 全部 >100MB + 全部被 `dossier_retention_pins` **或用户标记重要的**」。
- `dossier_retention_pins` 在计划里属 **M2**（§5 M2.4 / §4.3），M0.1 的表清单里没有它；「用户标记重要」在 M0 也没有对应列（`case_files.knowledge_mark` 是 OCR 知识标记，语义不同，不能复用）。

**M0 实际**：抽检 = 5% 确定性抽样 + 全部 >100MB。第三档缺失。
**理由**：不能为了 M0 提前建 M2 的表（违反里程碑边界），也不能把 `knowledge_mark` 当成「重要」用（语义污染现有列）。
**影响**：已知重要的文件在 M0 里只按 5% 概率被抽到。这是**覆盖率缺口，不是正确性问题**——抽检不一致本来就只记 `path_state='hash_mismatch'`，不会 silently adopt。
**建议**：M2 建 `dossier_retention_pins` 后，把 M0.3 的抽检函数补上第三档，并给已有的导入记录回补一次抽检。

---

## B. 与现有 casy 结构的冲突

### B-1 `case_files.source_type` 的 CHECK 里没有 `'scan'`

- M0.4 扫描登记的文件需要一个来源类型。既有 CHECK 是 `source_type IN ('inbox','manual','generated','imported',NULL)`。
- 计划要求「不动 `case_files` 现有列」（M0.1 不做清单），而 `source_type` 是**现有列**。

**M0 实际**：扫描登记的文件复用 `source_type='imported'`，同时用新增的 `root_id` / `relative_path` / `management_mode` / `path_state` 区分真实来源。
**理由**：改 CHECK 要重建 `case_files`。v52 已经为了放宽 `case_id` 重建了一次该表（含 FTS 重灌），再为一个枚举值重建第二次，风险收益比不划算——尤其是 `files_fts` 是 external-content 表，每次重建都要重灌。
**代价**：`source_type='imported'` 现在同时表示「从 manifest 导入」和「扫描发现」，二者只能靠 `management_mode` / `path_state` 区分。报表若按 `source_type` 统计会混淆。
**建议**：M1 或任何一次必须重建 `case_files` 的迁移里，顺手把 `'scan'` 加进 CHECK，并写一条数据修正把扫描登记的行改过去。

### B-2 `case_id` 被放宽为可空，计划却写「不动 case_files 现有列」

- 计划 §5 M0.1 不做清单：「不动 `case_files` 现有列」。
- 但 M0.5 要求「项目级/待归类文件」能存在，且 M0.6 的「待归类」默认视图要能列出它们。设计文档 §3.3 兼容策略明确：不得为无案件归属的文件制造假的「共享案件」。

**M0 实际**：`case_id` 放宽为可空（`CASE_FILES_DOSSIER_EXTENSION_V52_SQL` 走标准表重建：建新表 → 带 rowid 拷数据 → 换名 → 重建 FTS/索引/触发器，`legacy_alter_table=ON` 期间换名）。
**理由**：两条约束直接冲突。保留 NOT NULL 就必须造假案件，违反设计文档 §3.3 和「未知留空」；放宽则违反 M0.1 的不做清单。**「不动现有列」的意图是「不改现有列的含义与数据」，而不是「连可空性都不能碰」**——放宽不改变任何既有行的值，只让新行可以合法地为 NULL。故取后者。
**已采取的缓解**：既有列名、类型、默认值、CHECK 全部保持原样；`rowid` 显式拷贝；`ocr_text` 等三列由条件段补齐后才重建；重建期间 `foreign_keys` 已由 `run_migrations` 置 OFF，`document_pages` / `fact_nodes` 等子表不被级联清空。
**建议**：无。此项已决，登记备查。

### B-3 `dossier_derivations` 的外键目标表不存在

- 设计文档 §3.2：`dossier_derivations` 的 `source_representation_id` / `derived_representation_id` 指向 `dossier_representations`。
- `dossier_representations` 不在 M0.1 的表清单内。

**M0 实际**：两列建成裸 `TEXT`，**不加外键**，并建了索引。
**理由**：SQLite 无法给已存在的表补外键，提前建一张空的 `dossier_representations` 又超出 M0 边界。
**代价**：M0 期间写进这两列的值不受引用完整性保护。
**建议**：建 `dossier_representations` 的那次迁移里补外键，并先跑一次孤立值清理。

---

## C. M0 内部的任务冲突与顺序偏差

### C-1 M0.5 的「来源分流：复制进 intake 根」与 M0.6 的「全程无写命令可用」直接冲突

- 计划 §5 M0.5 做：「来源分流：易变来源（下载目录/邮件附件/剪贴板）→ **复制进 `intake` 根**」。
- 计划 §5 M0.6 做：「不做任何写操作入口」；完成判据：「**全程无写命令可用**」。
- 计划 §13 硬约束：「M0 全程只读 NAS」。

同一个里程碑里，M0.5 要求一次物理复制，M0.6 要求没有任何写命令。二者不可能同时满足。

**M0 实际**：**没有实现复制**。M0.5 只做「稳定来源原地登记」这一半；易变来源的文件在 M0 里同样原地登记，`path_state='unstable'` 直到稳定期结束。
**理由**：M0.6 的完成判据是硬性的、可验证的（「全程无写命令可用」有结构性测试守着）；而复制属于物理变更，一旦在 M0 出现就同时违反 §13 的「写入口唯一」和「M0 全程只读 NAS」。**在两条硬约束之间，选那条能被测试证明的。**
**代价**：下载目录里的文件在 M0 期间不会被搬进 intake 根，用户必须自己搬。这是**功能缺口**。
**建议**：M1 实现，且必须走 `dossier_operations` 计划—确认—执行链路（§11 状态机），不能作为一个独立的复制命令。

### C-2 intake 行的创建时机：计划说稳定期之后，M0 改成登记时

- 计划 §5 M0.4 新文件流程：「发现 → 记 `path_state='unstable'` → **稳定期过后** → 算哈希 → 建 blob + case_files 行 + **`dossier_intake` 行（resolution=NULL）**」。
- 计划 §5 M0.5 完成判据：「往登记目录丢一个文件，**quick 扫描后它出现在待归类列表**且可打开」。

按 M0.4 的顺序，一次 quick 扫描（不算哈希）永远造不出 intake 行，M0.5 的完成判据无法满足——除非连跑两次 full 扫描并间隔一个稳定期。

**M0 实际**：文件**首次登记时就建 `dossier_intake` 行**（`resolution = NULL`），不等稳定期、不等哈希。
**理由**：M0.5 的完成判据是可验收的硬条件，M0.4 的流程顺序是描述性文字。且 `resolution IS NULL` 的语义正好是「尚未跑过 triage」，与「尚未稳定」正交——一个不稳定但已登记的文件出现在待归类列表里是**正确**的，它的 `path_state='unstable'` 会告诉用户它还没定型。
**代价**：待归类列表里会混入尚未稳定的文件。界面必须显示 `path_state`，否则用户可能对一个马上要改名的文件做裁决。
**建议**：M1 给待归类列表加「仅稳定」过滤项（默认开），并考虑把 `path_state` 作为列表的一等列。

### C-3 `dossier_operations` 只建表，没有执行器（2026-11-14 任务 03 部分解决：导出路径接通，搬移路径仍未接）

M1.4 之后，**导出**批次与 `dossier_operations` 一一对应：`plan_export` 建操作行，`run_export` 逐项推进 `dossier_operation_items.phase`（planned → validated → prepared → moved → committed → verified / failed / skipped），`recover_pending_exports` 按 `dossier_exports.state` 决定续跑还是回滚。**文件搬移（重命名/移动）路径仍然没有执行器**——那条路径要等任务 09 的 skeleton 收纳，本次只把状态机跑通，没有给搬移开 API。

- 计划 §5 M0.1 表清单含 `dossier_operations` / `dossier_operation_items`（§11 状态机）。
- 计划 §13：「先生成计划：所有物理变更先生成 `dossier_operations` 计划，经确认后执行」——但 M0 没有任何物理变更。

**M0 实际**：两张表 + 状态机 CHECK + 索引全部建成，**没有任何 Rust 代码读写它们**。§11 的十个状态（`draft` → … → `completed` / `needs_recovery` / `failed`）在 M0 里一个都不会出现。
**注意别搞混**：`dossier_library` 的「待恢复操作」视图**不是**空的——它读的是 `dossier_proposals`（扫描产生的内容变化与移动候选都会落在这里，见 `commands/dossier.rs` 的 `pending_recovery`）。真正全空的是 `dossier_operations`。
**理由**：M0 无物理变更，造一个只会返回空数组的执行器是死代码。
**建议**：M1 接线。届时注意 `state='needs_recovery'` 的恢复路径要有独立测试（§16.2 崩溃类）。

### C-4 `workspace_id` 全表预留但恒为 NULL

- 设计文档 §3.2 多张 dossier 表都有 `workspace_id`。
- `dossier_workspaces` 不在 M0 表清单内。

**M0 实际**：`workspace_id` 列存在于 `dossier_roots` / `dossier_documents` / `dossier_collections`，**永远写 NULL**，没有任何查询按它过滤。
**理由**：列先留、值后填，避免 M? 建表时重建。
**建议**：建 `dossier_workspaces` 的里程碑里决定是回填历史数据还是声明「M0–M? 期间全部归属默认工作区」。

### C-5 保存视图无法持久化（2026-11-14 任务 03 已解决）

- 计划 §5 M0.6：「资料库首页：左侧案件/程序/集合/**保存视图**」。
- `dossier_saved_views` 不在 M0 表清单内（§3.3 有定义，M1.3 才加列）。

**M0 实际**：五个内置视图硬编码在 Rust 侧 `build_library_views`，**没有保存/自定义视图能力**，界面左侧不出现「保存视图」节点。
**理由**：没有表就无从持久化；把视图存进配置文件会绕开「写入口唯一」。

**已解决（v54，任务 03）**：`dossier_saved_views` 连同 M1 扩展列一次建齐（`projection` / `language` / `naming_policy_id` / `exportable` / `view_spec_json`），配套 `dossier/views.rs` 的 CRUD + 四种投影查询、8 个 IPC 命令、`DossierProjectionView.vue` 界面与路由。

**为什么一次建齐而不是先建基表再 ALTER**：设计文档 §3.3 把它列为基表，但 M0 的表清单里没有它，M1.3 才第一次需要。分成两次迁移只会多一个中间版本让降级回归测试重放，且中间版本的列集没有任何消费者。

**§3.3 的「查询视图 vs 可导出视图」区分落在 `exportable` 上**：查询视图默认 0。命名策略列（`naming_policy_id`）只是"渲染提案名时用哪套"，不等于"会导出"——这两件事必须分开，否则一个只用来看看的视图会被误当成导出规格的输入。

### C-6 manifest 导入不建 `dossier_intake` 行，11,385 项在五个内置视图里全部不可见（2026-11-13 验收发现，同日修复）

- 计划 §5 M0.3 不做清单：「**不自动归类（全部进"待归类"）**」——意图是导入的历史条目与扫描发现的新文件一样，先进待归类等人裁决。
- 计划 §5 M0.6 完成判据：「**能浏览 11,385 项**」。

**发现时的实际**（验收用 11,385 条等量合成数据实测）：一次纯 `import_manifest` 之后，`case_files` 有 11,385 行、`dossier_intake` 有 **0** 行、`blob_sha256 IS NULL` 有 **0** 行。而五个内置视图的判据分别是：

| 视图 | 判据 | 导入后的命中数 |
|---|---|---|
| `待归类` | `dossier_intake` 且 resolution 为空 | **0** |
| `未登记` | `blob_sha256 IS NULL` | **0** |
| `哈希不一致` | `path_state='hash_mismatch'` | 0（导入正确时） |
| `根离线` | 根在线态异常 | 0 |
| `待恢复操作` | `dossier_proposals` pending | 0 |

也就是说 manifest 导入的 11,385 项在资料库首页一个视图里都看不到，只能经 `list_dossier_collections` 或凭 file id 调 `get_dossier_file_detail` 触达。`dossier_intake` 的 INSERT 原先只有两处（`inventory.rs` 的扫描登记、`intake.rs` 的 triage），导入路径不经它们。M0 报告与 C-2 只覆盖了扫描路径的建行时机，没覆盖导入路径——C-2 的结论「首次登记时就建 intake 行」对 manifest 导入并不成立。

**已修复（2026-11-13，用户选定方案一）**：

- `import_one` 改为返回 `file_id`，四条返回路径（抽检不一致 ×2、已存在、新建）共用同一个出口；调用处在批处理循环里统一调 `ensure_intake_row`。将来给 `import_one` 加返回路径也不会漏建行——这是把建行点放在调用处而不是函数内部的原因。
- `ensure_intake_row` 幂等：已有 triage 行就不重复建。先扫描后导入（或反过来）不得产生第二行，否则同一条材料会在待归类列表里出现两次。
- `source_kind` 改由 `source_kind_for_root(root.kind)` 决定，扫描与导入共用同一映射：同一个文件的来源不能因为走了不同代码路径而变成两个值。
- `resolution` 留 NULL。归属未知不等于"未归类待清理"；未知留空（不变量 3）。
- 哈希不一致（`path_state='hash_mismatch'`）的条目同样建 triage 行：内容身份有问题不说明它归哪个案，两个视图回答的是两个问题。

**回归保护**：
- `inventory.rs` 单测 5 条：`manifest_import_creates_an_intake_row_for_every_record`（含"待归类"视图同一条 SQL 的命中数）、`manifest_import_is_idempotent_about_intake_rows`（重复导入 + 游标续跑均不重复）、`scan_then_import_keeps_exactly_one_intake_row`、`import_of_a_hash_mismatched_record_still_lands_in_intake`、`intake_source_kind_follows_the_root_kind`。
- `src-tauri/tests/dossier_manifest_scale_test.rs`（`#[ignore]`，显式 `-- --ignored` 才跑）：11,385 条规模下断言 `dossier_intake` 有 11,385 行、`COUNT(DISTINCT file_id)` 也是 11,385（无重复），并同时守住对账闭合与零写入。

**遗留代价（未解决）**：待归类列表一开始就是万级。`list_intake` 上限 5000、`build_library_views` 的视图 `LIMIT 200`，界面只能看到头部。**M1.3/M1.7 必须给待归类加分页或过滤**（建议默认"仅稳定"过滤 + 按目录/根分组计数），否则用户打开资料库看到 200 条会以为只有这么多。

**顺带发现（未修，范围外）**：`import_one` 里有两处几乎相同的 `if let Some(failure) = failure { … }` 块，第二处不可达（第一处已 `return`）。这次为了统一返回 `file_id` 给两处都补了返回值，但没有删除死代码——删不删是独立决定，需要人点头。

### C-7 `dossier_export_specs` / `dossier_exports` 建了表但没有读写入口（2026-11-13 任务 02 发现，未动手）

- 任务 02 M1.1 的要求是「建 `dossier_naming_policies`、`dossier_term_glossary`、`dossier_export_specs`、`dossier_exports`（字段见实施计划 §3.2 M1 表）」，只到建表。
- 读写命令、界面、种子在任务 03 / 04。

**当前实际**：v53 迁移把两张表建好了（含 CHECK 约束与十一态 `state`），但 `dossier/` 下没有任何代码引用它们；`commands/dossier.rs` 里没有 `list_dossier_export_specs` / `create_dossier_export` 之类的命令；前端也没有入口。

**判断：范围切分，非缺陷**（铁律「不做范围外的事」）。空表不会导致任何错误路径。

**03-m1b 开工前的核对结果（2026-11-14 已完成）**：列名与约束与任务 03 / 04 的设计一致，`conflict_policy` 仍**只允许 `'fail'`**（用户 2026-11-14 明确确认继续严格保留，不加 skip/overwrite）。导出引擎现在**连这个配置都不读**——`validate_export_spec` 只接受 `'fail'`，传别的直接拒。

**v55 补了两列**（任务 03 发现原设计不够用）：`dossier_exports.error` 与 `dossier_exports.created_target_dir`。
- `error`：失败/需恢复时的**原因**。原设计失败只有 `state` 没有原因，恢复协议无法判断该续跑还是该回滚，界面也说不清"为什么失败"。
- `created_target_dir`：目标目录是否由本批创建。回滚只许删本批建的目录（铁律「删除不默认传播」），不能靠"现在空着"倒推。
- 走 `apply_conditional_segments` 幂等补列，不用版本化 SQL（本仓库 ALTER 一律如此，v11/v13/v15/v20 同例）；条件段加了 `sqlite_master` 守卫，因为该段在 v52 之前的库上也会跑，那时表还不存在。

### C-8 格式统一（统一转 PDF / Word→PDF）在 M1.4 未实现，且**不能**用现有代码实现（2026-11-14 任务 03 发现）

任务 03 要求「格式统一：原样 / 统一转 PDF / Word→PDF（能复用现有 `commands/conversion.rs` 就复用，不要重写）」。

**实际**：`commands/conversion.rs` 唯一的转换入口 `convert_file_to_markdown` 只输出 markdown，没有任何 PDF 输出能力。仓库里的 PDF 相关依赖都不对口：`pdf-extract`（读）、`lopdf`（改已有 PDF，不能从 docx 生成）、`docx-rs`（写 docx，不读不转）、`typst-pdf`（从 typst 源生成，不读 docx）。**没有一条路径能把 docx 转成 PDF。**

**处置**：`original`（原样拷贝）完整实现；`unified_pdf` / `word_to_pdf` 在**规格校验期**就被拒，并说明缺什么。不静默降级成 original——那会让用户以为拿到了统一格式的 PDF，实际是原文件。

**为什么不新增依赖**：铁律「加新依赖必须先停下写 BLOCKED 问我」。要做格式统一需要 `libreoffice` 命令行 / `docx2pdf` / 商业转换服务之一，这是需要人拍板的选择（涉及外部进程、许可、体积），不是实现细节。

**建议**：M2 单独一个任务处理，先决定走哪条路线再动手。

### C-9 目录页没有真实页码（2026-11-14 任务 03 已知取舍）

任务 03 要求「目录页（带页码）」。M1.4 不做 PDF 排版，没有分页信息。**处置：页码列明确写"未生成"，不填 1,2,3。** 填了就是编造——拿到卷的人会按那个页码翻错页。真实页码要等有 PDF 产物之后从产物里读。

---

## D. 语义与统计口径

### D-1 导入对账报告的两份清单：语义边界与一处已修缺陷

- 计划 §5 M0.3 完成判据：「对账报告缺失/多余均为 0 或均有明确解释」。

**语义边界（设计使然，非缺陷）**：
- `missing_in_db`（manifest 有、库内无）在正常全量导入后恒为 0——导入会为 manifest 的**每一条**记录建一行 `case_files`。真正会进这份清单的是「导入时就被拒绝」的记录（例如越出根的绝对路径），它们同时进 `rejected` 计数，不会静默消失。
- `extra_in_db`（库内有、manifest 无）有实质内容：M0.4 扫描登记的文件若不在 manifest 里，就在这里报出来（测试 `manifest_import_is_idempotent_and_reconciles_both_ways` 覆盖了这个方向）。
- 但磁盘上多出一个 manifest 里没有的文件，**不扫描就不会进库**，所以一次纯导入的对账看不到它。这是 `p4 flush` 模式的必然结果：DB 单向对齐 manifest。要看到「磁盘有、manifest 没有」，必须先跑 M0.4 扫描。

**M0 自审发现并已修的一处缺陷**（本节原标题写「多余清单恒为空」，那个说法是错的，已改正）：
续跑（带 `after_relative_path` 游标）时，对账原先拿**本次游标窗口**当基准，于是上一批已导入的路径全不在窗口里，被 `db_keys.difference(manifest_keys)` 判成「库内多余」。一次 11,385 条的分批导入，第 2 批以后的每一轮都会把前面全部条目报成多余——报告反过来骗人，直接违反 M0.3 的完成判据。

修法（`inventory.rs` `import_manifest`）：两个方向用不同基准。
- 「多余」拿**整份 manifest** 比——游标只决定处理哪些，不决定对账基准；
- 「缺失」只拿**本次窗口** 比——游标之前的路径是「还没轮到处理」，不是数据缺失；否则每轮局部导入都报一堆缺失，操作者会以为丢了文件。完整对账留给最后那次不带游标的全量导入。
- 回归测试：`manifest_import_resumes_from_a_cursor` 现在对局部导入也断言两份清单均为空。

### D-2 `dossier:changed` 事件只在测试与真实 App 句柄下发出

`emit_changed` 依赖 `crate::get_app_handle()`。单元测试里没有 App 句柄，事件静默丢弃（`let _ =`），**不报错**。这意味着「事件发了没有」无法在单元测试里验证，只能靠前端 `safeListen` 的手动验收。
**建议**：M1 给事件加一个可注入的 sink，或在集成测试里起一个最小 Tauri app。

### D-3 `deterministic_spot_check` 是伪随机，不是真随机

按 `relative_path` 的 SHA-256 取模决定是否抽检。好处是同一 manifest 每次导入抽同一批、续跑不换批（计划要求「可中断可续跑」）；代价是**换一个 `relative_path` 命名规则会系统性抽到另一批**，若命名规则与文件重要性相关（例如大文件都在某个子目录），抽检会有偏。
**建议**：M2 补 `dossier_retention_pins` 后，重要性档位改为显式列举，抽样只作为兜底。

---

## E. 本次未做（范围外，仅登记）

> 本节是 M0 退出时的清单。M1 各任务的边界记在各自的节里（C-3 / C-7 / C-8 / C-9）。

- M1–M5 的全部内容，一行未动。
- 真实 NAS 未连接、未扫描。全部验证在本地合成临时目录上完成（`inventory.rs` 的测试用 `tempfile` 造目录，`assert_no_writes` 对比扫描/导入前后的 mtime / size / inode / 条目数）。
- `CaseFilesView.vue` 未改写（计划 M0.6 明确不做）。
- 11,385 条真实 manifest 未导入（无真实数据）。

---

## F. M1.3 / M1.4（任务 03）登记的事项

### F-1 `by_batch` 投影在 M1.3 没有事实源，全部报"未登记提交批次"

批次事实在 `dossier_evidence_assignments.process_event_id` → `dossier_process_events`，后者要到 M1.5 才建表。**处置：不按日期/目录/文件名推测批次**（那会把不同批次合成一个），整个投影只产生一个 `unassigned` 分组，界面据此显示"未登记提交批次"。这不是缺陷，是"未知留空"的必然结果；M1.5 建表后接入。

### F-2 关联案件簇只有 `patent_app_no` 一个判定列，请求方差异靠 `client_name`

`dossier_case_links` 不在任何已建表清单内。**可观测定义**：`cases.patent_app_no` 相同 → 成簇。阈值是 `> 1`（至少两个案件）而不是"专利相同即成群"——同专利同请求方出现两条说明数据重复，那也不该在这里被悄悄合并。等有真正的案件关系表再换判定口径。

### F-3 `ProjectionItem.doc_type` 来自 `case_files.sub_category`，不是 `dossier_documents`

`dossier_documents` 在 M1.3 还没有与 `case_files` 的外键（v52 只扩展了 `case_files`）。`ITEM_COLUMNS` 里的 `COALESCE` 顺序就是将来的接入点，现在只取 `sub_category`，没有就空。

### F-4 导出批次与 §11 操作批次的 id 加前缀对应，不共用 id 空间

`dossier_exports.id` 是主键，`dossier_operations.id = "op-" + export_id`。两边一一对应但不共用一个 id 空间——`dossier_operation_items` 的外键指向 `dossier_operations.id`，写错成 `export_id` 会直接 FK 失败（开发中真踩到过一次，现有测试覆盖）。

### F-5 计划期允许空选择集，执行期是干净失败

`plan_export` 对"所有材料都被排除"返回正常计划（带每条的原因）——那是给人看的信息。`run_export` 对同一情形**失败**并报"选择集为空"，不建目标目录。理由是：导出一个空目录还报成功，比明说失败危险。

### F-6 恢复协议只删本批自己写的文件，从不递归删目标目录

`rollback_export` 按 `manifest_json` 里记录的目标逐个删，只清理"本批建出来且现在为空"的目录，别人的文件一律不碰（有测试用一个 bystander 文件守住）。铁律「删除不默认传播」的落点。

---

## G. M1.5–M1.7（任务 04）登记的事项

### G-1 `dossier_process_events.document_id` 保留但不建外键（同 F-3）

v56 建 `dossier_process_events` 时，`document_id` 按设计文档 §3.2 保留，但**不加外键**：`dossier_documents` 与 `case_files` 的关联至今没建立（见 F-3），加了外键也指向一个空关联。**建议**：在建立 `dossier_documents ↔ case_files` 关联的那次迁移里补外键，并先跑一次孤立值清理（同 B-3 的先例）。

### G-2 导出事件的 type 由规格声明的 `recipient_kind` 决定，缺声明就不建事件

不变量 20 要求「每次导出完成自动建一条 `dossier_process_events`」。但"导出"本身说明不了发给谁——同一个目录树可以发给委托人、也可以发给法院，这是两种完全不同的披露。

**处置**：`dossier_export_specs.disclosure_json.recipient_kind` 成为**必填**（规格校验期就拒），完成时按 `client/court/opposing/internal` 映射到 `export_client/export_court/export_opposing/export_internal`。缺声明时**不建事件**，并在 `DossierExportRun.disclosure_note` 里写明原因，界面照原样显示。

**为什么不猜**：猜错收件方等于在披露历史里写一条假记录，而这条记录将来要回答"我们把哪一版发给了谁"。宁可没有记录并说明为什么。

**代价**：M1.4 之前保存的规格没有这一列，升级后第一次导出会没有披露事件（有 `disclosure_note` 说明）。这是可接受的——比伪造一条好。

### G-3 ZIP 产出与 §8.1 的 ZIP-as-evidence 是两件事，没有共用代码

设计文档 §8.1 的 ZIP 是**读**（把压缩包当证据材料解析），M1.6 的 ZIP 是**写**（把导出物打成压缩包）。二者除了都碰 zip 格式外没有共同假设：一边要处理 GBK 文件名、加密、RAR/7z，一边只要流式写出自己刚算过哈希的文件。

**处置**：`dossier/zipout.rs` 只做写出，不复用 §8.1 读路径的任何代码，也不读任何外部 ZIP。**建议**：M? 实现 §8.1 时单独一个模块，不要"顺手"合并。

### G-4 包内清单只能是导出计划，不能是写入后的实测清单

ZIP 的 `00-导出清单.json` 与 `dossier_exports.manifest_json` 逐字段一致——这是 M1.6 的要求。但 ZIP 一旦开始写就无法追加条目，而"写完之后每个文件的实际大小/哈希"要等写完才知道。

**处置**：包内清单放**计划**（写入前完全已知），并在写之前做一次**源预校验**（哈希 + 体积必须与登记一致，不一致整批失败，此时还没有任何 ZIP 落盘）；写入过程中再用 `HashingWriter` 逐字节复算，对不上就删掉整个 part 并失败。三道关卡换来"包内清单 == manifest"。

**代价**：包内清单记的是"打算写什么"，不是"实际写了什么"。后者由 `coverage_json` 负责（对产物重新计算），两份文件各司其职。

### G-5 集合级视图的成员从 `case_files` 现算，不从 `dossier_collection_items` 读

§12.1 四个视图要的是"这个目录现在包含什么"。`dossier_collection_items` 只有 `import_manifest` 会写，**扫描登记的集合在里面一行都没有**；而且它是非递归的。

**处置**：按集合 `parent` 链向上走，用 `case_files.relative_path` 前缀匹配现算成员（§5.4「目录成员关系是历史事实，虚拟视图则是当前查询」）。同一集合内的路径键**相对于该集合**取，否则跨集合比路径永远匹配不上，`path_consistency` / `name_change_rate` / `content_changed_at_same_path` 会静默变成 0——那是假数据。

**代价**：每次查询都全量走一遍 `case_files`。集合数受 `MAX_ROWS_PER_VIEW = 200` 限制，超了会在 `collections_truncated` 里说明，不静默截断。

### G-6 镜像阈值 0.9 是占位值，需要人定

`DEFAULT_MIRROR_THRESHOLD = 0.9`（双向覆盖率都要达到）。这个数直接决定哪些目录会被列为"镜像候选"。

**为什么是占位**：设计文档与实施计划都没给数值。定低了会把"大目录套了个小目录"也算成镜像；定高了会漏掉真正的镜像（用户手动整理过一侧就很容易掉到 0.85）。**这是业务判断，不是实现细节。**

**处置**：阈值可从界面调（`get_dossier_collection_views` 的 `mirrorThreshold` 参数），返回值里带 `mirror_threshold` 说明本次实际用了哪个数。**建议**：用户拿真实 NAS 试过之后定一个默认值。

### G-7 节选谱系没有事实来源，返回的是解释而不是空列表

`dossier_representations` 不在任何已建表清单内（B-3 登记了 `dossier_derivations` 指向它的两列没有外键）。因此 §12.1 第四行**无法计算**。

**处置**：`excerpt_lineage` 恒为空，同时给 `excerpt_lineage_note` 说明"表还没建"。空列表单独看等于"查过了，没有节选"——那是谎。`page_map_confirmed` 恒为 false（没有 representation 就没有页码映射可确认）。

**建议**：建 `dossier_representations` 的里程碑里补上，并同时处理 B-3 的外键。

### G-8 目录页页码写"未生成"这件事在 ZIP 里同样成立（同 C-9）

ZIP 包内的 `00-目录.md` 与目录导出的 `00-目录.md` 同源，所以页码列同样写"未生成"。M1 不做 PDF 排版，没有分页信息；填 1,2,3 会让收件方按错页翻。

## H. M2.1–M2.3（任务 05）登记的事项

### H-1 任务 05 写的是「Schema v54」，实际用 v57

实施计划 §3.2 的 M2 段落让「新增 Schema v54」。实际推进时 v54 / v55 / v56 已经分别被 M1.3 的保存视图表、M1.4 的导出补列、M1.5 的过程事件占掉。

**处置**：版本号按仓库既有顺序递增到 **v57**，不回改前面三个。`MIGRATION_V57_SQL` 的文档注释与 `test_v57_revisions_locks_and_the_two_independent_protection_switches` 的注释都写明了这件事。`Casy-STATUS.md` 第 3 行的 schema 号同步改为 57（原记 53 已漂移，同一行还留着 v46–v51 的说明）。

**代价**：任务书里的「v54」与代码里的 v57 对不上，后来人按任务书去 `MIGRATIONS` 里找 v54 会找到 M1.3 的保存视图。除此之外没有别的代价。

### H-2 `dossier_revisions` 不在任何已建表清单里，这次是连基表一起建

设计稿 §3.2 定义了这个表，但 M0.1 的建表清单没有它（B-3 已经为 `dossier_derivations` 指向不存在的表登记过一次同类问题）。

**处置**：v57 直接 `CREATE TABLE`，不是 `ALTER TABLE ... ADD COLUMN`。基表列取自设计稿 §3.2，五个 M2 新列（`source` / `protection` / `metadata_version` / `order_basis` / `scope_hash`）来自实施计划 §3.2 的 M2 段。

**代价**：如果设计稿后续再改 §3.2 的列清单，要改的是 v57 里的 `CREATE TABLE`，不能靠新迁移补（SQLite 加列可以，但改列名/改 CHECK 要重建表）。

### H-3 `supersedes_id` 的指向有两种可能解释，选了字面那一种

任务 05 自检 6 要求回滚产生的 revision「`supersedes_id` 指向被回滚到的那个版本」。但「supersede」在日常语义里也可以理解为「这一版取代了前一版」——那回滚行就该指向**回滚前**那一版。两种解释在数据库里都合法，查出来的链却不一样。

**处置**：按任务书字面要求，`supersedes_id` 指向**被回滚到的目标版本**。同时**新增一列 `reverted_from_id`** 记下回滚前的那一版——少了它，从链上无法回答「v5.1 是从谁退回的」，而这是披露场景里最常被问的问题。

**代价**：`supersedes_id` 一列身兼两义（普通新版本的「取代前一版」与回滚版本的「取代目标版本」）。`DossierRevisionChain` 的完整性检查把两者一起查悬空与成环，但没有按语义分开统计。**建议**：若后续要出对外的版本链报告，先在 Rust 侧按 `source` 分开解释这一列。

### H-4 `metadata_version` 计的是「对 head 的任何原地触碰」，不只是元数据变更

列名叫 `metadata_version`，但 M2.2 的元数据双计数器要求「原地保存也递增」。实现上原地保存（换内容指针）与纯元数据修改**都**让 `metadata_version + 1`，只有显式 check-in 才同时动文件版本号。

**处置**：语义写成「head revision 被原地触碰的次数」，`save_in_place` 与 `patch_metadata` 走同一条递增路径。界面把两个数分成两列显示， prompt 里也写明「文件版本号不变」。

**代价**：列名比实际语义窄。`metadata_version = 5` 不代表改过五次元数据，可能是三次内容两次元数据。要分开统计得另加计数器——现在没有。

### H-5 v57 一次建了五张表，其中四张在任务 05 没有读写入口

`dossier_locks`、`dossier_retention_policies`、`dossier_retention_pins`、`dossier_retention_holds` 是为 M2.4（任务 06）建的，表结构、索引与「只有一个生效 pin」的部分唯一索引都在 v57 里，但 Rust 侧还没有 `list/insert` 函数，界面上也没有入口。

**处置**：建表与逻辑分开。表先落地，任务 06 再接读写。这是有意的顺序——任务 06 的锁过期语义要改列时，改的是同一张表，不需要新迁移。

**代价**：在任务 06 完成前，这四张表是空转的。任何清理/归档脚本都不会读到它们，也不会因为它们而停下。

### H-6 「regulatory 不可改名」目前只暴露成一个查询命令，没有接进任何真实改名路径

`assert_file_renamable` 会拒绝「该 file 下存在 regulatory 版本」的改名，但它只被 `check_dossier_file_renamable` 一个命令调用。现有 `case_files` 的重命名路径不经过它。

**处置**：命令已注册、服务层已接、界面可见（`DossierRevisionsView` 的 alert 里说明了这档连改名都被拒）。但真正的阻断点不在 dossier 侧——dossier 不拥有 `case_files` 的改名命令。

**代价**：**现在从案件文件界面改名一个受监管版本，数据库不会拒绝。** 这是真实的缺口，不是文案问题。**建议**：在任务 06 或单独一个小任务里，把 `assert_file_renamable` 接进现有改名命令的前置检查。接的时候要注意：改名是既有功能，改它要单独说明，不能顺手改。

### H-7 不可篡改只拦 UPDATE，不拦 INSERT

SQLite 的触发器可以对 `BEFORE UPDATE` / `BEFORE DELETE` 设条件，但「regulatory 版本的内容指针不许变」这件事在「插入一条新 revision 指向同一 blob」时是完全合法的——那正是产生新版本的机制。

**处置**：触发器只拦 `UPDATE` 与 `DELETE`（`trg_dossier_revisions_regulatory_immutable` / `trg_dossier_revisions_final_kept`），注释里写明了「INSERT 不拦」以及为什么。regulatory 档下还能做什么，由 Rust 侧的 `save_in_place` / `patch_metadata` / `check_in` 判，给人话错误。

**代价**：如果有人绕过 Rust 直接写库，regulatory 档的边界会比界面承诺的宽。当前所有写入都走 Rust 命令（铁律 2），所以这条路是闭的；但这个保证依赖「写入口唯一」，不依赖 schema。

## I. M2.4–M2.6（任务 06）登记的事项

### I-1 pin 必须做两层，单层都不够（这是本任务最重要的结论）

任务要求写清「pin 在哪个层生效」。答案是**两层都要**，任一层单独存在都有具体的失效方式：

| 只有这一层 | 失效方式 |
| --- | --- |
| 只有 DB 触发器（v58） | 候选推导照常把 pin 对象算进候选清单，界面上会出现一条「可删」的 pin 对象。用户以为能删，点执行才失败。更糟：报告里的 `candidate_count` 会把被 pin 的算进去，数字不可信。 |
| 只有清理路径显式排除 | 任何绕过清理逻辑的写入方（脚本、别的界面、将来的新功能、别人直连库）都能 DELETE 掉被 pin 的版本或 blob。pin 形同虚设。 |

**处置**：两层都做了。DB 层是 v58 的 `trg_dossier_revisions_pinned_kept` / `trg_dossier_blobs_pinned_kept`（任何 DELETE 碰到有生效 pin 的行直接报错）；清理层是 `destruction_candidates` / `run_destruction_operation` 里的 `pinned_ids` 显式排除。

**代价**：两处逻辑要同步改。将来加新的清理入口（例如「清理孤儿 blob」）时，必须同时想起 DB 层已经兜底、但清单仍然要说清——只加 DB 触发器会让新入口产出不可信的候选数。这个约束没有机制保证，只有注释和本节。

### I-2 `dossier_locks` 没有「续期」命令，只有「同一人重新取锁」

重新取锁会刷新 `expires_at`（`the_same_holder_renews_instead_of_failing`），所以功能上够用。但语义上「续期」和「重新取锁」是两件事：后者在审计里看起来像一次新的授权。

**处置**：合并成一个行为，测试名写成 renews 而不是 re-acquires。

**代价**：审计里看不出这是续期还是重新授权。当前没有「锁被续期了几次」的统计，也就回答不了「这把锁是不是被无限续下去了」。

### I-3 强制解锁的权限边界是近似的，因为没有角色表

正确的模型是「权限更高的人可以解别人的锁」。当前没有 operator / role 表，所以边界近似为：理由非占位 + 一条已计划的 `dossier_operations` 批次 + 批次当事人不是持锁人 + 执行者不是持锁人。

**处置**：Rust 侧四项全查（`force_release_requires_a_reason_a_batch_and_a_disinterested_batch`），界面 `DossierLocksView` 明确写出「这里没有角色表，这是近似，不是等价」。

**代价**：任何人都可以造一条当事人是别人的计划批次来获得解锁权限——只要能写计划。真正的边界要等有 operator 表和批次审批流之后才成立。**建议**：operator 表独立成一个任务，不要在 dossier 里造一个半套的角色系统。

### I-4 `dossier_retention_holds` 的范围是快照，不是查询

`scope_query_json` 存的是 `{"targetType":"revision","targetIds":[...]}` 这样的**展开后的清单**，不是「以后所有满足某条件的对象」。

**处置**：范围读不出来（JSON 解析失败 / 结构不对）时按**全局 hold** 处理——`an_unreadable_hold_scope_blocks_everything_rather_than_nothing`。

**代价**：hold 不会自动覆盖新建的对象。结一个新案子不会自动被一条老 hold 覆盖，必须显式把新对象加进去。这是安全的（漏保护比误保护危险），但会让人以为挂了一条 hold 就万事大吉。

### I-5 保留期起点是「一个字段名」，不是一个日期

`event_field` 存的是字段名（如 `finalized_at`），具体日期在跑策略时从案卷元数据里取。取不到就不跑（`a_policy_without_an_event_field_refuses_to_run`）。

**处置**：`event_field` 为空 = 拒绝执行，不是「用默认起点」。界面上这条策略显示红色「未定起点」标签。

**代价**：「保留期 = 事件 + 期间」里的「期间」目前只有曲线本身的档位，没有一个独立的「N 年」字段。要表达「结案后 10 年销毁」，得把曲线配成 10 年。能用，但不直观。

### I-6 docx 取文本用 zip + quick-xml 手写，不用 docx 解析库

不引新依赖（铁律 6），所以 docx 只取 `word/document.xml` 的 `w:t` 文本，段落变行。

**处置**：`expand_entity` 处理 `&amp;` / `&lt;` / 数字实体，未知实体保留原始 `&name;` 文本而不是静默丢掉。

**代价**：取不到表格结构、批注、修订标记、页眉页脚。所以 summary 模式里的「表格行」分类对 docx 基本不生效（它看到的是普通行）。变更摘要对 docx 是可用的，但不是 FrameMaker composite 那种带修订标记的改痕。**这是明确的降级，不是对等实现。**

### I-7 PDF 文本层在同步路径上用 `pdf_extract` 直调

导出是同步的，`diff_dossier_files` 命令内部已经包了一层 async；在变更摘要里再嵌一层 `pdf-extract` 的 async 包装会嵌套 runtime。

**处置**：diffing.rs 内部直接调同步的 `pdf_extract::extract_text`（`pdf-extract` 已是直接依赖，不是新依赖）。

**代价**：大 PDF 会在同步路径上阻塞。当前只有导出勾选「附带变更摘要」时会走到，且导出本身也是同步的，所以没有让情况变更糟。但导出批量变大时这里会是一个真实的卡顿点。

### I-8 `comparable = false` 时 `ops` 是空数组，容易被误读

扫描件、不支持的类型、文件不在，都会让 `ops` 为空。空差异列表和「两份相同」在数据上同形。

**处置**：`comparable = false` + `degradations` 非空 + rendered 文档里写「不要从空的差异列表里读出『两份相同』」；界面 `DossierDiffView` 把这条做成红色加粗横幅放在结果最上方，测试 `shows a loud banner when the comparison is not comparable` 盯住这句话。

**代价**：纯粹靠文案兜底。将来如果有第二个消费方（例如自动生成披露附件）读到 `ops: []` 就下结论，这个保护不存在——它只保护看界面的人。

---

## J. M3.1–M3.3 远程同步（2026-11-14）

### J-1 远程根的配对是显式登记的，不是按 `kind` 猜

`dossier_roots` 里可能有多个 `kind='remote'` 的根（一个案卷一个镜像，或者一个本地根对多个备份）。按 kind 抓第一个，在多镜像环境下会把甲案的文件推到乙案的镜像上——这类错最难发现。

**处置**：`dossier_roots.sync_policy_json.remoteRootId` 由人填，`sync::pair_remote_root` 校验对方确实是 `remote` 且 uri 不同。没配对时 `plan_sync` 仍能出纯差分，但 `run_sync` / `recover_sync` 一律报错退出。`sync_policy_json` 同时承载 `autoSync` 段落，两处写都先读后改，不互相擦。

**代价**：多了一步人工登记。界面上 remote 根列表为空时会提示「同步需要人显式指定镜像到哪，不按 kind 猜」。

### J-2 `size` + `mtime` 没变但内容变了，会被漏掉

刷新策略是「stat 没变就复用库里那份哈希，一个字节都不读」。这是 SMB 流量成本的关键取舍，但它的反面是：有人原地把文件改回同样大小、且 mtime 也没动（刻意 `touch -r` 之类），差分看不到。

**处置**：`ObserveOptions.force_rehash`（界面上叫「重算所有哈希（流量更贵）」）会重算所有哈希，供核准用。默认走增量。

**代价**：默认路径下存在一个理论漏报。已在界面「远程状态缓存怎么刷新」一节点明代价，不是隐藏行为。要彻底消除就得每次全量重读，那在 92 TB 上不可行。

### J-3 远程 `mtime` 记了，`owner` 恒为空

`DossierRemoteStateRow` 有 `remote_owner` 列，`observe_remote_root` 永远填 `None`——`std::fs::Metadata` 在 Rust 稳定版上没有可移植的 owner 查询。

**处置**：列留着（迁移已建），值恒 NULL，界面显示「未登记」。**不拿 uid 号或"当前登录用户"去填**——那不就成了虚构修改者（不变量 19）。

**代价**：远程侧证据少一项。真需要 owner 得引 `nix` / `windows-permissions` 之类的依赖，违反铁律 6，所以记在这里不顺手做。

### J-4 Dropbox 的冲突副本认不出来

`FOREIGN_SYNC_MARKERS` 只列确定无疑、与 locale 无关的标记（`.sync-conflict-` / `~syncthing~` / `.!sync` / `.bts` / `.stfolder` / `.sync-temp-`）。Dropbox 的冲突副本在中文系统里叫「（冲突的副本）」、英文里叫「(conflicted copy)」，按名字匹配会漏。

**处置**：不列。漏报的代价是「没暂停自动同步」；误报的代价是「把用户文件当成冲突件并在界面上报警」——后者更难看，所以宁可漏。

**代价**：用 Dropbox 的用户不会被自动暂停保护，得自己看告警列表。这个取舍写在界面文案里，不是 silently 漏掉。

### J-5 传输层是本地目录实现，不是 WebDAV/SMB

`transfer_local_to_remote` 用 `std::fs` 流式 copy（固定 256 KiB 缓冲 + 同目录 `.casy-sync-*.tmp` + 原子 rename）。它是对的，但只对本地路径有效。

**处置**：任务 07 只用本地两个目录做自检（铁律 5：M0/M1 全程只读 NAS，且不动真实 NAS）。真正的 WebDAV/SMB 传输在任务 08。

**代价**：现在这套 `transfer_local_to_remote` 到 M3b 会被替换成 trait 化的传输层，`sync.rs` 里调用它的那一处（`run_sync` 的 `push_only_local` 分支）要跟着改。已把调用点收窄成一个函数，改动面只有一处。

### J-6 「本地已删、远程仍在」不计入四类差分里的任何一类

本地 `deleted_at` 有值的路径，远程仍在。它字面上符合「仅远程有」，但把它列成 `pull_candidate` 等于请人把刚删掉的东西再下一遍。

**处置**：`diff_sides` 多收一个 `locally_deleted` 参数，这些路径不进任何一类，单独数进 `DossierSyncPlan.localDeletedRemotePresentCount`，界面单独一个 tag 显示。看得见，但不当成待拉取。

**代价**：如果一个本地记录是误删的，它不会出现在「待拉取」列表里，只出现在「本地已删、远程仍在」的计数里。要找回得走版本/恢复那条路，不是同步这条路。这是刻意的——同步不该成为撤销删除的入口。

### J-7 隔离区回收的是「跟踪记录」，不是远程物理字节

`reclaim_quarantined` DELETE 的是 `dossier_remote_state` 行——我们不再跟踪这条远程路径。远程根上的物理文件不由 casy 拥有，所以物理侧只受根的保护策略约束。

**处置**：两边根都跑 `retention::assert_physically_reclaimable`（本地 protected / 远程 append_only 一律拒绝），加 pin 检查、审批过的批次、执行者不是批次提出人。命令文档里明说「不执行 unlink」。

**代价**：如果用户期望「回收 = 远程文件也没了」，这个函数不满足。那是 M3b 之后文件操作里程碑的事，且那时仍要走同样的更高权限边界。

---

## K. M3.4–M3.5 结构快照、归档副本、传输层（2026-11-14，任务 08）

### K-1 原生 SMB / UNC 不在支持范围内

任务 08 要求「传输层优先复用成熟组件（检查是否已有 rclone 或可用 crate）」。核查结果：本机无 `rclone`、无 `smbclient`、无 `mount.cifs`；仓库内无任何 SMB 协议实现，`Cargo.toml` 也无相关依赖。

**处置**：`transport.rs` 只处理**已挂载的共享**（`/Volumes/nas/…`、`Z:\…`）。对挂载点来说内核已经把 SMB rename 变成一个 syscall，`fs::rename` 就是服务器端 rename。不手写 SMB 协议——那等于自研同步引擎，任务书明确禁止，且铁律 6 禁止擅自加依赖。

**代价**：原生 UNC 路径（`\\server\share\…`）与协议级 SMB 不被支持，用户必须先把共享挂载成本地路径。界面文案已说明这一点。

### K-2 已挂载共享不自动断点续传（原子性与续传二选一）

`LocalShareTransport::supports_resume()` 返回 `false`。全新传输走「写 tmp → 同目录 rename」，中断时**目标路径上什么都没有**，只有 tmp 里有半份。所以 `put_with_retry` 中断后问「对端已有多少」只会得到「没有」，接着整份重传。

**为什么**：想让目标路径上留下可续传的半份，就得让一个半份文件出现在别人看得见的路径上。92 TB NAS 上一次中断重启，代价是重传；代价是用户看到一个只有一半的案卷文件。选前者。

**代价**：50 GB 归档副本传到 90% 断网，要从头再来。已用合成数据验证机制本身是对的（`transport.rs` 的 resume 测试），只是本地共享这条路径不会自动触发它。显式的 `put_from` 仍然可用且会核验前缀。

### K-3 断点续传的「据」是前缀哈希，不只是长度

`put_from` 在 append 之前会**哈希对端已有的前 `offset` 字节**，与本地文件前 `offset` 字节比对，不一致就拒绝。

**为什么**：只比长度是不够的。长度对得上、内容不是我们的，接着 append 就是把本地内容贴到别人的文件后面——那正是铁律 4 要防的事，只是换了一条更难发现的路。这个坑在实现过程中真实出现过一次：`put_with_retry` 曾把「拒绝覆盖」当成一次可重试的失败，第二次尝试带上 `resumed_from = 对端已有大小`，于是 append 到了人家那份文件后面。修法是引入 `TransferError::{Refused, Interrupted}` 两分法，`Refused` 不重试也不续传，并有回归测试钉住。

**代价**：续传前要多读 `offset` 字节（本地 + 对端各一遍）。这个成本换的是「不会把数据写到不该写的地方」。

### K-4 「结构快照」和「归档副本」是两个能力，不是一个「备份」功能的两档

M3.4 原文就要求区分，这里登记的是**界面上区分的代价**：同步页与快照页是两个路由，用户要在两个页面之间跳。

**处置**：同步页顶部放了「同步不是备份」的告警 + 指向快照页的链接；快照页顶部原样显示后端给的 `syncIsMirror` / `backupIsPointInTime` 两句话。误解是在同步页发生的，所以提示必须长在同步页上。

**代价**：多一个导航项。换来的是「以为配了同步就有了备份」这个误解有地方被纠正。

### K-5 逻辑删除过的归档副本不会被「再建一次」悄悄复活

`create_archive_copies` 遇到「字节相符但 state = logically_deleted」的已有副本时，跳过并单独计数（`skippedLogicallyDeleted`），**既不删字节也不改回 present**。

**为什么**：最初的实现是 `remove_file` 后重传。那样会把逻辑删除刻意保留的字节物理删掉，同时把记录复活回 `present`——物理回收的门槛和逻辑删除的意义一起被绕过去了。

**代价**：想重新启用一份被逻辑删除的副本，得走明确的恢复动作，不能靠「再点一次建副本」。

### K-6 复核实测哈希不符的副本记 `damaged`，不记 `present`

`dossier_archive_copies.state` 因此多了一个取值（`damaged`），CHECK 约束在同一个 v60 迁移里改——那张表是本里程碑新建的，没有已发布数据。

**为什么**：最初的实现两种情况都写 `state = 'present'`。界面上会显示成「在」，一个坏副本装成可用备份，比没有备份更难发现。字节仍然留着（不自动删），只是我们**不声明**它是副本。

**代价**：`state` 的取值从三个变四个。读取侧 `archive_coverage` 本来就按 `verified_sha256` 复核，行为不变；`list_archive_copies` 现在能把坏副本显示成红色标签。

### K-7 归档位置复用导出层的「不得落在登记根内」检查

`create_archive_copies` 调用 `export::ensure_target_outside_all_roots`。

**为什么**：归档副本写进登记根 → 那个根下一次快照会把归档件当成正主扫一遍 → 「给内容做备份」这个动作本身制造了要被备份的新内容。这不是规矩，是反馈环。

**代价**：复用意味着归档位置与导出目标受同一条约束。如果将来想让「归档根」本身也是一个登记根（例如把 NAS 上一个专用目录登记成 remote 根），这条检查会挡下它。真到那天要改成「归档根可以是登记根，但不得是内容来源根」。

## L. 任务 09 文件夹拖入预整理、压缩包透视、三级归属与标准案卷核心骨架（2026-11-14）

以下每一项都是实现过程中真实遇到的取舍，不是预防性登记。逐条给出「为什么这样定」和「代价是什么」。

### L-1 `dossier_revisions.source` 没有 `intake` 这个取值，与追加需求 §6.1 的字面表述不符

追加需求 §6.1 提到骨架构建要记 `source = 'intake'`。但 `dossier_revisions.source` 的 CHECK 约束只允许 `manual/auto/export/revert`——`intake` 不在其中。

**为什么选了 `auto`**：追加需求自己的总则写的是「既有取值，不新增枚举」。`intake` 不是既有取值，而 `auto` 是。为一个字段新增枚举值意味着改 CHECK 约束，而这张表在 M1.1 就有数据。

**代价**：版本历史里分不清「哪一版是拖入整理产生的」。当前用 `note` 文本补偿（写明天骨架 build id）。如果将来要按来源筛版本，得先做一次 CHECK 迁移；到那天 v61 的表已经没有历史包袱，改起来是安全的。

### L-2 「按优先级叠加」的三条分组规则，实现上是一条边界加两条折叠

追加需求的分组规则表述为「按优先级叠加」。实现时发现：规则 1（同父目录）与规则 2（同前缀）、规则 3（同扩展名）不是同一类东西——前者是**分组的边界**，后两者是在边界内做折叠。

**为什么这样定**：如果三条真是「优先级叠加」（1 命中就用 1，否则 2，否则 3），那么同一份文件在不同规则下会落到不同组，而「精简带序号分组序列」要求的是一个确定的序列。把规则 1 当边界、2 和 3 当折叠，得到的序列唯一且可复现。

**代价**：一个文件如果既符合同前缀又符合同扩展名，只会进一个组（先匹配前缀）。用户看不到「它同时也属于另一个组」。当前用 `samplePaths` 展示 5 条样例缓解，不完美。

### L-3 文件名与所在目录的归属冲突：按字面取文件名，只把「目录 vs 同级兄弟」记存疑

例：文件在 `不予授权/` 目录下，但文件名是 `01-受理通知书.pdf`。

**为什么这样定**：追加需求没有明说。选择「文件名优先」的理由是：文件名是当事人自己写的、针对这一份文件的；目录名是针对一批文件的、且经常是整个文件夹一次性拷过来没改。字面上也支持——归属规则本身是「按文件名判定」。

**代价**：目录名更可信的场景（例如整个目录是一次批量导出、文件名是系统生成的流水号）会被判错。所以**只有**「目录判出的类别与同级兄弟不一致」才进 `doubtful`，其余静默按文件名走。这条取舍已用测试注释钉住。

### L-4 zip 0.6 的 `by_name` 用 crate 自己的 CP437 解码，GBK 条目能列出但读不出

这是一个**真实缺陷**，不是取舍：中文 Windows 压出的 GBK 包（条目名无 UTF-8 标志位）在 `by_name()` 下 lookup 失败——列目录时我们用自己的 GBK 兜底解出了正确名字，读内容时 zip crate 内部用 CP437 解出另一个名字，于是 `by_name` 找不到。

**修法**：`read_by_index_or_name`。先试 `by_name`，失败就退回去扫 central directory，用 `decode_entry_name(raw.name_raw())` 逐个比对。索引扫描的代价是 O(条目数)，但只在 `by_name` 失败时发生。

**为什么不再往上修**：zip 0.6 没有暴露「用指定编码 lookup」的入口。要么换 crate（违反不引新依赖），要么 vendor（更糟）。索引回退是唯一不动依赖的办法。

**代价**：一个包里每个条目都 lookup 失败时，成本从 O(1) 变 O(n)。实测万级条目包仍可接受，且这是坏包的路径，不是正常路径。

### L-5 `encoding_rs` 是提升既有传递依赖，不是新引入 crate

GBK/GB18030 兜底解码需要 `encoding_rs`。它**早已在 `Cargo.lock` 里**——是 `reqwest` / `calamine` 的传递依赖，二进制里本来就带着。

**为什么单独说明**：铁律 6 是不引新依赖。把传递依赖提升为直接依赖，`Cargo.lock` 不变、二进制体积不变、不触发任何新的供应链面。这一点在 `Cargo.toml` 里写了注释，因为 `git diff Cargo.toml` 看起来就像加了一行依赖。

**代价**：`Cargo.toml` 多一行，且这一行看着像违规。注释是唯一的解释途径。

### L-6 骨架内落点 = `分类 / 原始父目录 / 原名`，不做任何改名

追加需求要求「原路径映射」，且铁律 3 是不自动改名。

**为什么这样定**：`<category>/<original_parent>/<original_name>` 是一个确定函数——同一份输入永远得到同一输出，可复现、可预期。而任何「智能简化路径」都要引入启发式，启发式就会改名字。

**代价**：原始父目录可能很深（`甲案/2024/往来/扫描件/` 四层），骨架里就是四层。用户觉得「不够整齐」。真正的改名是阶段二命名策略（M1.2 已有 `dossier_naming_policies`）的事，不该在拖入阶段偷做。

### L-7 序列缺口按「父目录」判缺失，不按「父目录 + 词干」

追加需求的例子是 `001_起诉状.pdf` 在、`002_答辩状.pdf` 不在——**词干不同，父目录同**。

**为什么这样定**：如果按 `父目录 + 词干` 分组，这个例子根本不会被判成缺口（`001_起诉状` 和 `002_答辩状` 是两个不同的词干组）。按追加需求自己的例子反推，判据必须是父目录。

**代价**：一个目录下混着多份独立编号的序列时（例如同时有 `001_起诉状/002_答辩状` 和 `001_证据/002_证据`）会被误报缺口。缓解：只有「序号连续但中途断」才算，`001` 后直接跳到 `003` 不算（无法判断是漏了还是本来就没有 002）。

### L-8 「将排除哪些」在实现里是后补的，暴露出一次真实的静默失败

追加需求 §7 要求计划预览显示「将排除哪些」。第一版实现**没有这个字段**——`SkeletonPlanItem.excluded_because` 存在但永远是 `None`，`SkeletonPlanPreview` 也没有透出它。

**为什么是问题**：内容去重（同一 blob 第二次出现）时 `physical = false`，那一项静默地不复制。界面上「缺失」和「已去重跳过」长得一模一样——用户看到一个文件没进骨架，无法分辨该不该补。这正是 §7 列这一项的原因。

**修法**：`SkeletonPlanPreview` 增加 `excluded: Vec<SkeletonExcludedItem>`，`excluded_because` 在去重时填上「内容重复（哈希前 8 位）：物理字节已复制到 <落点>，这一处只记位置」。有回归测试钉住（`the_preview_names_what_it_will_exclude_and_why`）。

**代价**：预览结构多一个字段。换来的是「每个源文件要么复制、要么被排除」这个不变式可验证——测试断言 `physical_copy_count + excluded.len() == source_file_count`。

### L-9 一条既有的偶发失败测试：断言「错误信息里没有 -1」会被临时目录名骗到

`a_conflicting_target_stops_that_item_without_a_dash_one_suffix` 原文是 `assert!(!error.contains("-1"))`。`sandbox()` 的临时目录名带 `new_id()`（随机 hex，含数字），偶发出现 `-1` 子串，断言就假失败——本次全量跑真实触发了一次。

**修法**：改成数文件。冲突后 `count_files(&skeleton)` 必须与冲突前相等，且错误信息里必须含目标文件名。数文件才是真的在查「没有改名另存一份」。

**为什么登记**：这是本次**修好的**一个既有 flaky，不是遗留。记下来是因为同类写法（用字符串包含/不包含断言文件系统行为）在别处可能还有——日志里那条 `-1` 断言就是活的例子。

### L-10 AI 初筛「只取首页/关键片段」的边界，以及一次真实的静默失败

追加规格 §4.3 路径 2 要求 AI 初筛只取首页/关键片段，且初筛结果不得跳过人工确认直接落盘。实现时发现两件事。

**第一件（已修，是一次真实缺陷）**：第一版实现的 `screen_dossier_doubtful` 里，`record_doubtful_screen` 的 SQL 有 10 列、6 个占位符，但传了 7 个参数——`extractor` 那一列被写死成字面量 `'dossier-skeleton-screen'`，而「谁发起的初筛」这个参数根本没用上。也就是说：**发起者没有被记录**，正好撞上「不虚构修改者」这条铁律的反面（不是虚构，是丢失）。修法是把那一列改成 `?6` 并补一条断言 `extractor` 里含发起者的测试。

**第二件（取舍）**：片段上限定为 4000 字符。追加规格只说「首页/关键片段」，没给数字。

**为什么是 4000**：一份 500 页扫描案卷整篇送出去既是分钟级延迟也是实打实费用，而初筛只需要回答「这大概是什么」；更要紧的是整篇送出去等于把整份案卷原文交出去，而判断依据一页就够。4000 字符约等于一页 A4 中文，够 AI 看到标题、案号、当事人和开头几行。

**代价**：一份材料的归属证据在第三页之后时，初筛会给 `unknown`。此时**不猜**——降级信息明说「没有原文就没有初筛」，条目保持第三类交人工。这是故意的：一个看起来有依据的错归属比一个诚实的 `unknown` 危险得多。

**同时钉住的边界**：`needs_human_confirmation` 是返回字段且恒为 `true`，测试断言它，而不是只断言界面上有个按钮。`record_doubtful_screen` 里没有任何一条 UPDATE `dossier_skeleton_items` 的语句——测试直接比对初筛前后的 `category` 与 `destination`，证明骨架一动不动。

### L-11 AI 给出的归属只接受六个既有分类之一

AI 可能在 `case_category` 里返回一个第七个分类名。命令层用 `CASE_CATEGORIES.contains()` 卡一道，不匹配就落 `unknown`。

**为什么**：骨架的六个分类是 `CASE_CATEGORIES` 常量，目录也是按它建的。AI 随口编一个第七类，我们要是接着收下，就会多出一个没有目录、没有 CHECK 约束、界面下拉里也没有的幽灵分类——然后下一次扫描按六类重新判，同一个文件换一个归属。

**代价**：AI 的原始输出被丢掉（只留 `unknown`）。`raw_value` 里仍然存着 AI 给的依据，人能看出来它本来想说什么。
