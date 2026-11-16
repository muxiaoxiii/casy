import { Extension } from '@tiptap/core'
import { PluginKey } from '@tiptap/pm/state'
import { Suggestion } from '@tiptap/suggestion'
import { joinAttorneys } from '../../../core/caseNormalize'
import { createSuggestionPopup, suggestionConfig } from './suggestionPopup'

function getSuggestionItems({ query, editor }) {
  const caseData = editor.storage.caseData || {}

  const fields = [
    { label: '案号', value: caseData.caseNo || '' },
    { label: '案件名称', value: caseData.caseName || '' },
    { label: '客户名称', value: caseData.clientName || '' },
    { label: '我方地位', value: caseData.ourRole || '' },
    { label: '对方名称', value: caseData.opponentName || '' },
    { label: '对方地位', value: caseData.opponentRole || '' },
    { label: '审理机关', value: caseData.court || '' },
    { label: '案由', value: caseData.causeAction || '' },
    { label: '专利名称', value: caseData.patentName || '' },
    { label: '专利申请号', value: caseData.patentAppNo || '' },
    { label: '内部卷号', value: caseData.internalNo || '' },
    { label: '今日日期', value: new Date().toLocaleDateString('zh-CN') },
    { label: '办案人', value: joinAttorneys(caseData.attorneys) },
  ]

  return fields
    .filter(f => f.label.includes(query) || f.value.includes(query))
    .map(f => ({
      ...f,
      command: ({ editor, range }) => {
        // 必须走 JSON 文本节点：`insertContent(字符串)` 在 TipTap 里是
        // **HTML 解析**（@tiptap/core createNodeFromContent 对 string 调
        // DOMParser.parseSlice），案件名 `甲方<b>乙方</b>` 会插出加粗、
        // 含 `<img src=...>` 的姓名会插出真图片节点。JSON 节点永远不会被当
        // HTML 解析，与 WikiLinkSuggestion / BlockReference 的处置对齐。
        editor.chain().focus().deleteRange(range).insertContent({ type: 'text', text: f.value }).run()
      },
    }))
}

export const CaseFieldSuggestion = Extension.create({
  name: 'caseFieldSuggestion',
  addOptions() {
    return {
      suggestion: {
        char: '{',
        items: getSuggestionItems,
        render: () =>
          createSuggestionPopup({
            emptyText: '无匹配字段',
            renderItem(div, item, selected) {
              div.textContent = item.label
              if (item.value) {
                const span = document.createElement('span')
                span.className = 'docs-suggestion-value'
                // 按码点切，不按 UTF-16 码元切：slice(0,20) 会把 emoji
                // 或生僻字切成半个代理对，渲染成替换方块。
                span.textContent = Array.from(item.value).slice(0, 20).join('')
                div.appendChild(span)
              }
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
          pluginKey: new PluginKey('caseFieldSuggestion'),
        }),
      }),
    ]
  },
})
