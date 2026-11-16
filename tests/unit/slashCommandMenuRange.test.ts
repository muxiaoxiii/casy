// @vitest-environment jsdom
import { describe, expect, it, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import ElementPlus from 'element-plus'
import SlashCommandMenu from '../../src/modules/docs/components/SlashCommandMenu.vue'

/**
 * SlashCommandMenu 的 triggerRange 边界。
 *
 * `triggerRange` 是触发那一刻记下的**裸位置**，从没做过映射。菜单打开期间
 * 文档完全可能变短（自动保存替换正文、用户删了一段），这时
 * `doc.textBetween(from, to)` 会抛 `RangeError: Invalid position`，
 * 整条 executeCommand 断掉——菜单关了，命令也没执行，光标留在原地。
 */
function menuWith(triggerRange: { from: number; to: number } | null, docText = '/') {
  const action = vi.fn()
  const run = vi.fn(() => true)
  // TipTap 的链式调用每一步都返回 chain 本身
  const chain: Record<string, unknown> = { run }
  chain.focus = () => chain
  chain.deleteRange = vi.fn(() => chain)
  const view = mount(SlashCommandMenu, {
    global: { plugins: [ElementPlus] },
    props: {
      editor: {
        state: {
          doc: {
            content: { size: 6 },
            textBetween: (from: number, to: number) => {
              if (from < 0 || to > 6 || from > to) {
                throw new RangeError(`Invalid position ${from}-${to}`)
              }
              return docText
            },
          },
        },
        chain: () => chain,
      },
      visible: true,
      position: { x: 0, y: 0 },
      triggerRange,
      caseData: {},
    },
  })
  return { view, action, deleteRange: chain.deleteRange as ReturnType<typeof vi.fn> }
}

describe('SlashCommandMenu · triggerRange 越界', () => {
  it('文档变短后不抛 RangeError，命令照旧执行', async () => {
    // 菜单打开期间文档被自动保存替换，原来的 to=8 已经越界
    const { view, action } = menuWith({ from: 7, to: 8 })
    const cmds = (view.vm as unknown as { filteredCommands: Array<{ id: string; action: () => void }> }).filteredCommands
    const target = cmds[0]
    // 直接驱 executeCommand：把 action 换成我们的 spy
    ;(view.vm as unknown as { executeCommand: (c: unknown) => void }).executeCommand({ ...target, action })

    expect(action).toHaveBeenCalledTimes(1)
    view.unmount()
  })

  it('位置合法且确实是 "/" 时才删掉触发字符', async () => {
    const { view, action, deleteRange } = menuWith({ from: 5, to: 6 })
    const cmds = (view.vm as unknown as { filteredCommands: Array<{ id: string; action: () => void }> }).filteredCommands
    ;(view.vm as unknown as { executeCommand: (c: unknown) => void }).executeCommand({ ...cmds[0], action })

    expect(deleteRange).toHaveBeenCalledWith({ from: 5, to: 6 })
    expect(action).toHaveBeenCalledTimes(1)
    view.unmount()
  })

  it('位置上已经不是 "/"（用户改过内容）时不删，避免吃掉无关文字', async () => {
    const { view, action, deleteRange } = menuWith({ from: 5, to: 6 }, 'X')
    const cmds = (view.vm as unknown as { filteredCommands: Array<{ id: string; action: () => void }> }).filteredCommands
    ;(view.vm as unknown as { executeCommand: (c: unknown) => void }).executeCommand({ ...cmds[0], action })

    expect(deleteRange).not.toHaveBeenCalled()
    // 但不删字符不等于不执行命令
    expect(action).toHaveBeenCalledTimes(1)
    view.unmount()
  })

  it('triggerRange 为 null 时也能执行命令', async () => {
    const { view, action } = menuWith(null)
    const cmds = (view.vm as unknown as { filteredCommands: Array<{ id: string; action: () => void }> }).filteredCommands
    ;(view.vm as unknown as { executeCommand: (c: unknown) => void }).executeCommand({ ...cmds[0], action })

    expect(action).toHaveBeenCalledTimes(1)
    view.unmount()
  })

  it('from > to 的倒置区间不抛错', async () => {
    const { view, action } = menuWith({ from: 9, to: 2 })
    const cmds = (view.vm as unknown as { filteredCommands: Array<{ id: string; action: () => void }> }).filteredCommands
    ;(view.vm as unknown as { executeCommand: (c: unknown) => void }).executeCommand({ ...cmds[0], action })

    expect(action).toHaveBeenCalledTimes(1)
    view.unmount()
  })
})
