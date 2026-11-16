<script setup lang="ts">
/** HBarChart —— 水平条形分布图（对标设计稿 TrackChart） */
import { computed } from 'vue'
import EmptyState from '../components/EmptyState.vue'

export interface BarDatum {
  key?: string
  label: string
  value: number
  color?: string
}

const props = withDefaults(defineProps<{ data: BarDatum[]; max?: number }>(), { max: 0 })

const emit = defineEmits<{ (e: 'select', d: BarDatum): void }>()

const maxValue = computed(() => Math.max(1, props.max || Math.max(...props.data.map(d => d.value), 0)))
</script>

<template>
  <div class="hbar ui-col">
    <button v-for="d in data" :key="d.label" type="button" class="hb-row" @click="emit('select', d)" :aria-label="`${d.label}，${d.value} 件，查看案件`">
      <span class="hb-label" :title="d.label">{{ d.label }}</span>
      <span class="hb-track">
        <span
          class="hb-fill"
          :style="{ width: Math.min(100, Math.max(0, d.value / maxValue * 100)) + '%', background: d.color || 'var(--c-primary)' }"
        />
      </span>
      <span class="hb-value">{{ d.value }}</span>
    </button>
    <div v-if="!data.length" class="hb-empty"><EmptyState type="custom" compact hide-action title="暂无数据" /></div>
  </div>
</template>

<style scoped>
.hbar { gap: 10px; } /* 布局走共享 .ui-col，此处只保留本文件特有的 10px 间距 */
.hb-row { display: flex; align-items: center; gap: 10px; width: 100%; padding: 8px 0; border: 0; background: transparent; text-align: left; font: inherit; cursor: pointer; }
.hb-row:hover { background: var(--c-bg-hover); }
.hb-row:active { background: var(--c-bg-selected); }
.hb-row:focus-visible { outline: 2px solid var(--c-primary); outline-offset: -2px; border-radius: 4px; }
.hb-label {
  width: 76px; flex-shrink: 0;
  font-size: var(--text-base); color: var(--c-text-regular);
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
}
.hb-track {
  flex: 1; height: 14px; border-radius: 4px;
  background: var(--gray-100); overflow: hidden;
}
.hb-fill {
  display: block;
  height: 100%; border-radius: 4px;
  transition: width var(--motion-slow) var(--ease-out);
}
.hb-value {
  width: 30px; text-align: right; font-size: var(--text-sm);
  color: var(--c-text-secondary); font-family: var(--font-mono);
}
.hb-empty { font-size: var(--text-base); color: var(--c-text-secondary); padding: 12px 0; text-align: center; }
</style>
