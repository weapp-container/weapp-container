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
    recentProjects: [],
  }
}

function normalizeSurface(value) {
  return SURFACES.has(value) ? value : 'desktop'
}

function normalizeProjectPath(value) {
  return typeof value === 'string' && value.trim() ? value.trim() : null
}

export function normalizeLauncherState(input) {
  const state = emptyLauncherState()
  if (!input || typeof input !== 'object' || Array.isArray(input)) return state
  state.lastProject = normalizeProjectPath(input.lastProject)
  state.lastSurface = normalizeSurface(input.lastSurface)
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

export function rememberProject(state, project, surface) {
  const next = normalizeLauncherState(state)
  const path = normalizeProjectPath(project)
  if (!path) return next
  next.lastProject = path
  next.lastSurface = normalizeSurface(surface ?? next.lastSurface)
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
