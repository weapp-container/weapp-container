# @weapp-container/container-manifest

## 1.2.0

### Minor Changes

- 默认打包清单加入 `wx.chooseLocation` 和 `wx.openLocation`，并要求定位权限。

- 默认打包清单加入 `wx.onLocationChange` 和 `wx.offLocationChange`，并要求定位权限。

- 默认打包清单加入 `wx.onMemoryWarning` 和 `wx.offMemoryWarning`，供普通小程序按能力协商使用内存告警。

- 普通小程序默认清单加入 Base64 转换、批量读写存储、异步系统信息、性能与日志查询、Buffer URL、空闲回调、旧版 Socket 接口及窗口和生命周期监听能力。导航栏加载、下拉刷新、页面背景与动态 tabBar 需宿主提供对应的显示能力。显式禁用的接口和小游戏默认能力保持不变。

## 1.1.0

### Minor Changes

- 安装后即可使用预编译模拟器进行预览和测试，自动解析编译器与渲染资源，并为新建项目提供完整的本地开发命令。

## 1.0.3

### Patch Changes

- 清单把 `wx.getUserInfo`、`wx.showShareMenu`、`wx.hideShareMenu` 和 `wx.hideHomeButton` 记为部分能力。资料接口只对应公开昵称和头像，分享菜单与首页按钮只是本地标记，不是微信会话。

- 发布只读小程序语言服务 `@weapp-container/lsp`。清单工具和 agent 升级兼容依赖；工作区依赖会连带发布 node、vite 和 vitest。

- AppService 默认接受 TypeScript、ESM 和 CommonJS 脚本。页面、组件、应用和小游戏入口按 `.js`、`.mjs`、`.cjs`、`.ts`、`.mts`、`.cts` 解析，已有 `.js` 优先；TypeScript 只做类型擦除。

## 1.0.2

### Patch Changes

- 统一可发布 TypeScript 包的 tsdown 构建边界，并为迁移后的 agent 与清单工具发布新的可验证构建产物。

## 1.0.0

### Major Changes

- 支持 Node 22 和 Node 24 的稳定 npm 消费路径，提供跨平台 runtime、Vite/Vitest 集成和独立 consumer smoke 验收。

## 0.2.0

### Minor Changes

- 统一公开 npm 包到 `@weapp-container` scope，并让 Node SDK 覆盖 macOS arm64/x64、Linux glibc/musl arm64/x64 和 Windows x64/arm64 的 QuickJS 测试运行时。
