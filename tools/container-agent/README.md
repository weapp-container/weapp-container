# @weapp-container/agent

小程序开发 CLI 和 MCP 服务。独立安装、新建品牌项目和宿主接入见[厂商快速开始](https://github.com/weapp-container/weapp-container/blob/main/docs/vendor-onboarding.md)。

使用 Node.js `24.22.2+`（24.x），并保留 npm 可选依赖。安装包包含当前平台的 QuickJS 运行库、模拟器与固定渲染资源，无需 Rust。浏览器测试默认无头运行，优先使用已安装的 Chrome，首次需要时自动下载 Chromium。下载需要联网，也可用 `WEAPP_CONTAINER_BROWSER_EXECUTABLE_PATH` 指定浏览器。

## CLI

```sh
npx --package @weapp-container/agent weapp-container-agent init --project <project>
npx --package @weapp-container/agent weapp-container-agent create --project <new-project> --name <display-name>
npx --package @weapp-container/agent weapp-container-agent inspect --project <project>
npx --package @weapp-container/agent weapp-container-agent build --project <project> --out <pack-directory>
npx --package @weapp-container/agent weapp-container-agent preview start --project <project>
npx --package @weapp-container/agent weapp-container-agent preview status --project <project>
npx --package @weapp-container/agent weapp-container-agent preview stop --project <project>
npx --package @weapp-container/agent weapp-container-agent test run --project <project> --scenario scenario.json --wait
npx --package @weapp-container/agent weapp-container-agent job status --project <project> --job <job-id>
npx --package @weapp-container/agent weapp-container-agent release prepare --project <project> --version 1.0.0
npx --package @weapp-container/agent weapp-container-agent release commit --project <project> --version 1.0.0 --confirm
npx --package @weapp-container/agent weapp-container-agent release publish --project <project> --version 1.0.0 --confirm --private-key /abs/path/private.key
```

`build` uses the project compiler when available and otherwise uses the supported compiler bundled as an Agent dependency. `preview start` resolves the simulator and renderer assets from the installed platform runtime. Advanced users can override the executable with `--simulator-bin` or `WEAPP_CONTAINER_SIMULATOR_BIN`.

`build --platform <target>` runs one compiler target. It creates a container portable pack only for `weapp`; other targets return their compiler output directory for validation with the matching platform tools.

## 小游戏和独立 App

```sh
npx --package @weapp-container/agent weapp-container-agent create --kind minigame --project ./tap-game --name 'Tap Game'
npx --package @weapp-container/agent weapp-container-agent build --project ./tap-game --out ./tap-game-pack
npx --package @weapp-container/agent weapp-container-agent preview start --project ./tap-game
npx --package @weapp-container/agent weapp-container-agent preview stop --project ./tap-game
npx --package @weapp-container/agent weapp-container-agent app export --platform android --pack ./tap-game-pack --out ./tap-game-android --bundle-id dev.example.tapgame --name 'Tap Game'
npx --package @weapp-container/agent weapp-container-agent app export --platform ios --pack ./tap-game-pack --out ./tap-game-ios --bundle-id dev.example.tapgame --name 'Tap Game' --ios-sdk /abs/path/WeappContainer
```

已有引擎项目可以在 `build`、`preview start` 或 `release prepare` 加上 `--game-dir <目录>`，指向包含 `game.json` 和 `game.js` 的微信构建产物。小游戏预览启动时生成一份包，修改后重启预览以加载新包。

Android 工程自带 Gradle 8.13 Wrapper，需要 JDK 17 和 Android SDK 36。`app build` 默认使用该 Wrapper，也支持用 `--gradle` 指定可执行文件。iOS 工程使用 Xcode 打开 `SDKConsumer.xcodeproj`。两个工程也支持小程序包。公开 SDK `0.1.0-preview.7.2` 支持小程序启动。构建 schema v4 小游戏时，请使用包含原生小游戏呈现支持的 SDK。Android 构建用 `--android-repository` 传入源码构建的 Maven 仓库，iOS 导出用 `--ios-sdk` 指定源码构建的 Swift 包。

Android 签名构建从 `WEAPP_CONTAINER_ANDROID_STORE_PASSWORD` 读取仓库密码。密钥密码不同时额外设置 `WEAPP_CONTAINER_ANDROID_KEY_PASSWORD`。iOS 需要本机签名身份、匹配的 provisioning profile 和 Xcode 测试分发的 `ExportOptions.plist`。

归档阶段使用 `--ios-team` 或 `ExportOptions.plist` 中的 `teamID`。手动签名时可将归档用的 `CODE_SIGN_STYLE`、`CODE_SIGN_IDENTITY` 和 `PROVISIONING_PROFILE_SPECIFIER` 写入本机 `.xcconfig`，再传入 `--ios-archive-xcconfig`。IPA 导出继续使用 `ExportOptions.plist` 中的分发设置。

测试 IPA 交付前会校验 Apple 签名、已签名的应用标识以及描述文件的有效期、设备安装资格和签名证书。使用开发或测试分发签名时，在真机安装前确认目标 iPhone 已包含在描述文件中。

```sh
npx --package @weapp-container/agent weapp-container-agent app build --project ./tap-game-android --out ./android-delivery \
  --android-repository /abs/path/maven --android-keystore /abs/path/keystore.p12 --android-key-alias test
npx --package @weapp-container/agent weapp-container-agent app build --project ./tap-game-ios --out ./ios-delivery \
  --ios-team ABCDE12345 --ios-export-options /abs/path/ExportOptions.plist
```

不传签名选项时，产物为 `app-unsigned.apk` 或 `app.xcarchive`。签名成功时生成 `app.apk` 或 `app.ipa`。`app-build.json` 记录实际包标识、portable pack 根摘要、签名检查结果和产物 SHA-256。对于未签名的 iOS 归档，SHA-256 对应归档内的可执行文件。

对于已有的原生微信小程序，先运行 `inspect`。输出中的 `compatibility.findings` 会扫描 JavaScript/TypeScript、WXML 和 WXSS 的实际使用点，并为每条记录提供文件、行号、`full`/`partial`/`unsupported`/`unknown` 状态、证据和修复建议。它是迁移预检，不会把静态扫描结果当成官方 DevTools 或真机通过。

最快的本地闭环如下：

```sh
npx --package @weapp-container/agent weapp-container-agent inspect --project ./my-miniprogram
npx --package @weapp-container/agent weapp-container-agent build --project ./my-miniprogram
npx --package @weapp-container/agent weapp-container-agent preview start --project ./my-miniprogram
npx --package @weapp-container/agent weapp-container-agent test run --project ./my-miniprogram --scenario scenario.json --wait
npx --package @weapp-container/agent weapp-container-agent preview stop --project ./my-miniprogram
```

`preview start` owns the simulator through a loopback daemon with a random token. `preview stop` refuses to guess ownership from a stale PID. Test jobs are persisted under `.weapp-container/agent/jobs`. Add `--wait` to wait for completion and return a failing exit code when the scenario fails. The default wait is 15 minutes to include initial browser preparation. Use `--timeout-ms` to override it. Without `--wait`, the CLI returns the job ID.

The MCP tool set also exposes project inspection, file listing, bounded source reads and atomic project-relative writes. This lets an AI client edit source, invoke a build, start a preview, drive a browser scenario, inspect durable job events, and prepare or upload a release through one project-scoped connection.

Scenario steps support `state`, `snapshot`, `bridge`, `browser`, and `wait`. Browser steps reuse one headless Playwright page and support `goto`, `locator`, `click`, `fill`, `press`, `wait`, and `screenshot`. Screenshots are written under `.weapp-container/agent/artifacts/<job-id>` and every `expect` object checks expected fields recursively.

```json
{
  "browser": { "viewport": { "width": 390, "height": 844 } },
  "steps": [
    { "op": "browser", "action": "fill", "selector": "#todo-input", "value": "Review checkout" },
    { "op": "browser", "action": "click", "selector": "#todo-submit" },
    { "op": "browser", "action": "locator", "selector": ".todo-item", "property": "text", "expect": { "value": "Review checkout" } },
    { "op": "browser", "action": "screenshot", "path": "todo-created.png" }
  ]
}
```

`release prepare` 会保存 portable pack、同次构建的微信工程和模拟器运行回执。运行 `release preview --version <版本> --out ../wechat-preview` 后，把校验过的副本导入微信开发者工具。准备发布前，在项目配置填写对应类型的真实 AppID，项目内安装 `miniprogram-ci`，并将 `WEAPP_CI_PRIVATE_KEY_PATH` 指向项目外的上传私钥。`release publish --confirm` 校验后上传已提交版本的微信工程。上传完成后可到微信平台控制台将该版本设为体验版。

用 `app export --project <工程> --version <版本>` 选择已验证或已提交的冻结版本，同时传入平台、输出位置、包标识和应用名。`app-export.json` 与 `app-build.json` 中的 `release` 记录版本、portable pack 摘要及该版本的微信产物摘要（如果存在）。`app build` 会校验生成的原生 App 内整份 pack 与冻结版本一致。已有 portable pack 可直接用 `--pack <目录>` 导出。

从冻结版本导出时，Android 的 `versionName` 使用完整的冻结版本号，iOS 的 `CFBundleShortVersionString` 使用其中的三段数字。导出回执中的 `appVersion` 记录生成工程使用的应用版本。

## MCP

Run `npx --package @weapp-container/agent weapp-container-agent mcp --project <project>` and connect an MCP client over newline-delimited JSON-RPC. The server implements `initialize`, `tools/list`, and `tools/call` for project inspection, build, preview, testing jobs, and local release lifecycle.
