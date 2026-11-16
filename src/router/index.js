import { rememberOrigin } from '../composables/useReturnOrigin'
import { createRouter, createWebHashHistory } from 'vue-router'

const routes = [
  {
    path: '/',
    name: 'home',
    component: () => import('../modules/home/HomeView.vue'),
    meta: { title: '首页' },
  },
  {
    path: '/cases',
    name: 'cases',
    component: () => import('../modules/cases/views/CaseListView.vue'),
    meta: { title: '案件管理' },
  },
  {
    path: '/cases/:id',
    name: 'case-detail',
    component: () => import('../modules/cases/views/CaseDetailView.vue'),
    meta: { title: '案件详情' },
    props: true,
  },
  {
    path: '/cases/kanban',
    name: 'case-kanban',
    component: () => import('../modules/cases/views/KanbanView.vue'),
    meta: { title: '案件看板' },
  },
  {
    path: '/cases/network',
    name: 'case-network',
    component: () => import('../modules/cases/views/CaseNetworkView.vue'),
    meta: { title: '案件关系网络' },
  },
  {
    path: '/calendar',
    name: 'calendar',
    component: () => import('../modules/calendar/views/CalendarView.vue'),
    meta: { title: '日历' },
  },
  {
    path: '/tasks',
    name: 'tasks',
    component: () => import('../modules/tasks/views/TasksView.vue'),
    meta: { title: '任务' },
  },
  {
    path: '/projects',
    name: 'projects',
    component: () => import('../modules/projects/views/ProjectsView.vue'),
    meta: { title: '项目' },
  },
  {
    path: '/inbox',
    name: 'inbox',
    component: () => import('../modules/inbox/views/InboxView.vue'),
    meta: { title: '收件箱' },
  },
  {
    // 便签管理入口（V2 规格 §6.1）。独立小窗走 sticky.html + sticky-main.js，
    // 这里是主窗口里的列表/搜索/送入口，两者共用 ctx.sticky 同一套命令。
    path: '/sticky',
    name: 'sticky',
    component: () => import('../modules/sticky/StickyListView.vue'),
    meta: { title: '便签' },
  },
  {
    path: '/docs',
    name: 'docs',
    component: () => import('../modules/docs/views/DocWorkshopView.vue'),
    meta: { title: '文书工坊' },
  },
  {
    path: '/docs/generate',
    name: 'doc-generate',
    component: () => import('../modules/docs/views/DocumentGenView.vue'),
    meta: { title: '文书生成' },
  },
  {
    path: '/write/:caseId?',
    name: 'write',
    component: () => import('../modules/docs/views/WritingView.vue'),
    meta: { title: '写作' },
    props: true,
  },
  {
    path: '/files/:caseId?',
    name: 'files',
    component: () => import('../modules/files/views/CaseFilesView.vue'),
    meta: { title: '案件文件' },
    props: true,
  },
  {
    path: '/dossier',
    name: 'dossier',
    component: () => import('../modules/dossier/views/DossierLibraryView.vue'),
    meta: { title: '案卷资料库' },
  },
  {
    // 任务 09：文件夹拖入预整理、压缩包透视、三级归属与标准案卷核心骨架。
    // 拖入树全程只读；物理字节只落在独立的骨架根里。
    path: '/dossier/intake',
    name: 'dossier-intake',
    component: () => import('../modules/dossier/views/DossierIntakeView.vue'),
    meta: { title: '拖入整理与案卷骨架' },
  },
  {
    // M1.2：命名策略与术语表。只读渲染 + 术语核定，没有任何改名入口。
    path: '/dossier/naming',
    name: 'dossier-naming',
    component: () => import('../modules/dossier/views/DossierNamingView.vue'),
    meta: { title: '命名策略与术语表' },
  },
  {
    // M1.3：视图与投影。投影是查询不是目录，界面内切换不生成第二套物理目录树。
    path: '/dossier/projection',
    name: 'dossier-projection',
    component: () => import('../modules/dossier/views/DossierProjectionView.vue'),
    meta: { title: '视图与投影' },
  },
  {
    // M1.4：导出引擎。目标位置硬检查 + 冲突即停 + §11 状态机 + 覆盖证明。
    path: '/dossier/export',
    name: 'dossier-export',
    component: () => import('../modules/dossier/views/DossierExportView.vue'),
    meta: { title: '导出' },
  },
  {
    // M1.5：披露历史。什么时间把哪些文件的哪个版本发给了谁。只读。
    path: '/dossier/disclosure',
    name: 'dossier-disclosure',
    component: () => import('../modules/dossier/views/DossierDisclosureView.vue'),
    meta: { title: '披露历史' },
  },
  {
    // M1.7：集合级视图（§12.1）。只读 + 人对关系的裁决，没有删除入口。
    path: '/dossier/collections',
    name: 'dossier-collections',
    component: () => import('../modules/dossier/views/DossierCollectionsView.vue'),
    meta: { title: '集合级视图' },
  },
  {
    // M2.2/M2.3：版本四分离与定稿三档保护。两个计数器分开显示，
    // 回滚建模为新 revision，不可篡改与不可删除是两个独立开关。
    path: '/dossier/revisions',
    name: 'dossier-revisions',
    component: () => import('../modules/dossier/views/DossierRevisionsView.vue'),
    meta: { title: '版本与定稿保护' },
  },
  {
    // M2.4：文件类型驱动的锁。锁必须有 TTL（绝不做无超时的锁），
    // 强制解锁要理由 + 一条当事人不是持锁人的操作批次。
    path: '/dossier/locks',
    name: 'dossier-locks',
    component: () => import('../modules/dossier/views/DossierLocksView.vue'),
    meta: { title: '文件锁' },
  },
  {
    // M2.5：保留与销毁。策略只标记候选；两级授权；执行是逻辑的。
    path: '/dossier/retention',
    name: 'dossier-retention',
    component: () => import('../modules/dossier/views/DossierRetentionView.vue'),
    meta: { title: '保留与销毁' },
  },
  {
    // M2.6：变更摘要。只读两份文件，产出可签文档；不可比对要显眼。
    path: '/dossier/diff',
    name: 'dossier-diff',
    component: () => import('../modules/dossier/views/DossierDiffView.vue'),
    meta: { title: '变更摘要' },
  },
  {
    // M3.1–M3.3：远程同步。同步 = 集合差分 + 传输 + 日志，不做冲突解决；
    // 删除不传播；远程删除进隔离区；离线不是删除。
    path: '/dossier/sync',
    name: 'dossier-sync',
    component: () => import('../modules/dossier/views/DossierSyncView.vue'),
    meta: { title: '远程同步' },
  },
  {
    // M3.4：结构快照（git 式）与归档副本（append-only 式）。
    // 与远程同步分开，是因为**同步是持续镜像、备份是时间点可恢复**，
    // 合成一个界面就会有人把同步当备份用。
    path: '/dossier/snapshot',
    name: 'dossier-snapshot',
    component: () => import('../modules/dossier/views/DossierSnapshotView.vue'),
    meta: { title: '快照与备份' },
  },
  {
    path: '/sync',
    name: 'sync',
    component: () => import('../modules/sync/views/SyncStatusView.vue'),
    meta: { title: '同步状态' },
  },
  {
    path: '/dashboard',
    name: 'dashboard',
    component: () => import('../modules/dashboard/DashboardView.vue'),
    meta: { title: '数据看板' },
  },
  {
    path: '/clients',
    name: 'clients',
    component: () => import('../modules/clients/views/ClientView.vue'),
    meta: { title: '客户管理' },
  },
  {
    path: '/whiteboard/:caseId',
    name: 'whiteboard',
    component: () => import('../modules/whiteboard/views/WhiteboardView.vue'),
    meta: { title: '事实白板' },
  },
  {
    path: '/audit',
    name: 'audit',
    component: () => import('../modules/cases/views/AuditTrailView.vue'),
    meta: { title: '操作记录' },
  },
  {
    path: '/persons',
    name: 'persons',
    component: () => import('../modules/persons/views/PersonsView.vue'),
    meta: { title: '实体管理' },
  },
  {
    path: '/settings',
    name: 'settings',
    component: () => import('../modules/settings/SettingsView.vue'),
    meta: { title: '设置' },
  },
  {
    path: '/knowledge',
    name: 'knowledge',
    component: () => import('../modules/knowledge/views/KnowledgeNotebookView.vue'),
    meta: { title: '知识库' },
  },
  {
    path: '/knowledge/style-guide',
    name: 'knowledge-style-guide',
    component: () => import('../modules/knowledge/views/KnowledgeStyleGuide.vue'),
    meta: { title: '文书风格指南' },
  },
  {
    path: '/knowledge/graph',
    name: 'knowledge-graph',
    component: () => import('../modules/knowledge/views/KnowledgeGraphView.vue'),
    meta: { title: '知识图谱' },
  },
  {
    path: '/ai',
    name: 'ai',
    component: () => import('../modules/ai/views/AICompanionView.vue'),
    meta: { title: 'AI 智伴' },
  },
  {
    path: '/reminder',
    name: 'reminder',
    component: () => import('../modules/reminder/views/ReminderView.vue'),
    meta: { title: '提醒预警' },
  },
]

const router = createRouter({
  history: createWebHashHistory(),
  routes,
})

router.afterEach((to, from, failure) => { if (!failure) rememberOrigin(to, from) })

export default router
