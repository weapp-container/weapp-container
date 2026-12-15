# `@weapp-container/lsp`

**简体中文** · [English](README.en.md)

只读的小程序源码语言服务。它在项目目录内提供定义跳转、引用、诊断和编译/运行错误反查，不修改源码，也不连接设备。

使用 Node.js 24.22.2。源码用 tsdown 构建，npm 包只分发 `dist`。安装后有两个命令：`weapp-container-lsp` 通过标准输入输出提供语言服务，`weapp-container-source` 对一次查询输出一行 JSON。

## 语言服务

```bash
weapp-container-lsp
```

进程始终使用 stdin/stdout。初始化时必须提供项目根 URI。支持增量文本文档、转到定义、查找引用、拉取诊断，以及实验请求 `weapp/sourceQuery`。

## 源码查询

```bash
weapp-container-source definition --project . --file pages/index/index.wxml --line 0 --character 10
weapp-container-source references --project . --file pages/index/index.js --line 4 --character 2
weapp-container-source diagnostics --project . --file pages/index/index.wxml
weapp-container-source trace --project . --kind compile --error 'pages/index/index.wxml:1:1'
weapp-container-source mcp --project .
```

`definition`、`references` 和 `diagnostics` 的 `--file` 是项目内相对路径。`--line` 与 `--character` 从 0 开始，列按 UTF-16 计算。`trace` 的 `--kind` 是 `compile` 或 `runtime`，`--error` 接受编译诊断 JSON、`file:line:column`、设备报告或运行时堆栈。`--pack` 指向含 `manifest.json` 和 `blobs/sha256` 的便携包目录。`mcp` 只接受 `--project`。

失败时进程以状态码 1 退出，并在 stderr 写一行 `{ "error": "..." }`。
