import type { HitTarget2D, Text2D } from '@wevu/pixijs/2d'
import type { MiniGameContext } from '@wevu/pixijs/game'
import type { CanvasTarget, Game } from '../types'
import type { CellPos } from './match/board'
import type { Actions } from './match/paint'
import { createRenderer2D } from '@wevu/pixijs/2d'
import { createTapGesture, getViewportContent } from '@wevu/pixijs/game'
import { Board, SIZE, mulberry32 } from './match/board'
import { LEVELS, goalDone, goalLabel, goalProgress, iceMap } from './match/levels'
import { SWEETS, candy, control, cream, disk, gold, mint, night, plum, rect, star, text } from './match/paint'
import { BOARD_X, BOARD_Y, MatchView, hitCell } from './match/view'

interface Progress {
  unlocked: number
  stars: number[]
  best: number
}

type Screen = 'home' | 'map' | 'play'

const PRAISE = ['不错', '漂亮', '精彩', '糖爆', '星雨', '无敌']

function decodeProgress(value: unknown): Progress | undefined {
  if (!value || typeof value !== 'object') {
    return undefined
  }
  const data = value as Progress
  if (!Number.isInteger(data.unlocked) || data.unlocked < 1 || data.unlocked > LEVELS.length) {
    return undefined
  }
  if (!Array.isArray(data.stars) || data.stars.length !== LEVELS.length) {
    return undefined
  }
  if (typeof data.best !== 'number') {
    return undefined
  }
  return { unlocked: data.unlocked, stars: data.stars.map(n => Math.max(0, Math.min(3, Number(n) || 0))), best: data.best }
}

