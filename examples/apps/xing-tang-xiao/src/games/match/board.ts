export const SIZE = 8
export const COLORS = 6
export const RAINBOW = 6

export type Special = 0 | 1 | 2 | 3 | 4
export const NONE: Special = 0
export const STRIPE_H: Special = 1
export const STRIPE_V: Special = 2
export const BOMB: Special = 3
export const RAIN: Special = 4

export interface Piece {
  color: number
  special: Special
  ice: number
}

export interface CellPos {
  r: number
  c: number
}

export interface ClearedCell extends CellPos {
  color: number
  special: Special
  iced: boolean
}

export interface FallMove extends CellPos {
  fromR: number
  piece: Piece
}

export interface SpawnMove extends CellPos {
  fromR: number
  piece: Piece
}

export interface CascadeStep {
  combo: number
  score: number
  cleared: ClearedCell[]
  created: Array<CellPos & { piece: Piece }>
  falls: FallMove[]
  spawns: SpawnMove[]
  iceBroken: number
  collected: number[]
}

export interface SwapOutcome {
  ok: boolean
  seed?: CellPos[]
}

export type Rng = () => number

export function mulberry32(seed: number): Rng {
  let t = seed >>> 0
  return () => {
    t += 0x6D2B79F5
    let r = Math.imul(t ^ (t >>> 15), 1 | t)
    r ^= r + Math.imul(r ^ (r >>> 7), 61 | r)
    return ((r ^ (r >>> 14)) >>> 0) / 4294967296
  }
}

function clonePiece(piece: Piece): Piece {
  return { color: piece.color, special: piece.special, ice: piece.ice }
}

function key(r: number, c: number) {
  return r * SIZE + c
}

function inBoard(r: number, c: number) {
  return r >= 0 && c >= 0 && r < SIZE && c < SIZE
}

function adjacent(a: CellPos, b: CellPos) {
  return Math.abs(a.r - b.r) + Math.abs(a.c - b.c) === 1
}

export class Board {
  grid: (Piece | null)[][]
  readonly rng: Rng
  colors: number

  constructor(rng: Rng = Math.random, colors = COLORS) {
    this.rng = rng
    this.colors = colors
    this.grid = Array.from({ length: SIZE }, () => Array.from({ length: SIZE }, () => null))
  }

  piece(r: number, c: number) {
    return this.grid[r][c]
  }

  fillFresh(iceMap?: number[][]) {
    for (let attempt = 0; attempt < 80; attempt++) {
      for (let r = 0; r < SIZE; r++) {
        for (let c = 0; c < SIZE; c++) {
          this.grid[r][c] = {
            color: this.pickColor(r, c),
            special: NONE,
            ice: iceMap?.[r]?.[c] ?? 0,
          }
        }
      }
      if (!this.hasMatch() && this.findHint()) {
        return
      }
    }
    this.forceOpening()
  }

  load(grid: (Piece | null)[][]) {
    this.grid = grid.map(row => row.map(cell => (cell ? clonePiece(cell) : null)))
  }

  cloneGrid() {
    return this.grid.map(row => row.map(cell => (cell ? clonePiece(cell) : null)))
  }

  hasMatch() {
    return this.matchMask().some(row => row.some(Boolean))
  }

  findHint(): [CellPos, CellPos] | undefined {
    for (let r = 0; r < SIZE; r++) {
      for (let c = 0; c < SIZE; c++) {
        for (const [dr, dc] of [[0, 1], [1, 0]] as const) {
          const nr = r + dr
          const nc = c + dc
          if (!inBoard(nr, nc) || !this.canSwap(r, c, nr, nc)) {
            continue
          }
          this.swapCells(r, c, nr, nc)
          const matched = this.hasMatch() || this.isRainbowPair(r, c, nr, nc)
          this.swapCells(r, c, nr, nc)
          if (matched) {
            return [{ r, c }, { r: nr, c: nc }]
          }
        }
      }
    }
    return undefined
  }

  canSwap(r1: number, c1: number, r2: number, c2: number) {
    const a = this.grid[r1]?.[c1]
    const b = this.grid[r2]?.[c2]
    return Boolean(a && b && a.ice === 0 && b.ice === 0 && adjacent({ r: r1, c: c1 }, { r: r2, c: c2 }))
  }

  trySwap(r1: number, c1: number, r2: number, c2: number): SwapOutcome {
    if (!this.canSwap(r1, c1, r2, c2)) {
      return { ok: false }
    }
    this.swapCells(r1, c1, r2, c2)
    const rainbow = this.rainbowActivation(r1, c1, r2, c2)
    if (!rainbow && !this.hasMatch()) {
      this.swapCells(r1, c1, r2, c2)
      return { ok: false }
    }
    return { ok: true, seed: rainbow }
  }

