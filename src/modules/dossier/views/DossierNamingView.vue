<!--
  命名策略与术语表（M1.2）

  设计依据：docs/DOSSIER_PLUGIN_DESIGN_2026-11-13.md §6.1–§6.5；实施计划 §6 M1.2。

  本界面的边界（与 Rust 侧一致）：
  - **只生成提案**。这里没有任何"应用改名"按钮——物理改名要走 M1.4 的
    dossier_operations 计划—确认—执行状态机。预览只是给人看的。
  - **信息保留警告必须显眼**。原名里的案号/专利号/证据编号/版本标签要丢时，
    逐条列出将丢失的片段，不许只显示"新旧名不相似"。
  - **未核定的术语不得进入文件名**。术语表里未核定的词，渲染时自动回退原词，
    并在这里明确标出来，等你核定。
  - 未知留空：没有证据的 token 就是省略，不用任何推测补齐。
-->
<script setup>
import { ref, computed, onMounted } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'

const dossier = casyContext.dossier

const policies = ref([])
const activePolicyId = ref('')
const allTerms = ref([])
const unconfirmedCount = ref(0)
const loading = ref(false)
const saving = ref(false)

/** 新术语表单。 */
const draftSource = ref('')
const draftTarget = ref('')
const draftDomain = ref('')
const draftNotes = ref('')
const confirmerName = ref('')

/** 预览：file id 手工粘贴（资料库视图里选中后带过来）。 */
const previewIds = ref('')
const previews = ref([])
const previewing = ref(false)

const activePolicy = computed(() => policies.value.find((p) => p.id === activePolicyId.value) || null)

/** 未核定的排前面，让"等你核定"的活儿一眼可见。 */
const sortedTerms = computed(() => {
  return [...allTerms.value].sort((a, b) => {
    if (a.confirmed !== b.confirmed) return a.confirmed ? 1 : -1
    return a.sourceTerm.localeCompare(b.sourceTerm, 'zh')
  })
})

function reportError(result, fallback) {
  const message = (result && result.error) || fallback
  ElMessage.error(message)
  return message
}

async function load() {
  loading.value = true
  try {
    const policyResult = await dossier.namingPolicies()
    if (!policyResult.ok) {
      reportError(policyResult, '读取命名策略失败')
      return
    }
    policies.value = policyResult.data || []
    if (!activePolicyId.value && policies.value.length > 0) {
      activePolicyId.value = policies.value[0].id
    }
    await reloadTerms()
  } catch (e) {
    // 原来是 try/finally 而没有 catch：reloadTerms 一抛就穿过 load()
    // 打到 onMounted(load) 上（那个 promise 没人接），页面停在空列表，
    // 既没有 loading 也没有原因。dossier 在插件系统就绪前是 undefined
    // 时正是这条路（const dossier = casyContext.dossier 存下 undefined）。
    reportError({ error: e instanceof Error ? e.message : '' }, '读取命名策略失败')
  } finally {
    loading.value = false
  }
}

async function reloadTerms() {
  if (!activePolicyId.value) {
    allTerms.value = []
    unconfirmedCount.value = 0
    return
  }
  try {
    const [all, pending] = await Promise.all([
      dossier.glossary(activePolicyId.value, false),
      dossier.glossary(activePolicyId.value, true),
    ])
    if (!all.ok) {
      reportError(all, '读取术语表失败')
      allTerms.value = []
    } else {
      allTerms.value = all.data || []
    }
    unconfirmedCount.value = pending.ok ? (pending.data || []).length : 0
  } catch (e) {
    allTerms.value = []
    unconfirmedCount.value = 0
    reportError({ error: e instanceof Error ? e.message : '' }, '读取术语表失败')
  }
}

async function selectPolicy(policyId) {
  activePolicyId.value = policyId
  previews.value = []
  await reloadTerms()
}

