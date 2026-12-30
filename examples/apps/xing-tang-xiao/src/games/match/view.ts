import type { Container2D } from '@wevu/pixijs/2d'
import type { Board, CascadeStep, CellPos, Piece } from './board'
import { SIZE } from './board'
import { disk, paintCandy, rect } from './paint'

export const CELL = 40
export const BOARD = CELL * SIZE
export const BOARD_X = 20
export const BOARD_Y = 168

interface GemView {
  root: Container2D
  piece: Piece
}

interface Particle {
  node: Container2D
  vx: number
  vy: number
  life: number
  max: number
}

interface Floater {
  node: Container2D
  life: number
}

interface Tween {
  node: Container2D
  x0: number
  y0: number
  x1: number
  y1: number
  s0: number
  s1: number
  a0: number
  a1: number
  t: number
  d: number
  done?: () => void
}

function ease(t: number) {
  return 1 - (1 - t) ** 3
}

export function cellCenter(r: number, c: number) {
  return { x: BOARD_X + c * CELL + CELL / 2, y: BOARD_Y + r * CELL + CELL / 2 }
}

export function hitCell(x: number, y: number): CellPos | undefined {
  const c = Math.floor((x - BOARD_X) / CELL)
  const r = Math.floor((y - BOARD_Y) / CELL)
  if (r < 0 || c < 0 || r >= SIZE || c >= SIZE) {
    return undefined
  }
  return { r, c }
}

export class MatchView {
  readonly board: Container2D
  readonly layer: Container2D
  readonly fx: Container2D
  gems: (GemView | undefined)[][]
  particles: Particle[] = []
  floaters: Floater[] = []
  tweens: Tween[] = []
  shake = 0
  hint?: [CellPos, CellPos]
  selected?: CellPos
  pulse = 0

  constructor(stage: Container2D) {
    this.board = stage.group()
    this.fx = stage.group()
    this.gems = Array.from({ length: SIZE }, () => Array.from({ length: SIZE }, () => undefined))
    rect(this.board, BOARD_X - 8, BOARD_Y - 8, BOARD + 16, BOARD + 16, '#2a1248', 18)
    rect(this.board, BOARD_X - 4, BOARD_Y - 4, BOARD + 8, BOARD + 8, '#3d1d63', 16)
    for (let r = 0; r < SIZE; r++) {
      for (let c = 0; c < SIZE; c++) {
        rect(this.board, BOARD_X + c * CELL + 2, BOARD_Y + r * CELL + 2, CELL - 4, CELL - 4, (r + c) % 2 ? '#341854' : '#3a1c5c', 8)
      }
    }
    this.layer = this.board.group()
  }

  busy() {
    return this.tweens.length > 0
  }

  mount(board: Board) {
    for (let r = 0; r < SIZE; r++) {
      for (let c = 0; c < SIZE; c++) {
        this.replace(r, c, board.piece(r, c) ?? undefined)
      }
    }
  }

  replace(r: number, c: number, piece?: Piece) {
    const prev = this.gems[r][c]
    if (prev) {
      this.layer.removeChild(prev.root)
      this.gems[r][c] = undefined
    }
    if (!piece) {
      return
    }
    const root = this.layer.group()
    const at = cellCenter(r, c)
    root.x = at.x
    root.y = at.y
    paintCandy(root, piece, CELL - 4)
    this.gems[r][c] = { root, piece: { ...piece } }
  }

  sync(board: Board) {
    for (let r = 0; r < SIZE; r++) {
      for (let c = 0; c < SIZE; c++) {
        const piece = board.piece(r, c)
        const view = this.gems[r][c]
        if (!piece) {
          this.replace(r, c)
          continue
        }
        if (!view || view.piece.color !== piece.color || view.piece.special !== piece.special || view.piece.ice !== piece.ice) {
          this.replace(r, c, piece)
        }
        else {
          const at = cellCenter(r, c)
          view.root.x = at.x
          view.root.y = at.y
          view.root.scaleX = view.root.scaleY = 1
          view.root.alpha = 1
        }
      }
    }
  }

  tween(node: Container2D, x1: number, y1: number, d: number, s1 = 1, a1 = 1, done?: () => void) {
    this.tweens.push({
      node,
      x0: node.x,
      y0: node.y,
      x1,
      y1,
      s0: node.scaleX,
      s1,
      a0: node.alpha,
      a1,
      t: 0,
      d,
      done,
    })
  }

