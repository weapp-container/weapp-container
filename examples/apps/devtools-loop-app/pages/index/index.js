Page({
  data: {
    count: 0,
    message: 'DevTools loop fixture ready',
    requestStatus: '',
    transferStatus: ''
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
  onUpload() {
    const url = (this.requestUrl || 'https://example.test/devtools-loop').replace(/\/fixture$/, '/upload')
    const fs = wx.getFileSystemManager()
    fs.writeFile({
      filePath: 'tmp/devtools-upload.txt',
      data: 'devtools-upload',
      success: () => {
        wx.uploadFile({
          url,
          filePath: 'tmp/devtools-upload.txt',
          name: 'file',
          success: (res) => {
            this.setData({ transferStatus: 'Upload: ' + res.statusCode + ' ' + res.data })
            console.log('upload', res.statusCode)
          },
          fail: (error) => {
            this.setData({ transferStatus: error.errMsg || 'upload failed' })
            console.log('upload failed', error.errMsg || error.message)
          }
        })
      },
      fail: (error) => {
        this.setData({ transferStatus: error.errMsg || 'write failed' })
      }
    })
  },
  onChooseImage() {
    wx.chooseImage({
      count: 1,
      timeout: 120000,
      success: (res) => {
        const path = res.tempFilePaths[0] || ''
        const size = res.tempFiles && res.tempFiles[0] ? res.tempFiles[0].size : 0
        this.setData({ transferStatus: 'Image: ' + path + ' ' + size })
        console.log('chooseImage', path, size)
      },
      fail: (error) => {
        this.setData({ transferStatus: error.errMsg || 'chooseImage failed' })
        console.log('chooseImage failed', error.errMsg || error.message)
      }
    })
  },
  onLocation() {
    wx.getLocation({
      type: 'gcj02',
      success: (res) => {
        this.setData({ transferStatus: 'Location: ' + res.latitude + ' ' + res.longitude })
        console.log('getLocation', res.latitude, res.longitude)
      },
      fail: (error) => {
        this.setData({ transferStatus: error.errMsg || 'getLocation failed' })
        console.log('getLocation failed', error.errMsg || error.message)
      }
    })
  },
  onChooseLocation() {
    wx.chooseLocation({
      timeout: 120000,
      success: (res) => {
        this.setData({ transferStatus: 'Place: ' + res.name + ' ' + res.latitude + ' ' + res.longitude })
        console.log('chooseLocation', res.name, res.latitude, res.longitude)
      },
      fail: (error) => {
        this.setData({ transferStatus: error.errMsg || 'chooseLocation failed' })
        console.log('chooseLocation failed', error.errMsg || error.message)
      }
    })
  },
  onOpenLocation() {
    wx.openLocation({
      latitude: 31.2304,
      longitude: 121.4737,
      name: 'Bund',
      address: 'Zhongshan East 1st Road',
      scale: 16,
      success: (res) => {
        this.setData({ transferStatus: 'Opened: ' + (res.errMsg || 'openLocation:ok') })
        console.log('openLocation', res.errMsg)
      },
      fail: (error) => {
        this.setData({ transferStatus: error.errMsg || 'openLocation failed' })
        console.log('openLocation failed', error.errMsg || error.message)
      }
    })
  },
  onTrackLocation() {
    if (this.trackingLocation) {
      wx.stopLocationUpdate({
        success: () => {
          this.trackingLocation = false
          this.setData({ transferStatus: 'Track: stopped' })
          console.log('stopLocationUpdate')
        },
        fail: (error) => {
          this.setData({ transferStatus: error.errMsg || 'stopLocationUpdate failed' })
          console.log('stopLocationUpdate failed', error.errMsg || error.message)
        }
      })
      return
    }
    wx.onLocationChange((res) => {
      this.setData({ transferStatus: 'Track: ' + res.latitude + ' ' + res.longitude })
      console.log('locationChange', res.latitude, res.longitude)
    })
    wx.startLocationUpdate({
      type: 'gcj02',
      success: () => {
        this.trackingLocation = true
        console.log('startLocationUpdate')
      },
      fail: (error) => {
        this.setData({ transferStatus: error.errMsg || 'startLocationUpdate failed' })
        console.log('startLocationUpdate failed', error.errMsg || error.message)
      }
    })
  },
  onPermission() {
    wx.getSetting({
      success: (setting) => {
        const granted = setting.authSetting && setting.authSetting['scope.userLocation']
        wx.getLocation({
          success: (res) => {
            this.setData({ transferStatus: 'Permission: ' + granted + ' ' + res.latitude })
            console.log('permission', granted, res.latitude)
          },
          fail: (error) => {
            this.setData({ transferStatus: 'Permission: ' + granted + ' ' + (error.errMsg || 'denied') })
            console.log('permission denied', error.errMsg || error.message)
          }
        })
      },
      fail: (error) => {
        this.setData({ transferStatus: error.errMsg || 'getSetting failed' })
      }
    })
  },
  onDevice() {
    wx.setKeepScreenOn({ keepScreenOn: true })
    wx.vibrateShort({ type: 'light' })
    wx.getScreenBrightness({
      success: (brightness) => {
        wx.getBatteryInfo({
          success: (battery) => {
            this.setData({ transferStatus: 'Device: ' + brightness.value + ' ' + battery.level })
            console.log('device', brightness.value, battery.level)
          },
          fail: (error) => {
            this.setData({ transferStatus: error.errMsg || 'getBatteryInfo failed' })
          }
        })
      },
      fail: (error) => {
        this.setData({ transferStatus: error.errMsg || 'getScreenBrightness failed' })
        console.log('device failed', error.errMsg || error.message)
      }
    })
  },
  onNetworkStatus() {
    if (!this.networkListening) {
      this.networkListening = true
      wx.onNetworkStatusChange((res) => {
        this.setData({ transferStatus: 'Network: ' + res.networkType })
        console.log('networkStatus', res.networkType)
      })
    }
    wx.getNetworkType({
      success: (res) => {
        this.setData({ transferStatus: 'Network: ' + res.networkType })
        console.log('getNetworkType', res.networkType)
      },
      fail: (error) => {
        this.setData({ transferStatus: error.errMsg || 'getNetworkType failed' })
        console.log('getNetworkType failed', error.errMsg || error.message)
      }
    })
  },
  onClipboard() {
    if (this.clipboardWritten) {
      wx.getClipboardData({
        success: (res) => {
          this.setData({ transferStatus: 'Clipboard: ' + (res.data || '') })
          console.log('clipboard', res.data)
        },
        fail: (error) => {
          this.setData({ transferStatus: error.errMsg || 'getClipboardData failed' })
          console.log('getClipboardData failed', error.errMsg || error.message)
        }
      })
      return
    }
    wx.setClipboardData({
      data: 'devtools-clipboard',
      success: () => {
        this.clipboardWritten = true
        this.setData({ transferStatus: 'Clipboard: devtools-clipboard' })
        console.log('setClipboardData', 'devtools-clipboard')
      },
      fail: (error) => {
        this.setData({ transferStatus: error.errMsg || 'setClipboardData failed' })
        console.log('setClipboardData failed', error.errMsg || error.message)
      }
    })
  },
  onScanCode() {
    wx.scanCode({
      timeout: 120000,
      success: (res) => {
        this.setData({ transferStatus: 'Scan: ' + res.result + ' ' + res.scanType })
        console.log('scanCode', res.result, res.scanType)
      },
      fail: (error) => {
        this.setData({ transferStatus: error.errMsg || 'scanCode failed' })
        console.log('scanCode failed', error.errMsg || error.message)
      }
    })
  },
  onSocket() {
    const url = (this.requestUrl || 'https://example.test/devtools-loop')
      .replace(/^http/, 'ws')
      .replace(/\/fixture$/, '/socket')
    const task = wx.connectSocket({
      url,
      fail: (error) => {
        this.setData({ transferStatus: error.errMsg || 'socket failed' })
        console.log('socket failed', error.errMsg || error.message)
      }
    })
    task.onOpen(() => {
      task.send({ data: 'devtools-socket' })
    })
    task.onMessage((res) => {
      this.setData({ transferStatus: 'Socket: ' + res.data })
      console.log('socket', res.data)
    })
    task.onError((error) => {
      this.setData({ transferStatus: error.errMsg || 'socket failed' })
    })
  },
  onDownload() {
    const url = (this.requestUrl || 'https://example.test/devtools-loop').replace(/\/fixture$/, '/download')
    wx.downloadFile({
      url,
      success: (res) => {
        wx.getFileSystemManager().readFile({
          filePath: res.tempFilePath,
          encoding: 'utf8',
          success: (file) => {
            this.setData({ transferStatus: 'Download: ' + res.statusCode + ' ' + file.data })
            console.log('download', res.statusCode)
          },
          fail: (error) => {
            this.setData({ transferStatus: error.errMsg || 'read failed' })
          }
        })
      },
      fail: (error) => {
        this.setData({ transferStatus: error.errMsg || 'download failed' })
        console.log('download failed', error.errMsg || error.message)
      }
    })
  },
  request(url) {
    wx.request({
      url,
      header: { 'x-trace': 'devtools-loop' },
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
