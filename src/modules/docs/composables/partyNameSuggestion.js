import { Extension } from '@tiptap/core'
import { PluginKey } from '@tiptap/pm/state'
import { Suggestion } from '@tiptap/suggestion'
import { createSuggestionPopup, suggestionConfig } from './suggestionPopup'

function getSuggestionItems({ query, editor }) {
  // 从 editor storage 获取所有当事人
  const caseData = editor.storage.caseData || {}
  const allCases = editor.storage.allCases || []

  const parties = new Set()
  // 当前案件的当事人
  if (caseData.clientName) parties.add(caseData.clientName)
  if (caseData.opponentName) parties.add(caseData.opponentName)
  if (caseData.opponentAgent) parties.add(caseData.opponentAgent)
  // 所有案件的当事人
  for (const c of allCases) {
    if (c.clientName) parties.add(c.clientName)
    if (c.opponentName) parties.add(c.opponentName)
  }

  return Array.from(parties)
    .filter(name => name.includes(query))
    .map(name => ({
      label: name,
      icon: '👤',
      command: ({ editor, range }) => {
        // 同 caseFieldSuggestion：当事人姓名来自各案件表（导入/同步/OCR），
        // 必须按 JSON 文本节点插入，不能走 TipTap 的 HTML 解析。
        editor.chain().focus().deleteRange(range).insertContent({ type: 'text', text: name }).run()
      },
    }))
}

export const PartyNameSuggestion = Extension.create({
  name: 'partyNameSuggestion',
  addOptions() {
    return {
      suggestion: {
        char: '@',
        items: getSuggestionItems,
        render: () =>
          createSuggestionPopup({
            emptyText: '无匹配当事人',
            minWidth: 180,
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
          pluginKey: new PluginKey('partyNameSuggestion'),
        }),
      }),
    ]
  },
})
