import { Board, NONE, SIZE, STRIPE_H, mulberry32 } from './board.ts'

function assert(condition: unknown, message: string): asserts condition {
  if (!condition) {
    throw new Error(message)
  }
}

function emptyBoard() {
  const board = new Board(mulberry32(7), 5)
  board.load(Array.from({ length: SIZE }, (_, r) => Array.from({ length: SIZE }, (_, c) => ({
    color: (r * 3 + c) % 5,
    special: NONE,
    ice: 0,
  }))))
  return board
}

const fresh = new Board(mulberry32(42), 6)
fresh.fillFresh()
assert(!fresh.hasMatch(), 'fresh board should start without matches')
assert(fresh.findHint(), 'fresh board should have a move')

const board = emptyBoard()
board.grid[7][0] = { color: 1, special: NONE, ice: 0 }
board.grid[7][1] = { color: 1, special: NONE, ice: 0 }
board.grid[7][2] = { color: 2, special: NONE, ice: 0 }
board.grid[6][2] = { color: 1, special: NONE, ice: 0 }
const swapped = board.trySwap(6, 2, 7, 2)
assert(swapped.ok, 'swap that makes three should succeed')
const steps = board.settle(swapped.seed, { r: 7, c: 2 })
assert(steps.length >= 1, 'match should produce a cascade step')
assert(steps[0].cleared.length >= 3, 'at least three candies clear')

const reject = emptyBoard()
const before = JSON.stringify(reject.cloneGrid())
const failed = reject.trySwap(0, 0, 0, 1)
assert(!failed.ok, 'swap without a match should fail')
assert(JSON.stringify(reject.cloneGrid()) === before, 'failed swap restores the board')

const stripe = emptyBoard()
stripe.grid[4][1] = { color: 3, special: NONE, ice: 0 }
stripe.grid[4][2] = { color: 3, special: NONE, ice: 0 }
stripe.grid[4][3] = { color: 3, special: NONE, ice: 0 }
stripe.grid[4][4] = { color: 0, special: NONE, ice: 0 }
stripe.grid[3][4] = { color: 3, special: NONE, ice: 0 }
const four = stripe.trySwap(3, 4, 4, 4)
assert(four.ok, 'four-match swap should succeed')
const fourSteps = stripe.settle(four.seed, { r: 4, c: 4 })
assert(fourSteps[0].created.some(item => item.piece.special === STRIPE_H || item.piece.special === 2), 'four match creates a stripe')

console.log('board tests passed')
