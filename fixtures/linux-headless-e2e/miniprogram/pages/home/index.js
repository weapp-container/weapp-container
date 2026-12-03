Page({
  data: { count: 0, label: 'ready' },
  increment() {
    const count = this.data.count + 1
    this.setData({ count, label: 'tapped' })
    return count
  },
  remember() {
    wx.setStorageSync('e2e-count', this.data.count)
    return wx.getStorageSync('e2e-count')
  },
  openDetail() {
    wx.navigateTo({ url: '/pages/detail/index?from=home' })
    return true
  },
})

function currentPage() {
  const pages = getCurrentPages()
  return pages[pages.length - 1]
}

exports.read = function () {
  const pages = getCurrentPages()
  const page = currentPage()
  return {
    stack: pages.map(function (item) { return item.route }),
    route: page && page.route,
    data: page && page.data,
    stored: wx.getStorageSync('e2e-count'),
  }
}
exports.increment = function () { return currentPage().increment() }
exports.remember = function () { return currentPage().remember() }
exports.openDetail = function () { return currentPage().openDetail() }
