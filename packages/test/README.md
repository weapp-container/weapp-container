# @weapp-container/test

在小程序项目根目录运行 `npm install -D @weapp-container/test vitest`。测试运行在 Node，每个测试使用独立的 QuickJS 子进程。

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