  settle(seed?: CellPos[], prefer?: CellPos) {
    return this.resolveAll(seed, prefer)
  }

  shuffleIfStuck() {
    return this.ensurePlayable()
  }

  private pickColor(r: number, c: number) {
    for (let i = 0; i < 12; i++) {
      const color = Math.floor(this.rng() * this.colors)
      const left = c >= 2 && this.grid[r][c - 1]?.color === color && this.grid[r][c - 2]?.color === color
      const up = r >= 2 && this.grid[r - 1][c]?.color === color && this.grid[r - 2][c]?.color === color
      if (!left && !up) {
        return color
      }
    }
    return Math.floor(this.rng() * this.colors)
  }

  private forceOpening() {
    for (let r = 0; r < SIZE; r++) {
      for (let c = 0; c < SIZE; c++) {
        this.grid[r][c] = { color: (r + c) % this.colors, special: NONE, ice: this.grid[r][c]?.ice ?? 0 }
      }
    }
    this.grid[0][0] = { color: 0, special: NONE, ice: 0 }
    this.grid[0][1] = { color: 1, special: NONE, ice: 0 }
    this.grid[0][2] = { color: 0, special: NONE, ice: 0 }
    this.grid[1][1] = { color: 0, special: NONE, ice: 0 }
  }

  private swapCells(r1: number, c1: number, r2: number, c2: number) {
    const tmp = this.grid[r1][c1]
    this.grid[r1][c1] = this.grid[r2][c2]
    this.grid[r2][c2] = tmp
  }

  private isRainbowPair(r1: number, c1: number, r2: number, c2: number) {
    const a = this.grid[r1][c1]
    const b = this.grid[r2][c2]
    return Boolean(a && b && (a.special === RAIN || b.special === RAIN))
  }

  private rainbowActivation(r1: number, c1: number, r2: number, c2: number): CellPos[] | undefined {
    const a = this.grid[r1][c1]
    const b = this.grid[r2][c2]
    if (!a || !b) {
      return undefined
    }
    if (a.special === RAIN || b.special === RAIN) {
      return [{ r: r1, c: c1 }, { r: r2, c: c2 }]
    }
    return undefined
  }

  private matchMask() {
    const mask = Array.from({ length: SIZE }, () => Array.from({ length: SIZE }, () => false))
    for (let r = 0; r < SIZE; r++) {
      let c = 0
      while (c < SIZE) {
        const color = this.grid[r][c]?.color
        let end = c + 1
        while (end < SIZE && color !== undefined && color < RAINBOW && this.grid[r][end]?.color === color) {
          end++
        }
        if (color !== undefined && color < RAINBOW && end - c >= 3) {
          for (let i = c; i < end; i++) {
            mask[r][i] = true
          }
        }
        c = end
      }
    }
    for (let c = 0; c < SIZE; c++) {
      let r = 0
      while (r < SIZE) {
        const color = this.grid[r][c]?.color
        let end = r + 1
        while (end < SIZE && color !== undefined && color < RAINBOW && this.grid[end][c]?.color === color) {
          end++
        }
        if (color !== undefined && color < RAINBOW && end - r >= 3) {
          for (let i = r; i < end; i++) {
            mask[i][c] = true
          }
        }
        r = end
      }
    }
    return mask
  }

  private groups(mask: boolean[][]) {
    const seen = Array.from({ length: SIZE }, () => Array.from({ length: SIZE }, () => false))
    const groups: CellPos[][] = []
    for (let r = 0; r < SIZE; r++) {
      for (let c = 0; c < SIZE; c++) {
        if (!mask[r][c] || seen[r][c]) {
          continue
        }
        const color = this.grid[r][c]?.color
        const stack = [{ r, c }]
        const group: CellPos[] = []
        seen[r][c] = true
        while (stack.length) {
          const cur = stack.pop()!
          group.push(cur)
          for (const [dr, dc] of [[0, 1], [0, -1], [1, 0], [-1, 0]] as const) {
            const nr = cur.r + dr
            const nc = cur.c + dc
            if (inBoard(nr, nc) && mask[nr][nc] && !seen[nr][nc] && this.grid[nr][nc]?.color === color) {
              seen[nr][nc] = true
              stack.push({ r: nr, c: nc })
            }
          }
        }
        groups.push(group)
      }
    }
    return groups
  }