async function submitTerm() {
  if (!activePolicyId.value) {
    ElMessage.warning('请先选择策略')
    return
  }
  if (!draftSource.value.trim() || !draftTarget.value.trim()) {
    ElMessage.warning('原文词与译名都不能为空')
    return
  }
  saving.value = true
  try {
    const result = await dossier.upsertGlossaryTerm({
      policyId: activePolicyId.value,
      sourceTerm: draftSource.value.trim(),
      targetTerm: draftTarget.value.trim(),
      domain: draftDomain.value.trim() || null,
      notes: draftNotes.value.trim() || null,
    })
    if (!result.ok) {
      reportError(result, '保存术语失败')
      return
    }
    draftSource.value = ''
    draftTarget.value = ''
    draftDomain.value = ''
    draftNotes.value = ''
    ElMessage.success('已保存。未核定的术语不会进入文件名——核定后才生效。')
    await reloadTerms()
  } finally {
    saving.value = false
  }
}

async function confirmTerm(term) {
  if (!confirmerName.value.trim()) {
    ElMessage.warning('核定人不能为空：术语必须能追溯到是谁核准的')
    return
  }
  saving.value = true
  try {
    const result = await dossier.confirmGlossaryTerm(term.id, confirmerName.value.trim())
    if (!result.ok) {
      reportError(result, '核定失败')
      return
    }
    ElMessage.success(`已核定「${term.sourceTerm}」→「${term.targetTerm}」，术语表版本已升级。`)
    await reloadTerms()
  } finally {
    saving.value = false
  }
}

async function unconfirmTerm(term) {
  saving.value = true
  try {
    const result = await dossier.unconfirmGlossaryTerm(term.id)
    if (!result.ok) {
      reportError(result, '取消核定失败')
      return
    }
    ElMessage.success(`已取消核定「${term.sourceTerm}」，渲染将回退到原词。`)
    await reloadTerms()
  } finally {
    saving.value = false
  }
}

async function runPreview() {
  const ids = previewIds.value
    .split(/[\s,]+/)
    .map((value) => value.trim())
    .filter(Boolean)
  if (ids.length === 0) {
    ElMessage.warning('请先填入至少一个 file id')
    return
  }
  previewing.value = true
  try {
    const result = await dossier.previewNames(activePolicyId.value, ids)
    if (!result.ok) {
      reportError(result, '预览失败')
      return
    }
    previews.value = result.data || []
    const withLoss = (result.data || []).filter((item) => item.rendered?.lostFragments?.length).length
    if (withLoss > 0) {
      ElMessage.warning(`${withLoss} 条材料存在信息保留警告，请逐条确认后再决定是否采用。`)
    }
  } finally {
    previewing.value = false
  }
}

const FRAGMENT_KIND_LABEL = {
  case_number: '案号',
  patent_number: '专利号',
  evidence_number: '证据/附件编号',
  version_label: '版本标签',
  digit_run: '数字编号',
  cjk_token: '中文词（可能是标题或作者标记）',
}

const ISSUE_KIND_LABEL = {
  component_too_long: '分量过长',
  path_too_long: '完整路径过长',
  windows_reserved_name: 'Windows 保留名',
  control_character: '控制字符',
  trailing_dot_or_space: '尾部点/空格',
  illegal_character: '非法字符',
  not_nfc: '疑似 NFD/全角',
  case_collision: '忽略大小写碰撞',
  number_conflict: '编号冲突',
  unknown_token: '无法识别的 token',
}

const kindLabel = (kind) => FRAGMENT_KIND_LABEL[kind] || kind
const issueLabel = (kind) => ISSUE_KIND_LABEL[kind] || kind

onMounted(load)
</script>

