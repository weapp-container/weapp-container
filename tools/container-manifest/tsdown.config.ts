import { defineConfig } from 'tsdown'

export default defineConfig({
  entry: {"index": "src/index.ts", "cli": "src/cli.ts", "json-integrity": "src/json-integrity.ts", "rendering": "src/rendering.ts", "wxs-compiler": "src/wxs-compiler.ts", "wxs-dependencies": "src/wxs-dependencies.ts", "modern-view": "src/modern-view.ts"},
  format: ["esm"],
  dts: true,
  clean: true,
  copy: [{ from: 'compiler-compatibility.json', to: 'dist' }],
  target: 'node22',
  shims: true,
  failOnWarn: true,
  deps: { neverBundle: ['typescript'] },
})
