# @weapp-container/test

Run `npm install -D @weapp-container/test vitest` in the test project. Put the native mini-program’s `app.json`, `app.js` and `pages/` under `mini/`, keeping tests and `node_modules` outside the source directory. Tests run in Node with a separate QuickJS subprocess per test.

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
