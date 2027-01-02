# Weapp Container

**简体中文** · [English](README.en.md)

独立的开源便携运行时，用于在受控进程中加载小程序格式的页面、组件、脚本和样式，也支持以独立 Canvas、定时器和平台无关事件桥接运行未加密小游戏包。项目提供 manifest 打包器、Rust 运行时、QuickJS/V8 执行引擎、模拟器以及 Node 测试绑定。

本项目由社区独立开发，与 Tencent/WeChat、Ant Group/Alipay 及其平台、品牌或服务不存在隶属、官方授权、背书或商业合作关系。文中的平台名称、商标与 API 标识仅用于说明兼容目标或上游样例来源，相关权利归各自权利人所有。本仓库另含按随附许可证分发的第三方开源代码。

## 下载使用

直接使用桌面 DevTools：打开[下载页](https://container.weapp.dev/downloads/)，选择适合系统与处理器的安装包，然后在工具中打开已有的小程序项目。也可打开[在线演示](https://container.weapp.dev/)体验固定样例，无需下载项目源码。

在应用中集成时，从对应平台的公开 SDK 包或发行归档开始，见下方[SDK 发行状态](docs/public-sdk-release.md)。

Rust 和 C ABI 嵌入的 Cargo 包、安装方式及版本发布流程见 [Rust crate 发布指南](docs/rust-crate-release.md)。

### Node 测试集成

Node 测试绑定可以直接从 npm 安装。支持 Node `22.23.4+` 和 `24.22.1+`，npm 会自动选择当前平台的 QuickJS runtime，不需要 Rust。

```sh
npm install -D @weapp-container/vite
```

只需要编写测试时，安装 `npm install -D @weapp-container/test vitest`，在配置中从 `@weapp-container/test/config` 导入 `weappContainer`，在测试中使用 `import { test, expect } from '@weapp-container/test'`。见[计数器示例](packages/test/README.md)。

`@weapp-container/vite` 带上 QuickJS 运行时和 `weapp-vite@7.16.0`。本版本支持的 `weapp-vite` 范围是 `7.16.0`；项目里的版本超出范围时，插件会提示升级 `@weapp-container/vite`。`vite` 是 peer，npm 7+ 和 pnpm 会一起装上。在 `vite.config.ts` 或 `vitest.config.ts` 中配置 `weappContainer()`。写测试时安装 `vitest`，从 `@weapp-container/vite/vitest` 导入 `test` 与 `expect`。`@weapp-container/vitest` 转出同一入口。已经有 portable pack、只驱动运行时的项目可以单独安装 `@weapp-container/node`。完整 API 和生命周期约束见 [`packages/node/README.md`](packages/node/README.md)、[`packages/vite/README.md`](packages/vite/README.md) 与 [`packages/vitest/README.md`](packages/vitest/README.md)。

### 厂商小程序定制

用 CLI 创建可独立维护的品牌项目，修改首页、Logo 和颜色，在本地 Web Player 迭代，再导出 Android 和 iOS 都可加载的 portable pack。已有项目可从兼容性检查开始。 [厂商快速开始](docs/vendor-onboarding.md)

## 仓库开发检查

下面的命令面向维护和贡献者，不是普通应用的安装或预览步骤。

```sh
pnpm install
pnpm container:manifest:test
pnpm conformance:verify
pnpm api:inventory:verify
```

Node 绑定只消费源码目录或已生成的 portable pack。编译器、宿主服务和外部网络由调用方自行选择和管理。

普通小程序开发者可以从[小程序开发闭环](docs/mini-program-closed-loop.md)开始，按项目检查、编译、预览、场景测试和可审计发布的顺序接入。

## Native SDK 示例与发行状态

Android、iOS、React Native、Flutter 与 Desktop 的 reference consumer 位于 `sdk/` 子模块中，包含 pack 加载、会话、视图、消息、导航、存储和生命周期用法。公开注册源上的原生 SDK 仍是 `0.1.0-preview.7.1` 预览包；DevTools 与核心运行库也没有稳定版。`@weapp-container` 下另有非 prerelease 的工具链包，它们是工具链发行，稳定产品发行仍未发布。各平台的普通安装方式、限制和示例运行步骤见[SDK 发行状态](docs/public-sdk-release.md)及各 SDK README。[源码构建指南](docs/sdk-source-build.md)只适用于维护 SDK 或重建发行物。

- [Android 示例应用](sdk/android/consumer/README.md)
- [iOS UIKit 示例应用](sdk/ios/examples/consumer/README.md)
- [React Native 示例应用](sdk/react-native/example/README.md)
- [Flutter 示例应用](sdk/flutter/example/README.md)
- [Desktop 消费示例](sdk/desktop/consumer/README.md)
- [Contract C ABI 宿主示例](sdk/contract/examples/consumer/README.md)

## DevTools 下载预览

桌面 DevTools 安装包包含固定版本的 Node.js、weapp-vite 编译器、manifest packer 和模拟器。安装后选择项目目录，工具会先检查 `project.config.json`、小程序的源 `app.json` 与页面路由，或小游戏的 `game.json` 与 `game.js`，以及编译器兼容矩阵和项目依赖，再启动 Web Player、Desktop Player，或同时启动两者。小游戏启动后会监视源码并在修改后重新打包。启动器会记住最近项目、初始页面、页面参数和视口，可在界面中安装缺失依赖或重启当前 Player，并在启动器内嵌运行预览，同时显示路由、诊断、小程序控制台输出、页面栈、页面数据和本地存储。运行中可以写入或删除当前页面数据，也可以写入、删除或清空本地存储。启动和运行中打开页面时都可以带上查询参数，页面栈会显示这些参数。Player 运行期间可以打开、压入或重定向已声明页面，也可以切换 tabBar 页面或返回上一页。压入和重定向不能打开 tabBar 页面。Desktop Player 也会发布本机控制接口，因此默认的桌面会话同样可以在启动器里查看诊断并切换页面。Web Player 和 Desktop Player 会按运行时页面配置绘制导航栏和 tabBar，点击 tabBar 会切换到对应页面，点击返回会回到上一页。开发会话中的 `wx.request`、`wx.uploadFile` 和 `wx.downloadFile` 会发出真实 HTTP 请求，`wx.connectSocket` 会建立真实 WebSocket，并把服务端消息交给页面的 `onMessage`。`wx.chooseImage` 和 `wx.chooseMedia` 会等待本地选择文件，选中的内容写入临时文件后再回调页面；取消会进入页面的失败回调。`wx.scanCode` 会等待启动器或 Player 提交扫码结果，取消同样进入失败回调。开发会话中的 `wx.getLocation` 返回启动器或 Player 设置的模拟位置，默认是纬度和经度都为 0。`wx.chooseLocation` 会等待启动器或 Player 提交地点，取消进入失败回调。`wx.openLocation` 会立刻成功，并在启动器或 Player 中显示这次打开的地点。`wx.startLocationUpdate` 之后，`wx.onLocationChange` 会收到当前模拟位置；再次设置模拟位置会再通知一次，`wx.stopLocationUpdate` 之后不再通知。启动器和 Player 会显示当前剪贴板，也可以写入剪贴板，页面随后的 `wx.getClipboardData` 会读到这段文本。启动器和 Player 会显示当前网络类型，也可以改成 `wifi`、`5g`、`4g`、`3g`、`2g`、`unknown` 或 `none`，页面的 `wx.getNetworkType` 和 `wx.onNetworkStatusChange` 会看到这次变化。启动器和 Player 会显示亮度、电量、屏幕常亮和最近一次震动，也可以改亮度和电量，页面随后的 `wx.getScreenBrightness` 和 `wx.getBatteryInfo` 会读到新值。开发会话默认授予定位和相机权限，启动器和 Player 可以查看并拒绝定位、相机、剪贴板、设备和用户信息权限；拒绝后，对应的 `wx` 调用会失败。扫码或选图成功后的控制台输出会留在开发会话里。启动器会列出方法、地址、状态和耗时，点开一条记录可以看到请求头、请求体、响应头和响应。Authorization 和 Cookie 会显示为 `***`。上传会读取当前会话里的文件，下载会把响应写入临时文件后再回调页面。请求或连接失败会留在这份列表里，页面仍可继续运行。当前生产样本为 `examples/apps/community/miniprogram-demo-text`、`ant-design-button`、`taro-blended` 和 `examples/apps/shop-demo`。

发行包中的 `weapp-devtools.json` 记录源码、编译器、Node、兼容矩阵和文件哈希。稳定版使用签名更新清单，macOS 安装包使用 Developer ID 签名并完成公证，Windows MSI 使用 Authenticode 签名。缺少稳定版签名材料时发布工作流会在发布前失败。预览版不会自动参与稳定更新。发行签名、平台安装和官方工具证据按平台单独记录，不能由本地 headless 检查替代。

维护者可以用仓库自带的最小项目验证 launcher、项目预检、Web Player 首屏与交互、WXSS 原位重载、JS 重启、构建失败保留和恢复：

```sh
pnpm devtools:loop:smoke
```

报告默认写入 `~/.codex/private-validation/weapp-container/devtools-loop/report.json`。可以用 `--project <dir>` 对其他受支持项目执行预检、启动和首屏检查，完整热重载回归仍使用仓库最小项目。该检查使用本机构建的 simulator 和 headless Chromium，只验证本地 Web 开发链路。官方微信开发者工具基线和真实设备仍需分别通过对应门禁。

### 未签名预览版启动

当前 GitHub prerelease 的 macOS 和 Windows 安装包没有平台签名，首次启动可能显示系统警告。只从对应 GitHub Release 下载，并先用发布页的 `SHA256SUMS` 核对文件哈希。确认来源和哈希后，可以按平台移除下载隔离标记。

macOS 按处理器架构选择对应的 `.dmg`，Apple Silicon 选择 `macos-arm64`，Intel Mac 选择 `macos-x86_64`。打开 DMG，将 `Weapp Container DevTools.app` 拖到 Applications，再执行：

```sh
shasum -a 256 "$HOME/Downloads/weapp-container-devtools-macos-arm64.dmg"
xattr -dr com.apple.quarantine "/Applications/Weapp Container DevTools.app"
open "/Applications/Weapp Container DevTools.app"
```

网站下载页会在浏览器提供可靠架构提示时标记匹配的 DMG。Safari 以及未提供可靠架构提示的浏览器会同时显示两个选项，请按 Mac 的处理器架构手动选择。便携 `.tar.gz` 与 `.zip` 仍保留在 GitHub Release 中，但网站只提供可直接安装的 DMG、DEB 和 MSI。

`xattr` 只会移除这个应用的 macOS quarantine 元数据，不会创建签名或公证。应用安装在其他目录时，替换为实际路径。不要为了运行预览版而全局关闭 Gatekeeper。

Windows MSI 可以在 PowerShell 中核对哈希、移除该文件的 Zone Identifier 后启动：

```powershell
Get-FileHash "$env:USERPROFILE\Downloads\weapp-container-devtools-windows-x86_64.msi" -Algorithm SHA256
Unblock-File -Path "$env:USERPROFILE\Downloads\weapp-container-devtools-windows-x86_64.msi"
Start-Process "$env:USERPROFILE\Downloads\weapp-container-devtools-windows-x86_64.msi"
```

使用 ZIP 时，先对 ZIP 执行 `Unblock-File`，再解压。若 SmartScreen 仍然出现，在已经核对来源和哈希后选择 **More info** > **Run anyway**。`Unblock-File` 只会移除下载文件的 Zone Identifier，不会创建 Authenticode 签名。不要全局关闭 Defender 或 SmartScreen。完成平台签名的稳定版（macOS 另需公证）通常不需要这些手动步骤。

## 小游戏

**[千帆渡：从地图到可导入的小游戏](examples/apps/qianfan-du/)**。在仓库根目录安装依赖后运行 `pnpm demo:fleet`，将同一套 TypeScript 玩法构建为 Web 试玩版和可导入的 `artifacts/qianfan-du/qianfan-du.zip`。示例使用 npm 发布的 `@wevu/pixijs`，包含原创图集、首帧加载、阵型切换、双指输入和进度存档。详情见[案例说明](examples/apps/qianfan-du/README.md)。

**[星糖消：容器里的三消小游戏](examples/apps/xing-tang-xiao/)**。运行 `pnpm demo:match3` 可构建浏览器试玩版和可导入的 `artifacts/xing-tang-xiao/xing-tang-xiao.zip`。玩法包含滑动交换、特殊糖、连消、关卡目标和进度存档。详情见[案例说明](examples/apps/xing-tang-xiao/README.md)。

使用 `--game` 打包未加密、已解包的小游戏产物，并通过 QuickJS simulator 启动：

```sh
pnpm container:pack -- ./game-dist --game --out ./artifacts/game
cargo run -p container-simulator --features quickjs-native -- \
  run --pack ./artifacts/game --snapshot ./artifacts/game/snapshot.json
```

运行时提供 Canvas 2D 子集和 requestAnimationFrame。宿主通过平台无关的 `game.event` 提交规范化触摸、键盘、传感器、音频中断和内存告警事件。显示/隐藏沿用 `app.lifecycle`，viewport 更新会调整游戏 Canvas 并通知 `wx.onWindowResize`。事件载荷见 [game-event-v1.schema.json](schemas/game-event-v1.schema.json)。小游戏 API 仍按清单和宿主能力协商，官方 DevTools、GPU 与设备一致性尚未验证。

macOS 模拟器默认启用 `native-webgl`：QuickJS 小游戏主画布与 WebView 页面的 `<canvas type="webgl">` 可通过 `getContext('webgl')` 或 `getContext('webgl2')` 使用原生 OpenGL。WebGL 2 部分支持 VAO、实例化绘制、32 位索引、std140 和 GLSL ES 3.00 转换，不代表完整 WebGL 2 规范。清屏、绘制与缓冲上传走二进制接口。可通过 `gl.getParameter(gl.RENDERER)` 确认实际后端；没有加速设备、请求模板缓冲或设置 `WEAPP_CONTAINER_WEBGL_GPU=0` 时使用软件实现。交互预览按显示刷新唤醒 `requestAnimationFrame`，无显示信号或虚拟时钟下使用计时器。可设置 `WEAPP_CONTAINER_WEBGL_TRACE=1` 和 `WEAPP_CONTAINER_DISPLAY_TRACE=1` 查看绘制与刷新记录。

macOS 上可用 `weapp-simulator dev --project <项目目录> --renderer webview --metal-window`，小游戏用 `weapp-simulator dev --pack <游戏包目录> --metal-window`。这个独立窗口让 WebKit 与模拟器在同一进程，只允许本地回环地址，不能与 `--open`、`--software` 同用。

集成原生 Metal 宿主的 macOS 版 Eta 可在预览面板内自动使用共享纹理，无需 `--metal-window`。两种模式都由 WebGL 写入 IOSurface、Metal 直接采样，省去逐帧 CPU 像素读回，但仍有 GPU 合成和同步开销。网页不接收原生句柄。页面内绘制顺序明确的同级 WebGL 画布（最多四层）和每层最多八个纯色矩形前景可保留原生合成。不透明区域由原生层裁切，半透明区域由 GPU 混合。复杂遮挡或无法确定层级时回退到位图；显式 `readPixels` 仍会读回。普通浏览器和未配对的宿主继续使用二进制帧。

## 开源小程序示例

`examples/apps/community/` 收录了上游 `miniprogram-demo` 文本页、Ant Design Mini 按钮组件和 Taro blended-basic 页面三个经过整理的可运行快照。每个样例保留上游 MIT 许可证，并在目录说明与 `SOURCES.json` 中记录仓库、固定提交和本地调整。

```sh
pnpm --dir vendor/weapp-vite exec wv build \
  "$PWD/examples/apps/community/miniprogram-demo-text" -p weapp \
  --outDir "$PWD/artifacts/community/miniprogram-demo-text/raw"
pnpm container:pack -- artifacts/community/miniprogram-demo-text/raw \
  --out artifacts/community/miniprogram-demo-text/pack \
  --compiler-commit "$(git -C vendor/weapp-vite rev-parse HEAD)"
cp examples/apps/community/miniprogram-demo-text/LICENSE.upstream \
  artifacts/community/miniprogram-demo-text/pack/LICENSE.upstream
pnpm simulator:dev:smoke -- \
  --project examples/apps/community/miniprogram-demo-text
```

另外两个样例将命令中的 `miniprogram-demo-text` 分别替换为 `ant-design-button` 和 `taro-blended`。样例列表、逐项命令和来源见 [`examples/apps/community/README.md`](examples/apps/community/README.md)。

在浏览器中保持模拟器运行：

```sh
cargo run -p container-simulator --features quickjs-native -- \
  dev --project examples/apps/community/miniprogram-demo-text --surface web
```

## 许可证

Apache-2.0。请阅读 [NOTICE](NOTICE) 和 [SECURITY.md](SECURITY.md)。
