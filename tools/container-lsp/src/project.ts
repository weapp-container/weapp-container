import { closeSync, constants, fstatSync, lstatSync, openSync, readFileSync, readSync, realpathSync, statSync } from 'node:fs'
import type { Stats } from 'node:fs'
import { dirname, extname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { ErrorCodes, ResponseError } from 'vscode-languageserver/node'
import type { DidChangeTextDocumentParams, TextDocumentItem } from 'vscode-languageserver/node'
import { TextDocument } from 'vscode-languageserver-textdocument'

function invalid(message: string): never {
  throw new ResponseError(ErrorCodes.InvalidParams, message)
}

function localPath(uri: string) {
  let path: string
  try {
    const url = new URL(uri)
    if (url.host || url.search || url.hash) invalid('Expected a local file URI')
    path = fileURLToPath(url)
  }
  catch (error) {
    if (error instanceof TypeError || error instanceof URIError) invalid('Expected a local file URI')
    throw error
  }
  if (path.includes('\0')) invalid('Invalid file path')
  return resolve(path)
}

export interface Source {
  file: string
  document: TextDocument
}

export type ScriptSource = Source | 'missing-script' | 'ambiguous-script'

export interface Sources {
  requested: string
  template: Source | undefined
  loadScript(): ScriptSource
}

interface DiskFile {
  key: string
  path: string
  stat: Stats
}

function sameFile(a: Stats, b: Stats) {
  return a.dev === b.dev && a.ino === b.ino
}

export class Project {
  private readonly root: string
  private readonly diskRoot: string
  private readonly rootStat: Stats
  private readonly buffers = new Map<string, TextDocument>()

  constructor(uri: string) {
    this.root = localPath(uri)
    const stat = statSync(this.root, { throwIfNoEntry: false })
    if (!stat?.isDirectory()) invalid('Expected a project directory')
    this.diskRoot = realpathSync.native(this.root)
    this.rootStat = stat
  }

  private key(uri: string) {
    const key = relative(this.root, localPath(uri))
    if (isAbsolute(key) || key === '..' || key.startsWith(`..${sep}`) || key.includes(':')) {
      invalid('Document outside the project root')
    }
    if (!/^(?:\.[cm]?[jt]s|\.json|\.wxml|\.wxss|\.wxs)$/u.test(extname(key))) invalid('Expected a mini-program source document')
    return key
  }

  uri(file: string) {
    const key = file.replaceAll('/', sep)
    return this.buffers.get(key)?.uri ?? pathToFileURL(join(this.root, key)).href
  }

  open({ uri, languageId, version, text }: TextDocumentItem) {
    this.buffers.set(this.key(uri), TextDocument.create(uri, languageId, version, text))
  }

  change({ textDocument, contentChanges }: DidChangeTextDocumentParams) {
    const document = this.buffers.get(this.key(textDocument.uri))
    if (document && textDocument.version > document.version) {
      TextDocument.update(document, contentChanges, textDocument.version)
    }
  }

  close(uri: string) {
    this.buffers.delete(this.key(uri))
  }

  private diskFile(key: string): DiskFile | undefined {
    const path = join(this.diskRoot, key)
    const stat = lstatSync(path, { throwIfNoEntry: false })
    if (stat && !stat.isFile()) invalid('Expected a regular source file, not a link or device')
    return stat && { key, path, stat }
  }

  private source(key: string) {
    const entry = this.diskFile(key)
    return this.buffers.get(key) ?? entry
  }

  private read(source: TextDocument | DiskFile) {
    if ('getText' in source) return source
    const { key } = source
    const text = this.withFile(source, fd => readFileSync(fd, 'utf8'))
    return TextDocument.create(this.uri(key), extname(key).slice(1), 0, text)
  }

  private withFile<T>({ path, stat }: DiskFile, read: (fd: number) => T) {
    const fd = openSync(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
    try {
      // O_NOFOLLOW covers only the leaf. Check the opened file and its path before reading bytes.
      if (!sameFile(stat, fstatSync(fd)) || realpathSync.native(path) !== path) {
        invalid('Source path changed during lookup')
      }
      return read(fd)
    }
    finally {
      closeSync(fd)
    }
  }

  private checkDirectory(key: string) {
    const root = lstatSync(this.diskRoot, { throwIfNoEntry: false })
    if (!root || !sameFile(this.rootStat, root)) invalid('Project root changed since initialization')
    let directory = this.diskRoot
    for (const part of dirname(key).split(sep)) {
      directory = join(directory, part)
      const stat = lstatSync(directory, { throwIfNoEntry: false })
      if (stat && !stat.isDirectory()) invalid('Expected a project directory, not a link')
    }
  }

  get(file: string): Source | undefined {
    if (isAbsolute(file) || file.includes('\\') || file.split('/').includes('..')) invalid('Expected a project-relative source path')
    const key = this.key(this.uri(file))
    this.checkDirectory(key)
    const entry = this.source(key)
    return entry && { file: key.replaceAll(sep, '/'), document: this.read(entry) }
  }

  // Pack bytes are immutable inputs. Never substitute an editor buffer for a CAS blob.
  packBytes(pack: string, hash: string | undefined, limit: number) {
    if (isAbsolute(pack) || /[\\:\0]/u.test(pack) || pack.split('/').includes('..')) invalid('Invalid pack directory')
    if (hash !== undefined && !/^[a-f0-9]{64}$/u.test(hash)) invalid('Invalid pack blob digest')
    const key = join(pack, hash === undefined ? 'manifest.json' : `blobs/sha256/${hash}`)
    this.checkDirectory(key)
    const entry = this.diskFile(key)
    if (!entry) return
    const size = entry.stat.size
    if (size > limit) invalid('Pack artifact exceeds the size limit')
    return this.withFile(entry, (fd) => {
      const buffer = Buffer.alloc(size + 1)
      let length = 0
      while (length < buffer.length) {
        const count = readSync(fd, buffer, length, buffer.length - length, length)
        if (!count) break
        length += count
      }
      if (length !== size) invalid('Pack artifact changed during lookup')
      return buffer.subarray(0, length)
    })
  }

  documentPath(uri: string) {
    return this.key(uri).replaceAll(sep, '/')
  }

  sources(uri: string, from: 'script' | 'template'): Sources | undefined {
    const key = this.key(uri)
    this.checkDirectory(key)
    const extension = extname(key)
    const requested = this.source(key)
    if (!requested || (from === 'script' ? extension !== '.js' && extension !== '.ts' : extension !== '.wxml')) return
    const base = key.slice(0, -extension.length)
    const stem = base.split(sep).join('/')
    const template = from === 'script' ? this.source(`${base}.wxml`) : requested
    return {
      requested: stem + extension,
      template: template && { file: `${stem}.wxml`, document: this.read(template) },
      // Syntax and dynamic-only checks must not open a script sibling.
      loadScript: () => {
        const js = extension === '.js' ? requested : this.source(`${base}.js`)
        const ts = extension === '.ts' ? requested : this.source(`${base}.ts`)
        const candidate = js ?? ts
        if (!candidate) return 'missing-script'
        if (js && ts) return 'ambiguous-script'
        return { file: stem + (js ? '.js' : '.ts'), document: this.read(candidate) }
      },
    }
  }
}
