import { mkdir, readdir, readFile, writeFile } from 'node:fs/promises';
import { dirname, join, relative, resolve, sep } from 'node:path';
import process from 'node:process';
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

function parseArguments(argv: string[]): { outputRoot: string; mappings: SourceMapping[] } {
  if (argv[0] !== '--out-dir' || !argv[1]) {
    throw new Error('Usage: strip-types.ts --out-dir PATH --source PATH --prefix PATH [...]');
  }

  const outputRoot = resolve(argv[1]);
  const mappings: SourceMapping[] = [];
  for (let index = 2; index < argv.length; index += 4) {
    if (argv[index] !== '--source' || !argv[index + 1] || argv[index + 2] !== '--prefix' || !argv[index + 3]) {
      throw new Error('Each source mapping requires --source PATH --prefix PATH');
    }
    const sourceRoot = resolve(argv[index + 1]);
    const outputPrefix = argv[index + 3].split(/[\\/]/).join(sep);
    if (outputPrefix.split(sep).some(part => part === '..' || part === '.')) {
      throw new Error(`Invalid output prefix: ${argv[index + 3]}`);
    }
    let bootstrapPrefix: string | undefined;
    if (argv[index + 4] === '--bootstrap-prefix' && argv[index + 5]) {
      bootstrapPrefix = argv[index + 5].split(/[\\/]/).join(sep);
      if (bootstrapPrefix.split(sep).some(part => part === '..' || part === '.')) {
        throw new Error(`Invalid bootstrap prefix: ${argv[index + 5]}`);
      }
      index += 2;
    }
    mappings.push({ sourceRoot, outputPrefix, bootstrapPrefix });
  }
  if (mappings.length === 0) throw new Error('At least one source mapping is required');
  return { outputRoot, mappings };
}

async function typescriptFiles(directory: string): Promise<string[]> {
  const entries = await readdir(directory, { withFileTypes: true });
  const files = await Promise.all(entries.map(async entry => {
    const path = resolve(directory, entry.name);
    if (entry.isDirectory()) return typescriptFiles(path);
    if (entry.isFile() && entry.name.endsWith('.ts') && !entry.name.endsWith('.d.ts')) return [path];
    return [];
  }));
  return files.flat().sort();
}

async function collectFragments(outputRoot: string, mapping: SourceMapping, startIndex: number) {
  const sources = await typescriptFiles(mapping.sourceRoot);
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
    const source = (await Promise.all(paths.map(path => readFile(path, 'utf8')))).join('\n');
    add(resolve(outputRoot, mapping.bootstrapPrefix ?? mapping.outputPrefix, `${bootstrap.name}.js`), source);
    paths.forEach(path => consumed.add(path));
  }

  for (const sourcePath of sources) {
    if (consumed.has(sourcePath)) continue;
    const source = await readFile(sourcePath, 'utf8');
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
    cwd: process.cwd(),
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

const { outputRoot, mappings } = parseArguments(process.argv.slice(2));
await buildSources(outputRoot, mappings);
