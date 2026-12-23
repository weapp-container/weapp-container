# 小程序开发闭环

这条路径面向普通小程序开发者，覆盖项目检查、编译、portable pack、预览、场景测试和可审计发布。容器当前使用 WeChat 兼容的 `weapp` 编译产物。

## 1. 安装

使用 Node.js `24.22.2+`（24.x），在项目中安装工具，并保留可选依赖。

```sh
pnpm add -D @weapp-container/vite vitest
pnpm add -D @weapp-container/agent
```

`@weapp-container/vite` 带上运行时和 `weapp-vite@7.14.0`。`vite` 是 peer，pnpm 会一起装上。Agent 从匹配的平台运行库加载预编译模拟器和渲染资源。预览与场景测试无需 Rust 或仓库源码。浏览器测试默认无头运行，优先使用已安装的 Chrome，需要时自动下载 Chromium。可用 `WEAPP_CONTAINER_BROWSER_EXECUTABLE_PATH` 指定已有浏览器。

Vite 插件在项目自己的 `weapp-vite` 位于支持范围 `7.14.0` 内时使用项目里的 `weapp-vite/test`，项目没有安装时使用包内的 7.14.0。项目里的版本超出范围时，插件停止并提示升级 `@weapp-container/vite`。使用 `test run --wait` 等待场景完成并取得对应退出码。全新项目可直接按[厂商快速开始](vendor-onboarding.md)创建。

### 用 Agent 查询小程序源码（可选）

只查源码时，在 Container 仓库使用 Node 24.22.2+（24.x）执行 `pnpm install --frozen-lockfile` 即可。用 `pnpm --silent container:lsp` 启动只读 stdio LSP，或让客户端直接运行 Node，避免包管理器日志混入 stdout。无需构建、模拟器或 MCP。

例如，在以原生小程序目录为工作目录的 OMP 会话中，使用 `.omp/lsp.json`（将路径换成 Container 源码的绝对路径）：

```json
{
  "servers": {
    "weapp-container": {
      "command": "node",
      "args": ["/path/to/weapp-container/tools/container-lsp/src/server.ts", "--stdio"],
      "fileTypes": [".wxml", ".js", ".ts", ".json"],
      "rootMarkers": ["app.json", "project.config.json"]
    }
  }
}
```

以项目根 `file:` URI 初始化。对 WXML 字面量 `bind` / `catch` 处理器查 `textDocument/definition`，对返回的 JS/TS 方法名查 `textDocument/references`（`includeDeclaration: false` 仅返回模板绑定），对 WXML 主动查 `textDocument/diagnostic`。位置是从零开始的 UTF-16 半开范围。若宿主只选一个主服务，请在独立的小程序会话中路由这三类查询，不要全局替换 JS/TS 服务。Vue SFC 继续使用 Volar。

支持 `bind`、`catch`、`mut-bind`、`capture-bind` 和 `capture-catch`。事件和数据绑定使用同名的 WXML 与唯一的 JS 或 TS。WXML 语法诊断不依赖脚本。只有能确定 `Page` 或 `Component.methods` 缺少静态处理器时才报 `missing-event-handler`。标准 LSP 诊断的 `data.hint` 提供修复建议。查询不跟随项目内的符号链接，不执行业务代码。

- 在文本或属性的 `{{count}}`、`{{user.name}}` 上查定义；在 `Page.data`、`Component.data` 和 `Component.properties` 的声明键上反查模板引用。循环局部变量不应跳到同名的页面字段。运行时 `setData` 可能新增字段，找不到静态声明不能证明字段缺失。
- 以包含 `app.json` 的源码目录为项目根。在 WXML 标签名或 `usingComponents` 的 JSON 键与路径上查组件定义。在 JSON 声明上反查标签名（起止标签分列）。同名局部配置优先；全局反查只遍历 `app.json` 声明的页面及分包，不扫描项目目录。插件和无法静态解析的包不猜路径。

### 只读 MCP 与 JSON CLI

在 Container 仓库根目录运行，`--file` 相对于 `--project`。行号和列号与 LSP 一致，从零开始。引用查询不含声明。

```sh
app=examples/apps/devtools-loop-app
pnpm --silent container:source definition --project "$app" --file pages/index/index.wxml --line 3 --character 47
pnpm --silent container:source references --project "$app" --file pages/index/index.js --line 5 --character 2
pnpm --silent container:source diagnostics --project "$app" --file pages/index/index.wxml
```

