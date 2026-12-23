import { mkdir, readFile, rename, writeFile } from 'node:fs/promises'
import { homedir } from 'node:os'
import { dirname, join } from 'node:path'

export const LAUNCHER_STATE_SCHEMA_VERSION = 1
export const RECENT_PROJECT_LIMIT = 8
const SURFACES = new Set(['desktop', 'web', 'both'])

export function defaultLauncherStatePath() {
  if (process.env.WEAPP_DEVTOOLS_STATE) return process.env.WEAPP_DEVTOOLS_STATE
  return join(homedir(), '.weapp-devtools', 'launcher-state.json')
}

export function emptyLauncherState() {
  return {
    schemaVersion: LAUNCHER_STATE_SCHEMA_VERSION,
    lastProject: null,
    lastSurface: 'desktop',
    lastRoute: null,
    lastQuery: '',
    lastViewport: '375x667',
    recentProjects: [],
  }
}

function normalizeSurface(value) {
  return SURFACES.has(value) ? value : 'desktop'
}

function normalizeProjectPath(value) {
  return typeof value === 'string' && value.trim() ? value.trim() : null
}

function normalizeRoute(value) {
  if (typeof value !== 'string') return null
  const route = value.trim().replace(/^\//, '').split('?')[0]
  return route && /^[A-Za-z0-9_./-]+$/.test(route) && !route.includes('..') ? route : null
}

function normalizeQuery(value) {
  if (typeof value !== 'string') return ''
  const query = value.trim().replace(/^\?/, '')
  return query && query.length <= 1024 && /^[A-Za-z0-9._~%+\-=&]+$/.test(query) ? query : ''
}

function normalizeViewport(value) {
  if (typeof value !== 'string') return '375x667'
  const match = /^(\d{3,4})x(\d{3,4})$/.exec(value.trim())
  if (!match) return '375x667'
  const width = Number(match[1])
  const height = Number(match[2])
  if (width < 200 || width > 4096 || height < 200 || height > 4096) return '375x667'
  return `${width}x${height}`
}

export function normalizeLauncherState(input) {
  const state = emptyLauncherState()
  if (!input || typeof input !== 'object' || Array.isArray(input)) return state
  state.lastProject = normalizeProjectPath(input.lastProject)
  state.lastSurface = normalizeSurface(input.lastSurface)
  state.lastRoute = normalizeRoute(input.lastRoute)
  state.lastQuery = normalizeQuery(input.lastQuery)
  state.lastViewport = normalizeViewport(input.lastViewport)
  const recent = Array.isArray(input.recentProjects) ? input.recentProjects : []
  const seen = new Set()
  for (const entry of recent) {
    const project = normalizeProjectPath(entry)
    if (!project || seen.has(project)) continue
    seen.add(project)
    state.recentProjects.push(project)
    if (state.recentProjects.length >= RECENT_PROJECT_LIMIT) break
  }
  if (state.lastProject && !seen.has(state.lastProject)) {
    state.recentProjects.unshift(state.lastProject)
    state.recentProjects = state.recentProjects.slice(0, RECENT_PROJECT_LIMIT)
  }
  return state
}

export function rememberProject(state, project, surface, extras = {}) {
  const next = normalizeLauncherState(state)
  const path = normalizeProjectPath(project)
  if (!path) return next
  next.lastProject = path
  next.lastSurface = normalizeSurface(surface ?? next.lastSurface)
  if (extras.route !== undefined) next.lastRoute = normalizeRoute(extras.route)
  if (extras.query !== undefined) next.lastQuery = normalizeQuery(extras.query)
  if (extras.viewport !== undefined) next.lastViewport = normalizeViewport(extras.viewport)
  next.recentProjects = [path, ...next.recentProjects.filter(entry => entry !== path)].slice(0, RECENT_PROJECT_LIMIT)
  return next
}

export async function loadLauncherState(statePath = defaultLauncherStatePath()) {
  try {
    return normalizeLauncherState(JSON.parse(await readFile(statePath, 'utf8')))
  } catch (error) {
    if (error.code === 'ENOENT') return emptyLauncherState()
    return emptyLauncherState()
  }
}

export async function saveLauncherState(state, statePath = defaultLauncherStatePath()) {
  const next = normalizeLauncherState(state)
  await mkdir(dirname(statePath), { recursive: true })
  const temporary = `${statePath}.${process.pid}.tmp`
  await writeFile(temporary, `${JSON.stringify(next, null, 2)}\n`)
  await rename(temporary, statePath)
  return next
}
