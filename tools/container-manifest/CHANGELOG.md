# @weapp-container/container-manifest

## 1.0.2

### Patch Changes

- 统一可发布 TypeScript 包的 tsdown 构建边界，并为迁移后的 agent 与清单工具发布新的可验证构建产物。

## 1.0.0

### Major Changes

- 支持 Node 22 和 Node 24 的稳定 npm 消费路径，提供跨平台 runtime、Vite/Vitest 集成和独立 consumer smoke 验收。

## 0.2.0

### Minor Changes

- 统一公开 npm 包到 `@weapp-container` scope，并让 Node SDK 覆盖 macOS arm64/x64、Linux glibc/musl arm64/x64 和 Windows x64/arm64 的 QuickJS 测试运行时。
