const workload = require('../../workload.js')

Page({
  data: { rows: [], error: '' },
  runBenchmark() {
    const report = workload.suite()
    const labels = { scalar: '标量循环', project: 'Uint8Array 坐标', matrix: 'Float64Array 矩阵' }
    const rows = Object.keys(report).map(key => {
      const { samplesMs, calls, checksum } = report[key]
      const median = samplesMs.slice().sort((a, b) => a - b)[Math.floor(samplesMs.length / 2)]
      return { label: labels[key], time: (median * 1000 / calls).toFixed(2), checksum }
    })
    this.setData({ rows, error: '' })
    return report
  },
  measure() {
    try { this.runBenchmark() }
    catch (e) { this.setData({ rows: [], error: String(e) }) }
  },
})
