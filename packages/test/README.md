# @weapp-container/test

在测试项目中运行 `npm install -D @weapp-container/test vitest`。本例将原生小程序的 `app.json`、`app.js` 和 `pages/` 放在 `mini/` 下，测试文件与 `node_modules` 留在外层。测试运行在 Node，每个测试使用独立的 QuickJS 子进程。

```ts
// vitest.config.ts
import { defineConfig } from 'vitest/config'
import { weappContainer } from '@weapp-container/test/config'

import { fileURLToPath } from 'node:url'

export default defineConfig({
  plugins: [weappContainer({ weappVite: { cwd: fileURLToPath(new URL('./mini', import.meta.url)) } })],
})
```

```ts
// counter.test.ts
import { test, expect } from '@weapp-container/test'

test('increment', async ({ container }) => {
  const page = await container.renderPage('/pages/counter/index')
  await (await page.query('#increment')).tap()
  expect(await page.data('count')).toBe(1)
})
```

```sh
npx vitest run
```
