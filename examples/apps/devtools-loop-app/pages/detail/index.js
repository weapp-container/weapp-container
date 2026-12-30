Page({
  data: {
    title: 'Detail page',
    from: 'devtools-loop',
    id: ''
  },
  onLoad(query) {
    this.setData({
      from: query.from || 'devtools-loop',
      id: query.id || ''
    })
    console.log('DevTools detail page ready')
  }
})
