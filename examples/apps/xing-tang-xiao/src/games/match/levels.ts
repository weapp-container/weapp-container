export type Goal =
  | { kind: 'score', target: number }
  | { kind: 'collect', color: number, target: number }
  | { kind: 'ice', target: number }

export interface Level {
  name: string
  moves: number
  colors: number
  goal: Goal
  ice: number
  stars: [number, number, number]
}

const names = [
  '糖霜门口', '薄荷巷', '橘子灯', '莓果桥', '柠檬井', '葡萄屋顶',
  '焦糖钟楼', '海盐广场', '蜜桃车站', '可可码头', '星屑花园', '奶油剧场',
  '琉璃回廊', '霜糖仓库', '夜市烟火', '琥珀塔', '月饼坊', '银河柜台',
  '极光冰柜', '流心火山', '糖果王座', '彗星厨房', '永恒糖罐', '最终甜点',
]

export const LEVELS: Level[] = names.map((name, index) => {
  const n = index + 1
  const colors = n < 4 ? 5 : 6
  const moves = Math.max(16, 26 - Math.floor(index / 3))
  const ice = n < 6 ? 0 : Math.min(18, 4 + Math.floor((n - 6) * 0.8))
  let goal: Goal
  if (n % 5 === 0) {
    goal = { kind: 'ice', target: Math.max(6, ice) }
  }
  else if (n % 2 === 0) {
    goal = { kind: 'collect', color: index % colors, target: 12 + n }
  }
  else {
    goal = { kind: 'score', target: 800 + n * 220 }
  }
  const base = goal.kind === 'score' ? goal.target : 900 + n * 180
  return {
    name,
    moves,
    colors,
    goal,
    ice: goal.kind === 'ice' ? Math.max(ice, goal.target) : ice,
    stars: [base, Math.round(base * 1.35), Math.round(base * 1.75)],
  }
})

export function iceMap(level: Level, seed: number) {
  const map = Array.from({ length: 8 }, () => Array.from({ length: 8 }, () => 0))
  if (!level.ice) {
    return map
  }
  let placed = 0
  let t = seed >>> 0
  const next = () => {
    t = (Math.imul(t, 1664525) + 1013904223) >>> 0
    return t
  }
  while (placed < level.ice) {
    const r = next() % 8
    const c = next() % 8
    if (map[r][c] >= 2) {
      continue
    }
    map[r][c] += level.ice > 12 && placed % 4 === 0 ? 2 : 1
    placed++
  }
  return map
}

export function goalLabel(goal: Goal, colors: string[]) {
  if (goal.kind === 'score') {
    return `达到 ${goal.target} 分`
  }
  if (goal.kind === 'ice') {
    return `敲碎 ${goal.target} 层糖霜`
  }
  return `收集 ${goal.target} 颗${colors[goal.color]}`
}

export function goalProgress(goal: Goal, score: number, collected: number[], iceBroken: number) {
  if (goal.kind === 'score') {
    return Math.min(1, score / goal.target)
  }
  if (goal.kind === 'ice') {
    return Math.min(1, iceBroken / goal.target)
  }
  return Math.min(1, collected[goal.color] / goal.target)
}

export function goalDone(goal: Goal, score: number, collected: number[], iceBroken: number) {
  return goalProgress(goal, score, collected, iceBroken) >= 1
}
