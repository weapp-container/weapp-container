---
"@weapp-container/agent": patch
"@weapp-container/vite": minor
"@weapp-container/vitest": patch
---

Agent 预览与 Vite 插件统一使用 `weapp-vite@7.16.0`。仅修改 WXSS 或展示用 WXML 时保留页面状态，修改入口脚本时仍重启预览。

安装 `@weapp-container/vite` 即可编译小程序并打包小游戏。本版本支持 `weapp-vite` `7.16.0`：项目编译器在这个范围内时使用项目里的副本，超出范围时停止并提示升级 `@weapp-container/vite`。测试 fixture 继续从 `@weapp-container/vitest` 转出。
