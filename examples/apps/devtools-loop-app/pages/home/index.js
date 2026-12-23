Page({
  data: {
    title: 'Home tab',
    visits: 0
  },
  onShow() {
    this.setData({ visits: this.data.visits + 1 })
    console.log('DevTools home tab ready', this.data.visits)
  }
})
