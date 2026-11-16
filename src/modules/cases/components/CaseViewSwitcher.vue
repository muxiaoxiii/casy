<script setup>
import { computed } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { Connection, List, Rank } from '../../../shared/icons'

/**
 * 案件三种视图的切换器（列表 / 看板 / 关系网络）。
 *
 * 为什么需要它：`/cases/kanban` 和 `/cases/network` 在 `src/router/index.js` 里
 * 注册得完完整整（`case-kanban` / `case-network`），但全仓库没有任何一处链接过去——
 * 侧边栏只有"案件 → /cases"，看板页和网络页自己的页头也只有一句"← 返回列表"。
 * 于是 KanbanView（483 行，含拖拽改诉讼状态）和 CaseNetworkView（337 行，含四类
 * 关系统计）对用户完全不可见：不手打 `#/cases/kanban` 就永远看不到。
 *
 * 三个视图各放一个实例，所以从任何一个都能横跳到另一个，不存在"进去了出不来"。
 */
const VIEW_OPTIONS = [
  { name: 'cases', label: '列表', icon: List, title: '案件列表（主从工作台）' },
  { name: 'case-kanban', label: '看板', icon: Rank, title: '案件看板：拖拽卡片切换诉讼阶段' },
  { name: 'case-network', label: '关系', icon: Connection, title: '案件关系网络：同专利 / 同客户 / 审级关联' },
]

const route = useRoute()
const router = useRouter()

// 落在三个案件视图之外的路径（理论上只有 /cases/:id 详情页不会挂这个组件）
// 不高亮任何一颗，避免给出错误的"当前视图"信号。
const activeName = computed(() => VIEW_OPTIONS.find((item) => item.name === route.name)?.name || '')

function switchTo(name) {
  if (name === route.name) return
  void router.push({ name })
}
</script>

<template>
  <div class="case-view-switch ui-row" role="group" aria-label="案件视图切换">
    <button
      v-for="item in VIEW_OPTIONS"
      :key="item.name"
      type="button"
      class="switch-btn"
      :class="{ active: activeName === item.name }"
      :aria-current="activeName === item.name ? 'true' : undefined"
      :title="item.title"
      @click="switchTo(item.name)"
    >
      <el-icon :size="13"><component :is="item.icon" /></el-icon>
      <span>{{ item.label }}</span>
    </button>
  </div>
</template>

<style scoped>
/* 与 CalendarView 的 .view-switch-pill / .switch-btn 同一套语言（同 token、
   同圆角、同 :active 缩放），三处视图切换胶囊长得一样，用户学一次就够。
   动效走 --motion-fast + --ease-out，被 theme.css 的 prefers-reduced-motion
   全局兜底覆盖。 */
.case-view-switch {
  background: var(--c-bg-subtle);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  padding: 2px;
  gap: 2px;
}

.switch-btn {
  display: flex;
  align-items: center;
  gap: 4px;
  padding: 4px 10px;
  border: none;
  background: transparent;
  color: var(--c-text-secondary);
  font-size: 11.5px;
  font-weight: 500;
  cursor: pointer;
  border-radius: 5px;
  transition:
    background var(--motion-fast) var(--ease-out),
    color var(--motion-fast) var(--ease-out),
    box-shadow var(--motion-fast) var(--ease-out),
    transform var(--motion-fast) var(--ease-out);
}
.switch-btn:active { transform: scale(0.96); }

.switch-btn.active {
  background: var(--c-bg-card);
  color: var(--c-text);
  box-shadow: var(--shadow-sm);
  font-weight: 600;
}

/* 窄窗下不藏文字：三颗胶囊最长各 2 个汉字 + 图标，720px 也放得下；
   藏成纯图标反而要把列表/看板/关系三个隐喻分清，成本更高。 */
</style>
