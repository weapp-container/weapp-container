# @weapp-container/vitest

## 1.0.4

### Patch Changes

- 测试宿主用开发沙箱执行未 mock 的 `wx.login` 和窗口信息，启动失败时保留运行时错误说明。Vite 插件可以直接打包未设置编译根目录的原生小程序，并在小游戏缺少 `game.js` 时要求先构建。

- Agent 预览与 Vite 插件统一使用 `weapp-vite@7.16.0`。仅修改 WXSS 或展示用 WXML 时保留页面状态，修改入口脚本时仍重启预览。

  安装 `@weapp-container/vite` 即可编译小程序并打包小游戏。本版本支持 `weapp-vite` `7.16.0`：项目编译器在这个范围内时使用项目里的副本，超出范围时停止并提示升级 `@weapp-container/vite`。测试 fixture 继续从 `@weapp-container/vitest` 转出。

- Updated dependencies:
  - @weapp-container/node@1.1.1
  - @weapp-container/vite@1.1.0

## 1.0.3

### Patch Changes

- Updated dependencies:
  - @weapp-container/node@1.1.0
  - @weapp-container/vite@1.0.3

## 1.0.2

### Patch Changes

- Updated dependencies:
  - @weapp-container/node@1.0.2
  - @weapp-container/vite@1.0.2

## 1.0.1

### Patch Changes

- Updated dependencies:
  - @weapp-container/node@1.0.1
  - @weapp-container/vite@1.0.1

## 1.0.0

### Major Changes

- 支持 Node 22 和 Node 24 的稳定 npm 消费路径，提供跨平台 runtime、Vite/Vitest 集成和独立 consumer smoke 验收。

### Patch Changes

- Updated dependencies:
  - @weapp-container/node@1.0.0
  - @weapp-container/vite@1.0.0

## 0.1.1

### Patch Changes

- Updated dependencies:
  - @weapp-container/node@0.2.0
  - @weapp-container/vite@0.1.1
