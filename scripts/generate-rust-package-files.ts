import { mkdir, mkdtemp, readdir, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { build } from 'tsdown';
import ts from 'typescript';

type SourceMapping = {
  sourceRoot: string;
  outputPrefix: string;
  bootstrapPrefix?: string;
};

const CORE_BOOTSTRAPS = [
  { name: 'legacy-view', files: ['view/module_runtime.ts', 'view/document_evaluation.ts', 'view/document_rendering.ts'] },
  { name: 'modern-view', files: ['modern_view/module_runtime.ts', 'modern_view/document_evaluation.ts', 'modern_view/document_rendering.ts'] },
  { name: 'webassembly', files: ['webassembly/binary_reader.ts', 'webassembly/execution_engine.ts', 'webassembly/api_wrappers.ts'] },
];

async function files(directory: string, extension?: string): Promise<string[]> {
  const entries = await readdir(directory, { withFileTypes: true }).catch(error => {
    if (error.code === 'ENOENT') return [];
    throw error;
  });
  const children = await Promise.all(entries.map(async entry => {
    const path = resolve(directory, entry.name);
    if (entry.isDirectory()) return files(path, extension);
    if (entry.isFile() && (!extension || entry.name.endsWith(extension))) return [path];
    return [];
  }));
  return children.flat().sort();
}

async function readGuestSource(path: string) {
  return (await readFile(path, 'utf8')).replaceAll('\r\n', '\n');
}

async function collectFragments(outputRoot: string, mapping: SourceMapping, startIndex: number) {
  const sources = (await files(mapping.sourceRoot, '.ts')).filter(path => !path.endsWith('.d.ts'));
  const sourcePaths = new Set(sources);
  const consumed = new Set<string>();
  const fragments: Array<{ name: string; outputPath: string; source: string }> = [];
  const add = (outputPath: string, source: string) => {
    const index = startIndex + fragments.length;
    fragments.push({ name: `__guest_fragment_${String(index).padStart(4, '0')}`, outputPath, source });
  };

  for (const bootstrap of CORE_BOOTSTRAPS) {
    const paths = bootstrap.files.map(file => resolve(mapping.sourceRoot, file));
    if (!paths.every(path => sourcePaths.has(path))) continue;
    const source = (await Promise.all(paths.map(readGuestSource))).join('\n');
    add(resolve(outputRoot, mapping.bootstrapPrefix ?? mapping.outputPrefix, `${bootstrap.name}.js`), source);
    paths.forEach(path => consumed.add(path));
  }

  for (const sourcePath of sources) {
    if (consumed.has(sourcePath)) continue;
    const source = await readGuestSource(sourcePath);
    const outputPath = resolve(outputRoot, mapping.outputPrefix,
      relative(mapping.sourceRoot, sourcePath).replace(/\.ts$/, '.js'));
    add(outputPath, source);
  }
  return fragments;
}

async function buildSources(outputRoot: string, mappings: SourceMapping[]): Promise<void> {
  const fragments = [];
  for (const mapping of mappings) {
    fragments.push(...await collectFragments(outputRoot, mapping, fragments.length));
  }
  const buildRoot = resolve(outputRoot, '.tsdown');
  const aggregatePath = resolve(outputRoot, 'guest-fragments.ts');
  const outputPath = join(buildRoot, 'guest-fragments.js');
  const aggregate = fragments.map(fragment =>
    `export function ${fragment.name}() {\n${fragment.source}\n}`,
  ).join('\n');
  await writeFile(aggregatePath, aggregate);
  await build({
    entry: { 'guest-fragments': aggregatePath },
    cwd: root,
    root: outputRoot,
    outDir: buildRoot,
    format: ['esm'],
    platform: 'neutral',
    target: 'esnext',
    dts: false,
    clean: true,
    treeshake: false,
    minify: false,
    sourcemap: false,
    report: false,
    hash: false,
    logLevel: 'silent',
  });

  const javascript = await readFile(outputPath, 'utf8');
  const outputFile = ts.createSourceFile(outputPath, javascript, ts.ScriptTarget.Latest, true, ts.ScriptKind.JS);
  const emitted = new Map<string, string>();
  for (const statement of outputFile.statements) {
    if (!ts.isFunctionDeclaration(statement) || !statement.name || !statement.body) continue;
    const body = statement.body;
    emitted.set(statement.name.text, javascript.slice(body.getStart(outputFile) + 1, body.end - 1));
  }

  for (const fragment of fragments) {
    const body = emitted.get(fragment.name);
    if (body === undefined) throw new Error(`tsdown did not emit guest fragment ${fragment.name}`);
    await mkdir(dirname(fragment.outputPath), { recursive: true });
    await writeFile(fragment.outputPath, body);
  }
}

const root = fileURLToPath(new URL('../', import.meta.url));
const check = process.argv.includes('--check');
const crates = join(root, 'crates');
const apacheCrates = ['render-skia', 'engine-quickjs', 'engine-v8', 'runtime', 'sdk', 'sdk-ffi'];
const dualLicensedCrates = ['ir', 'core', 'bridge'];
const temporary = await mkdtemp(join(tmpdir(), 'weapp-rust-package-files-'));
const differences: string[] = [];

async function syncFile(source: string, destination: string) {
  const data = await readFile(source);
  const current = await readFile(destination).catch(error => {
    if (error.code === 'ENOENT') return undefined;
    throw error;
  });
  if (current?.equals(data)) return;
  if (check) {
    differences.push(relative(root, destination));
    return;
  }
  await mkdir(dirname(destination), { recursive: true });
  await writeFile(destination, data);
}

try {
  const mappings = [
    { sourceRoot: join(crates, 'container-core/src'), outputPrefix: 'core/src', bootstrapPrefix: 'core/bootstrap' },
    { sourceRoot: join(crates, 'container-engine-quickjs/src'), outputPrefix: 'engine-quickjs' },
    { sourceRoot: join(crates, 'container-engine-v8/src/bootstrap'), outputPrefix: 'engine-v8' },
  ];
  // Generate Core separately to retain the exact source bytes that Core embedded
  // before the move. Both engines now use those same shared fragments.
  const coreBuild = join(temporary, 'core-build');
  const engineBuild = join(temporary, 'engine-build');
  await mkdir(coreBuild);
  await buildSources(coreBuild, mappings.slice(0, 1));
  await mkdir(engineBuild);
  await buildSources(engineBuild, mappings.slice(1));

  for (const [name, buildRoot] of [
    ['core', coreBuild], ['engine-quickjs', engineBuild], ['engine-v8', engineBuild],
  ]) {
    const source = join(buildRoot, name);
    const destination = join(crates, `container-${name}/generated/guest`);
    const expected = new Set((await files(source)).map(path => relative(source, path)));
    for (const path of expected) await syncFile(join(source, path), join(destination, path));
    for (const path of await files(destination)) {
      if (expected.has(relative(destination, path))) continue;
      if (check) differences.push(relative(root, path));
      else await rm(path);
    }
  }

  for (const name of apacheCrates) {
    await syncFile(join(root, 'LICENSE'), join(crates, `container-${name}/LICENSE`));
  }
  for (const name of [...apacheCrates, ...dualLicensedCrates]) {
    await syncFile(join(root, 'NOTICE'), join(crates, `container-${name}/NOTICE`));
  }
  for (const header of ['weapp_container_sdk.h', 'weapp_container_sdk_gl.h']) {
    await syncFile(join(root, 'sdk/contract/include', header), join(crates, 'container-sdk-ffi/include', header));
  }
} finally {
  await rm(temporary, { recursive: true, force: true });
}

if (differences.length) {
  throw Error(`Run pnpm rust:assets:generate to refresh:\n${differences.join('\n')}`);
}
