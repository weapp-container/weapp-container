# @weapp-container/agent

## 0.2.1

### Patch Changes

- 修复预览启动期间模拟器异常退出时，守护进程尚未释放项目目录就返回失败的问题。保留原始退出诊断，避免清理时误停新会话。

- Agent 预览与 Vite 插件统一使用 `weapp-vite@7.16.0`。仅修改 WXSS 或展示用 WXML 时保留页面状态，修改入口脚本时仍重启预览。

  安装 `@weapp-container/vite` 即可编译小程序并打包小游戏。本版本支持 `weapp-vite` `7.16.0`：项目编译器在这个范围内时使用项目里的副本，超出范围时停止并提示升级 `@weapp-container/vite`。测试 fixture 继续从 `@weapp-container/vitest` 转出。

- Updated dependencies:
  - @weapp-container/container-manifest@1.2.0
  - @weapp-container/node@1.1.1

## 0.2.0

### Minor Changes

- 安装后即可使用预编译模拟器进行预览和测试，自动解析编译器与渲染资源，并为新建项目提供完整的本地开发命令。

### Patch Changes

- Updated dependencies:
  - @weapp-container/container-manifest@1.1.0
  - @weapp-container/node@1.1.0

## 0.1.5

### Patch Changes

- 发布只读小程序语言服务 `@weapp-container/lsp`。清单工具和 agent 升级兼容依赖；工作区依赖会连带发布 node、vite 和 vitest。

- Updated dependencies:
  - @weapp-container/container-manifest@1.0.3

## 0.1.4

### Patch Changes

- 统一可发布 TypeScript 包的 tsdown 构建边界，并为迁移后的 agent 与清单工具发布新的可验证构建产物。

- Updated dependencies:
  - @weapp-container/container-manifest@1.0.2

## 0.1.2

### Patch Changes

- Updated dependencies:
  - @weapp-container/container-manifest@1.0.0

## 0.1.1

### Patch Changes

- 统一公开 npm 包到 `@weapp-container` scope，并让 Node SDK 覆盖 macOS arm64/x64、Linux glibc/musl arm64/x64 和 Windows x64/arm64 的 QuickJS 测试运行时。

- Updated dependencies:
  - @weapp-container/container-manifest@0.2.0