  swapGems(a: CellPos, b: CellPos) {
    const ga = this.gems[a.r][a.c]
    this.gems[a.r][a.c] = this.gems[b.r][b.c]
    this.gems[b.r][b.c] = ga
  }

  animateSwap(a: CellPos, b: CellPos, reverse: boolean, done: () => void) {
    const ga = this.gems[a.r][a.c]
    const gb = this.gems[b.r][b.c]
    if (!ga || !gb) {
      done()
      return
    }
    const pa = cellCenter(a.r, a.c)
    const pb = cellCenter(b.r, b.c)
    let left = 2
    const finish = () => {
      left--
      if (left === 0) {
        done()
      }
    }
    this.tween(ga.root, reverse ? pa.x : pb.x, reverse ? pa.y : pb.y, 0.16, 1, 1, finish)
    this.tween(gb.root, reverse ? pb.x : pa.x, reverse ? pb.y : pa.y, 0.16, 1, 1, finish)
  }

  animateCascade(step: CascadeStep, done: () => void) {
    let pending = 0
    const finish = () => {
      pending--
      if (pending <= 0) {
        done()
      }
    }
    for (const cell of step.cleared) {
      const gem = this.gems[cell.r][cell.c]
      if (!gem) {
        continue
      }
      pending++
      this.burst(gem.root.x, gem.root.y, cell.color)
      if (cell.iced) {
        this.tween(gem.root, gem.root.x, gem.root.y, 0.18, 1.08, 1, finish)
      }
      else {
        this.tween(gem.root, gem.root.x, gem.root.y - 8, 0.2, 0.2, 0, () => {
          this.replace(cell.r, cell.c)
          finish()
        })
      }
    }
    for (const item of step.created) {
      this.replace(item.r, item.c, item.piece)
      const gem = this.gems[item.r][item.c]
      if (gem) {
        gem.root.scaleX = gem.root.scaleY = 0.2
        pending++
        this.tween(gem.root, gem.root.x, gem.root.y, 0.22, 1.12, 1, () => {
          gem.root.scaleX = gem.root.scaleY = 1
          finish()
        })
      }
    }
    if (step.cleared.length >= 6 || step.combo >= 3) {
      this.shake = Math.min(10, 3 + step.combo * 1.4)
    }
    if (pending === 0) {
      this.animateFalls(step, done)
      return
    }
    const waitClear = () => {
      if (this.tweens.length) {
        return
      }
      this.animateFalls(step, done)
    }
    this.afterClear = waitClear
  }

  afterClear?: () => void

  animateFalls(step: CascadeStep, done: () => void) {
    const next: (GemView | undefined)[][] = Array.from({ length: SIZE }, () => Array.from({ length: SIZE }, () => undefined))
    const claimed = new Set<string>()
    for (const fall of step.falls) {
      const gem = this.gems[fall.fromR][fall.c]
      if (gem) {
        next[fall.r][fall.c] = gem
        claimed.add(`${fall.fromR},${fall.c}`)
      }
    }
    for (let r = 0; r < SIZE; r++) {
      for (let c = 0; c < SIZE; c++) {
        if (next[r][c]) {
          continue
        }
        const stay = this.gems[r][c]
        const fellAway = step.falls.some(fall => fall.fromR === r && fall.c === c)
        const spawned = step.spawns.some(item => item.r === r && item.c === c)
        if (stay && !fellAway && !spawned && !step.cleared.some(cell => cell.r === r && cell.c === c && !cell.iced)) {
          next[r][c] = stay
        }
      }
    }
    let pending = 0
    const finish = () => {
      pending--
      if (pending <= 0) {
        this.gems = next
        done()
      }
    }
    for (const fall of step.falls) {
      const gem = next[fall.r][fall.c]
      if (!gem) {
        continue
      }
      const at = cellCenter(fall.r, fall.c)
      pending++
      this.tween(gem.root, at.x, at.y, 0.12 + (fall.r - fall.fromR) * 0.04, 1, 1, finish)
    }
    for (const spawn of step.spawns) {
      this.replace(spawn.r, spawn.c, spawn.piece)
      const gem = this.gems[spawn.r][spawn.c]
      if (!gem) {
        continue
      }
      const at = cellCenter(spawn.r, spawn.c)
      gem.root.y = Math.max(BOARD_Y + CELL / 2, cellCenter(spawn.fromR, spawn.c).y)
      next[spawn.r][spawn.c] = gem
      pending++
      this.tween(gem.root, at.x, at.y, 0.16 + Math.max(1, spawn.r - spawn.fromR) * 0.03, 1, 1, finish)
    }
    this.gems = next
    if (pending === 0) {
      done()
    }
  }