export function createGame(canvas: CanvasTarget, context: MiniGameContext): Game {
  const renderer = createRenderer2D(canvas)
  const background = renderer.stage.rect({ width: 0, height: 0, color: night })
  const stage = renderer.stage.group({ clipRect: { width: 360, height: 696 } })
  const save = context.createSave('xing-tang-xiao:progress', {
    decode: decodeProgress,
    onError: () => {
      canSave = false
    },
  })
  let canSave = true
  const progress = save.read() ?? { unlocked: 1, stars: Array.from({ length: LEVELS.length }, () => 0), best: 0 }
  let screen: Screen = 'home'
  let root = stage.group()
  let overlay = stage.group()
  const actions: Actions = new Map()
  const dialogs: Actions = new Map()
  let view: MatchView | undefined
  let board: Board | undefined
  let levelIndex = 0
  let score = 0
  let moves = 0
  let collected = Array.from({ length: 6 }, () => 0)
  let iceBroken = 0
  let comboBest = 0
  let busy = false
  let paused = false
  let ended: 'won' | 'lost' | undefined
  let idle = 0
  let cursor: CellPos = { r: 3, c: 3 }
  let selected: CellPos | undefined
  let dragFrom: CellPos | undefined
  let scoreText: Text2D | undefined
  let movesText: Text2D | undefined
  let goalText: Text2D | undefined
  let goalFill: ReturnType<typeof rect> | undefined
  const point = { x: 0, y: 0 }

  const tap = createTapGesture<HitTarget2D>({
    pick: (x, y) => renderer.stage.hitTest(x, y, node => currentActions().has(node)),
    onPressChange(node, pressed) {
      node.alpha = pressed ? 0.7 : 1
      context.invalidate()
    },
    onTap: node => currentActions().get(node)?.(),
  })

  function currentActions() {
    return ended || paused || screen !== 'play' ? (dialogs.size ? dialogs : actions) : actions
  }

  function persist() {
    if (canSave) {
      canSave = save.write(progress)
    }
  }

  function clearOverlay() {
    stage.removeChild(overlay)
    overlay = stage.group()
    dialogs.clear()
  }

  function clearScene() {
    actions.clear()
    stage.removeChild(root)
    root = stage.group()
    clearOverlay()
    view = undefined
    board = undefined
    busy = false
    paused = false
    ended = undefined
    selected = undefined
    dragFrom = undefined
  }

  function showHome() {
    screen = 'home'
    clearScene()
    rect(root, 0, 0, 360, 696, night)
    for (let i = 0; i < 18; i++) {
      disk(root, 20 + (i * 47) % 330, 40 + (i * 73) % 620, 10 + (i % 4) * 4, i % 2 ? '#3b2160' : '#4a246e', 0.55)
    }
    text(root, '星 糖 消', 180, 118, 48, cream)
    text(root, '滑动交换 · 连消停不下来', 180, 162, 16, mint, 'center', false)
    const demo = root.group({ x: 180, y: 280 })
    for (let i = 0; i < 6; i++) {
      const gem = demo.group({ x: Math.cos(i) * 78, y: Math.sin(i * 1.3) * 36 })
      disk(gem, 0, 0, 22, SWEETS[i].fill)
      disk(gem, -6, -7, 6, SWEETS[i].shine, 0.85)
    }
    text(root, `已解锁 ${progress.unlocked} / ${LEVELS.length} 关`, 180, 400, 16, gold)
    text(root, `最高分 ${progress.best}`, 180, 428, 15, cream, 'center', false)
    control(root, actions, '开始消除', 70, 500, 220, 56, () => startLevel(Math.min(progress.unlocked, LEVELS.length) - 1), true)
    control(root, actions, '选择关卡', 70, 572, 220, 48, showMap)
  }

  function showMap() {
    screen = 'map'
    clearScene()
    rect(root, 0, 0, 360, 696, night)
    text(root, '糖罐地图', 180, 48, 28)
    control(root, actions, '返回', 16, 24, 64, 36, showHome)
    LEVELS.forEach((level, index) => {
      const col = index % 4
      const row = Math.floor(index / 4)
      const x = 28 + col * 82
      const y = 96 + row * 92
      const locked = index >= progress.unlocked
      const tile = rect(root, x, y, 70, 78, locked ? '#2a1840' : plum, 12)
      text(root, locked ? '锁' : `${index + 1}`, x + 35, y + 28, 20, locked ? '#7a628f' : cream)
      for (let s = 0; s < 3; s++) {
        star(root, x + 18 + s * 17, y + 56, 6, progress.stars[index] > s)
      }
      if (!locked) {
        actions.set(tile, () => startLevel(index))
      }
    })
  }

  function startLevel(index: number) {
    screen = 'play'
    clearScene()
    levelIndex = index
    const level = LEVELS[index]
    board = new Board(mulberry32(1000 + index * 97), level.colors)
    board.fillFresh(iceMap(level, 50 + index * 13))
    score = 0
    moves = level.moves
    collected = Array.from({ length: 6 }, () => 0)
    iceBroken = 0
    comboBest = 0
    idle = 0
    drawPlay()
    view = new MatchView(root)
    view.mount(board)
    refreshHud()
  }

  function drawPlay() {
    const level = LEVELS[levelIndex]
    rect(root, 0, 0, 360, 696, night)
    rect(root, 0, 0, 360, 150, plum)
    text(root, `第 ${levelIndex + 1} 关`, 24, 28, 14, mint, 'left')
    text(root, level.name, 180, 28, 16, cream)
    scoreText = text(root, '0', 24, 62, 26, gold, 'left')
    movesText = text(root, `${moves}`, 336, 62, 26, cream, 'right')
    text(root, '分数', 24, 88, 12, mint, 'left', false)
    text(root, '步数', 336, 88, 12, mint, 'right', false)
    goalText = text(root, goalLabel(level.goal, SWEETS.map(item => item.name)), 180, 112, 14, cream)
    rect(root, 40, 132, 280, 8, '#1a0b2e', 4)
    goalFill = rect(root, 40, 132, 8, 8, candy, 4)
    control(root, actions, '暂停', 16, 640, 72, 40, togglePause)
    control(root, actions, '提示', 144, 640, 72, 40, showHint)
    control(root, actions, '重开', 272, 640, 72, 40, () => startLevel(levelIndex))
    text(root, '点选或滑向相邻糖果', 180, 616, 13, '#cbb6e0', 'center', false)
  }

  function refreshHud() {
    const level = LEVELS[levelIndex]
    if (scoreText) {
      scoreText.text = `${score}`
    }
    if (movesText) {
      movesText.text = `${moves}`
      movesText.color = moves <= 5 ? candy : cream
    }
    if (goalText) {
      const extra = level.goal.kind === 'collect'
        ? `  ${collected[level.goal.color]}/${level.goal.target}`
        : level.goal.kind === 'ice'
          ? `  ${iceBroken}/${level.goal.target}`
          : `  ${Math.min(score, level.goal.target)}/${level.goal.target}`
      goalText.text = goalLabel(level.goal, SWEETS.map(item => item.name)) + extra
    }
    if (goalFill) {
      const progress = goalProgress(level.goal, score, collected, iceBroken)
      goalFill.visible = progress > 0
      goalFill.width = Math.max(8, 280 * progress)
    }
  }

  function togglePause() {
    if (screen !== 'play' || ended) {
      return
    }
    paused = !paused
    if (paused) {
      showDialog('先歇一口', '糖果不会逃走', [['继续', togglePause], ['回地图', showMap]])
    }
    else {
      clearOverlay()
    }
  }

  function showHint() {
    if (!board || busy || paused || ended) {
      return
    }
    const hint = board.findHint()
    if (view) {
      view.hint = hint
    }
    idle = 0
  }

  function showDialog(title: string, subtitle: string, buttons: Array<[string, () => void]>) {
    clearOverlay()
    rect(overlay, 0, 0, 360, 696, '#090412', 0, 0.62)
    rect(overlay, 36, 210, 288, 250, plum, 18)
    text(overlay, title, 180, 258, 28, cream)
    text(overlay, subtitle, 180, 298, 15, mint, 'center', false)
    buttons.forEach(([label, action], index) => {
      control(overlay, dialogs, label, 70, 340 + index * 54, 220, 46, action, index === 0)
    })
  }

  function finishIfNeeded() {
    if (!board || ended) {
      return
    }
    const level = LEVELS[levelIndex]
    if (goalDone(level.goal, score, collected, iceBroken)) {
      ended = 'won'
      const stars = score >= level.stars[2] ? 3 : score >= level.stars[1] ? 2 : 1
      progress.stars[levelIndex] = Math.max(progress.stars[levelIndex], stars)
      progress.unlocked = Math.max(progress.unlocked, Math.min(LEVELS.length, levelIndex + 2))
      progress.best = Math.max(progress.best, score)
      persist()
      const next = levelIndex + 1 < LEVELS.length
      showDialog('过关！', `${stars} 星 · ${score} 分 · 最长连消 ${comboBest}`, [
        [next ? '下一关' : '回地图', next ? () => startLevel(levelIndex + 1) : showMap],
        ['再来一次', () => startLevel(levelIndex)],
      ])
      return
    }
    if (moves <= 0) {
      ended = 'lost'
      showDialog('步数用完', '差一点点，再来一局就能爆糖', [
        ['重试本关', () => startLevel(levelIndex)],
        ['回地图', showMap],
      ])
    }
  }

  function applyStep(step: ReturnType<Board['settle']>[number]) {
    score += step.score
    iceBroken += step.iceBroken
    comboBest = Math.max(comboBest, step.combo)
    step.collected.forEach((n, i) => {
      collected[i] += n
    })
    refreshHud()
    if (view) {
      const label = step.combo >= 2 ? `${PRAISE[Math.min(PRAISE.length, step.combo) - 1]} x${step.combo}` : `+${step.score}`
      view.float(label, 180, 200, step.combo >= 3 ? gold : cream)
    }
    if (step.combo >= 2) {
      void context.vibrate(step.combo >= 4 ? 'medium' : 'light')
    }
  }

  function playSteps(steps: ReturnType<Board['settle']>, index: number) {
    if (!view || !board) {
      busy = false
      return
    }
    if (index >= steps.length) {
      view.sync(board)
      if (board.shuffleIfStuck()) {
        view.sync(board)
        view.float('重新铺糖', 180, 360, mint)
      }
      busy = false
      finishIfNeeded()
      return
    }
    const step = steps[index]
    applyStep(step)
    view.animateCascade(step, () => playSteps(steps, index + 1))
  }

  function attemptSwap(a: CellPos, b: CellPos) {
    if (!board || !view || busy || paused || ended) {
      return
    }
    if (!board.canSwap(a.r, a.c, b.r, b.c)) {
      return
    }
    busy = true
    idle = 0
    view.hint = undefined
    view.selected = undefined
    selected = undefined
    view.animateSwap(a, b, false, () => {
      const outcome = board!.trySwap(a.r, a.c, b.r, b.c)
      if (!outcome.ok) {
        view!.animateSwap(a, b, true, () => {
          busy = false
        })
        return
      }
      view!.swapGems(a, b)
      moves--
      refreshHud()
      playSteps(board!.settle(outcome.seed, b), 0)
    })
  }

  function tapCell(cell: CellPos) {
    if (!board || busy || paused || ended) {
      return
    }
    const piece = board.piece(cell.r, cell.c)
    if (!selected) {
      selected = cell
      if (view) {
        view.selected = cell
      }
      if (piece && piece.special !== 0 && piece.ice === 0) {
        // keep selection; double-tap activates later
      }
      return
    }
    if (selected.r === cell.r && selected.c === cell.c) {
      if (piece && piece.special !== 0 && piece.ice === 0) {
        busy = true
        moves--
        refreshHud()
        const steps = board.settle([{ r: cell.r, c: cell.c }], cell)
        playSteps(steps, 0)
      }
      selected = undefined
      if (view) {
        view.selected = undefined
      }
      return
    }
    if (Math.abs(selected.r - cell.r) + Math.abs(selected.c - cell.c) === 1) {
      attemptSwap(selected, cell)
      return
    }
    selected = cell
    if (view) {
      view.selected = cell
    }
  }

  showHome()

  return {
    frameMode: 'continuous',
    keepScreenOn: true,
    resize(viewport) {
      const area = getViewportContent(viewport)
      renderer.resize(viewport.width, viewport.height, viewport.pixelRatio)
      background.width = viewport.width
      background.height = viewport.height
      const scale = Math.min(area.width / 360, area.height / 696)
      stage.visible = scale > 0
      stage.scaleX = stage.scaleY = scale
      stage.x = area.x + (area.width - 360 * scale) / 2
      stage.y = area.y + (area.height - 696 * scale) / 2
    },
    input(kind, x, y, id, detail) {
      if (!stage.visible || !stage.toLocal(x, y, point)) {
        return
      }
      tap(kind, x, y, id, detail)
      if (screen !== 'play' || paused || ended || busy) {
        return
      }
      const cell = hitCell(point.x, point.y)
      if (kind === 'start') {
        dragFrom = cell
        return
      }
      if (kind === 'move' && dragFrom && cell && (cell.r !== dragFrom.r || cell.c !== dragFrom.c)) {
        if (Math.abs(cell.r - dragFrom.r) + Math.abs(cell.c - dragFrom.c) === 1) {
          attemptSwap(dragFrom, cell)
          dragFrom = undefined
          selected = undefined
        }
        return
      }
      if (kind === 'end') {
        if (cell && dragFrom && cell.r === dragFrom.r && cell.c === dragFrom.c) {
          tapCell(cell)
        }
        dragFrom = undefined
        return
      }
      if (kind === 'cancel') {
        dragFrom = undefined
      }
    },
    keyInput(kind, { code, repeat }) {
      if (kind !== 'down' || !code || repeat) {
        return
      }
      if (screen !== 'play') {
        if (code === 'Enter') {
          if (screen === 'home') {
            startLevel(Math.min(progress.unlocked, LEVELS.length) - 1)
          }
        }
        return
      }
      if (code === 'Escape' || code === 'KeyP') {
        togglePause()
        return
      }
      if (paused || ended || busy) {
        if ((paused || ended) && code === 'Enter') {
          if (paused) {
            togglePause()
          }
        }
        return
      }
      if (code === 'KeyH') {
        showHint()
      }
      const move: Record<string, [number, number]> = {
        ArrowUp: [-1, 0],
        ArrowDown: [1, 0],
        ArrowLeft: [0, -1],
        ArrowRight: [0, 1],
      }
      if (move[code]) {
        cursor = {
          r: Math.max(0, Math.min(SIZE - 1, cursor.r + move[code][0])),
          c: Math.max(0, Math.min(SIZE - 1, cursor.c + move[code][1])),
        }
        selected = cursor
        if (view) {
          view.selected = cursor
        }
      }
      if (code === 'Space' || code === 'Enter') {
        tapCell(cursor)
      }
    },
    suspend() {
      if (screen === 'play' && !paused && !ended) {
        togglePause()
      }
      persist()
    },
    frame(seconds) {
      if (screen === 'play' && view && !paused && !ended) {
        idle += seconds
        if (idle > 4.5 && board && !busy) {
          view.hint = board.findHint()
        }
        view.update(seconds)
      }
      renderer.render()
    },
    snapshot() {
      return {
        phase: ended ?? (screen === 'play' ? 'playing' : 'ready'),
        score,
        level: levelIndex + 1,
      }
    },
  }
}
