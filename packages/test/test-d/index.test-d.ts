import { expectError, expectType } from 'tsd'
import { defineConfig } from 'vitest/config'
import { createContainerTest, expect, test } from '@weapp-container/test'
import { weappContainer } from '@weapp-container/test/config'

defineConfig({ plugins: [weappContainer()] })
test('counter', async ({ container }) => {
  const page = await container.renderPage('/pages/counter/index')
  await (await page.query('#increment')).tap()
  expectType<Promise<number>>(page.data<number>('count'))
  expect(await page.data('count')).toBe(1)
})
expectError(createContainerTest({ nowMs: 'invalid' }))
