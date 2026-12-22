# @weapp-container/vitest

[简体中文](README.md) · **English**

Vitest fixtures create a separate real QuickJS subprocess per test. Ordinary projects install `@weapp-container/vite` and `vitest`. `weappContainer()` uses the bundled `weapp-vite@7.14.0` to produce artifact generations, and uses the project's compiler when that `weapp-vite` is inside the supported range `7.14.0`. A project compiler outside that range stops the run and asks you to upgrade `@weapp-container/vite`. Supported Node versions are `22.23.4+` and `24.22.1+`.

```ts
import { defineConfig } from 'vitest/config'
import { weappContainer } from '@weapp-container/vite'

export default defineConfig({ plugins: [weappContainer()] })
```

```ts
import { test, expect } from '@weapp-container/vite/vitest'
```

This package re-exports the same `test`, `expect`, and `weappContainerTest`, so existing `@weapp-container/vitest` imports keep working.

Projects with a custom compiler can use the explicit artifact-factory configuration below and own the compiler lifecycle.

```ts
// vitest.config.ts
import { defineConfig } from 'vitest/config'
import { weappContainerTest } from '@weapp-container/vitest/config'

export default defineConfig({
  plugins: [weappContainerTest({ artifact: { build: () => loadPortablePack() } })],
  test: { environment: 'node' },
})
```

```ts
import { test, expect } from '@weapp-container/vitest'

test('点击增加计数', async ({ container }) => {
  const page = await container.renderPage('/pages/counter/index')
  await (await page.query('#increment')).tap()
  expect(await page.data('count')).toBe(1)
})
```

The `artifact` option accepts a custom `build()` function and an optional `watch()` implementation. Tests execute in Node; business artifacts execute in QuickJS.

Use `createContainerTest({ host, syncValues, ... })` for test mocks, or call `container.mock(...)` before mounting. Config `container` accepts serializable options; function handlers stay inside the test worker. Existing packs can use `createContainerTest({ pack, artifact })` directly.

Watch publishes complete artifacts before rerunning the owning project. Active tests continue using their original generation. Compilation errors enter Vitest's error state and provide a failure descriptor to fixtures, preventing fallback to stale output. Shutdown waits for compilation, reruns and fixture cleanup before deleting owned generations.

Custom compilers accept `artifact: { build, watch? }`. Build returns `{ packPath, sourceRoot, generationRoot? }`; watch returns `{ artifact, close, generations? }` and publishes through callbacks. The plugin cleans generations created by `packArtifact`; custom factories own their paths. Set `disposeArtifacts: false` for external lifecycle management.

See the Node SDK README for APIs, clocks, mocks, node snapshots and testing limits. The integration uses a standard Node environment and fixtures without a custom pool.
