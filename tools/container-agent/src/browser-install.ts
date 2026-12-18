import { access } from 'node:fs/promises'
import { runCommand } from './command.ts'
import { AgentError } from './errors.ts'

const preparations = new Map<string, Promise<void>>()

/** Playwright owns its versioned cache and download lock. Never install OS packages. */
export async function prepareChromium(executable: string, cli: string, options: {
  exists?: (path: string) => Promise<boolean>
  run?: typeof runCommand
  progress?: (message: string) => void
} = {}) {
  const exists = options.exists ?? (path => access(path).then(() => true, () => false))
  if (await exists(executable)) return
  const pending = preparations.get(cli)
  if (pending) return pending
  const prepare = async () => {
    const progress = options.progress ?? (message => process.stderr.write(`${message}\n`))
    progress('首次浏览器测试正在下载 Chromium，请稍候。')
    try {
      const result = await (options.run ?? runCommand)(process.execPath, [cli, 'install', 'chromium'], { cwd: process.cwd(), timeoutMs: 600_000 })
      if (result.code !== 0 || !await exists(executable)) throw new Error(result.stderr || result.stdout || 'Chromium download did not produce an executable')
      progress('Chromium 已准备完成。')
    } catch (cause) {
      throw new AgentError('ERR_BROWSER_UNAVAILABLE', `Chromium 自动下载失败。请检查网络或代理后重试，也可设置 WEAPP_CONTAINER_BROWSER_EXECUTABLE_PATH 指向已安装的浏览器。${cause instanceof Error ? cause.message : cause}`, { cause, status: 'blocked' })
    }
  }
  const preparation = prepare()
  preparations.set(cli, preparation)
  try { await preparation } finally { preparations.delete(cli) }
}