  burst(x: number, y: number, color: number) {
    const palette = ['#ff4d6d', '#ff9f1c', '#d4f05a', '#3DDC97', '#4d7cff', '#c77dff', '#fff4dc']
    for (let i = 0; i < 7; i++) {
      const node = this.fx.group({ x, y })
      disk(node, 0, 0, 2 + (i % 3), palette[color] ?? palette[6])
      const angle = (Math.PI * 2 * i) / 7
      this.particles.push({
        node,
        vx: Math.cos(angle) * (40 + i * 8),
        vy: Math.sin(angle) * (40 + i * 8) - 30,
        life: 0.38,
        max: 0.38,
      })
    }
  }

  float(label: string, x: number, y: number, color: string) {
    const node = this.fx.group({ x, y })
    node.text(label, { font: 'bold 22px serif', baseline: 'middle', align: 'center', color })
    this.floaters.push({ node, life: 0.9 })
  }

  update(seconds: number) {
    this.pulse += seconds
    this.shake = Math.max(0, this.shake - seconds * 18)
    this.board.x = this.shake ? Math.sin(this.pulse * 40) * this.shake : 0
    this.board.y = this.shake ? Math.cos(this.pulse * 36) * this.shake * 0.6 : 0
    for (const tween of this.tweens) {
      tween.t += seconds
      const k = ease(Math.min(1, tween.t / tween.d))
      tween.node.x = tween.x0 + (tween.x1 - tween.x0) * k
      tween.node.y = tween.y0 + (tween.y1 - tween.y0) * k
      const scale = tween.s0 + (tween.s1 - tween.s0) * k
      tween.node.scaleX = tween.node.scaleY = scale
      tween.node.alpha = tween.a0 + (tween.a1 - tween.a0) * k
    }
    const finished = this.tweens.filter(tween => tween.t >= tween.d)
    this.tweens = this.tweens.filter(tween => tween.t < tween.d)
    for (const tween of finished) {
      tween.done?.()
    }
    if (this.afterClear && !this.tweens.length) {
      const next = this.afterClear
      this.afterClear = undefined
      next()
    }
    for (const particle of this.particles) {
      particle.life -= seconds
      particle.vy += 180 * seconds
      particle.node.x += particle.vx * seconds
      particle.node.y += particle.vy * seconds
      particle.node.alpha = Math.max(0, particle.life / particle.max)
    }
    for (const particle of this.particles.filter(item => item.life <= 0)) {
      this.fx.removeChild(particle.node)
    }
    this.particles = this.particles.filter(item => item.life > 0)
    for (const floater of this.floaters) {
      floater.life -= seconds
      floater.node.y -= 28 * seconds
      floater.node.alpha = Math.max(0, floater.life / 0.9)
    }
    for (const floater of this.floaters.filter(item => item.life <= 0)) {
      this.fx.removeChild(floater.node)
    }
    this.floaters = this.floaters.filter(item => item.life > 0)
    for (let r = 0; r < SIZE; r++) {
      for (let c = 0; c < SIZE; c++) {
        const gem = this.gems[r][c]
        if (!gem || this.busy()) {
          continue
        }
        const selected = this.selected && this.selected.r === r && this.selected.c === c
        const hinted = this.hint?.some(cell => cell.r === r && cell.c === c)
        const bob = Math.sin(this.pulse * 3 + r + c) * 0.8
        const at = cellCenter(r, c)
        gem.root.y = at.y + bob
        const scale = selected ? 1.12 : hinted ? 1.06 + Math.sin(this.pulse * 8) * 0.05 : 1
        gem.root.scaleX = gem.root.scaleY = scale
      }
    }
  }
}
