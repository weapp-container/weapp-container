# @weapp-container/runtime-linux-arm64-musl

## 1.0.0

### Major Changes

- 支持 Node 22 和 Node 24 的稳定 npm 消费路径，提供跨平台 runtime、Vite/Vitest 集成和独立 consumer smoke 验收。

## 0.1.1

### Patch Changes

- 统一公开 npm 包到 `@weapp-container` scope，并让 Node SDK 覆盖 macOS arm64/x64、Linux glibc/musl arm64/x64 和 Windows x64/arm64 的 QuickJS 测试运行时。
