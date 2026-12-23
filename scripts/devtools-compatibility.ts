import { access, readFile, realpath, stat } from 'node:fs/promises'
import { constants } from 'node:fs'
import { createRequire } from 'node:module'
import { join, relative, resolve, sep } from 'node:path'
import compiler from '../tools/container-manifest/compiler-compatibility.json' with { type: 'json' }

export const DEVTOOLS_COMPATIBILITY = Object.freeze({
  schemaVersion: 1,
  projectType: 'weapp-vite-miniprogram',
  compiler: Object.freeze(compiler),
  nodeVersion: '24.22.2',
  packageManager: 'pnpm@12.11.2',
  supportedProjects: Object.freeze([
    'examples/apps/community/miniprogram-demo-text',
    'examples/apps/community/ant-design-button',
    'examples/apps/community/taro-blended',
    'examples/apps/shop-demo',
  ]),
  requiredFiles: Object.freeze(['project.config.json', 'app.json']),
})

const exists = async path => access(path, constants.R_OK).then(() => true).catch(() => false)

async function readJson(path, label) {
  let bytes
  try {
    bytes = await readFile(path, 'utf8')
  } catch (error) {
    throw new Error(`${label} 不可读：${error.message}`)
  }
  try {
    return JSON.parse(bytes)
  } catch (error) {
    throw new Error(`${label} 不是有效 JSON：${error.message}`)
  }
}

async function projectRootFromConfig(project, config) {
  const configured = config.srcMiniprogramRoot || config.miniprogramRoot || '.'
  const value = typeof configured === 'string' && configured.trim() ? configured.trim() : '.'
  const root = resolve(project, value)
  if (root !== project && !root.startsWith(`${project}${sep}`)) {
    throw new Error('project.config.json 的小程序源目录不能越过项目目录')
  }
  const canonicalRoot = await realpath(root).catch(error => { throw new Error(`小程序源目录不可用：${error.message}`) })
  if (canonicalRoot !== project && !canonicalRoot.startsWith(`${project}${sep}`)) {
    throw new Error('小程序源目录不能通过符号链接越过项目目录')
  }
  return canonicalRoot
}

function dependencyNames(packageJson) {
  return Object.keys({
    ...packageJson?.dependencies,
    ...packageJson?.devDependencies,
    ...packageJson?.optionalDependencies,
  }).sort()
}

function missingDependencies(project, packageJson) {
  const require = createRequire(join(project, 'package.json'))
  return dependencyNames(packageJson).filter(name => {
    try {
      require.resolve(name, { paths: [project] })
      return false
    } catch {
      return true
    }
  })
}