<template>
  <div class="dossier-naming">
    <header class="dossier-header">
      <div>
        <h1>命名策略与术语表</h1>
        <p class="dossier-subtitle">
          模板 + 术语表 + 字段值 → 文件名，三步全是确定性的。本页只生成提案，
          <strong>不提供任何改名入口</strong>——物理改名走操作计划状态机。
        </p>
      </div>
      <el-button size="small" :loading="loading" @click="load">刷新</el-button>
    </header>

    <section class="dossier-panel">
      <h2>命名策略</h2>
      <div v-if="policies.length === 0" class="dossier-hint">
        暂无策略（迁移应已播种 zh / en 两套）。
      </div>
      <el-radio-group v-else v-model="activePolicyId" size="small" @change="selectPolicy">
        <el-radio-button
          v-for="policy in policies"
          :key="policy.id"
          :label="policy.id"
          :value="policy.id"
        >
          {{ policy.name }}（{{ policy.language }}）
          <span v-if="policy.isBuiltin" class="dossier-tag">内置</span>
          <span class="dossier-tag">术语表 v{{ policy.glossaryVersion }}</span>
        </el-radio-button>
      </el-radio-group>
      <dl v-if="activePolicy" class="dossier-detail dossier-templates">
        <dt>文件名模板</dt>
        <dd class="dossier-mono">{{ activePolicy.filenameTemplate }}</dd>
        <dt>目录模板</dt>
        <dd class="dossier-mono">{{ activePolicy.directoryTemplate }}</dd>
      </dl>
    </section>

    <section class="dossier-panel">
      <h2>
        术语表
        <el-tag v-if="unconfirmedCount > 0" type="warning" size="small" round>
          {{ unconfirmedCount }} 条待核定
        </el-tag>
        <el-tag v-else type="success" size="small" round>全部已核定</el-tag>
      </h2>
      <p class="dossier-hint">
        未核定的术语<strong>不进入文件名</strong>：渲染时自动回退到原词。
        核定即升级术语表版本，导出批次据此证明用的是哪一版术语。
      </p>

      <el-table :data="sortedTerms" size="small" max-height="360">
        <el-table-column prop="sourceTerm" label="原文词" width="180" />
        <el-table-column prop="targetTerm" label="译名" width="220" />
        <el-table-column prop="domain" label="领域" width="140">
          <template #default="{ row }">
            <span class="dossier-dim">{{ row.domain || '—' }}</span>
          </template>
        </el-table-column>
        <el-table-column label="状态" width="260">
          <template #default="{ row }">
            <el-tag v-if="row.confirmed" type="success" size="small">
              {{ row.confirmedBy }} · {{ row.confirmedAt }}
            </el-tag>
            <el-tag v-else type="warning" size="small">未核定</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="操作" width="150">
          <template #default="{ row }">
            <el-button
              v-if="!row.confirmed"
              type="primary"
              size="small"
              :loading="saving"
              @click="confirmTerm(row)"
            >
              核定
            </el-button>
            <el-button v-else size="small" :loading="saving" @click="unconfirmTerm(row)">
              取消核定
            </el-button>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">术语表为空。结构就绪，但不预填翻译——由你逐条核定。</span>
        </template>
      </el-table>

      <div class="dossier-new-term">
        <el-input v-model="draftSource" placeholder="原文词（规范词）" size="small" />
        <el-input v-model="draftTarget" placeholder="译名" size="small" />
        <el-input v-model="draftDomain" placeholder="领域（可空）" size="small" />
        <el-input v-model="confirmerName" placeholder="核定人（核定时必填）" size="small" />
        <el-button type="primary" size="small" :loading="saving" @click="submitTerm">
          保存术语
        </el-button>
      </div>
    </section>

    <section class="dossier-panel">
      <h2>命名预览</h2>
      <p class="dossier-hint">
        填入 file id（空格或逗号分隔），按当前策略渲染新名，并列出信息保留警告与预检问题。
      </p>
      <div class="dossier-preview-bar">
        <el-input v-model="previewIds" placeholder="file id，多个用空格或逗号分隔" size="small" />
        <el-button
          type="primary"
          size="small"
          :loading="previewing"
          :disabled="!activePolicyId"
          @click="runPreview"
        >
          预览
        </el-button>
      </div>

      <div v-for="item in previews" :key="item.fileId" class="dossier-preview-item">
        <div class="dossier-preview-head">
          <strong>{{ item.fileName || item.fileId }}</strong>
          <span class="dossier-dim">{{ item.relativePath || '' }}</span>
        </div>
        <el-alert
          v-if="item.error"
          :title="item.error"
          type="error"
          show-icon
          :closable="false"
          class="dossier-alert"
        />
        <template v-else-if="item.rendered">
          <p class="dossier-mono dossier-new-name">
            {{ item.rendered.directory || '（无目录）' }}/{{ item.rendered.filename }}
          </p>

          <p v-if="item.rendered.tokensOmitted.length" class="dossier-hint">
            省略的无证据 token：{{ item.rendered.tokensOmitted.join('、') }}（未知留空，不推测补齐）
          </p>
          <p v-if="item.rendered.glossaryFallbacks.length" class="dossier-hint">
            术语未核定、回退原词：{{ item.rendered.glossaryFallbacks.join('、') }}
          </p>

          <el-alert
            v-if="item.rendered.numberConflicts.length"
            type="error"
            :closable="false"
            show-icon
            class="dossier-alert"
          >
            <strong>编号冲突——已保留原名，不静默纠正任何一边：</strong>
            <ul class="dossier-warn-list">
              <li v-for="(issue, index) in item.rendered.numberConflicts" :key="`c${index}`">
                {{ issue.detail }}
              </li>
            </ul>
          </el-alert>

          <el-alert
            v-if="item.rendered.lostFragments.length"
            type="warning"
            :closable="false"
            show-icon
            class="dossier-alert"
          >
            <strong>信息保留警告——以下片段未进入新名：</strong>
            <ul class="dossier-warn-list">
              <li v-for="(fragment, index) in item.rendered.lostFragments" :key="`f${index}`">
                <el-tag size="small" type="warning">{{ kindLabel(fragment.kind) }}</el-tag>
                <span class="dossier-mono">{{ fragment.fragment }}</span>
                <span class="dossier-dim">{{ fragment.reason }}</span>
              </li>
            </ul>
          </el-alert>

          <el-alert
            v-if="item.rendered.issues.length"
            type="warning"
            :closable="false"
            show-icon
            class="dossier-alert"
          >
            <strong>预检问题：</strong>
            <ul class="dossier-warn-list">
              <li v-for="(issue, index) in item.rendered.issues" :key="`i${index}`">
                <el-tag size="small" :type="issue.severity === 'error' ? 'danger' : 'warning'">
                  {{ issueLabel(issue.kind) }}
                </el-tag>
                <span class="dossier-dim">{{ issue.detail }}</span>
              </li>
            </ul>
          </el-alert>
        </template>
      </div>

      <el-empty
        v-if="previews.length === 0 && !previewing"
        description="还没有预览。填入 file id 后点预览——预览只生成提案，不会改任何文件名。"
        :image-size="60"
      />
    </section>
  </div>
