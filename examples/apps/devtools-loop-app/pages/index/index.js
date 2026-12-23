Page({
  data: {
    count: 0,
    message: 'DevTools loop fixture ready'
  },
  onLoad() {
    console.log('DevTools loop fixture ready')
    wx.setStorageSync('fixture', 'devtools-loop')
  },
  onTap() {
    this.setData({ count: this.data.count + 1 })
    console.log('count', this.data.count)
    wx.setStorageSync('count', this.data.count)
  }
})
