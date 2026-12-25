# @weapp-container/test

Run `npm install -D @weapp-container/test vitest` from your mini-program root. Tests run in Node with a separate QuickJS subprocess per test.

```ts
// vitest.config.ts
import { defineConfig } from 'vitest/config'
import { weappContainer } from '@weapp-container/test/config'

export default defineConfig({ plugins: [weappContainer()] })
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
