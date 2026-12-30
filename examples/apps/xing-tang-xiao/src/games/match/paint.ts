import type { Container2D, HitTarget2D, Rect2D } from '@wevu/pixijs/2d'
import { BOMB, RAIN, STRIPE_H, STRIPE_V, type Piece } from './board'

export const night = '#1a0b2e'
export const plum = '#2b1248'
export const candy = '#ff5d8f'
export const gold = '#ffd166'
export const cream = '#fff4dc'
export const mint = '#7dffd2'
export const ink = '#14081f'

export const SWEETS = [
  { name: '草莓', fill: '#ff4d6d', deep: '#b3123a', shine: '#ffd0d8' },
  { name: '橘子', fill: '#ff9f1c', deep: '#c46a00', shine: '#ffe0a3' },
  { name: '柠檬', fill: '#d4f05a', deep: '#7aa312', shine: '#f4ffc2' },
  { name: '薄荷', fill: '#3DDC97', deep: '#1a8f62', shine: '#c8ffe8' },
  { name: '蓝莓', fill: '#4d7cff', deep: '#243ea8', shine: '#c9d7ff' },
  { name: '葡萄', fill: '#c77dff', deep: '#7b2cbf', shine: '#f0d6ff' },
]

export type Actions = Map<HitTarget2D, () => void>

export function text(
  g: Container2D,
  value: string,
  x: number,
  y: number,
  size: number,
  color = cream,
  align: CanvasTextAlign = 'center',
  bold = true,
) {
  return g.text(value, {
    x,
    y,
    font: `${bold ? 'bold ' : ''}${size}px ${size >= 22 ? 'serif' : 'sans-serif'}`,
    baseline: 'middle',
    align,
    color,
  })
}

export function rect(g: Container2D, x: number, y: number, width: number, height: number, color: string, radius = 0, alpha = 1) {
  return g.rect({ x, y, width, height, color, cornerRadius: radius, alpha })
}

export function disk(g: Container2D, x: number, y: number, r: number, color: string, alpha = 1) {
  return rect(g, x - r, y - r, r * 2, r * 2, color, r, alpha)
}

export function control(
  g: Container2D,
  actions: Actions,
  label: string,
  x: number,
  y: number,
  width: number,
  height: number,
  action: () => void,
  primary = false,
) {
  const body = g.group({ x, y })
  if (primary) {
    rect(body, 0, 4, width, height, '#7a1840', 12)
  }
  const button = rect(body, 0, 0, width, height, primary ? candy : '#3b2160', 12)
  rect(body, 2, 2, width - 4, height * 0.42, '#ffffff', 10, primary ? 0.16 : 0.08)
  text(body, label, width / 2, height / 2 + 1, primary ? 20 : 15, primary ? cream : mint)
  actions.set(button, action)
  return button
}

export function target(actions: Actions, node: Rect2D, action: () => void) {
  actions.set(node, action)
}

export function paintCandy(g: Container2D, piece: Piece, size: number) {
  const s = size
  if (piece.special === RAIN) {
    disk(g, 0, 2, s * 0.42, '#2a1144', 0.35)
    const colors = ['#ff4d6d', '#ff9f1c', '#d4f05a', '#3DDC97', '#4d7cff', '#c77dff']
    for (let i = 0; i < 6; i++) {
      const a0 = (i / 6) * Math.PI * 2 - Math.PI / 2
      const a1 = ((i + 1) / 6) * Math.PI * 2 - Math.PI / 2
      g.polygon([
        0, 0,
        Math.cos(a0) * s * 0.4, Math.sin(a0) * s * 0.4,
        Math.cos(a1) * s * 0.4, Math.sin(a1) * s * 0.4,
      ], { color: colors[i] })
    }
    disk(g, 0, 0, s * 0.16, cream)
    disk(g, -s * 0.12, -s * 0.14, s * 0.07, '#ffffff', 0.8)
    return
  }
  const palette = SWEETS[piece.color] ?? SWEETS[0]
  disk(g, 0, 3, s * 0.4, '#120818', 0.28)
  if (piece.color === 0) {
    disk(g, 0, 0, s * 0.38, palette.deep)
    disk(g, 0, -1, s * 0.34, palette.fill)
  }
  else if (piece.color === 1) {
    rect(g, -s * 0.32, -s * 0.32, s * 0.64, s * 0.64, palette.deep, 12)
    rect(g, -s * 0.28, -s * 0.3, s * 0.56, s * 0.56, palette.fill, 10)
  }
  else if (piece.color === 2) {
    g.polygon([0, -s * 0.4, s * 0.34, 0, 0, s * 0.4, -s * 0.34, 0], { color: palette.deep })
    g.polygon([0, -s * 0.32, s * 0.27, 0, 0, s * 0.32, -s * 0.27, 0], { color: palette.fill })
  }
  else if (piece.color === 3) {
    g.polygon([
      0, -s * 0.4, s * 0.34, -s * 0.18, s * 0.34, s * 0.18, 0, s * 0.4, -s * 0.34, s * 0.18, -s * 0.34, -s * 0.18,
    ], { color: palette.deep })
    g.polygon([
      0, -s * 0.32, s * 0.27, -s * 0.14, s * 0.27, s * 0.14, 0, s * 0.32, -s * 0.27, s * 0.14, -s * 0.27, -s * 0.14,
    ], { color: palette.fill })
  }
  else if (piece.color === 4) {
    g.polygon([0, -s * 0.42, s * 0.36, s * 0.28, -s * 0.36, s * 0.28], { color: palette.deep })
    g.polygon([0, -s * 0.32, s * 0.28, s * 0.22, -s * 0.28, s * 0.22], { color: palette.fill })
  }
  else {
    rect(g, -s * 0.22, -s * 0.38, s * 0.44, s * 0.76, palette.deep, 16)
    rect(g, -s * 0.18, -s * 0.34, s * 0.36, s * 0.68, palette.fill, 14)
  }
  disk(g, -s * 0.12, -s * 0.14, s * 0.08, palette.shine, 0.9)
  if (piece.special === STRIPE_H) {
    rect(g, -s * 0.3, -4, s * 0.6, 3, cream, 2, 0.95)
    rect(g, -s * 0.3, 2, s * 0.6, 3, cream, 2, 0.95)
  }
  else if (piece.special === STRIPE_V) {
    rect(g, -4, -s * 0.3, 3, s * 0.6, cream, 2, 0.95)
    rect(g, 2, -s * 0.3, 3, s * 0.6, cream, 2, 0.95)
  }
  else if (piece.special === BOMB) {
    disk(g, 0, 0, s * 0.16, cream, 0.9)
    disk(g, 0, 0, s * 0.08, palette.deep)
  }
  if (piece.ice > 0) {
    rect(g, -s * 0.4, -s * 0.4, s * 0.8, s * 0.8, '#d9f4ff', 10, piece.ice > 1 ? 0.62 : 0.38)
    rect(g, -s * 0.28, -s * 0.3, s * 0.22, 3, '#ffffff', 2, 0.7)
  }
}

export function star(g: Container2D, x: number, y: number, r: number, filled: boolean) {
  const pts: number[] = []
  for (let i = 0; i < 10; i++) {
    const a = -Math.PI / 2 + i * Math.PI / 5
    const rad = i % 2 === 0 ? r : r * 0.42
    pts.push(x + Math.cos(a) * rad, y + Math.sin(a) * rad)
  }
  g.polygon(pts, { color: filled ? gold : '#5a3d78' })
}
