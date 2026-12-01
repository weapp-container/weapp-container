---
'@weapp-container/agent': patch
'@weapp-container/container-manifest': minor
'@weapp-container/node': minor
'@weapp-container/runtime-darwin-arm64': patch
'@weapp-container/runtime-darwin-x64': patch
'@weapp-container/runtime-linux-arm64': patch
'@weapp-container/runtime-linux-arm64-musl': patch
'@weapp-container/runtime-linux-x64': patch
'@weapp-container/runtime-linux-x64-musl': patch
'@weapp-container/runtime-win32-arm64': patch
'@weapp-container/runtime-win32-x64': patch
---

统一公开 npm 包到 `@weapp-container` scope，并让 Node SDK 覆盖 macOS arm64/x64、Linux glibc/musl arm64/x64 和 Windows x64/arm64 的 QuickJS 测试运行时。
