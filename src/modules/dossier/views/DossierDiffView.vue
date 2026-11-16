<!--
  M2.6 变更摘要。

  设计依据：实施计划 §7 M2.6；外部参照 FrameMaker 双文档 diff
  （composite 改痕 vs summary 可签）与 Word 法律 blackline（结果落在第三份新文档，
  原件不动）。

  这个界面要守住四件事：
  1. **comparable = false 必须显眼**。扫描件 / 不支持的类型 / 文件不在，
     结果不是"空的差异"，而是一份写着"没法比"的说明。空的差异列表
     会被人读成"两份相同"。
  2. **两份文件都不动**。这个界面只读，输出是一份新文档。
  3. **可签**。rendered 字段由后端一并算好，界面原样展示——
     数据和文档不可能漂移。
  4. **模式要说清差别**。composite = 逐行改痕；summary = 分类汇总，适合签字。
-->
<script setup>
import { ref, onMounted } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'

const dossier = casyContext.dossier

const MODES = [
  {
    value: 'composite',
    label: 'composite 改痕',
    hint: '逐行对比，标出插入与删除。适合看清到底改了什么。',
  },
  {
    value: 'summary',
    label: 'summary 汇总',
    hint: '按元素类型（标题/列表/表格/空行）汇总改动量。适合签字。',
  },
]

const baselinePath = ref('')
const targetPath = ref('')
const mode = ref('summary')
const result = ref(null)
const loading = ref(false)
const error = ref('')

const CLASS_LABELS = {
  heading: '标题',
  listItem: '列表项',
  tableRow: '表格行',
  blank: '空行',
  other: '其他',
}

function classLabel(value) {
  return CLASS_LABELS[value] || value || '其他'
}

async function run() {
  if (!baselinePath.value.trim() || !targetPath.value.trim()) {
    ElMessage.warning('两条路径都要填')
    return
  }
  loading.value = true
  error.value = ''
  result.value = null
  try {
    const res = await dossier.diffFiles(
      mode.value,
      baselinePath.value.trim(),
      targetPath.value.trim(),
    )
    if (!res.ok) {
      error.value = res.error || '对比失败'
      ElMessage.error(error.value)
      return
    }
    result.value = res.data
    if (!result.value.comparable) {
      // 不是"没差异"，是"没法比"。这句话必须出现在最上面。
      ElMessage.warning('这份对比没法比——请看降级说明，不要从空的差异列表里读出「两份相同」。')
    } else {
      ElMessage.success('对比完成。')
    }
  } finally {
    loading.value = false
  }
}

function copyRendered() {
  if (!result.value?.rendered) return
  navigator.clipboard
    ?.writeText(result.value.rendered)
    .then(() => ElMessage.success('已复制到剪贴板。'))
    .catch(() => ElMessage.error('复制失败，请手动选中文本。'))
}

onMounted(() => {
  // 模式默认 summary：能签字的那份才是这个界面的主要产物。
})
</script>

