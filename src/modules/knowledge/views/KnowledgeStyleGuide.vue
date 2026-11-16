<script setup>
import { ref, onMounted, onBeforeUnmount, computed } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import EmptyState from '../../../shared/components/EmptyState.vue'

const loading = ref(false)
/** 请求序号：卸载时 ++ 让在飞的那次白跑，过期响应不许覆盖新响应 */
let loadSeq = 0
const loadError = ref('')
const knowledgeList = ref([])
const activeStyle = ref('complaint')

// 5 种文书风格定义（视觉克制：无 emoji，颜色用现有语义色）。
// 修前五颗色值是 Element Plus 默认色（#409eff/#67c23a/#e6a23c/#f56c6c/#909399），
// 与 8 套主题的主色完全无关——换成主题的 5 个语义 token，暗色主题下才跟得上。
// 注意：JS 里不能写 color + '20' 去拼 CSS 变量的透明度（那只会得到
// "var(--c-primary)20" 这种非法值），所以下面 el-tag 的边框改用 currentColor。
const styles = [
  {
    key: 'complaint',
    label: '起诉状',
    color: 'var(--c-primary)',
    features: [
      '诉讼请求明确、具体、可执行',
      '事实陈述简洁，按时间线组织',
      '法条引用精准，与诉求一一对应',
      '证据清单与事实陈述相互印证',
    ],
    scenarios: ['民事起诉', '行政起诉', '知识产权侵权诉讼'],
  },
  {
    key: 'defense_brief',
    label: '代理词',
    color: 'var(--c-success)',
    features: [
      '论证层次清晰，分点论述',
      '证据引用规范，标注证据编号',
      '反驳有力，针对对方主张逐项回应',
      '法律适用准确，结合案情解释法条',
    ],
    scenarios: ['庭审代理意见', '书面辩论意见', '庭后代理词'],
  },
  {
    key: 'legal_opinion',
    label: '法律意见',
    color: 'var(--c-warning)',
    features: [
      '结论先行，开门见山',
      '风险分析全面，按可能性分级',
      '建议具体可操作',
      '引用法律依据充分',
    ],
    scenarios: ['客户法律咨询', '内部案件分析', '交易法律尽调'],
  },
  {
    key: 'lawyer_letter',
    label: '律师函',
    color: 'var(--c-danger)',
    features: [
      '立场明确，不回避核心问题',
      '期限警告清晰，给出合理期限',
      '法律依据充分，引用具体法条',
      '措辞专业但保持礼貌克制',
    ],
    scenarios: ['侵权警告函', '催告函', '停止侵权通知', '律师声明'],
  },
  {
    key: 'reply_brief',
    label: '答辩状',
    color: 'var(--c-text-secondary)',
    features: [
      '逐项反驳对方诉讼请求',
      '证据清单完整，标注三性意见',
      '时效抗辩等程序性抗辩优先',
      '事实认定争议逐点澄清',
    ],
    scenarios: ['民事答辩', '行政答辩', '反诉答辩'],
  },
]

const currentStyle = computed(() => styles.find(s => s.key === activeStyle.value))

// 修前是 `item.category === activeStyle.value`。这两个词汇集根本不相交：
// activeStyle 的取值是文书类型（complaint / defense_brief / legal_opinion /
// lawyer_letter / reply_brief，与 WritingView 的文书类型下拉同一套），
// 而 knowledge_items.category 的全集是 6 个职能分类
// （KnowledgeView.vue:42-49 / useKnowledgeCapture.js:29-36 /
//  KnowledgeNotebookView.vue:150-159：inspiration / method / reference /
//  question / experience / log）。后端 v23 起 category 已是自由文本、
// 没有 CHECK（src-tauri/src/db/schema.rs:481，注释"分类由应用层演进"），
// 但 src/ 下没有任何一处会把 category 写成这五个文书类型。
// → 五个页签下的"知识条目"列表**恒定**显示空态，一条都不会出现。
//
// 改成按标题 / 标签 / 正文匹配风格名：用户在知识库里建过
// "起诉状写作要点"、或给条目打了"起诉状"标签，它就真的出现在
// "起诉状"页签下。知识条目与文书风格之间本来就没有字段级关联，
// 这是唯一诚实的筛选口径。
const filteredKnowledge = computed(() => {
  const style = currentStyle.value
  if (!style) return []
  const needles = [style.label, style.key].filter(Boolean)
  return knowledgeList.value.filter((item) => {
    const haystack = `${item?.title || ''} ${item?.tags || ''} ${item?.content || ''}`
    return needles.some((needle) => haystack.includes(needle))
  })
})

