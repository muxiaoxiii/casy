<script setup>
import { ref, onMounted, computed } from 'vue'
import { useRouter } from 'vue-router'
import { casyContext } from '../../../core/plugin/context'
import { Connection } from '../../../shared/icons'
import EmptyState from '../../../shared/components/EmptyState.vue'
import CaseViewSwitcher from '../components/CaseViewSwitcher.vue'
import { ElMessage } from 'element-plus'

const router = useRouter()
const loading = ref(false)
const loadError = ref('')
const activeGroups = ref(['same_patent', 'same_party', 'appeal_of', 'cross_reference'])
const cases = ref([])
const relations = ref([])
const selectedCaseId = ref(null)

// 关系类型映射
const relationTypeMap = {
  same_patent: { label: '同专利', color: '#409eff' },
  same_party: { label: '同客户', color: '#67c23a' },
  appeal_of: { label: '审级关联', color: '#e6a23c' },
  cross_reference: { label: '交叉引用', color: '#909399' },
}

// 加载所有案件
async function loadCases() {
  const result = await casyContext.cases.listAll()
  if (result.ok) {
    cases.value = result.data || []
  }
  else throw new Error(result.error || '案件加载失败')
}

// 加载所有关系
async function loadAllRelations() {
  const allRelations = []
  for (const c of cases.value) {
    const result = await casyContext.cases.relations(c.id)
    if (!result.ok) throw new Error(result.error || '案件关系加载失败')
    if (result.ok) {
      for (const rel of result.data) {
        // 避免重复（双向关系只记录一次）
        const key = [rel.caseId, c.id].sort().join('-')
        if (!allRelations.find(r => r._key === key)) {
          allRelations.push({
            ...rel,
            _key: key,
            sourceCaseId: c.id,
            targetCaseId: rel.caseId,
          })
        }
      }
    }
  }
  relations.value = allRelations
}

// 按关系类型分组的关系
const groupedRelations = computed(() => {
  const groups = {}
  for (const [type, config] of Object.entries(relationTypeMap)) {
    groups[type] = {
      ...config,
      relations: relations.value.filter(r => r.relationType === type),
    }
  }
  return groups
})

// 获取案件信息
function getCaseById(caseId) {
  return cases.value.find(c => c.id === caseId)
}

// 获取关联案件列表
const relatedCases = computed(() => {
  if (!selectedCaseId.value) return []

  const caseRelations = relations.value.filter(
    r => r.sourceCaseId === selectedCaseId.value || r.targetCaseId === selectedCaseId.value
  )

  return caseRelations.map(r => {
    const relatedId = r.sourceCaseId === selectedCaseId.value ? r.targetCaseId : r.sourceCaseId
    const relatedCase = getCaseById(relatedId)
    return {
      ...r,
      relatedCase,
    }
  }).filter(r => r.relatedCase)
})

// 跳转到案件详情
function goToCase(caseId) {
  router.push(`/cases/${caseId}`)
}

// 选择案件
function selectCase(caseId) {
  selectedCaseId.value = selectedCaseId.value === caseId ? null : caseId
}

async function reload() {
  if (loading.value) return
  loading.value = true
  loadError.value = ''
  try { await loadCases(); await loadAllRelations() }
  catch (e) { loadError.value = String(e) }
  finally { loading.value = false }
}
onMounted(reload)

</script>

