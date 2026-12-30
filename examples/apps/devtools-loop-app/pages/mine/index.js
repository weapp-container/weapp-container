Page({
  data: {
    title: 'Mine tab',
    visits: 0
  },
  onShow() {
    this.setData({ visits: this.data.visits + 1 })
    console.log('DevTools mine tab ready', this.data.visits)
  }
})
