import { defineStore } from 'pinia'
import { casyContext } from '../core/plugin/context'
import type { InboxItem, InboxStatus } from '../types'
import type { CommandMap } from '../types/commandMap'

type ProcessedInboxResult = CommandMap['process_inbox_item']['result']

interface InboxState {
  items: InboxItem[]
  loading: boolean
  processing: boolean
  /** 上一次加载失败的原因。空串表示正常。
   *  之前这里什么也不记：调用方拿到 ok=false 也无从判断是"真的没有待处理"
   *  还是"查询失败了"，界面于是把错误渲染成空列表——那是谎。 */
  loadError: string
}

export const useInboxStore = defineStore('inbox', {
  state: (): InboxState => ({
    items: [],
    loading: false,
    processing: false,
    loadError: '',
  }),

  getters: {
    pendingItems: (state): InboxItem[] =>
      state.items.filter((i) => i.status === 'pending'),

    filedItems: (state): InboxItem[] =>
      state.items.filter((i) => i.status === 'filed'),

    pendingCount: (state): number =>
      state.items.filter((i) => i.status === 'pending').length,
  },

  actions: {
    async loadItems(status: InboxStatus | null = null): Promise<void> {
      // 并发去重：重复触发时让后到的请求直接返回，避免旧响应覆盖新响应。
      if (this.loading) return
      this.loading = true
      const result = await casyContext.inbox.list(status || undefined)
      if (result.ok && result.data) {
        this.items = result.data
        this.loadError = ''
      } else {
        this.loadError = result.error || '收件箱加载失败'
      }
      this.loading = false
    },

    async addItem({
      sourceType,
      contentText,
      sourcePath,
      title,
    }: {
      sourceType: string
      contentText?: string
      sourcePath?: string
      title?: string
    }): Promise<{ ok: boolean; data?: string; error?: string }> {
      this.processing = true
      const result = await casyContext.inbox.add(sourceType, contentText, sourcePath)
      this.processing = false
      if (result.ok) {
        await this.loadItems()
      }
      return result
    },

    async processItem(id: string): Promise<{ ok: boolean; data?: ProcessedInboxResult; error?: string }> {
      this.processing = true
      const result = await casyContext.inbox.process(id)
      this.processing = false
      if (result.ok) {
        await this.loadItems()
      }
      return result
    },

    async fileItem(itemId: string, caseId: string, category: string): Promise<{ ok: boolean; error?: string }> {
      const result = await casyContext.inbox.file(itemId, caseId, category)
      if (result.ok) {
        await this.loadItems()
      }
      return result
    },

    async dismissItem(id: string): Promise<{ ok: boolean; error?: string }> {
      const result = await casyContext.inbox.dismiss(id)
      if (result.ok) {
        await this.loadItems()
      }
      return result
    },
  },
})
