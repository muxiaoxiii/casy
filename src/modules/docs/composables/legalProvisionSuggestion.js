import { Extension } from '@tiptap/core'
import { PluginKey } from '@tiptap/pm/state'
import { Suggestion } from '@tiptap/suggestion'
import { createSuggestionPopup, suggestionConfig } from './suggestionPopup'

// 本地法条数据库（常用专利法条）
const PATENT_LAW = [
  { article: '第2条', title: '发明创造的定义', law: '专利法' },
  { article: '第22条', title: '授予专利权的条件（新颖性、创造性、实用性）', law: '专利法' },
  { article: '第23条', title: '外观设计的授权条件', law: '专利法' },
  { article: '第25条', title: '不授予专利权的客体', law: '专利法' },
  { article: '第26条', title: '说明书和权利要求书', law: '专利法' },
  { article: '第33条', title: '修改不得超范围', law: '专利法' },
  { article: '第42条', title: '专利权期限', law: '专利法' },
  { article: '第45条', title: '无效宣告请求', law: '专利法' },
  { article: '第46条', title: '无效宣告审查决定', law: '专利法' },
  { article: '第47条', title: '无效宣告的效力', law: '专利法' },
  { article: '第59条', title: '保护范围', law: '专利法' },
  { article: '第64条', title: '权利要求的解释', law: '专利法' },
  { article: '第65条', title: '损害赔偿', law: '专利法' },
  { article: '第71条', title: '诉前保全', law: '专利法' },
  // 专利法实施细则
  { article: '第11条', title: '发明人或设计人', law: '专利法实施细则' },
  { article: '第14条', title: '专利申请权和专利权转让', law: '专利法实施细则' },
  { article: '第65条', title: '无效宣告请求的理由', law: '专利法实施细则' },
  { article: '第69条', title: '无效宣告程序', law: '专利法实施细则' },
  // 审查指南
  { article: '第二部分第四章', title: '创造性审查', law: '审查指南' },
  { article: '第二部分第三章', title: '新颖性审查', law: '审查指南' },
  { article: '第四部分第三章', title: '无效宣告请求审查', law: '审查指南' },
]

function getSuggestionItems({ query }) {
  return PATENT_LAW
    .filter(l =>
      l.article.includes(query) ||
      l.title.includes(query) ||
      l.law.includes(query)
    )
    .map(l => ({
      label: `《${l.law}》${l.article} ${l.title}`,
      icon: '📜',
      command: ({ editor, range }) => {
        editor.chain().focus().deleteRange(range).insertContent(`《${l.law}》${l.article}`).run()
      },
    }))
}

export const LegalProvisionSuggestion = Extension.create({
  name: 'legalProvisionSuggestion',
  addOptions() {
    return {
      suggestion: {
        char: '【',
        items: getSuggestionItems,
        render: () =>
          createSuggestionPopup({
            emptyText: '无法条匹配',
            minWidth: 280,
            renderItem(div, item, selected) {
              div.textContent = `${item.icon} ${item.label}`
              if (selected) div.classList.add('is-selected')
            },
          }),
      },
    }
  },
  addProseMirrorPlugins() {
    return [
      Suggestion({
        editor: this.editor,
        ...suggestionConfig({
          char: this.options.suggestion.char,
          items: this.options.suggestion.items,
          render: this.options.suggestion.render,
          pluginKey: new PluginKey('legalProvisionSuggestion'),
        }),
      }),
    ]
  },
})
