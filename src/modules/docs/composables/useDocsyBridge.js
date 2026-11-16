import { ref, computed } from 'vue'
import { tauriCallSafe } from '../../../core/tauriBridge'

/**
 * Docsy 桥接 composable
 * 提供模板列表、渲染、导出等功能
 */
export function useDocsyBridge() {
  const templates = ref([])
  const loading = ref(false)
  const error = ref(null)
  const renderResult = ref(null)
  const exportResult = ref(null)
  // 渲染请求序号/派生状态（P2-3 竞态修复）：
  // - renderRequestId 单调递增，仅“最新”请求允许写入 renderResult/error 并释放渲染忙碌状态；
  // - renderLoading 是渲染忙碌的唯一状态源：stale 请求绝不触碰它，
  //   因此旧请求既不会提前复位（把 spinner 关掉）也不会悬挂（最新请求或 clearRenderResult 必释放）。
  // - 与模板列表/导出共用 loading 不同，渲染用独立的 renderLoading，避免双重状态源互相打架。
  let renderRequestId = 0
  const renderLoading = ref(false)

  /**
   * 加载模板列表
   */
  async function loadTemplates() {
    loading.value = true
    error.value = null

    const result = await tauriCallSafe('list_docsy_templates', {})

    if (result.ok) {
      templates.value = result.data?.templates || []
    } else {
      error.value = result.error
      templates.value = []
    }

    loading.value = false
    return result
  }

  /**
   * 渲染模板（预览）
   * @param {string} templateId - 模板 ID
   * @param {string} caseId - 案件 ID
   */
  async function renderTemplate(templateId, caseId) {
    const requestId = ++renderRequestId
    renderLoading.value = true
    error.value = null

    const result = await tauriCallSafe('render_docsy_template', {
      templateId,
      caseId,
    })

    // 连续切换案件/模板时，旧请求不得覆盖较新的选择，
    // 也不得提前释放渲染忙碌状态（那属于最新请求的职责）。
    if (requestId !== renderRequestId) {
      return { ...result, stale: true, requestId }
    }

    if (result.ok) {
      renderResult.value = result.data
    } else {
      error.value = result.error
      renderResult.value = null
    }

    renderLoading.value = false
    return { ...result, stale: false, requestId }
  }

  function clearRenderResult() {
    renderRequestId += 1
    renderResult.value = null
    error.value = null
    renderLoading.value = false
  }

  /**
   * 导出 DOCX 文件
   * @param {string} templateId - 模板 ID
   * @param {string} caseId - 案件 ID
   * @param {string} [outputPath] - 输出路径（可选）
   */
  async function exportDocx(templateId, caseId, outputPath = null) {
    loading.value = true
    error.value = null

    const result = await tauriCallSafe('export_docx', {
      templateId,
      caseId,
      outputPath: outputPath || null,
    })

    if (result.ok) {
      exportResult.value = result.data
    } else {
      error.value = result.error
      exportResult.value = null
    }

    loading.value = false
    return result
  }

  /**
   * 按分类分组的模板列表
   */
  const templatesByCategory = computed(() => {
    const groups = {}
    for (const tpl of templates.value) {
      const cat = tpl.category || '其他'
      if (!groups[cat]) {
        groups[cat] = []
      }
      groups[cat].push(tpl)
    }
    return groups
  })

  /**
   * 搜索模板
   * @param {string} keyword - 搜索关键词
   */
  function searchTemplates(keyword) {
    if (!keyword) return templates.value
    const lower = keyword.toLowerCase()
    return templates.value.filter(
      (t) =>
        t.name.toLowerCase().includes(lower) ||
        t.category.toLowerCase().includes(lower) ||
        (t.description || '').toLowerCase().includes(lower)
    )
  }

  return {
    // 状态
    templates,
    loading,
    error,
    renderResult,
    renderLoading,
    exportResult,

    // 计算属性
    templatesByCategory,

    // 方法
    loadTemplates,
    renderTemplate,
    clearRenderResult,
    exportDocx,
    searchTemplates,
  }
}

// 字段映射纯函数已抽到 utils/fieldMapping.js（不依赖 Vue / IPC / 组件），
// 这里只做再导出，保持既有 import 路径可用。
// 原来这两个函数在 useDocsyBridge 和 fieldMapping.js 里各存了一份**逐字相同**
// 的 150 行实现：任何一侧改了字段表，另一侧不会跟着变，而预览用的是
// fieldMapping、真正喂给渲染的可能还是 bridge 那份——两边悄悄漂移。
export { mapCaseToTemplate, mapToFieldRows } from '../utils/fieldMapping.js'