  private classify(group: CellPos[]) {
    const rows = new Map<number, number>()
    const cols = new Map<number, number>()
    for (const cell of group) {
      rows.set(cell.r, (rows.get(cell.r) ?? 0) + 1)
      cols.set(cell.c, (cols.get(cell.c) ?? 0) + 1)
    }
    const longRow = [...rows.values()].some(n => n >= 5)
    const longCol = [...cols.values()].some(n => n >= 5)
    const row4 = [...rows.values()].some(n => n >= 4)
    const col4 = [...cols.values()].some(n => n >= 4)
    const bent = rows.size > 1 && cols.size > 1
    if (longRow || longCol || group.length >= 5 && !bent) {
      return RAIN
    }
    if (bent && (row4 || col4 || group.length >= 5)) {
      return BOMB
    }
    if (bent) {
      return BOMB
    }
    if (row4) {
      return STRIPE_V
    }
    if (col4) {
      return STRIPE_H
    }
    return NONE
  }

  private spawnCell(group: CellPos[], prefer?: CellPos) {
    if (prefer && group.some(cell => cell.r === prefer.r && cell.c === prefer.c)) {
      return prefer
    }
    const rows = new Map<number, CellPos[]>()
    const cols = new Map<number, CellPos[]>()
    for (const cell of group) {
      rows.set(cell.r, [...(rows.get(cell.r) ?? []), cell])
      cols.set(cell.c, [...(cols.get(cell.c) ?? []), cell])
    }
    for (const cell of group) {
      if ((rows.get(cell.r)?.length ?? 0) >= 3 && (cols.get(cell.c)?.length ?? 0) >= 3) {
        return cell
      }
    }
    return group[Math.floor(group.length / 2)]
  }

  private resolveAll(seedClear: CellPos[] | undefined, prefer?: CellPos) {
    const steps: CascadeStep[] = []
    let combo = 0
    let pending = seedClear
    while (combo < 24) {
      const mask = this.matchMask()
      const matched = mask.some(row => row.some(Boolean))
      if (!pending && !matched) {
        break
      }
      combo++
      steps.push(this.resolveOnce(combo, pending, prefer))
      pending = undefined
      prefer = undefined
    }
    return steps
  }

  private resolveOnce(combo: number, seed: CellPos[] | undefined, prefer?: CellPos): CascadeStep {
    const mask = this.matchMask()
    const groups = this.groups(mask)
    const clear = new Set<number>()
    const created: Array<CellPos & { piece: Piece }> = []
    const activated = new Set<number>()

    const mark = (r: number, c: number) => {
      if (inBoard(r, c) && this.grid[r][c]) {
        clear.add(key(r, c))
      }
    }

    if (seed) {
      for (const cell of seed) {
        mark(cell.r, cell.c)
      }
      this.applyRainbowSeed(seed, mark)
    }

    for (const group of groups) {
      for (const cell of group) {
        mark(cell.r, cell.c)
      }
      const special = this.classify(group)
      if (special !== NONE) {
        const at = this.spawnCell(group, prefer)
        const color = special === RAIN ? RAINBOW : (this.grid[at.r][at.c]?.color ?? 0)
        created.push({ r: at.r, c: at.c, piece: { color, special, ice: 0 } })
      }
    }

    const queue = [...clear]
    while (queue.length) {
      const id = queue.pop()!
      if (activated.has(id)) {
        continue
      }
      activated.add(id)
      const r = Math.floor(id / SIZE)
      const c = id % SIZE
      const piece = this.grid[r][c]
      if (!piece || piece.special === NONE || piece.ice > 0) {
        continue
      }
      if (created.some(item => item.r === r && item.c === c)) {
        continue
      }
      this.blast(piece, r, c, mark, queue, clear)
    }

    const createdKeys = new Set(created.map(item => key(item.r, item.c)))
    const cleared: ClearedCell[] = []
    const collected = Array.from({ length: COLORS }, () => 0)
    let iceBroken = 0
    let score = 0

    for (const id of clear) {
      const r = Math.floor(id / SIZE)
      const c = id % SIZE
      const piece = this.grid[r][c]
      if (!piece) {
        continue
      }
      if (createdKeys.has(id)) {
        continue
      }
      if (piece.ice > 0) {
        piece.ice--
        iceBroken++
        cleared.push({ r, c, color: piece.color, special: piece.special, iced: true })
        score += 40
        continue
      }
      cleared.push({ r, c, color: piece.color, special: piece.special, iced: false })
      if (piece.color < COLORS) {
        collected[piece.color]++
      }
      score += 30 + piece.special * 40
      this.grid[r][c] = null
    }

    for (const item of created) {
      this.grid[item.r][item.c] = clonePiece(item.piece)
    }

    score = Math.round(score * (1 + (combo - 1) * 0.5) + created.length * 80)
    const falls = this.collapse()
    const spawns = this.refill()
    return { combo, score, cleared, created, falls, spawns, iceBroken, collected }
  }

