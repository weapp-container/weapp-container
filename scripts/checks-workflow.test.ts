import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import test from 'node:test'

test('macOS arm64 runtime retries runners abandoned before execution', async () => {
  const workflow = await readFile(new URL('../.github/workflows/checks.yml', import.meta.url), 'utf8')

  assert.match(
    workflow,
    /node-runtime-darwin-arm64-attempt\.result == 'cancelled' \|\| needs\.node-runtime-darwin-arm64-attempt\.result == 'abandoned'/,
  )
  assert.match(
    workflow,
    /node-runtime-darwin-arm64-retry\.result == 'cancelled' \|\| needs\.node-runtime-darwin-arm64-retry\.result == 'abandoned'/,
  )
})
