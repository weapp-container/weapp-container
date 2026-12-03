// Rebuild the vendored Cocos2d-html5 canvas subset.
// Usage: node scripts/vendor-cocos2d-html5-canvas.mjs <cocos2d-html5 checkout>
// The checkout used for the committed bundle is recorded in the bundle header.
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs'
import path from 'node:path'

const source = path.resolve(process.argv[2] || '')
if (!source) {
  console.error('usage: node scripts/vendor-cocos2d-html5-canvas.mjs <cocos2d-html5 checkout>')
  process.exit(1)
}
const config = JSON.parse(readFileSync(path.join(source, 'moduleConfig.json'), 'utf8')).module
const seenModules = new Set()
function walk(name) {
  if (seenModules.has(name)) return []
  seenModules.add(name)
  const out = []
  for (const item of config[name]) {
    if (!item.endsWith('.js') && config[item]) out.push(...walk(item))
    else if (item.endsWith('.js')) out.push(item)
  }
  return out
}
const files = []
const seenFiles = new Set()
for (const file of ['CCBoot.js', ...walk('core'), ...walk('actions'), ...walk('shape-nodes')]) {
  if (seenFiles.has(file)) continue
  seenFiles.add(file)
  files.push(file)
}

let boot = readFileSync(path.join(source, 'CCBoot.js'), 'utf8')
const loader = `            } else {
                var fs = require("fs");
                fs.readFile(url, function (err, data) {
                    err ? cb(err) : cb(null, data.toString());
                });
            }`
const loaderReplacement = `            } else {
                cb({status:0, errorMessage:"loadTxt has no package file reader on this runtime"}, null);
            }`
if (!boot.includes(loader)) throw new Error('CCBoot loadTxt node fallback not found')
boot = boot.replace(loader, loaderReplacement)
const blend = /sys\._supportCanvasNewBlendModes = \(function\(\)\{[\s\S]*?\}\)\(\);/
if (!blend.test(boot)) throw new Error('canvas blend probe not found')
boot = boot.replace(blend, `// This runtime does not read canvas pixels back and does not apply
    // globalCompositeOperation. The upstream probe called getImageData after
    // drawImage, which cannot observe a blend here. Report blend modes unsupported.
    sys._supportCanvasNewBlendModes = false;`)

const parts = files.map((file) => file === 'CCBoot.js' ? boot : readFileSync(path.join(source, file), 'utf8'))
const header = `/* Cocos2d-html5 canvas subset.
 * Upstream: https://github.com/cocos2d/cocos2d-html5
 * License: MIT (see LICENSE.upstream).
 * Modules: CCBoot.js, core, actions, shape-nodes.
 * Adaptations: the Node filesystem fallback in loadTxt was removed; the canvas
 * blend-mode probe is forced off because this software canvas does not read
 * pixels back or apply composite modes.
 */
`
const body = `${header}${parts.join('\n;\n')}\n;\nmodule.exports = cc;\n`
if (/\brequire\s*\(/.test(body)) throw new Error('vendored bundle still contains require()')
const outDir = path.resolve('examples/apps/community/cocos2d-html5-lanterns/engine')
mkdirSync(outDir, { recursive: true })
const out = path.join(outDir, 'cocos2d-html5.canvas.js')
writeFileSync(out, body)
console.log(`wrote ${out} (${body.length} bytes, ${files.length} files)`)
