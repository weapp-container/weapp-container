import { startWebGame } from '@wevu/pixijs/game'
import { createGame } from './games/match'

startWebGame(createGame, { canvas: document.querySelector('canvas')! })
