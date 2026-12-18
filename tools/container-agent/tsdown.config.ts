import { defineConfig } from 'tsdown'

export default defineConfig([
  {
    entry: { index: 'src/index.ts' },
    format: ['esm', 'cjs'],
    dts: true,
    clean: true,
    target: 'node24',
    shims: true,
    failOnWarn: true,
    checks: { legacyCjs: false },
    copy: [
      { from: '../../examples/hosts/android/gradlew*', to: 'dist/android-gradle-wrapper' },
      { from: '../../examples/hosts/android/gradle/wrapper/*', to: 'dist/android-gradle-wrapper/gradle/wrapper' },
    ],
  },
  {
    entry: { 'toolchain/simulator-watch': '../../scripts/simulator-watch.ts' },
    format: ['esm'],
    dts: false,
    clean: false,
    target: 'node24',
    shims: true,
    failOnWarn: true,
  },
  {
    entry: { cli: 'src/cli.ts' },
    format: ['esm'],
    dts: false,
    clean: false,
    target: 'node24',
    shims: true,
    failOnWarn: true,
  },
])