</template>

<style scoped>
.dossier-naming {
  display: flex;
  flex-direction: column;
  gap: 12px;
  padding: 12px;
  overflow: auto;
}

.dossier-header h1 {
  margin: 0 0 4px;
  font-size: 18px;
}

.dossier-dim {
  opacity: 0.65;
  font-size: 12px;
}

.dossier-tag {
  margin-left: 4px;
  font-size: 11px;
  opacity: 0.7;
}

.dossier-templates {
  margin-top: 10px;
}

.dossier-new-term {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 10px;
}

.dossier-new-term .el-input {
  flex: 1 1 160px;
}

/* 修前没有 flex-wrap。这一行是"原名 → 新名"的预览 chips，术语一长（含案号 +
   专利号 + 证据编号 + 版本标签）就会横向溢出，而 .dossier-templates 在窄窗下
   本来就只有一列。 */
.dossier-preview-bar {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin: 8px 0;
}

/* 修前 border-top: 1px solid var(--el-border-color-lighter, #e4e7ed)：
   --el-border-color-lighter 在本仓库**没有**被重映射（只重映射了
   --el-border-color / --el-border-color-light 系列的一部分），
   所以这个回退值 #e4e7ed 在暗色主题下是一条近白分割线。 */
.dossier-preview-item {
  padding: 8px 0;
  border-top: 1px solid var(--c-border);
}

.dossier-preview-head {
  display: flex;
  align-items: baseline;
  gap: 8px;
  font-size: 13px;
}

.dossier-new-name {
  margin: 6px 0;
  word-break: break-all;
}

.dossier-alert {
  margin-top: 6px;
}

.dossier-warn-list {
  margin: 6px 0 0;
  padding-left: 18px;
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: 12px;
}

.dossier-warn-list li {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
}
</style>
