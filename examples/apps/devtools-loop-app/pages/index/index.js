Page({
  data: {
    count: 0,
    message: 'DevTools loop fixture ready',
    requestStatus: ''
  },
  onLoad(query) {
    console.log('DevTools loop fixture ready')
    wx.setStorageSync('fixture', 'devtools-loop')
    if (query.url) {
      this.requestUrl = decodeURIComponent(query.url)
      this.request(this.requestUrl)
    }
  },
  onTap() {
    this.setData({ count: this.data.count + 1 })
    console.log('count', this.data.count)
    wx.setStorageSync('count', this.data.count)
  },
  onRequest() {
    this.request(this.requestUrl || 'https://example.test/devtools-loop')
  },
  request(url) {
    wx.request({
      url,
      success: (res) => {
        this.setData({ requestStatus: String(res.statusCode), message: JSON.stringify(res.data) })
        console.log('request', res.statusCode)
      },
      fail: (error) => {
        this.setData({ requestStatus: error.errMsg || 'request failed' })
        console.log('request failed', error.errMsg || error.message)
      }
    })
  }
})