<template>
  <div class="dossier-diff">
    <header class="dossier-header">
      <div>
        <h1>变更摘要</h1>
        <p class="dossier-subtitle">
          <strong>两份文件都不动。</strong>这里只读，输出是一份新文档。
          扫描件和不支持的类型会变成明确的降级说明——不是一份看起来正常的空差异。
        </p>
      </div>
    </header>

    <section class="dossier-panel">
      <div class="dossier-spec-bar">
        <el-input
          v-model="baselinePath"
          size="small"
          style="width: 320px"
          placeholder="基线文件绝对路径（较早那份）"
        />
        <span class="dossier-arrow">→</span>
        <el-input
          v-model="targetPath"
          size="small"
          style="width: 320px"
          placeholder="目标文件绝对路径（较新那份）"
        />
      </div>
      <div class="dossier-spec-bar">
        <el-radio-group v-model="mode" size="small">
          <el-radio-button
            v-for="m in MODES"
            :key="m.value"
            :label="m.value"
            :value="m.value"
          >
            {{ m.label }}
          </el-radio-button>
        </el-radio-group>
        <el-button size="small" type="primary" :loading="loading" @click="run">对比</el-button>
        <span class="dossier-hint">{{ MODES.find((m) => m.value === mode)?.hint }}</span>
      </div>
      <p class="dossier-hint">
        支持：纯文本、markdown、docx（取正文文本）、pdf（取文本层）。
        扫描版 pdf 取不到文本层时会明确说"这是扫描件"，不会给出一份空的差异。
      </p>
    </section>

    <el-alert
      v-if="error"
      type="error"
      :closable="false"
      show-icon
      title="对比失败"
      class="dossier-alert"
    >
      {{ error }}
    </el-alert>

    <template v-if="result">
      <!-- comparable = false 的横幅。放在结果最上面，不放在角落里。 -->
      <el-alert
        v-if="!result.comparable"
        type="error"
        :closable="false"
        show-icon
        title="这份对比没法比"
        class="dossier-alert dossier-loud"
      >
        <div>下面<strong>不是</strong>「两份相同」的结论。差异为空是因为没能读出可比对的文本。</div>
        <div v-for="(reason, index) in result.degradations" :key="index" class="dossier-degrade">
          {{ reason }}
        </div>
      </el-alert>

      <section class="dossier-panel">
        <div class="dossier-result-head">
          <h2>
            {{ result.baselineLabel }} → {{ result.targetLabel }}
          </h2>
          <el-tag size="small" :type="result.comparable ? 'success' : 'danger'">
            {{ result.comparable ? '可比对' : '不可比对' }}
          </el-tag>
          <el-button size="small" @click="copyRendered">复制文档</el-button>
        </div>

        <div class="dossier-stats">
          <el-tag size="small">模式 {{ result.mode }}</el-tag>
          <el-tag size="small" type="info">未变 {{ result.totals.equalLines }} 行</el-tag>
          <el-tag size="small" type="success">新增 {{ result.totals.insertedLines }} 行</el-tag>
          <el-tag size="small" type="danger">删除 {{ result.totals.deletedLines }} 行</el-tag>
          <el-tag size="small" type="warning">改动块 {{ result.totals.changeBlocks }}</el-tag>
        </div>

        <div v-if="result.degradations?.length" class="dossier-hint dossier-degrade">
          <div v-for="(reason, index) in result.degradations" :key="index">⚠ {{ reason }}</div>
        </div>

        <div v-if="result.byClass?.length" class="dossier-classes">
          <h3>按元素类型</h3>
          <el-table :data="result.byClass" size="small" max-height="220">
            <el-table-column label="类型" width="110">
              <template #default="{ row }">{{ classLabel(row.class) }}</template>
            </el-table-column>
            <el-table-column prop="total" label="总行数" width="100" />
            <el-table-column prop="changed" label="改动行" width="100" />
            <el-table-column label="占比" min-width="140">
              <template #default="{ row }">
                <el-progress
                  :percentage="row.total ? Math.round((row.changed / row.total) * 100) : 0"
                  :stroke-width="10"
                  :show-text="false"
                  style="max-width: 120px"
                />
                <span class="dossier-dim">
                  {{ row.total ? Math.round((row.changed / row.total) * 100) : 0 }}%
                </span>
              </template>
            </el-table-column>
          </el-table>
        </div>

        <div v-if="result.ops?.length" class="dossier-ops">
          <h3>逐行改动（最多 500 条，完整的看导出的变更摘要文档）</h3>
          <div
            v-for="(op, index) in result.ops.slice(0, 500)"
            :key="index"
            :class="['dossier-op', `dossier-op-${op.kind}`]"
          >
            <span class="dossier-op-mark">
              {{
                op.kind === 'insert'
                  ? '+'
                  : op.kind === 'delete'
                    ? '-'
                    : ' '
              }}
            </span>
            <span class="dossier-op-lines">
              {{ op.oldLine ?? '·' }} → {{ op.newLine ?? '·' }}
            </span>
            <span class="dossier-op-text">{{ op.text }}</span>
          </div>
        </div>
      </section>

      <section class="dossier-panel">
        <h2>可签文档</h2>
        <p class="dossier-hint">
          这段文字由后端随数据一起生成，界面原样展示——数据和文档不可能各说各话。
        </p>
        <pre class="dossier-rendered">{{ result.rendered }}</pre>
      </section>
    </template>
  </div>
</template>

<style scoped>
.dossier-diff {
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

.dossier-panel h2 {
  margin: 0 0 8px;
  font-size: 15px;
}

.dossier-panel h3 {
  margin: 12px 0 6px;
  font-size: 13px;
}

.dossier-spec-bar {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
  margin-bottom: 8px;
}

.dossier-arrow {
  opacity: 0.6;
}

.dossier-alert {
  margin-bottom: 4px;
}

.dossier-loud {
  border-width: 2px;
}

.dossier-degrade {
  font-size: 12px;
  line-height: 1.6;
}

.dossier-dim {
  opacity: 0.65;
  font-size: 12px;
}

.dossier-hint {
  display: block;
  margin: 4px 0 0;
  font-size: 12px;
  opacity: 0.75;
}

.dossier-stats {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.dossier-result-head {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
}

.dossier-classes {
  margin-top: 12px;
}

.dossier-ops {
  margin-top: 12px;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 12px;
}

.dossier-op {
  display: flex;
  gap: 8px;
  padding: 1px 6px;
  white-space: pre-wrap;
  word-break: break-all;
}

/* 修前用 var(--el-color-success-light-9) / var(--el-color-danger-light-9)。
   theme.css 重映射了 --el-color-{success,warning,danger,info}（:151-154/:572-575）、
   --el-color-primary-light-3..9（:144-148/:566-570）和 --el-{bg,fill,border}-*
   （:162-175/:581-593），**唯独没有这两个**。于是它们落到 Element Plus 的
   默认值 #f0f9eb / #fef0f0，而 .dossier-op 链条不设 color，继承
   body 的 var(--c-text)。三套暗色主题下的实测对比度：
     dark           #F5F7FA on #f0f9eb → 1.01 : 1
     docket-dark    #e7edf5 on #f0f9eb → 1.02 : 1
     solarized-dark #EEE8D5 on #fef0f0 → 0.90 : 1（背景比文字还亮）
   也就是说 composite 模式的**全部核心内容**（+/- 标记、行号、正文）
   在三套暗色主题下一起消失，而上面的统计标签用的是有重映射的
   el-tag type="success"/"danger"，于是"统计说有、列表说无"。
   换成 9 套主题全定义的语义令牌。 */
.dossier-op-insert {
  background: var(--c-success-light);
}

.dossier-op-delete {
  background: var(--c-danger-light);
}

.dossier-op-mark {
  width: 10px;
  font-weight: 700;
}

.dossier-op-lines {
  width: 80px;
  opacity: 0.6;
}

.dossier-op-text {
  flex: 1;
}

.dossier-rendered {
  max-height: 460px;
  margin: 0;
  padding: 10px;
  overflow: auto;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
  background: var(--el-fill-color-light);
  border-radius: 4px;
}
</style>
