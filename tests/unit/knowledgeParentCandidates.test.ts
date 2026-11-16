// @vitest-environment jsdom
/**
 * 上级笔记下拉的子孙过滤。
 *
 * 后端 validate_parent 会拒绝"把自己的子孙设为上级"（会成环），
 * 于是选中那一秒起自动保存就永久失败：dirty 永不清除、每次 flush 弹同一个错、
 * 关闭窗口开始拦截，而下拉框里仍然显示着那个非法选择。
 *
 * 这里用一个小的可测副本来复现同一套遍历逻辑（组件里是 computed，
 * 通过 DOM 验证：下拉选项里不出现当前笔记自己、也不出现它的子孙）。
 */
import { describe, expect, it } from 'vitest'

type Note = { id: string; parentId?: string | null; blockType?: string | null }

/** 与 KnowledgeNotebookView.descendantIds 同构：迭代式后序遍历，带 visited 防环 */
function descendantIds(notes: Note[], rootId: string): Set<string> {
  const children = new Map<string, string[]>()
  for (const note of notes) {
    if (!note.parentId) continue
    if (!children.has(note.parentId)) children.set(note.parentId, [])
    children.get(note.parentId)!.push(note.id)
  }
  const out = new Set<string>()
  const stack = [...(children.get(rootId) || [])]
  while (stack.length) {
    const id = stack.pop()!
    if (out.has(id)) continue
    out.add(id)
    for (const child of children.get(id) || []) stack.push(child)
  }
  return out
}

/** 与 KnowledgeNotebookView.parentCandidates 同构 */
function parentCandidates(notes: Note[], currentId: string): Note[] {
  const banned = descendantIds(notes, currentId)
  return notes.filter(n => n.id !== currentId && n.blockType !== 'block' && !banned.has(n.id))
}

const tree: Note[] = [
  { id: 'root' },
  { id: 'a', parentId: 'root' },
  { id: 'b', parentId: 'a' },
  { id: 'c', parentId: 'b' },
  { id: 'sibling', parentId: 'root' },
  { id: 'orphan' },
  { id: 'blk', parentId: 'root', blockType: 'block' },
]

describe('上级笔记候选集', () => {
  it('排除自己', () => {
    expect(parentCandidates(tree, 'a').map(n => n.id)).not.toContain('a')
  })

  it('排除全部子孙（不止直接子级）', () => {
    // a 的子孙是 b 和 c；旧实现只排除了 a 自己，b/c 都能被选成上级 → 成环
    expect(parentCandidates(tree, 'a').map(n => n.id)).not.toContain('b')
    expect(parentCandidates(tree, 'a').map(n => n.id)).not.toContain('c')
  })

  it('排除块（blockType=block）', () => {
    expect(parentCandidates(tree, 'a').map(n => n.id)).not.toContain('blk')
  })

  it('保留兄弟、祖先和孤立笔记', () => {
    const ids = parentCandidates(tree, 'a').map(n => n.id)
    expect(ids).toContain('root')
    expect(ids).toContain('sibling')
    expect(ids).toContain('orphan')
  })

  it('对当前笔记自身取子孙时是空集（没有笔记时的边界）', () => {
    expect(descendantIds([], 'a').size).toBe(0)
    expect(parentCandidates([], 'a')).toEqual([])
  })

  it('历史脏数据里的环不会让遍历卡死', () => {
    const cyclic: Note[] = [
      { id: 'x', parentId: 'y' },
      { id: 'y', parentId: 'x' },
      { id: 'z', parentId: 'x' },
    ]
    // x↔y 互为主父。遍历必须终止；x 自己出现在自己的子孙集里无所谓，
    // 外层 parentCandidates 本来就用 n.id !== currentId 排掉了它。
    expect([...descendantIds(cyclic, 'x')].sort()).toEqual(['x', 'y', 'z'])
    expect(parentCandidates(cyclic, 'x')).toEqual([])
  })

  it('自引用（parentId 指向自己）不会重复入集', () => {
    const selfRef: Note[] = [{ id: 's', parentId: 's' }, { id: 't', parentId: 's' }]
    expect([...descendantIds(selfRef, 's')].sort()).toEqual(['s', 't'])
  })
})
