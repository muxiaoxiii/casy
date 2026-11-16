<script setup lang="ts">
import { formatTimestamp } from '../../../shared/utils/date'
import { onMounted, onUnmounted, ref } from 'vue'
import { useSettingsStore } from '../../../stores/settings'
import { tauriCallSafe } from '../../../core/tauriBridge'
import type { CommandMap } from '../../../types/commandMap'
const settings = useSettingsStore()
const status = ref<CommandMap['get_workspace_sync_status']['result'] | null>(null)
const flags = [
  ['register', '自动登记案卷目录中的新增文件'],
  ['ocr', '自动提取正文 / OCR（含原件更新）'],
  ['knowledge', '自动保存 Markdown 知识快照'],
  ['embeddings', '自动更新向量索引（使用已配置接口）'],
  ['name', '自动在文件名前添加案号'],
  ['content_name', '根据正文标题自动修正文件名'],
] as const
let timer: ReturnType<typeof setInterval> | undefined
const statusError = ref('')
async function refresh() {
  const result = await tauriCallSafe('get_workspace_sync_status', {})
  // 每 10 秒轮询一次，失败不能无声无息：status 留 null 时下面连
  // "最近检查 …" 都不渲染，界面看着和"从没检查过"一模一样，
  // 而 flags 那排开关照样能改——用户以为自动同步在工作。
  if (result.ok) { status.value = result.data!; statusError.value = '' }
  else statusError.value = result.error || '同步状态读取失败'
}
onMounted(() => { void refresh(); timer = setInterval(refresh, 10000) })
onUnmounted(() => clearInterval(timer))
</script>
<template>
  <fieldset class="workspace-settings"><legend>案卷与知识库同步</legend>
    <label v-for="[key, label] in flags" :key="key"><span>{{ label }}</span><el-switch v-model="settings.workspace_sync[key]" :aria-label="label" /></label>
    <el-alert v-if="statusError" :title="statusError" type="error" :closable="false" show-icon style="margin-top: 10px">
      <el-button text type="primary" @click="refresh">重试</el-button>
    </el-alert>
    <div v-else-if="status?.checkedAt" class="sync-status ui-text--caption" role="status">最近检查 {{ formatTimestamp(status.checkedAt) }}<span v-if="status.missing"> · {{ status.missing }} 份原件缺失</span></div>
    <!-- 修前两处：(1) :key="error" 直接用字符串，而后端 workspace_sync.rs 的
         MAX_STATUS_ERRORS 只封顶 50 条、不去重，:299 推的还是每条根目录
         都会重复的同一句"卷宗目录过深或文件超过 100,000 个"——重复字符串让 Vue
         报 duplicate key。(2) 50 条通栏 warning 在「常规设置」里叠成一堵墙，
         把下面所有内容顶出视口。现在只显示前 3 条并说明还有多少。 -->
    <template v-for="(error, index) in (status?.errors || []).slice(0, 3)" :key="`${index}-${error}`">
      <el-alert :title="error" type="warning" :closable="false" />
    </template>
    <p v-if="(status?.errors || []).length > 3" class="sync-more" role="status">
      还有 {{ (status?.errors || []).length - 3 }} 条同类问题未显示
    </p>
  </fieldset>
</template>
<style scoped>
.workspace-settings{border:0;border-top:1px solid var(--c-border);margin:16px 0;padding:16px 0;max-width:680px}
.workspace-settings legend{font-weight:600;padding-right:12px}.workspace-settings label{display:flex;align-items:center;justify-content:space-between;gap:20px;padding:8px 0;font-size:13px}
.sync-status{margin-top:10px}
.sync-more{margin:6px 0 0;font-size:12px;color:var(--c-text-secondary)}
</style>
