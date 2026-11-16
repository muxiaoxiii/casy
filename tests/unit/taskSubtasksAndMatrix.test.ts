import { describe, expect, it } from 'vitest'
import {
  applyTaskCardFilters,
  buildChildrenMap,
  buildMatrixQuadrants,
  quadrantOf,
  tasksForPerspective,
  topLevelPerspectiveTasks,
} from '../../src/modules/tasks/utils/taskFilter'

/**
 * 任务模块纯函数回归。
 *
 * 重点盯三处"线上字段名/兜底分支"缺陷——它们的共同点是类型层面完全合法
 * （Task.parentId 和 Task.parentTaskId 都是可选字段），所以 vue-tsc 一声不响，
 * 只有按后端真实返回的字段名构造 fixture 才能暴露：
 * 1. childrenMap 只读 parentId → 子任务整块消失（TaskRow 的展开箭头根本不渲染）
 * 2. 四象限四个 filter 条件重叠 → 同一任务出现在两个象限，且拖拽对 waiting 任务无效
 * 3. 四象限吃全量列表 → 搜索/筛选在矩阵视图全部失效
 */

const base = {
  completed: 0,
  taskType: 'action' as const,
  startBucket: 'anytime' as const,
  // 故意不给 priority：兜底分支只在"没有优先级"时才走，
  // 而 buildMatrixQuadrants 的 q4 原条件含 `!t.priority`，正是要靠它覆盖的路径。
  priority: null as unknown as string,
}

const task = (over: Record<string, unknown> = {}) => ({ ...base, ...over }) as never

describe('父子链字段名（parentTaskId 是线上名）', () => {
  it('maps children when only the backend field name parentTaskId is present', () => {
    // 真实数据形状：后端 TaskDto 是 rename_all="camelCase"，只产 parentTaskId。
    const tasks = [
      task({ id: 'p', taskName: '父' }),
      task({ id: 'c1', taskName: '子1', parentTaskId: 'p' }),
      task({ id: 'c2', taskName: '子2', parentTaskId: 'p' }),
      task({ id: 'other', taskName: '别人的孩子', parentTaskId: 'nope' }),
    ]
    const map = buildChildrenMap(tasks)
    expect(map.get('p')?.map(t => (t as { id: string }).id)).toEqual(['c1', 'c2'])
    // 父任务不在列表里时也要能查到，否则"父不在透视中"的提升逻辑对不上
    expect(map.get('nope')?.map(t => (t as { id: string }).id)).toEqual(['other'])
  })

  it('still maps children created by this view, which sends parentId', () => {
    const tasks = [task({ id: 'p' }), task({ id: 'c', parentId: 'p' })]
    expect(buildChildrenMap(tasks).get('p')?.map(t => (t as { id: string }).id)).toEqual(['c'])
  })

  it('prefers the backend field when both are present, matching topLevelPerspectiveTasks', () => {
    const tasks = [
      task({ id: 'p' }),
      task({ id: 'c', parentId: 'p', parentTaskId: 'p' }),
    ]
    expect(buildChildrenMap(tasks).get('p')?.map(t => (t as { id: string }).id)).toEqual(['c'])
    expect(topLevelPerspectiveTasks(tasks).map(t => (t as { id: string }).id)).toEqual(['p'])
  })
})

describe('四象限归属', () => {
  it('puts every task in exactly one quadrant', () => {
    const tasks = [
      task({ id: 'a', priority: 'urgent_important' }),
      task({ id: 'b', priority: 'important', taskType: 'waiting', waitingFor: '法官' }),
      task({ id: 'c', priority: 'urgent' }),
      task({ id: 'd', priority: 'normal' }),
      task({ id: 'e' }), // 无优先级
      task({ id: 'f', plannedStartDate: '2027-04-01', plannedEndDate: '2027-04-03', planDefined: true }),
      task({ id: 'g', taskType: 'waiting' }),
      task({ id: 'done', priority: 'urgent_important', completed: 1 }),
    ]
    const quads = buildMatrixQuadrants(tasks)
    const placed = [
      ...quads.q1.tasks,
      ...quads.q2.tasks,
      ...quads.q3.tasks,
      ...quads.q4.tasks,
    ].map(t => (t as { id: string }).id)
    expect(placed.sort()).toEqual(['a', 'b', 'c', 'd', 'e', 'f', 'g'])
    expect(new Set(placed).size).toBe(placed.length)
    // 无优先级兜底之间也互斥：多日计划 → q2，等待中 → q3，其余 → q4
    expect(quads.q2.tasks.map(t => (t as { id: string }).id)).toEqual(['b', 'f'])
    expect(quads.q3.tasks.map(t => (t as { id: string }).id)).toEqual(['c', 'g'])
    expect(quads.q4.tasks.map(t => (t as { id: string }).id)).toEqual(['d', 'e'])
    expect(quads.q1.tasks.map(t => (t as { id: string }).id)).toEqual(['a'])
  })

  it('makes drag-to-quadrant actually move a waiting task', () => {
    // 原实现 q3 的条件是 `priority === 'urgent' || taskType === 'waiting'`，
    // 于是一个 waiting 任务无论被拖到哪都留在 q3，而界面照旧弹"已移动至对应象限"。
    const waiting = task({ id: 'w', priority: 'normal', taskType: 'waiting' })
    expect(quadrantOf(waiting)).toBe('normal')
    const moved = task({ id: 'w', priority: 'urgent_important', taskType: 'waiting' })
    expect(quadrantOf(moved)).toBe('urgent_important')
    const quads = buildMatrixQuadrants([moved])
    expect(quads.q1.tasks.map(t => (t as { id: string }).id)).toEqual(['w'])
    expect(quads.q3.tasks).toHaveLength(0)
  })

  it('keeps a priority-less multi-day task out of the normal quadrant', () => {
    const multi = task({
      id: 'm',
      plannedStartDate: '2027-04-01',
      plannedEndDate: '2027-04-03',
      planDefined: true,
    })
    expect(quadrantOf(multi)).toBe('important')
  })
})

describe('矩阵视图必须跟随卡片筛选', () => {
  it('a case filter narrows the quadrants, not just the list', () => {
    // TasksView 原先喂的是 tasks.value（全量），四象限视图里搜索/筛选全部失效。
    const all = [
      task({ id: 'hit', caseId: 'c1', priority: 'urgent_important' }),
      task({ id: 'miss', caseId: 'c2', priority: 'urgent_important' }),
    ]
    const filtered = applyTaskCardFilters(tasksForPerspective(all, 'matrix', { todayStr: '2026-11-14' }), {
      caseFilter: 'c1',
      todayStr: '2026-11-14',
    })
    const quads = buildMatrixQuadrants(filtered)
    expect(quads.q1.tasks.map(t => (t as { id: string }).id)).toEqual(['hit'])
  })
})
