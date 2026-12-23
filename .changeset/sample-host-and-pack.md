---
"@weapp-container/vite": minor
"@weapp-container/node": patch
"@weapp-container/vitest": patch
---

测试宿主用开发沙箱执行未 mock 的 `wx.login` 和窗口信息，启动失败时保留运行时错误说明。Vite 插件可以直接打包未设置编译根目录的原生小程序，并在小游戏缺少 `game.js` 时要求先构建。
