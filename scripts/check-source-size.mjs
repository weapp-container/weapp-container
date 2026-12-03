#!/usr/bin/env node
import { execFileSync } from 'node:child_process'
import { readFile } from 'node:fs/promises'
import { basename, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

export const SOURCE_SIZE_LIMITS = Object.freeze({
  warning: 800,
  error: 1200,
})

const SOURCE_EXTENSIONS = new Set([
  '.c', '.cc', '.cpp', '.cxx', '.dart', '.h', '.hpp', '.java', '.js', '.jsx',
  '.kt', '.m', '.mm', '.mjs', '.rs', '.swift', '.ts', '.tsx', '.vue',
])

const EXCLUDED_PATHS = [
  /^vendor\//,
  /(?:^|\/)node_modules\//,
  /(?:^|\/)(?:target|dist|generated|gen)\//,
  /(?:^|\/)(?:fixtures?|tests?)\//,
  /(?:^|\/)(?:test|tests|__tests__|test-support)(?:[._-]|\/|$)/i,
  /(?:^|\/)(?:test|tests|__tests__)[^/]*\.[^.]+$/i,
  /(?:^|\/)(?:test|tests|__tests__)[._-][^/]*\.[^.]+$/i,
  /(?:^|\/)[^/]+(?:[._-](?:test|tests|spec|smoke))(?:[._-][^/]*)?\.[^.]+$/i,
  /^examples\/apps\/community\/cocos2d-html5-lanterns\/engine\/cocos2d-html5\.canvas\.js$/,
  /^examples\/hosts\/conformance-desktop\/template(?:-sfc)?-format-inputs\.mjs$/,
]

function normalizePath(path) {
  return path.replaceAll('\\', '/')
}

export function isSourcePath(path) {
  const normalized = normalizePath(path)
  const extension = normalized.slice(normalized.lastIndexOf('.'))
  return SOURCE_EXTENSIONS.has(extension) && !EXCLUDED_PATHS.some(pattern => pattern.test(normalized))
}

export function countPhysicalLines(source) {
  if (source.length === 0) return 0
  const matches = source.match(/\r\n|\r|\n/g)
  const separators = matches?.length || 0
  const lastCharacter = source.at(-1)
  return separators + (lastCharacter === '\n' || lastCharacter === '\r' ? 0 : 1)
}

export function inspectSource(path, source, limits = SOURCE_SIZE_LIMITS) {
  const lines = countPhysicalLines(source)
  const level = lines > limits.error ? 'error' : lines >= limits.warning ? 'warning' : 'ok'
  return { path: normalizePath(path), lines, level }
}

export function inspectSources(entries, limits = SOURCE_SIZE_LIMITS) {
  return entries
    .filter(({ path }) => isSourcePath(path))
    .map(({ path, source }) => inspectSource(path, source, limits))
    .sort((left, right) => right.lines - left.lines || left.path.localeCompare(right.path))
}

function trackedSourcePaths(root) {
  const output = execFileSync('git', ['ls-files', '--cached', '--others', '--exclude-standard', '-z'], { cwd: root })
  return output.toString('utf8').split('\0').filter(Boolean).filter(isSourcePath)
}

async function inspectTrackedSources(root) {
  const paths = trackedSourcePaths(root)
  const entries = await Promise.all(paths.map(async path => ({
    path,
    source: await readFile(resolve(root, path), 'utf8').catch(error => {
      if (error.code === 'ENOENT') return null
      throw error
    }),
  })))
  return inspectSources(entries.filter(({ source }) => source !== null))
}

function parseArgs(args) {
  const options = { json: false, strict: false, root: process.cwd() }
  for (let index = 0; index < args.length; index++) {
    const argument = args[index]
    if (argument === '--json') options.json = true
    else if (argument === '--strict') options.strict = true
    else if (argument === '--root') {
      const value = args[++index]
      if (!value) throw new Error('--root requires a directory')
      options.root = resolve(value)
    } else throw new Error(`Unknown option: ${argument}`)
  }
  return options
}

function renderText(results) {
  const warnings = results.filter(result => result.level === 'warning')
  const errors = results.filter(result => result.level === 'error')
  const lines = [
    `Source size policy: ${results.length} files checked`,
    `Warnings (${warnings.length}):`,
    ...warnings.map(result => `  ${result.lines} ${result.path}`),
    `Errors (${errors.length}):`,
    ...errors.map(result => `  ${result.lines} ${result.path}`),
  ]
  return lines.join('\n')
}

export async function runSourceSizeCheck({ root = process.cwd(), strict = false, json = false } = {}) {
  const results = await inspectTrackedSources(root)
  const errors = results.filter(result => result.level === 'error')
  const output = json ? JSON.stringify({ limits: SOURCE_SIZE_LIMITS, results }, null, 2) : renderText(results)
  if (json) process.stdout.write(`${output}\n`)
  else process.stdout.write(`${output}\n`)
  if (strict && errors.length > 0) return 1
  return 0
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try {
    const options = parseArgs(process.argv.slice(2))
    process.exitCode = await runSourceSizeCheck(options)
  } catch (error) {
    process.stderr.write(`${basename(process.argv[1])}: ${error.message}\n`)
    process.exitCode = 2
  }
}