export async function inspectProject(value, { metadata = {}, requireDependencies = false } = {}) {
  if (metadata.weappViteCommit && metadata.weappViteCommit !== DEVTOOLS_COMPATIBILITY.compiler.commit) {
    throw new Error('此 DevTools 的编译器来源与兼容矩阵不一致，请重新安装官方发行包')
  }
  if (typeof value !== 'string' || !value.trim()) throw new Error('请选择项目目录')
  const project = await realpath(value.trim()).catch(error => { throw new Error(`项目路径不可用：${error.message}`) })
  const projectStat = await stat(project).catch(error => { throw new Error(`项目路径不可用：${error.message}`) })
  if (!projectStat.isDirectory()) throw new Error('项目路径不是目录')

  const configPath = join(project, 'project.config.json')
  const config = await readJson(configPath, 'project.config.json')
  if (!config || typeof config !== 'object' || Array.isArray(config)) throw new Error('project.config.json 必须是对象')
  if (config.compileType !== 'miniprogram' && config.compileType !== 'game') {
    throw new Error(`当前只支持 compileType=miniprogram 或 compileType=game，实际为 ${config.compileType}`)
  }

  const sourceRoot = await projectRootFromConfig(project, config)
  const game = config.compileType === 'game' || (await exists(join(sourceRoot, 'game.json')) && !(await exists(join(sourceRoot, 'app.json'))))
  let appPath
  let pages
  let tabBarPages
  if (game) {
    appPath = join(sourceRoot, 'game.json')
    if (!(await exists(appPath))) throw new Error(`小游戏入口不存在：${relative(project, appPath)}`)
    const gameJson = await readJson(appPath, 'game.json')
    if (!gameJson || typeof gameJson !== 'object' || Array.isArray(gameJson)) throw new Error('game.json 必须是对象')
    const entry = ['game.js', 'game.mjs', 'game.cjs', 'game.ts', 'game.mts', 'game.cts'].map(name => join(sourceRoot, name))
    let found = false
    for (const candidate of entry) {
      if (await exists(candidate)) { found = true; break }
    }
    if (!found) throw new Error(`小游戏入口不存在：${relative(project, join(sourceRoot, 'game.js'))}`)
    pages = []
    tabBarPages = []
  } else {
    appPath = join(sourceRoot, 'app.json')
    if (!(await exists(appPath))) throw new Error(`小程序入口不存在：${relative(project, appPath)}`)
    const app = await readJson(appPath, 'app.json')
    if (!app || typeof app !== 'object' || Array.isArray(app)) throw new Error('app.json 必须是对象')
    if (!Array.isArray(app.pages) || app.pages.length === 0 || app.pages.some(page => typeof page !== 'string' || !page.trim())) {
      throw new Error('app.json 必须声明至少一个有效 pages 路由')
    }
    pages = app.pages.map(page => page.trim())
    tabBarPages = tabBarPagesFromApp(app, pages)
  }
  if (config.miniprogramRoot && typeof config.miniprogramRoot !== 'string') {
    throw new Error('project.config.json 的 miniprogramRoot 必须是相对路径')
  }
  if (config.miniprogramRoot) {
    const outputRoot = resolve(project, config.miniprogramRoot)
    if (outputRoot !== project && !outputRoot.startsWith(`${project}${sep}`)) {
      throw new Error('project.config.json 的 miniprogramRoot 不能越过项目目录')
    }
  }

  const packagePath = join(project, 'package.json')
  const packageJson = await exists(packagePath) ? await readJson(packagePath, 'package.json') : null
  const missing = missingDependencies(project, packageJson)
  const dependenciesInstalled = missing.length === 0
  const expectedCompiler = metadata.weappViteCommit || DEVTOOLS_COMPATIBILITY.compiler.commit
  const compatibility = {
    projectType: DEVTOOLS_COMPATIBILITY.projectType,
    compiler: { expected: expectedCompiler, version: DEVTOOLS_COMPATIBILITY.compiler.version },
    nodeVersion: metadata.nodeVersion || DEVTOOLS_COMPATIBILITY.nodeVersion,
    packageManager: metadata.packageManager || DEVTOOLS_COMPATIBILITY.packageManager,
    dependencies: dependenciesInstalled ? 'ready' : 'missing',
    missingDependencies: missing,
  }
  if (requireDependencies && !dependenciesInstalled) {
    throw new Error('项目依赖尚未安装，请在启动器中安装依赖，或在项目目录执行随包提供的 pnpm install 后重试')
  }
  return {
    project,
    configPath,
    sourceRoot,
    appPath,
    compileType: game ? 'game' : config.compileType,
    miniprogramRoot: typeof config.miniprogramRoot === 'string' ? config.miniprogramRoot : null,
    srcMiniprogramRoot: typeof config.srcMiniprogramRoot === 'string' ? config.srcMiniprogramRoot : null,
    pages,
    tabBarPages,
    packagePath: packageJson ? packagePath : null,
    packageName: packageJson?.name || null,
    dependenciesInstalled,
    compatibility,
  }
}

export function tabBarPagesFromApp(app, pages) {
  const list = app?.tabBar?.list
  if (!Array.isArray(list)) return []
  const declared = new Map(pages.map(page => [page.replace(/^\//, ''), page]))
  const tabBarPages = []
  for (const item of list) {
    const pagePath = typeof item?.pagePath === 'string' ? item.pagePath.trim().replace(/^\//, '') : ''
    const declaredPage = declared.get(pagePath)
    if (!declaredPage || tabBarPages.includes(declaredPage)) continue
    tabBarPages.push(declaredPage)
  }
  return tabBarPages
}

export function compatibilityMetadata() {
  return JSON.parse(JSON.stringify(DEVTOOLS_COMPATIBILITY))
}
