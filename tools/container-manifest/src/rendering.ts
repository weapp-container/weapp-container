// Renderer requirements are separate from executable View language profiles.
// The source compiler's app/page JSON bytes are retained unchanged in the pack.
import type { Route } from './types.ts';

export const RENDERING_MANIFEST_SCHEMA_VERSION = 3;
export const RENDERING_PROFILE_VERSION = '1.0';
type RendererProfile = 'skia' | 'webview' | 'skyline-compat';
interface RendererSettings { default?: RendererProfile; pages?: Record<string, RendererProfile> }
interface SourceConfig { bytes: Uint8Array; configPath?: string }
interface RendererProfiles { version: string; default: RendererProfile; pages: Record<string, RendererProfile> }

const profiles = new Set<RendererProfile>(['skia', 'webview', 'skyline-compat']);
const record = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === 'object' && !Array.isArray(value);
const canonicalRoute = (value: unknown): value is string => typeof value === 'string' && value.length > 0
  && !/[\\#?:\x00-\x1f\x7f-\x9f]/.test(value) && !value.startsWith('/')
  && value.split('/').every(part => part && part !== '.' && part !== '..')
  && !/\.(?:wxml|json)$/.test(value);

function invalid(message: string, file: string): never {
  throw Object.assign(new Error(message), { code: 'ERR_RENDERER_CONFIG', path: file });
}

function originalProfile(config: unknown, file: string): 'webview' | 'skyline-compat' | undefined {
  const value = record(config) ? config.renderer : undefined;
  if (value === undefined) return undefined;
  if (value === 'webview') return 'webview';
  if (value === 'skyline') return 'skyline-compat';
  invalid(`Unsupported source renderer ${JSON.stringify(value)}; expected webview or skyline`, file);
}

/** Precedence: configured page > source page > configured default > source app > skia. */
export function buildRendererProfiles(
  routes: Route[],
  app: unknown,
  sourceConfigs: ReadonlyMap<string, unknown>,
  sourceConfig?: SourceConfig | null,
): RendererProfiles | undefined {
  let configured: unknown;
  if (sourceConfig) {
    const config = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(sourceConfig.bytes));
    configured = config.renderer;
  }
  const configFile = sourceConfig?.configPath ?? 'container.config.json';
  if (configured !== undefined && (!record(configured)
    || Object.keys(configured).some(key => !['default', 'pages'].includes(key)))) {
    invalid('renderer must be an object containing default and/or pages', configFile);
  }
  if (configured?.default !== undefined && !profiles.has(configured.default as RendererProfile)) {
    invalid('renderer.default must be skia, webview or skyline-compat', configFile);
  }
  if (configured?.pages !== undefined && !record(configured.pages)) {
    invalid('renderer.pages must be an object keyed by emitted route path', configFile);
  }
  const settings = record(configured) ? configured as unknown as RendererSettings : undefined;
  const declaredRoutes = new Set(routes.map(route => route.path));
  for (const [page, profile] of Object.entries(settings?.pages ?? {})) {
    if (!canonicalRoute(page) || !declaredRoutes.has(page)) {
      invalid(`renderer.pages key is not a declared emitted route: ${page}`, configFile);
    }
    if (!profiles.has(profile as RendererProfile)) {
      invalid(`Unsupported renderer profile for ${page}: ${JSON.stringify(profile)}`, configFile);
    }
  }
  const appProfile = originalProfile(app, 'app.json');
  const pageProfiles = new Map(routes.map(route => [route.path,
    originalProfile(sourceConfigs.get(route.config ?? `${route.path}.json`), route.config ?? `${route.path}.json`)]));
  if (configured === undefined && appProfile === undefined
    && ![...pageProfiles.values()].some(profile => profile !== undefined)) return undefined;
  const defaultProfile = settings?.default ?? appProfile ?? 'skia';
  const pageOverrides = settings?.pages ?? {};
  return {
    version: RENDERING_PROFILE_VERSION,
    default: defaultProfile,
    pages: Object.fromEntries([...routes].sort((a, b) => Buffer.compare(Buffer.from(a.path), Buffer.from(b.path)))
      .map(route => [route.path, Object.hasOwn(pageOverrides, route.path)
        ? pageOverrides[route.path] : pageProfiles.get(route.path) ?? defaultProfile])),
  };
}