async function loadKnowledge() {
  const request = ++loadSeq
  loading.value = true
  try {
    const result = await casyContext.knowledge.list({ filter: {} })
    if (request !== loadSeq) return
    // 失败必须和"库是空的"分开：原来没有 else，读取失败时五个页签全都显示
    // "暂无X风格的知识条目"外加一句"去建几条吧"——用户完全看不出是接口挂了。
    if (result.ok) {
      knowledgeList.value = result.data
      loadError.value = ''
    } else {
      knowledgeList.value = []
      loadError.value = result.error || '知识条目读取失败'
    }
  } catch (e) {
    // 修前这里没有 try/catch：插件系统还没初始化完时 casyContext.knowledge 是
    // undefined（Proxy 对缺失服务返回 undefined，不抛），这句抛 TypeError
    // → loading 永真，而错误提示要等 loadError 才渲染。
    if (request !== loadSeq) return
    knowledgeList.value = []
    loadError.value = e instanceof Error ? e.message : '知识条目读取失败'
  } finally {
    if (request === loadSeq) loading.value = false
  }
}

function selectStyle(key) {
  activeStyle.value = key
}

function truncate(text, max) {
  if (!text) return ''
  return text.length > max ? text.substring(0, max) + '...' : text
}

function formatDate(dateStr) {
  if (!dateStr) return '-'
  return dateStr.replace('T', ' ').substring(0, 10)
}

onMounted(() => {
  loadKnowledge()
})
onBeforeUnmount(() => { loadSeq++ })
</script>

<template>
  <div class="style-guide-page">
    <div class="style-guide-header">
      <h2>文书风格指南</h2>
      <p class="subtitle">每种文书风格的特征描述与知识条目库</p>
    </div>

    <div class="style-guide-body" v-loading="loading">
      <el-alert v-if="loadError" :title="loadError" type="error" :closable="false" class="style-guide-error"><el-button text @click="loadKnowledge">重试</el-button></el-alert>
      <!-- 左侧风格列表 -->
      <div class="style-nav">
        <!-- 修前是裸 <div> 挂 @click：没有 role/tabindex/@keydown，
             Tab 永远聚焦不到这五颗风格页签，回车/空格也切不了——
             而这个左侧列表是本视图唯一的风格切换入口。 -->
        <div
          v-for="style in styles"
          :key="style.key"
          class="style-nav-item"
          :class="{ active: activeStyle === style.key }"
          role="button"
          :tabindex="0"
          :aria-current="activeStyle === style.key ? 'true' : undefined"
          :aria-label="`${style.label}风格`"
          @click="selectStyle(style.key)"
          @keydown.enter.prevent="selectStyle(style.key)"
          @keydown.space.prevent="selectStyle(style.key)"
        >
          <span class="style-dot" :style="{ backgroundColor: style.color }" />
          <span class="style-label">{{ style.label }}</span>
          <el-badge
            :value="knowledgeList.filter(k => k.category === style.key).length"
            :max="99"
            class="style-count"
          />
        </div>
      </div>

      <!-- 右侧详情 -->
      <div class="style-detail" v-if="currentStyle">
        <el-card shadow="never">
          <template #header>
            <div class="detail-title" :style="{ borderLeftColor: currentStyle.color }">
              <h3>{{ currentStyle.label }}</h3>
            </div>
          </template>

          <!-- 特征描述 -->
          <div class="section">
            <h4>风格特征</h4>
            <ul class="feature-list">
              <li v-for="(feat, idx) in currentStyle.features" :key="idx">
                {{ feat }}
              </li>
            </ul>
          </div>

          <!-- 适用场景 -->
          <div class="section">
            <h4>适用场景</h4>
            <div class="scenario-tags">
              <!-- 修前 `:color="currentStyle.color + '20'"`。当 color 还是
                   hex 字面量时这拼出 "#409eff20"（8 位 hex 带透明度），能用；
                   换成 var(--c-primary) 之后拼出来是 "var(--c-primary)20"，
                   不是合法颜色，el-tag 的背景会整个失效。
                   透明度一律用 color-mix 表达。边框跟字色走 currentColor。 -->
              <el-tag
                v-for="scene in currentStyle.scenarios"
                :key="scene"
                size="default"
                :style="{
                  background: `color-mix(in srgb, ${currentStyle.color} 14%, transparent)`,
                  color: currentStyle.color,
                  borderColor: 'currentColor',
                }"
              >
                {{ scene }}
              </el-tag>
            </div>
          </div>

          <!-- 该风格下的知识条目 -->
          <div class="section">
            <h4>知识条目（{{ filteredKnowledge.length }}）</h4>
            <div v-if="filteredKnowledge.length === 0" class="empty-hint">
              <!-- 修前的文案让用户"在编辑器中选中文本，右键选择『标注：X风格』"。
                   全仓库 grep "标注" 没有任何编辑器右键菜单提供这个动作，
                   用户按提示去右键，找不到该入口——这个分区等于无法被填充。
                   改成说清楚真实的路径：知识库按职能分类管，标题/标签带上
                   风格名就会出现在这里。 -->
              <EmptyState type="custom" compact hide-action
                :title="`暂无${currentStyle.label}风格的知识条目`"
                :description="`知识条目按职能分类（灵感 / 方法 / 参考 / 问题 / 经验 / 日志）管理，不与文书风格直接关联。在知识库新建条目，让标题或标签带上「${currentStyle.label}」，它就会出现在这里。`" />
            </div>
            <div v-else class="knowledge-cards ui-col">
              <div
                v-for="item in filteredKnowledge"
                :key="item.id"
                class="knowledge-card"
              >
                <div class="card-title">{{ item.title }}</div>
                <div class="card-content">{{ truncate(item.content, 120) }}</div>
                <div class="card-meta ui-row ui-row--between">
                  <span v-if="item.tags" class="card-tags">
                    <el-tag v-for="tag in item.tags.split(',').slice(0, 3)" :key="tag" size="small" type="info">
                      {{ tag.trim() }}
                    </el-tag>
                  </span>
                  <span class="card-date">{{ formatDate(item.updatedAt) }}</span>
                </div>
              </div>
            </div>
          </div>
        </el-card>
      </div>
    </div>
  </div>
