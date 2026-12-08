import { resolve } from 'node:path';
import process from 'node:process';
import { build } from 'tsdown';

function parseArguments(argv: string[]): { outputRoot: string; sourcePath: string } {
  if (argv.length !== 4 || argv[0] !== '--out-dir' || argv[2] !== '--source') {
    throw new Error('Usage: compile-browser-control.ts --out-dir PATH --source PATH');
  }
  return { outputRoot: resolve(argv[1]), sourcePath: resolve(argv[3]) };
}

const { outputRoot, sourcePath } = parseArguments(process.argv.slice(2));
await build({
  entry: { 'browser-dev-http-control': sourcePath },
  cwd: process.cwd(),
  outDir: outputRoot,
  format: ['esm'],
  platform: 'browser',
  target: 'esnext',
  dts: false,
  clean: true,
  minify: false,
  sourcemap: false,
  report: false,
  logLevel: 'silent',
});