<template>
  <div class="case-network-view">
    <el-card v-loading="loading">
      <template #header>
        <div class="ui-row ui-row--between card-header">
          <strong>案件关系网络</strong>
          <div class="ui-row" style="gap:8px">
            <!-- 与列表页/看板页共用同一个切换器，三个视图互相可达 -->
            <CaseViewSwitcher />
            <el-button size="small" :loading="loading" @click="reload">刷新</el-button>
          </div>
        </div>
      </template>

      <el-alert v-if="loadError" :title="loadError" type="error" :closable="false"><el-button text @click="reload">重试</el-button></el-alert>
      <EmptyState v-else-if="!loading && cases.length === 0" type="cases" title="暂无案件数据" hide-action />

      <template v-else>
        <!-- 关系统计 -->
        <div class="relation-stats">
          <el-row :gutter="16">
            <el-col :span="6" v-for="(group, type) in groupedRelations" :key="type">
              <el-card class="stat-card" shadow="hover" :style="{ borderLeft: `4px solid ${group.color}` }">
                <div class="ui-row stat-content" style="gap:12px">
                  <span class="stat-icon"><el-icon><Connection /></el-icon></span>
                  <div class="stat-info">
                    <div class="stat-label">{{ group.label }}</div>
                    <div class="stat-value">{{ group.relations.length }}</div>
                  </div>
                </div>
              </el-card>
            </el-col>
          </el-row>
        </div>

        <!-- 关系网络列表 -->
        <div class="relation-groups">
          <el-collapse v-model="activeGroups">
            <el-collapse-item
              v-for="(group, type) in groupedRelations"
              :key="type"
              :name="type"
              :title="`${group.label} (${group.relations.length})`"
            >
              <EmptyState v-if="group.relations.length === 0" type="custom" compact hide-action title="暂无此类关系" />

              <div v-else class="ui-col relation-list" style="gap:12px">
                <div
                  v-for="rel in group.relations"
                  :key="rel._key"
                  class="ui-row ui-row--between relation-item"
                >
                  <div class="ui-row relation-cases" style="gap:12px">
                    <!-- 修前 el-tag 渲染成 <span>，挂着 @click 但没有 role/tabindex/
                         keydown——选中一个案件只能靠鼠标。 -->
                    <el-tag
                      class="case-tag"
                      effect="plain"
                      role="button"
                      :tabindex="0"
                      :aria-label="`选中案件 ${getCaseById(rel.sourceCaseId)?.caseName || '未知'}`"
                      @click="selectCase(rel.sourceCaseId)"
                      @keydown.enter.prevent="selectCase(rel.sourceCaseId)"
                      @keydown.space.prevent="selectCase(rel.sourceCaseId)"
                      :type="selectedCaseId === rel.sourceCaseId ? 'primary' : ''"
                    >
                      {{ getCaseById(rel.sourceCaseId)?.caseName || '未知案件' }}
                    </el-tag>

                    <el-icon class="relation-arrow" :style="{ color: group.color }">
                      <Connection />
                    </el-icon>

                    <el-tag
                      class="case-tag"
                      effect="plain"
                      role="button"
                      :tabindex="0"
                      :aria-label="`选中案件 ${getCaseById(rel.targetCaseId)?.caseName || '未知'}`"
                      @click="selectCase(rel.targetCaseId)"
                      @keydown.enter.prevent="selectCase(rel.targetCaseId)"
                      @keydown.space.prevent="selectCase(rel.targetCaseId)"
                      :type="selectedCaseId === rel.targetCaseId ? 'primary' : ''"
                    >
                      {{ getCaseById(rel.targetCaseId)?.caseName || '未知案件' }}
                    </el-tag>
                  </div>

                  <div v-if="rel.label" class="relation-label">
                    <!-- 修前 style="color: white"：group.color 是 relationTypeMap 里的
                         hex（#409eff / #67c23a / #e6a23c / #909399），写死白字在
                         #e6a23c（琥珀）上只有约 1.9:1，读不清。
                         改用 el-tag 的 color 属性（EP 自己会按亮度挑字色）。 -->
                    <el-tag size="small" :color="group.color">
                      {{ rel.label }}
                    </el-tag>
                  </div>
                </div>
              </div>
            </el-collapse-item>
          </el-collapse>
        </div>

        <!-- 选中案件的关联详情 -->
        <el-card v-if="selectedCaseId" class="selected-case-card" style="margin-top: 20px">
          <template #header>
            <div class="ui-row ui-row--between card-header">
              <strong>📌 选中案件关联详情</strong>
              <el-button size="small" @click="selectedCaseId = null">取消选择</el-button>
            </div>
          </template>

          <el-descriptions :column="2" border size="small">
            <el-descriptions-item label="案件名称">
              {{ getCaseById(selectedCaseId)?.caseName }}
            </el-descriptions-item>
            <el-descriptions-item label="案号">
              {{ getCaseById(selectedCaseId)?.caseNo || '-' }}
            </el-descriptions-item>
            <el-descriptions-item label="客户">
              {{ getCaseById(selectedCaseId)?.clientName }}
            </el-descriptions-item>
            <el-descriptions-item label="状态">
              <el-tag :type="getCaseById(selectedCaseId)?.caseStatus === '已完结' ? 'success' : 'warning'" size="small">
                {{ getCaseById(selectedCaseId)?.caseStatus || '未知' }}
              </el-tag>
            </el-descriptions-item>
          </el-descriptions>

          <div class="related-cases-list" style="margin-top: 16px">
            <h4>关联案件 ({{ relatedCases.length }})</h4>
            <el-table :data="relatedCases" size="small" stripe>
              <el-table-column label="案件名称" min-width="200">
                <template #default="{ row }">
                  <el-link type="primary" @click="goToCase(row.relatedCase.id)">
                    {{ row.relatedCase.caseName }}
                  </el-link>
                </template>
              </el-table-column>
              <el-table-column label="案号" prop="relatedCase.caseNo" width="180" />
              <el-table-column label="关系类型" width="120">
                <template #default="{ row }">
                  <el-tag size="small" :color="relationTypeMap[row.relationType]?.color">
                    {{ relationTypeMap[row.relationType]?.label || row.relationType }}
                  </el-tag>
                </template>
              </el-table-column>
              <el-table-column label="操作" width="100">
                <template #default="{ row }">
                  <el-button size="small" type="primary" link @click="goToCase(row.relatedCase.id)">
                    查看详情
                  </el-button>
                </template>
              </el-table-column>
            </el-table>
          </div>
        </el-card>
      </template>
    </el-card>
  </div>