</template>

<style scoped>
.style-guide-page {
  padding: 20px;
  height: 100%;
  display: flex;
  flex-direction: column;
}

.style-guide-header {
  margin-bottom: 20px;
}

.style-guide-header h2 {
  margin: 0 0 4px;
}

.subtitle {
  margin: 0;
  color: var(--gray-400);
  font-size: 14px;
}

.style-guide-error{margin:0 20px;flex-basis:100%}
.style-guide-body {
  flex: 1;
  display: flex;
  gap: 20px;  overflow: hidden;
}

/* 左侧导航 */
.style-nav {
  width: 180px;
  flex-shrink: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.style-nav-item {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 12px 16px;
  border-radius: 8px;
  cursor: pointer;
  /* 修前 transition: all：这一条同时挂在 .style-nav-item 上，
      hover/选中时 width/padding 会被一起插值，五颗导航签会呼吸。
      改成显式属性列表。 */
  transition: background var(--motion-base) var(--ease-out),
    color var(--motion-base) var(--ease-out),
    font-weight var(--motion-base) var(--ease-out);
  position: relative;
}

.style-nav-item:hover {
  background: var(--gray-50);
}

.style-nav-item.active {
  /* 修前 #ecf5ff / #409eff 是 Element Plus 默认蓝，不跟 8 套主题走；
     暗色主题下选中态是亮蓝底 + 亮蓝字。 */
  background: var(--c-primary-light);
  color: var(--c-primary);
  font-weight: 600;
}

.style-dot {
  width: 10px;
  height: 10px;
  border-radius: 50%;
  flex-shrink: 0;
}

.style-label {
  flex: 1;
  font-size: 14px;
}

.style-count {
  margin-left: auto;
}

/* 右侧详情 */
.style-detail {
  flex: 1;
  overflow-y: auto;
}

.detail-title {
  display: flex;
  align-items: center;
  gap: 10px;
  border-left: 3px solid var(--c-primary);
  padding-left: 12px;
}

.detail-title h3 {
  margin: 0;
  font-size: 18px;
}

.section {
  margin-bottom: 24px;
}

.section h4 {
  margin: 0 0 12px;
  font-size: 15px;
  color: var(--c-text-heading);
}

.feature-list {
  margin: 0;
  padding-left: 20px;
}

.feature-list li {
  font-size: 14px;
  line-height: 2;
  color: var(--c-text-regular);
}

.scenario-tags {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

.empty-hint {
  padding: 24px;
  text-align: center;
  color: var(--gray-400);
  font-size: 13px;
  line-height: 1.8;
  background: var(--c-bg-subtle);
  border-radius: 8px;
  border: 1px dashed var(--c-border);
}

.knowledge-cards {
  gap: 12px;
}

.knowledge-card {
  padding: 14px;
  border: 1px solid var(--c-border);
  border-radius: 8px;
  transition: box-shadow var(--motion-base);
}

.knowledge-card:hover {
  box-shadow: 0 2px 8px rgba(0, 0, 0, 0.08);
}

.card-title {
  font-size: 14px;
  font-weight: 600;
  color: var(--c-text-heading);
  margin-bottom: 6px;
}

.card-content {
  font-size: 13px;
  color: var(--c-text-regular);
  line-height: 1.6;
  margin-bottom: 8px;
}

.card-tags {
  display: flex;
  gap: 4px;
}

.card-date {
  font-size: 12px;
  /* 修前 --gray-300 是边框色（theme.css:21 #E0E3E5，docket.css:70 里
     甚至直接映射到 --c-border-strong），被当文字色用：白卡上约 1.1:1，
     日期基本看不见。 */
  color: var(--c-text-secondary);
}
</style>
