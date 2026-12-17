import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { test } from 'node:test'

const dist = join(import.meta.dirname, '../dist')

test('published command entry points include a Node.js shebang', async () => {
  for (const entry of ['server.mjs', 'cli.mjs']) {
    const content = await readFile(join(dist, entry), 'utf8')
    assert.ok(content.startsWith('#!/usr/bin/env node\n'), `${entry} must be directly executable by npm bin links`)
  }
})
