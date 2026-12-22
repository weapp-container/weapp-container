# @weapp-container/vite

为 Vite 和 Vitest 生成 Weapp Container 使用的不可变 portable pack。安装本包即可编译小程序并打包小游戏：它自带 `weapp-vite@7.14.0` 和 `@weapp-container/node`，把编译结果转换成容器 artifact，并管理 watch 代际。

## 安装与支持

```sh
npm install -D @weapp-container/vite
```

支持 Node `22.23.4+` 和 `24.22.1+`。`vite` 是 peer，npm 7+ 和 pnpm 会随这次安装装上。本版本支持的 `weapp-vite` 范围是 `7.14.0`。项目自己安装了这个范围内的 `weapp-vite` 时，插件使用项目里的 `weapp-vite/test`；项目没有安装时，使用本包自带的 7.14.0。项目里的 `weapp-vite` 超出这个范围时，插件会停止并提示升级 `@weapp-container/vite`。`compileType` 为 `game`，或目录里只有 `game.json` 没有 `app.json` 时，插件按小游戏打包，跳过小程序编译器。小游戏目录缺少 `game.js` 时会停止并提示先构建。原生小程序如果没有设置 `miniprogramRoot` 或 `srcMiniprogramRoot`，但项目目录里已有 `app.json` 和 `app.js`，插件直接打包该目录。

```ts
// vite.config.ts / vitest.config.ts
import { defineConfig } from 'vite'
import { weappContainer } from '@weapp-container/vite'

export default defineConfig({
  plugins: [weappContainer()],
  test: { environment: 'node' },
})
```

写测试时再安装 `vitest`，从本包导入 fixture：

```ts
import { expect, test } from '@weapp-container/vite/vitest'

test('点击增加计数', async ({ container }) => {
  const page = await container.renderPage('/pages/index/index')
  await (await page.query('#increment')).tap()
  expect(await page.data('count')).toBe(1)
})
```

`@weapp-container/vitest` 转出同一组 `test`、`expect` 和 `weappContainerTest`。已经配置 `weapp()` 时，Vite 构建会打包该插件的输出目录。

Vitest 会使用同一插件配置生成 artifact。watch 模式下每次编译都会发布完整的新代际，当前测试完成后才重跑所属 project。编译错误会进入 Vitest 错误状态，不会回退到旧产物。

默认编译器通过 `weapp-vite/test` 的 `buildTestArtifact` 和 `watchTestArtifact` 工作。也可以传入 `artifact` 覆盖产物工厂，或传入 `compiler` 适配其他等价的测试编译器。

Vite 开发模式会启动 artifact watcher，产物通过 `onArtifact` 暴露。所有由 `packArtifact` 创建的代际会在 Vite/Vitest 关闭时清理。外部工厂可设置 `disposeArtifacts: false` 自行管理路径。
