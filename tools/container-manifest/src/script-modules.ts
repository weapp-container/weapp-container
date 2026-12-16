import path from 'node:path';
import ts from 'typescript';

/** AppService script extensions. `.js` stays first so compiled output wins. */
export const SCRIPT_MODULE_EXTENSIONS = Object.freeze(['.js', '.mjs', '.cjs', '.ts', '.mts', '.cts']);

/** Extensions the packer and runtime try for an extensionless import. */
export const MODULE_SOURCE_EXTENSIONS = Object.freeze([...SCRIPT_MODULE_EXTENSIONS, '.json']);

export function isDeclarationFile(file: string) {
  const base = path.posix.basename(file).toLowerCase();
  return base.endsWith('.d.ts') || base.endsWith('.d.mts') || base.endsWith('.d.cts');
}

/** Executable TypeScript. Declaration files stay assets. */
export function isTypeScriptModule(file: string) {
  const extension = path.posix.extname(file).toLowerCase();
  return (extension === '.ts' || extension === '.mts' || extension === '.cts') && !isDeclarationFile(file);
}

/**
 * Resolve a page, component, app, or game stem to the script that should run.
 * The historical `.js` name wins when several siblings exist.
 */
export function scriptEntry(stem: string, files: { has(file: string): boolean }) {
  for (const extension of SCRIPT_MODULE_EXTENSIONS) {
    const candidate = `${stem}${extension}`;
    if (files.has(candidate) && !isDeclarationFile(candidate)) return candidate;
  }
  return null;
}

/**
 * Erase types without checking them. JavaScript engines execute the result;
 * `.mts` stays ESM and `.cts` is lowered to CommonJS. `.ts` keeps `import` /
 * `export` so the existing classifier can tell ESM from CommonJS.
 */
export function eraseTypeScriptModule(source: string, file: string) {
  const extension = path.posix.extname(file).toLowerCase();
  const result = ts.transpileModule(source, {
    fileName: file,
    reportDiagnostics: true,
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: extension === '.cts' ? ts.ModuleKind.CommonJS : ts.ModuleKind.ESNext,
      isolatedModules: true,
      newLine: ts.NewLineKind.LineFeed,
      sourceMap: false,
      inlineSourceMap: false,
    },
  });
  const error = (result.diagnostics ?? []).find((item) => item.category === ts.DiagnosticCategory.Error);
  if (error) {
    const failure = new Error(ts.flattenDiagnosticMessageText(error.messageText, '\n'));
    if (typeof error.start === 'number') {
      const location = ts.getLineAndCharacterOfPosition(
        ts.createSourceFile(file, source, ts.ScriptTarget.ES2022, true),
        error.start,
      );
      Object.assign(failure, { loc: { line: location.line + 1, column: location.character } });
    }
    throw Object.assign(failure, { code: 'ERR_TYPESCRIPT_MODULE' });
  }
  return result.outputText;
}