**Agent 客户端**可以通过 stdio MCP 调用同一个语言服务。下面的 JSON 适用于 OMP 的 `.omp/mcp.json` 和 [Claude Code](https://code.claude.com/docs/en/mcp) 的项目级 `.mcp.json`。请替换两个绝对路径。

```json
{
  "mcpServers": {
    "weapp-source": {
      "command": "node",
      "args": ["/path/to/weapp-container/tools/container-lsp/src/cli.ts", "mcp", "--project", "/path/to/mini-program"]
    }
  }
}
```

- [OpenCode v2](https://opencode.ai/docs/mcp-servers/)：在 `opencode.jsonc` 的 `mcp.servers.weapp-source` 下设置 `type: "local"`，将上面的 `command` 和各项 `args` 按顺序合成一个 `command` 数组。
- [Codex App](https://developers.openai.com/codex/mcp/)：添加 STDIO 服务，分别填入上面的命令和参数，或在 `config.toml` 的 `[mcp_servers.weapp-source]` 下配置 `command` 和 `args`。

**编辑器**也可以接入。例如，将上面的 JSON 放入 [Cursor](https://cursor.com/docs/mcp) 的 `.cursor/mcp.json`，供编辑器中的 Agent 调用。配置 MCP 不会自动启用编辑器的跳转或未保存缓冲同步。

提供 `container_source_definition`、`container_source_references` 和 `container_source_diagnostics`，参数为 `file`，前两项还需要 `line` 和 `character`。另有 `container_source_trace` 反查错误位置。项目根在启动时固定，不接受请求覆盖。此服务与可写入、构建或发布的 `weapp-container-agent mcp` 分离。

CLI 和 MCP 分别启动同一套 stdio LSP，查询已保存源码。若要分析未保存的修改，请在同步该缓冲的 LSP 连接上调用 `weapp/sourceQuery`，参数如 `{"operation":"definition","file":"pages/index/index.wxml","line":3,"character":47}`。三种入口共用以下结果：

- `locations` 给出 `file`、`range` 和导航符号 `symbol` 或反查依据 `via`；`diagnostics` 给出 `file`、`range`、`code`、`severity`、`message` 和 `hint`。
- `status: "ok"` 表示查询完成，仍须检查诊断；`not-found` 表示没有匹配的导航结果。`skipped` 表示无法确认，`partial` 表示有结果但分析不完整。查看 `skipped[]` 中的 `reason` 和 `message`，例如 `dynamic-event`、`has-behaviors`、`has-spread`。不要据此自动补方法；交互仍需场景测试验证。

### 数据、组件和错误定位

```sh
app=examples/apps/devtools-loop-app
pnpm --silent container:source definition --project "$app" --file pages/index/index.wxml --line 2 --character 42
pnpm --silent container:source definition --project examples/apps/reference-app --file pages/home/index.wxml --line 6 --character 6
pnpm --silent container:source references --project examples/apps/reference-app --file pages/home/index.json --line 2 --character 5
```

用 `trace`、MCP `container_source_trace` 或 `weapp/sourceQuery` 的 `operation: "trace"` 提交已有错误。`error` 是字符串，不是待执行的命令。反查不会触发构建、预览或模拟器。

- `kind: "compile"`：传入 `container-pack --diagnostic-json` 报告内容、带 `loc` 的编译诊断或 `文件:行:列` / `文件(行,列)` 文本。文本坐标从 1 开始；Babel `loc` 和现代 View 的列从 0 开始。没有源码起点的内嵌表达式不直接套用片段行号。
- `kind: "runtime"`：传入设备报告的 `sourceMapping`、带 `[generated …]` 的已映射栈，或原始栈及对应代次的 `pack` 相对目录。原始栈用包清单与 SHA-256 校验后的 source map 解析；现代 View 还校验源码摘要。没有映射或位置无效时看 `skipped`，不会按文件名猜行号。
- `range` 是源码中的零基 UTF-16 位置；仅有点位置时起止相同。`generated` 保留原始栈的一基行列。

```sh
pnpm --silent container:source trace --project . --kind compile --error "$(cat diagnostics.json)"
pnpm --silent container:source trace --project . --kind runtime --pack artifacts/pack --error "$(cat runtime-stack.txt)"
```

## 2. 接入 Vite 和 Vitest

在项目根目录创建或更新 `vite.config.ts`：

```ts
import { defineConfig } from 'vitest/config'
import { weappContainer } from '@weapp-container/vite'

export default defineConfig({
  plugins: [weappContainer()],
  test: {
    environment: 'node',
  },
})
```

测试文件使用真实容器 fixture：

```ts
import { expect, test } from '@weapp-container/vite/vitest'

test('页面可以完成一次交互', async ({ container }) => {
  const page = await container.renderPage('/pages/index/index')
  await (await page.query('#increment')).tap()
  expect(await page.data('count')).toBe(1)
})
```

`weappContainer()` 在 Vite/Vitest 生命周期中调用 `weapp-vite/test`，将每次编译得到的完整代际转换成容器 artifact。`compileType` 为 `game`，或源码目录只有 `game.json` 时，同一插件按小游戏打包。原生小程序未设置编译根目录、但已有 `app.json` 和 `app.js` 时，插件直接打包项目目录。watch 模式下只重跑受影响的 Vitest project，编译失败会作为测试错误报告，不会继续使用旧产物。`@weapp-container/vitest` 仍可导入同一 fixture。

如果项目已经有自定义编译器或固定 pack，可以使用 `@weapp-container/vitest/config` 的 `weappContainerTest({ artifact })`。这是显式 artifact 工厂路径，适合已有构建系统的项目。

## 3. 从检查到测试

在项目根目录执行：

```sh
pnpm exec weapp-container-agent inspect --project .
pnpm exec weapp-container-agent build --project .
pnpm exec weapp-container-agent preview start --project . --simulator-bin /abs/path/weapp-simulator
pnpm exec weapp-container-agent test run --project . --scenario scenario.json
pnpm exec weapp-container-agent job status --project . --job <job-id>
pnpm exec weapp-container-agent preview stop --project .
```

`inspect` 的兼容性结果是源码静态预检。`build` 默认选择 `weapp`，输出编译目录和 portable pack。预览服务通过 loopback 控制端点和随机 token 归属当前项目。`test run` 返回 job ID。通过 `job status` 确认结果后关闭预览。默认 WebView 的截图使用场景中的浏览器 `screenshot` 操作，输出写入对应 job 的 artifacts 目录。

最小浏览器场景示例：

```json
{
  "browser": { "viewport": { "width": 390, "height": 844 } },
  "steps": [
    { "op": "browser", "action": "goto", "url": "/" },
    { "op": "browser", "action": "click", "frame": "#domScreen iframe:visible", "selector": "#increment" },
    { "op": "browser", "action": "wait", "frame": "#domScreen iframe:visible", "selector": "#count:text-is('1')" },
    { "op": "browser", "action": "locator", "frame": "#domScreen iframe:visible", "selector": "#count", "property": "text", "expect": { "value": "1" } },
    { "op": "browser", "action": "screenshot", "path": "counter.png" }
  ]
}
```

也可以运行 `pnpm exec weapp-container-agent mcp --project .`，让 MCP 客户端通过同一项目范围执行检查、文件读写、构建、预览、场景任务和发布操作。

## 4. 单目标编译

先为项目配置目标平台，再按目标分别执行构建。支付宝使用 `mini.project.json`，百度使用 `project.swan.json`。

```sh
pnpm exec weapp-container-agent build --project . --platform weapp
pnpm exec weapp-container-agent build --project . --platform alipay
pnpm exec weapp-container-agent build --project . --platform swan
pnpm exec weapp-container-agent build --project . --platform tt
pnpm exec weapp-container-agent build --project . --platform jd
pnpm exec weapp-container-agent build --project . --platform xhs
```

这些是独立的单目标编译。当前 portable pack 入口和容器运行时路径使用 `weapp` 兼容输出，因此其它目标需要使用对应平台的产物和验证工具。Web、Desktop、Android、iOS、Harmony、Flutter、React Native 等宿主验证与编译目标正交，不能将它们组合成未经执行的全交叉矩阵。官方开发者工具、GPU 和真机结果也需要单独记录。

## 5. 可审计发布

仓库的微信验收工程为 [小程序](../examples/apps/devtools-loop-app) 和 [Tap Counter 小游戏](../examples/apps/tap-counter-game)。各自的 `project.config.json` 记录了对应的 AppID 和基础库版本。

先准备并提交本地版本：

```sh
pnpm exec weapp-container-agent release prepare --project . --version 0.1.0
pnpm exec weapp-container-agent release commit --project . --version 0.1.0 --confirm
```

`prepare` 把同一次构建的 `pack/` 和 `wechat/` 保存到版本目录，对待交付的 `pack/` 运行模拟器 smoke，并将结果保存为 `runtime-smoke.json`。版本记录包含源码摘要、编译器身份和两个产物的摘要。`pack/` 可交给宿主 SDK。独立 App 可用 `app export --project <工程> --version <版本>` 直接选用冻结版本，`app build` 会校验包内的 pack 摘要并记录该版本的微信产物摘要。`commit` 重新校验源码和产物，更新当前版本指针。

通过 `release preview` 导出校验后的副本，再把 `../wechat-preview/` 导入官方微信开发者工具。开发者工具保存的配置留在副本里。需要指定基础库时，在 `prepare` 前设置 `project.config.json` 的 `libVersion`。

```sh
pnpm exec weapp-container-agent release preview --project . --version 0.1.0 --out ../wechat-preview
```

需要撤回时执行：

```sh
pnpm exec weapp-container-agent release rollback --project . --version 0.1.0 --confirm
```

有微信代码上传私钥和项目中的上传依赖时，才执行开发者上传：

```sh
export WEAPP_CI_PRIVATE_KEY_PATH=/secure/path/private.key
pnpm exec weapp-container-agent release publish --project . --version 0.1.0 --confirm
```

微信上传直接使用该版本的 `wechat/`。准备前在 `project.config.json` 填写真实 AppID，并在项目内安装 `miniprogram-ci`。CLI 等待上传完成并返回回执。通过 MCP 调用 `container_release_publish` 时，使用返回的 job ID 查询任务状态。缺少上传私钥时，CLI 返回 `ERR_PUBLISH_CREDENTIALS`，MCP 任务显示 `blocked`。上传回执确认开发者版本提交，体验版需要在微信平台控制台选定。

## 6. 维护者检查

仓库改动完成后按以下顺序执行最小基线：

```sh
pnpm conformance:verify
pnpm api:inventory:verify
node scripts/check-toolchain.ts --strict --json
```

随后运行相关包的 build、typecheck、test、test:types 和 lint，再扩展到工作区检查。辅助 runtime、headless 浏览器和本地测试不能替代官方开发者工具或物理设备证据。
