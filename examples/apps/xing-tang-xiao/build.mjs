import { copyFile, readFile, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { zipSync } from 'fflate'
import { build } from 'vite'
import { packContainer } from '../../../tools/container-manifest/src/index.ts'

const root = fileURLToPath(new URL('.', import.meta.url))
const repo = resolve(root, '../../..')
const output = join(repo, 'artifacts/xing-tang-xiao')
const game = join(output, 'game')
const web = join(output, 'web')
const pack = join(output, 'pack')
const license = join(root, 'graphics/LICENSE.upstream')
const banner = `/*! @wevu/pixijs\n${await readFile(license, 'utf8')}*/\n`
const common = {
  root, configFile: false, base: './',
  plugins: [{
    name: 'xing-tang-xiao-license',
    enforce: 'post',
    generateBundle(_, bundle) {
      for (const file of Object.values(bundle)) {
        if (file.type === 'chunk') file.code = banner + file.code
      }
    },
  }],
}

await build({
  ...common,
  publicDir: false,
  build: {
    outDir: game, emptyOutDir: true, target: 'es2018',
    rolldownOptions: {
      input: join(root, 'src/container.ts'),
      output: { format: 'iife', entryFileNames: 'game.js', codeSplitting: false },
    },
  },
})
await copyFile(join(root, 'game.json'), join(game, 'game.json'))
await build({
  ...common,
  build: { outDir: web, emptyOutDir: true, target: 'es2018', modulePreload: false },
})
const result = await packContainer(game, pack, { mode: 'game' })
const files = ['manifest.json', 'capability-matrix.json', 'diagnostics.json', ...[...result.blobs.keys()].sort().map(hash => `blobs/sha256/${hash}`)]
const entries = Object.fromEntries(await Promise.all(files.map(async name => [name, await readFile(join(pack, name))])))
await writeFile(join(output, 'xing-tang-xiao.zip'), zipSync(entries, { mtime: new Date(2000, 0, 1) }))
console.log(`Xing Tang Xiao: ${output} · pack v${result.manifest.schemaVersion} · ${result.manifest.integrity.root}`)
