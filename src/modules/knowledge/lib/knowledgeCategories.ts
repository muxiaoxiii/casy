/**
 * 知识条目的"职能分类"——全仓库唯一一份真相。
 *
 * 修前三处各写一份，而且互不相同：
 *   · `views/KnowledgeView.vue`      inspiration #6C6A9C / method #3E5C9A / reference #4C8067 /
 *                                   question #B4554F / experience #B0823A / log #9BA2AF
 *   · `composables/useKnowledgeCapture.js`  inspiration #8B5CF6 / method #409EFF / reference #67C23A /
 *                                   question #F56C6C / experience #E6A23C / log #909399
 *   · `views/KnowledgeNotebookView.vue`    inspiration #7c6cae / method #3e5c9a / reference #4c8067 /
 *                                   question #b4554f / experience #b0823a / log #7b8492
 * 同一个"灵感"在知识库列表里是 #6C6A9C、在捕获弹窗里是 #8B5CF6、在笔记本侧栏里是 #7c6cae。
 * 用户根本没法建立"颜色 = 分类"的心智模型——而这套颜色就是干这个用的。
 *
 * 另一个问题：这些值是写死的 hex，与 8 套主题无关。分类色要当"可辨识的标签色"用，
 * 所以不能简单换成单一主色；这里保留一套中性、明度接近的标签色，让它们在任何
 * 主题的浅/深底上都还能分辨（色相不同、明度接近，不会出现某个分类在暗色底上
 * 突然读不了）。需要严格跟随主题的地方（例如状态点、成功/失败反馈）请用
 * `--c-success` / `--c-warning` / `--c-danger` 语义 token，不要用这里的值。
 *
 * 后端 `knowledge_items.category` 自 v23 起是自由文本、没有 CHECK
 * （src-tauri/src/db/schema.rs:481，注释"分类由应用层演进"），
 * 所以这里列的是"应用层约定"，不是数据库约束。
 */

export const KNOWLEDGE_CATEGORIES = [
  { value: 'inspiration', label: '灵感', color: '#7C6CAE' },
  { value: 'method', label: '方法', color: '#3E5C9A' },
  { value: 'reference', label: '参考', color: '#4C8067' },
  { value: 'question', label: '问题', color: '#B4554F' },
  { value: 'experience', label: '经验', color: '#B0823A' },
  { value: 'log', label: '日志', color: '#7B8492' },
  /** 卷宗沉淀进来的知识树用这一个（KnowledgeNotebookView 独有，别处不需要） */
  { value: 'document_summary', label: '卷宗', color: '#9B5C52' },
] as const

export type KnowledgeCategory = (typeof KNOWLEDGE_CATEGORIES)[number]['value']

// 注意 key 用 string 而不是字面量联合：category 在后端是自由文本
// （v23 起无 CHECK），历史数据/用户手填什么都可能有，Map.get 要收得进 string。
const BY_VALUE = new Map<string, { value: string; label: string; color: string }>(
  KNOWLEDGE_CATEGORIES.map((item) => [item.value, item]),
)

/** 分类 → 标签色。未知分类退回中性灰（历史数据 / 用户手填） */
export function knowledgeCategoryColor(value: string | null | undefined): string {
  return BY_VALUE.get(value || '')?.color || '#9BA2AF'
}

/** 分类 → 中文标签。未知分类原样返回，别显示一个空白 */
export function knowledgeCategoryLabel(value: string | null | undefined): string {
  return BY_VALUE.get(value || '')?.label || value || '未分类'
}
