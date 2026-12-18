import { readFile } from 'node:fs/promises'

/** A zombie has exited. Its parent or the container init still owns reaping it. */
export async function processRunning(pid: number, options: {
  platform?: string
  kill?: typeof process.kill
  read?: (path: string) => Promise<string>
} = {}) {
  if (!Number.isSafeInteger(pid) || pid <= 0) return false
  try { (options.kill ?? process.kill)(pid, 0) } catch (error) {
    if (error.code === 'ESRCH') return false
    if (error.code !== 'EPERM') throw error
  }
  if ((options.platform ?? process.platform) === 'linux') {
    try {
      const stat = await (options.read ?? (path => readFile(path, 'utf8')))(`/proc/${pid}/stat`)
      if (stat.slice(stat.lastIndexOf(')') + 2, stat.lastIndexOf(')') + 3) === 'Z') return false
    } catch (error) {
      if (error.code === 'ENOENT' || error.code === 'ESRCH') return false
      throw error
    }
  }
  return true
}

export async function waitForProcessesExit(pids: number[], timeoutMs = 15_000) {
  const deadline = Date.now() + timeoutMs
  do {
    if (!(await Promise.all(pids.map(pid => processRunning(pid)))).some(Boolean)) return
    await new Promise(resolve => setTimeout(resolve, 25))
  } while (Date.now() < deadline)
  throw new Error(`Preview processes did not exit within ${timeoutMs}ms`)
}
