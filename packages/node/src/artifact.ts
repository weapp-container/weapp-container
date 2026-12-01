import type { ComponentOptions } from './types.ts'
export interface ContainerArtifact { packPath: string; sourceRoot: string; generationRoot?: string }
export interface CompiledArtifact { projectPath: string; miniprogramRootPath?: string; appConfigPath?: string }

export interface ArtifactWatcher {
  artifact: ContainerArtifact
  close(): void | Promise<void>
  generations?: Iterable<ContainerArtifact>
}

export interface ArtifactFactory {
  build(): ContainerArtifact | Promise<ContainerArtifact>
  watch?(hooks: {
    onRebuilt: (artifact: ContainerArtifact) => void | Promise<void>
    onError: (error: unknown) => void
  }): ArtifactWatcher | Promise<ArtifactWatcher>
}
import { cp, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const marker = '.weapp-container-test-artifact';
async function generation() {
  const root = await mkdtemp(join(tmpdir(), 'weapp-container-test-'));
  await writeFile(join(root, marker), '1\n');
  return root;
}

/** Snapshot compiled output before packing; published generations never mutate. */
export async function packArtifact(artifact: CompiledArtifact, options: Record<string, unknown> = {}): Promise<ContainerArtifact> {
  // The packer is ESM; keep it asynchronous for both SDK export formats.
  const { packContainer } = await import('@weapp-container/container-manifest');
  const root = await generation();
  try {
    let input = artifact.miniprogramRootPath;
    if (!input) {
      const project = resolve(artifact.projectPath);
      let config: { miniprogramRoot?: string } = {};
      try { config = JSON.parse(await readFile(join(project, 'project.config.json'), 'utf8')); }
      catch (error) { if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error; }
      input = resolve(project, config.miniprogramRoot ?? '.');
    }
    const sourceRoot = join(root, 'source');
    await cp(input, sourceRoot, { recursive: true, dereference: true });
    const packPath = join(root, 'pack');
    await packContainer(sourceRoot, packPath, { platform: 'weapp', project: artifact.projectPath, resolveRoot: artifact.projectPath, ...options });
    return { packPath, sourceRoot, generationRoot: root };
  } catch (error) { await rm(root, { recursive: true, force: true }); throw error; }
}

export async function componentArtifact(artifact: ContainerArtifact, componentPath: string, options: ComponentOptions = {}): Promise<ContainerArtifact> {
  const { packContainer } = await import('@weapp-container/container-manifest');
  if (typeof componentPath !== 'string' || !componentPath.trim() || componentPath.split('/').includes('..')) throw new TypeError('component path must be project-relative');
  const root = await generation();
  try {
    const sourceRoot = join(root, 'source');
    await cp(artifact.sourceRoot, sourceRoot, { recursive: true, dereference: true });
    const route = '__container_test__/index';
    const host = join(sourceRoot, '__container_test__');
    await mkdir(host, { recursive: true });
    const app = JSON.parse(await readFile(join(sourceRoot, 'app.json'), 'utf8'));
    app.pages = [...new Set([...(app.pages ?? []), route])];
    await writeFile(join(sourceRoot, 'app.json'), JSON.stringify(app));
    const properties = options.properties ?? {};
    for (const name of Object.keys(properties)) if (!/^[A-Za-z_][\w-]*$/.test(name)) throw new TypeError(`Invalid component property: ${name}`);
    const attributes = Object.keys(properties).map(name => `${name}="{{__properties.${name}}}"`).join(' ');
    const events = options.events ?? [];
    for (const name of events) if (!/^[A-Za-z_][\w-]*$/.test(name)) throw new TypeError(`Invalid component event: ${name}`);
    const bindings = events.map((name, index) => `bind:${name}="__event${index}"`).join(' ');
    const methods = events.map((name, index) => `__event${index}(event){const next=this.data.__emitted.slice();next.push({name:${JSON.stringify(name)},detail:event.detail});this.setData({__emitted:next});}`).join(',');
    const slots = Object.entries(options.slots ?? {}).map(([name, markup]) => {
      if (name === 'default') return markup;
      if (!/^[A-Za-z_][\w-]*$/.test(name)) throw new TypeError(`Invalid slot: ${name}`);
      return `<view slot="${name}">${markup}</view>`;
    }).join('');
    await Promise.all([
      writeFile(join(host, 'index.json'), JSON.stringify({ usingComponents: { subject: '/' + componentPath.replace(/^\/+/, '').replace(/\.(js|json|wxml)$/, '') } })),
      writeFile(join(host, 'index.js'), `Page({data:{__properties:${JSON.stringify(properties)},__emitted:[]},__setProperties(value){this.setData({__properties:{...this.data.__properties,...value}})},${methods}});`),
      writeFile(join(host, 'index.wxml'), `<subject id="subject" ${attributes} ${bindings}>${slots}</subject>`),
    ]);
    const packPath = join(root, 'pack');
    await packContainer(sourceRoot, packPath, { platform: 'weapp' });
    return { packPath, sourceRoot, generationRoot: root };
  } catch (error) { await rm(root, { recursive: true, force: true }); throw error; }
}

async function ownedGenerationRoot(artifact: ContainerArtifact) {
  if (!artifact.generationRoot) return undefined;
  const root = resolve(artifact.generationRoot);
  if (artifact.packPath !== join(root, 'pack') || artifact.sourceRoot !== join(root, 'source')) return undefined;
  try {
    if (await readFile(join(root, marker), 'utf8') !== '1\n') return undefined;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return undefined;
    throw error;
  }
  return root;
}

/** Dispose a generation only when it carries this package's ownership marker. */
export async function disposeOwnedArtifact(artifact: ContainerArtifact): Promise<boolean> {
  const root = await ownedGenerationRoot(artifact);
  if (!root) return false;
  await rm(root, { recursive: true });
  return true;
}

/** Call only after every container using the generation has closed. */
export async function disposeArtifact(artifact: ContainerArtifact) {
  if (!artifact.generationRoot) return;
  if (!await ownedGenerationRoot(artifact)) throw new Error('Refusing to remove an unowned artifact generation');
  await rm(resolve(artifact.generationRoot), { recursive: true });
}
