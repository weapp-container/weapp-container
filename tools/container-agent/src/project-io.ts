// @ts-nocheck
import { createHash, randomUUID } from 'node:crypto'
import { access, lstat, mkdir, readFile, readdir, rename, rm, writeFile } from 'node:fs/promises'
import { createReadStream, createWriteStream } from 'node:fs'
import { pipeline } from 'node:stream/promises'
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { AgentError } from './errors.ts'

export function now() {
  return new Date().toISOString()
}

export function safeJson(value) {
  return JSON.stringify(value, null, 2) + '\n'
}

export async function exists(path) {
  return access(path).then(() => true).catch(() => false)
}

export function inside(root, target) {
  const rootPath = resolve(root)
  const targetPath = resolve(target)
  const suffix = relative(rootPath, targetPath)
  return suffix === '' || (suffix !== '..' && !suffix.startsWith(`..${sep}`) && !isAbsolute(suffix))
}

export function projectPath(root, value) {
  const target = resolve(root, value)
  if (!inside(root, target)) throw new AgentError('ERR_PATH_OUTSIDE_PROJECT', `Path is outside project root: ${value}`)
  return target
}

export async function readJson(path, fallback = {}) {
  try {
    return JSON.parse(await readFile(path, 'utf8'))
  } catch (error) {
    if (error?.code === 'ENOENT') return fallback
    throw error
  }
}

export async function writeJson(path, value) {
  await mkdir(dirname(path), { recursive: true })
  const temporary = join(dirname(path), `.agent-json-${randomUUID()}.tmp`)
  try {
    await writeFile(temporary, safeJson(value), { flag: 'wx', mode: 0o600 })
    await rename(temporary, path)
  } catch (error) {
    await rm(temporary, { force: true })
    throw error
  }
}

export async function walkFiles(root, options = {}) {
  const ignored = new Set(['.git', '.weapp-container', '.weapp-vite', 'node_modules', 'dist', 'coverage'])
  const includeHidden = options.includeHidden ?? false
  const ignoredDirectories = options.ignoredDirectories ?? ignored
  const files = []
  async function visit(directory) {
    for (const entry of await readdir(directory, { withFileTypes: true })) {
      if (!includeHidden && entry.name.startsWith('.') && entry.name !== '.env.example') continue
      if (entry.isDirectory()) {
        if (!ignoredDirectories.has(entry.name)) await visit(join(directory, entry.name))
      } else if (entry.isFile()) {
        files.push(join(directory, entry.name))
      }
    }
  }
  await visit(root)
  return files.sort()
}

export async function digestDirectory(root, options = {}) {
  const hash = createHash('sha256')
  for (const file of await walkFiles(root, options)) {
    hash.update(relative(root, file).split(sep).join('/') + '\0')
    hash.update(await readFile(file))
  }
  return hash.digest('hex')
}

export async function digestArtifact(directory: string) {
  const inventory: [string, string][] = []
  async function visit(current: string) {
    for (const entry of await readdir(current, { withFileTypes: true })) {
      const file = join(current, entry.name)
      if (entry.isDirectory()) await visit(file)
      else if (entry.isFile()) {
        const hash = createHash('sha256')
        for await (const bytes of createReadStream(file)) hash.update(bytes)
        inventory.push([relative(directory, file).split(sep).join('/'), hash.digest('hex')])
      } else throw new AgentError('ERR_ARTIFACT_ENTRY', `Unsupported artifact entry: ${relative(directory, file)}`)
    }
  }
  if (!(await lstat(directory)).isDirectory()) throw new AgentError('ERR_ARTIFACT_ENTRY', 'Artifact root must be a directory.')
  await visit(directory)
  inventory.sort(([left], [right]) => Buffer.compare(Buffer.from(left), Buffer.from(right)))
  return createHash('sha256').update(JSON.stringify(inventory)).digest('hex')
}

export async function copyDirectory(source, destination, { filter = undefined, rejectLinks = false, prefix = '' } = {}) {
  await mkdir(destination, { recursive: true })
  for (const entry of await readdir(source, { withFileTypes: true })) {
    const path = `${prefix}${entry.name}`
    if (filter && !filter(path, entry)) continue
    const from = join(source, entry.name)
    const to = join(destination, entry.name)
    if (entry.isDirectory()) await copyDirectory(from, to, { filter, rejectLinks, prefix: `${path}/` })
    else if (entry.isFile()) {
      await pipeline(createReadStream(from), createWriteStream(to))
    } else if (rejectLinks) throw new AgentError('ERR_ARTIFACT_ENTRY', `Unsupported artifact entry: ${path}`)
  }
}