</template>

<style scoped>
.case-network-view {
  max-width: 1200px;
}

.relation-stats {
  margin-bottom: 24px;
}

.stat-card {
  cursor: pointer;
  /* 修前 transition: all：el-card 上有 padding/border-radius，all 会把
     width/height 一起插值，四张统计卡同时动时整行会抖。 */
  transition: transform var(--motion-slow) var(--ease-out), box-shadow var(--motion-slow) var(--ease-out);
}

.stat-card:hover {
  transform: translateY(-2px);
}


.stat-icon {
  font-size: 24px;
}

.stat-info {
  flex: 1;
}

.stat-label {
  font-size: 12px;
  color: var(--gray-400);
}

.stat-value {
  font-size: 20px;
  font-weight: bold;
  /* 修前 #303133：暗色主题下四张统计卡上的数字是深灰压深底。 */
  color: var(--c-text);
}

.relation-groups {
  margin-top: 16px;
}


.relation-item {
  padding: 12px;
  background: var(--gray-50);
  border-radius: 8px;
  transition: background var(--motion-slow) var(--ease-out);
}

/* 修前 background:#ecf5ff——接近纯白的悬停带。.relation-item 自己没有 color，
   里面的 el-tag effect="plain" 用的是主题的浅色字，暗色主题下一行变白、
   字还是浅色，直接读不了。 */
.relation-item:hover {
  background: var(--c-bg-hover);
}


.case-tag {
  cursor: pointer;
  transition: transform var(--motion-slow) var(--ease-out), background var(--motion-slow) var(--ease-out);
  /* 修前没有 max-width：一个长案名会把整条 ui-row--between 撑开，
     关系列表横向溢出。 */
  max-width: 280px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.case-tag:hover {
  transform: scale(1.05);
}

.relation-arrow {
  font-size: 18px;
}

.relation-label {
  margin-left: 12px;
}

.selected-case-card {
  /* 修前 #409eff 是 Element Plus 默认蓝，不跟主题走；别处都用 --c-primary。 */
  border-top: 3px solid var(--c-primary);
}

.related-cases-list h4 {
  margin: 0 0 12px 0;
  color: var(--c-text);
}
</style>