  private applyRainbowSeed(seed: CellPos[], mark: (r: number, c: number) => void) {
    if (seed.length < 2) {
      return
    }
    const a = this.grid[seed[0].r][seed[0].c]
    const b = this.grid[seed[1].r][seed[1].c]
    if (!a || !b) {
      return
    }
    const rainbow = a.special === RAIN ? a : b.special === RAIN ? b : undefined
    const other = rainbow === a ? b : a
    if (!rainbow) {
      return
    }
    if (other.special === RAIN) {
      for (let r = 0; r < SIZE; r++) {
        for (let c = 0; c < SIZE; c++) {
          mark(r, c)
        }
      }
      return
    }
    const target = other.color
    for (let r = 0; r < SIZE; r++) {
      for (let c = 0; c < SIZE; c++) {
        const piece = this.grid[r][c]
        if (piece && piece.color === target) {
          if (other.special === STRIPE_H || other.special === STRIPE_V) {
            piece.special = this.rng() < 0.5 ? STRIPE_H : STRIPE_V
          }
          else if (other.special === BOMB) {
            piece.special = BOMB
          }
          mark(r, c)
        }
      }
    }
  }

  private blast(
    piece: Piece,
    r: number,
    c: number,
    mark: (r: number, c: number) => void,
    queue: number[],
    clear: Set<number>,
  ) {
    const add = (nr: number, nc: number) => {
      if (!inBoard(nr, nc) || !this.grid[nr][nc]) {
        return
      }
      const id = key(nr, nc)
      if (!clear.has(id)) {
        mark(nr, nc)
        queue.push(id)
      }
    }
    if (piece.special === STRIPE_H) {
      for (let i = 0; i < SIZE; i++) {
        add(r, i)
      }
    }
    else if (piece.special === STRIPE_V) {
      for (let i = 0; i < SIZE; i++) {
        add(i, c)
      }
    }
    else if (piece.special === BOMB) {
      for (let dr = -1; dr <= 1; dr++) {
        for (let dc = -1; dc <= 1; dc++) {
          add(r + dr, c + dc)
        }
      }
    }
    else if (piece.special === RAIN) {
      const color = this.mostCommonColor()
      for (let nr = 0; nr < SIZE; nr++) {
        for (let nc = 0; nc < SIZE; nc++) {
          if (this.grid[nr][nc]?.color === color) {
            add(nr, nc)
          }
        }
      }
    }
  }

  private mostCommonColor() {
    const counts = Array.from({ length: this.colors }, () => 0)
    for (const row of this.grid) {
      for (const piece of row) {
        if (piece && piece.color < this.colors) {
          counts[piece.color]++
        }
      }
    }
    let best = 0
    for (let i = 1; i < counts.length; i++) {
      if (counts[i] > counts[best]) {
        best = i
      }
    }
    return best
  }

  private collapse() {
    const falls: FallMove[] = []
    for (let c = 0; c < SIZE; c++) {
      let write = SIZE - 1
      for (let r = SIZE - 1; r >= 0; r--) {
        const piece = this.grid[r][c]
        if (!piece) {
          continue
        }
        if (write !== r) {
          this.grid[write][c] = piece
          this.grid[r][c] = null
          falls.push({ r: write, c, fromR: r, piece: clonePiece(piece) })
        }
        write--
      }
    }
    return falls
  }

  private refill() {
    const spawns: SpawnMove[] = []
    for (let c = 0; c < SIZE; c++) {
      let missing = 0
      for (let r = 0; r < SIZE; r++) {
        if (!this.grid[r][c]) {
          missing++
        }
      }
      let spawned = 0
      for (let r = 0; r < SIZE; r++) {
        if (this.grid[r][c]) {
          continue
        }
        const piece = { color: Math.floor(this.rng() * this.colors), special: NONE, ice: 0 }
        this.grid[r][c] = piece
        spawned++
        spawns.push({ r, c, fromR: r - missing, piece: clonePiece(piece) })
      }
      void spawned
    }
    return spawns
  }

  private ensurePlayable() {
    if (this.findHint()) {
      return false
    }
    const ice = this.grid.map(row => row.map(cell => cell?.ice ?? 0))
    const bag: Piece[] = []
    for (const row of this.grid) {
      for (const cell of row) {
        if (cell) {
          bag.push({ color: cell.color, special: cell.special, ice: 0 })
        }
      }
    }
    for (let attempt = 0; attempt < 40; attempt++) {
      for (let i = bag.length - 1; i > 0; i--) {
        const j = Math.floor(this.rng() * (i + 1))
        const tmp = bag[i]
        bag[i] = bag[j]
        bag[j] = tmp
      }
      let i = 0
      for (let r = 0; r < SIZE; r++) {
        for (let c = 0; c < SIZE; c++) {
          const piece = bag[i++]
          this.grid[r][c] = { color: piece.color, special: piece.special, ice: ice[r][c] }
        }
      }
      if (!this.hasMatch() && this.findHint()) {
        return true
      }
    }
    this.fillFresh(ice)
    return true
  }
}
