import { createRequire } from 'node:module'
import { lstat, readFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { AgentError } from './errors.ts'
import { copyDirectory, inside, readJson, writeJson } from './project-io.ts'

const ignoredEntries = new Set(['.git', '.weapp-container', '.weapp-vite', 'node_modules', 'project.config.json', 'project.private.config.json'])

export async function stageWechatProject(root: string, source: string, destination: string, game: boolean) {
  const config = await readJson(join(root, 'project.config.json')) ?? {}
  const payload = join(destination, 'payload')
  await copyDirectory(source, payload, {
    rejectLinks: true,
    filter: (path, entry) => !entry.name.startsWith('.') && !ignoredEntries.has(entry.name)
      && !/\.(?:key|pem|p12|pfx|jks|keystore|mobileprovision)$/i.test(entry.name)
      && !(entry.isDirectory() && inside(join(source, path), destination)),
  })
  const manifest = game ? 'game.json' : 'app.json'
  if (!await readJson(join(payload, manifest), null)) {
    throw new AgentError('ERR_WECHAT_ENTRY', `The WeChat artifact is missing ${manifest}`)
  }
  if (game && !(await lstat(join(payload, 'game.js')).catch(() => null))?.isFile()) {
    throw new AgentError('ERR_WECHAT_ENTRY', 'The WeChat game artifact is missing game.js')
  }
  delete config.srcMiniprogramRoot
  await writeJson(join(destination, 'project.config.json'), { ...config, compileType: game ? 'game' : 'miniprogram', miniprogramRoot: 'payload/' })
  return payload
}

export interface WechatUploadOptions {
  projectRoot: string
  directory: string
  keyPath: string
  version: string
  description: string
}

export async function uploadWechatProject({ projectRoot, directory, keyPath, version, description }: WechatUploadOptions) {
  const config = await readJson(join(directory, 'project.config.json'))
  if (!/^wx[0-9a-f]{16}$/i.test(config.appid ?? '')) {
    throw new AgentError('ERR_PUBLISH_APP_ID', 'Release preparation needs a real WeChat AppID in project.config.json.', { status: 'blocked' })
  }
  const privateKey = await readFile(keyPath, 'utf8').catch(() => '')
  if (!privateKey.trim()) {
    throw new AgentError('ERR_PUBLISH_CREDENTIALS', 'The WeChat upload key is unreadable or empty.', { status: 'blocked' })
  }
  const require = createRequire(resolve(projectRoot, 'package.json'))
  let ciEntry: string
  try {
    ciEntry = require.resolve('miniprogram-ci')
  } catch {
    throw new AgentError('ERR_PUBLISH_PROVIDER', 'Install miniprogram-ci in the project to upload the prepared WeChat artifact.', { status: 'blocked' })
  }
  try {
    const ci = require(ciEntry)
    const project = new ci.Project({
      appid: config.appid,
      type: config.compileType === 'game' ? 'miniGame' : 'miniProgram',
      projectPath: directory,
      privateKey,
      ignores: ['node_modules/**/*'],
    })
    const reply = await ci.upload({ project, version, desc: description, setting: { useProjectConfig: true } })
    return { appId: config.appid, providerVersion: reply?.strUint64Version ?? null }
  } catch (error) {
    const message = String(error?.message ?? error).replaceAll(privateKey, '[redacted]').replaceAll(privateKey.trim(), '[redacted]').replaceAll(keyPath, '[redacted]')
    throw new AgentError('ERR_PUBLISH_FAILED', message)
  }
}
