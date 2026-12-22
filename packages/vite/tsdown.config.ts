import { defineConfig } from 'tsdown'

export default defineConfig({
  entry: {
    index: 'src/index.ts',
    vitest: 'src/fixture.ts',
    config: 'src/test-config.ts',
  },
  format: ['esm'],
  dts: true,
  clean: true,
  target: 'node22',
  shims: true,
  failOnWarn: true,
})
