const title = 'Tap Counter'
const canvas = wx.createCanvas()
const context = canvas.getContext('2d')
let score = 0
let frame = null

function draw(time) {
  const { width, height } = canvas
  context.fillStyle = '#153e40'
  context.fillRect(0, 0, width, height)
  context.fillStyle = '#ffffff'
  context.font = '20px sans-serif'
  context.fillText(title, 24, 48)
  context.fillText('Score: ' + score, 24, 82)
  context.fillStyle = '#f4bf62'
  const offset = (Math.sin(time / 450) + 1) / 2
  context.fillRect(24 + offset * Math.max(0, width - 88), height / 2, 40, 40)
  frame = requestAnimationFrame(draw)
}

wx.onTouchEnd(() => { score += 1 })
wx.onHide(() => {
  if (frame !== null) cancelAnimationFrame(frame)
  frame = null
})
wx.onShow(() => {
  if (frame === null) frame = requestAnimationFrame(draw)
})
draw(0)
