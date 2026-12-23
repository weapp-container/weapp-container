# 星糖消：在容器里玩上瘾的三消

**简体中文** · [English](README.en.md)

这是一款中文竖屏三消小游戏。滑动或点选相邻糖果，三个同色即可消除。四连生成条纹糖，五连生成彩虹糖，L 形或 T 形生成炸弹糖。连续下落会叠加连消倍率，后段关卡还会出现糖霜。通关后按得分给星，并在支持存储的宿主记录进度。

<a id="build"></a>
## 构建和运行

在核心仓库根目录使用 Node.js 24.22.2+（24.x）和 pnpm 12.11.2。安装依赖时从 npm 获取固定的预发布版 `@wevu/pixijs@0.1.1-dev.20261219.1`。

```sh
pnpm install --frozen-lockfile
pnpm demo:match3
pnpm exec vite preview --outDir artifacts/xing-tang-xiao/web --host 127.0.0.1
```

浏览器打开 Vite 打印的地址。运行容器版需要 Rust 和[模拟器构建依赖](../../../crates/container-simulator/README.md)：

```sh
cargo run -p container-simulator --features quickjs-native -- \
  dev --pack artifacts/xing-tang-xiao/pack --viewport 360x696
```

[构建脚本](build.mjs) 先检查类型，再由 Vite 生成浏览器页面 `web/` 和小游戏入口 `game/`。仓库打包器以 `mode: 'game'` 读取 `game.json` 与 `game.js`，生成 schema v4 目录 `pack/` 和可导入的 `xing-tang-xiao.zip`。这些产物都在 `artifacts/xing-tang-xiao/` 下。浏览器使用原生 Canvas，不等同于在原生容器中运行。

<a id="implementation"></a>
## 从交换到连消

1. [入口](src/games/match.ts) 用 `getViewportContent()` 扣除安全区，再把画布触点变换到 360 × 696 的场景。点选、滑动和键盘都可以交换糖果；切后台时暂停。
2. [棋盘规则](src/games/match/board.ts) 负责匹配、特殊糖、下落、补糖和死局重铺。[关卡](src/games/match/levels.ts) 提供分数、收集和破冰三类目标。
3. [容器入口](src/container.ts) 通过 `startContainerGame` 接收触点；[Web 入口](src/web.ts) 使用 `startWebGame`。糖果用场景树图元绘制，不依赖外部图集。

<a id="sources"></a>
## 来源和许可

图形库使用 [@wevu/pixijs](https://www.npmjs.com/package/@wevu/pixijs) 的 `/2d` 和 `/game` 公开入口，保留 [MIT 许可](graphics/LICENSE.upstream)。玩法、关卡和绘制均为本示例原创。
