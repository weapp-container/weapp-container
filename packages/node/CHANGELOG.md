# @weapp-container/node

## 1.0.1

### Patch Changes

- Updated dependencies:
  - @weapp-container/container-manifest@1.0.2

## 1.0.0

### Major Changes

- 支持 Node 22 和 Node 24 的稳定 npm 消费路径，提供跨平台 runtime、Vite/Vitest 集成和独立 consumer smoke 验收。

### Patch Changes

- Updated dependencies:
  - @weapp-container/container-manifest@1.0.0
  - @weapp-container/runtime-darwin-arm64@1.0.0
  - @weapp-container/runtime-darwin-x64@1.0.0
  - @weapp-container/runtime-linux-arm64@1.0.0
  - @weapp-container/runtime-linux-arm64-musl@1.0.0
  - @weapp-container/runtime-linux-x64@1.0.0
  - @weapp-container/runtime-linux-x64-musl@1.0.0
  - @weapp-container/runtime-win32-arm64@1.0.0
  - @weapp-container/runtime-win32-x64@1.0.0

## 0.2.0

### Minor Changes

- 统一公开 npm 包到 `@weapp-container` scope，并让 Node SDK 覆盖 macOS arm64/x64、Linux glibc/musl arm64/x64 和 Windows x64/arm64 的 QuickJS 测试运行时。

### Patch Changes

- Updated dependencies:
  - @weapp-container/container-manifest@0.2.0
  - @weapp-container/runtime-darwin-arm64@0.1.1
  - @weapp-container/runtime-darwin-x64@0.1.1
  - @weapp-container/runtime-linux-arm64@0.1.1
  - @weapp-container/runtime-linux-arm64-musl@0.1.1
  - @weapp-container/runtime-linux-x64@0.1.1
  - @weapp-container/runtime-linux-x64-musl@0.1.1
  - @weapp-container/runtime-win32-arm64@0.1.1
  - @weapp-container/runtime-win32-x64@0.1.1
