# @weapp-container/vite

Generate immutable portable packs for Weapp Container from Vite and Vitest. Installing this package is enough to compile a mini-program and pack a mini-game: it ships `weapp-vite@7.16.0` and `@weapp-container/node`, turns each compilation into a container artifact, and owns watch generations.

## Installation and support

```sh
npm install -D @weapp-container/vite
```

Supported Node versions are `22.23.4+` and `24.22.1+`. `vite` is a peer dependency, and npm 7+ and pnpm install it with this package. This release supports the `weapp-vite` range `7.16.0`. When the project depends on a `weapp-vite` inside that range, the plugin uses that project's `weapp-vite/test`. When the project has no `weapp-vite`, the plugin uses the bundled 7.16.0. When the project's `weapp-vite` is outside the range, the plugin stops and asks you to upgrade `@weapp-container/vite`. A project whose `compileType` is `game`, or whose directory has `game.json` and no `app.json`, is packed as a mini-game and skips the mini-program compiler. A mini-game directory without `game.js` stops and asks you to build the game first. A native mini-program that omits `miniprogramRoot` and `srcMiniprogramRoot`, but already has `app.json` and `app.js` in the project directory, is packed from that directory.

```ts
// vite.config.ts / vitest.config.ts
import { defineConfig } from 'vite'
import { weappContainer } from '@weapp-container/vite'

export default defineConfig({
  plugins: [weappContainer()],
  test: { environment: 'node' },
})
```

Install `vitest` when writing tests, and import the fixture from this package:

```ts
import { expect, test } from '@weapp-container/vite/vitest'

test('tapping increments the counter', async ({ container }) => {
  const page = await container.renderPage('/pages/index/index')
  await (await page.query('#increment')).tap()
  expect(await page.data('count')).toBe(1)
})
```

`@weapp-container/vitest` re-exports the same `test`, `expect`, and `weappContainerTest`. When `weapp()` is already configured, a Vite build packs that plugin's output directory.

Vitest uses the same plugin configuration to build an artifact. In watch mode each compilation publishes a complete new generation and reruns only the owning project after the active tests finish. Compilation errors enter Vitest's error state without falling back to stale output.

The default compiler uses `buildTestArtifact` and `watchTestArtifact` from `weapp-vite/test`. Pass `artifact` to provide a custom artifact factory, or `compiler` to adapt an equivalent test compiler.

Vite development mode starts an artifact watcher and exposes generations through `onArtifact`. Generations created by `packArtifact` are removed on Vite/Vitest shutdown. Set `disposeArtifacts: false` when an external factory owns its paths.
