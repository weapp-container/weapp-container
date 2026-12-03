import type { CssRule, CssDeclaration } from "../types.ts";

export const WXSS_IR_VERSION = 2;

function stripCssComments(source: string) {
  let result = '';
  let quote = null;
  for (let cursor = 0; cursor < source.length; cursor += 1) {
    const byte = source[cursor];
    if (quote) {
      result += byte;
      if (byte === '\\' && cursor + 1 < source.length) result += source[++cursor];
      else if (byte === quote) quote = null;
      continue;
    }
    if (byte === '"' || byte === "'") {
      quote = byte;
      result += byte;
    } else if (source.startsWith('/*', cursor)) {
      const end = source.indexOf('*/', cursor + 2);
      if (end < 0) throw new Error('unterminated WXSS comment');
      result += ' ';
      cursor = end + 1;
    } else {
      result += byte;
    }
  }
  return result;
}

function findTopLevel(source: string, start: number, delimiters: string[]) {
  let quote = null;
  let parens = 0;
  for (let cursor = start; cursor < source.length; cursor += 1) {
    const byte = source[cursor];
    if (quote) {
      if (byte === '\\') cursor += 1;
      else if (byte === quote) quote = null;
    } else if (byte === '"' || byte === "'") quote = byte;
    else if (byte === '(') parens += 1;
    else if (byte === ')') parens = Math.max(0, parens - 1);
    else if (parens === 0 && delimiters.includes(byte)) return { byte, index: cursor };
  }
  return null;
}

function findMatchingBrace(source: string, start: number) {
  let depth = 1;
  let quote = null;
  for (let cursor = start; cursor < source.length; cursor += 1) {
    const byte = source[cursor];
    if (quote) {
      if (byte === '\\') cursor += 1;
      else if (byte === quote) quote = null;
    } else if (byte === '"' || byte === "'") quote = byte;
    else if (byte === '{') depth += 1;
    else if (byte === '}' && --depth === 0) return cursor;
  }
  throw new Error('unterminated WXSS block');
}

function splitSelectors(prelude: string) {
  const selectors = [];
  let start = 0;
  let quote = null;
  let parens = 0;
  for (let cursor = 0; cursor < prelude.length; cursor += 1) {
    const byte = prelude[cursor];
    if (quote) {
      if (byte === quote) quote = null;
    } else if (byte === '"' || byte === "'") quote = byte;
    else if (byte === '(') parens += 1;
    else if (byte === ')') parens = Math.max(0, parens - 1);
    else if (byte === ',' && parens === 0) {
      const selector = prelude.slice(start, cursor).trim();
      if (selector) selectors.push(selector);
      start = cursor + 1;
    }
  }
  const selector = prelude.slice(start).trim();
  if (selector) selectors.push(selector);
  return selectors;
}

function parseDeclarations(source: string) {
  const declarations: CssDeclaration[] = [];
  let start = 0;
  let quote = null;
  let parens = 0;
  const push = (chunk: string) => {
    const value = chunk.trim();
    if (!value) return;
    const colon = value.indexOf(':');
    if (colon < 0) throw new Error(`WXSS declaration has no colon: ${value}`);
    const property = value.slice(0, colon).trim();
    let declarationValue = value.slice(colon + 1).trim();
    if (!property || !declarationValue) throw new Error('WXSS declaration requires property and value');
    const important = /!important$/i.test(declarationValue);
    if (important) declarationValue = declarationValue.replace(/\s*!important$/i, '').trimEnd();
    declarations.push({ property, value: declarationValue, important });
  };
  for (let cursor = 0; cursor < source.length; cursor += 1) {
    const byte = source[cursor];
    if (quote) {
      if (byte === '\\') cursor += 1;
      else if (byte === quote) quote = null;
    } else if (byte === '"' || byte === "'") quote = byte;
    else if (byte === '(') parens += 1;
    else if (byte === ')') parens = Math.max(0, parens - 1);
    else if (byte === ';' && parens === 0) {
      push(source.slice(start, cursor));
      start = cursor + 1;
    }
  }
  push(source.slice(start));
  return declarations;
}

function hasTopLevelBrace(source: string) {
  const found = findTopLevel(source, 0, ['{']);
  return found !== null;
}

function parseCssRules(source: string): { rules: CssRule[] } {
  const rules: CssRule[] = [];
  let pos = 0;
  while (pos < source.length) {
    while (pos < source.length && /\s/.test(source[pos])) pos += 1;
    if (pos >= source.length) break;
    const start = pos;
    const found = findTopLevel(source, pos, ['{', ';', '}']);
    if (!found) throw new Error('unterminated WXSS rule');
    const prelude = source.slice(start, found.index).trim();
    pos = found.index + 1;
    if (found.byte === '}') throw new Error('unexpected WXSS closing brace');
    if (found.byte === ';') {
      if (!prelude) continue;
      const keyword = /^@([a-z_-][a-z0-9_-]*)/i.exec(prelude)?.[1].toLowerCase();
      if (!keyword) throw new Error(`unsupported top-level WXSS statement: ${prelude}`);
      if (keyword === 'import' && !prelude.slice(7).trim()) throw new Error('WXSS @import requires a prelude');
      // Imports are rules in v2: preserve their source position and enclosing
      // group, including invalid placements for runtime diagnostics.
      rules.push({ selectors: [], declarations: [], nested: [], atRule: prelude });
      continue;
    }
    const blockEnd = findMatchingBrace(source, pos);
    const body = source.slice(pos, blockEnd);
    if (prelude.startsWith('@')) {
      const keyword = /^@([a-z_-][a-z0-9_-]*)/i.exec(prelude)?.[1].toLowerCase();
      if (!keyword) throw new Error(`invalid WXSS at-rule: ${prelude}`);
      if (keyword === 'import') throw new Error('WXSS @import cannot have a block');
      const groups = new Set(['media', 'supports', 'container', 'layer', 'document', 'scope', 'keyframes', '-webkit-keyframes', 'starting-style']);
      const isGroup = groups.has(keyword) || hasTopLevelBrace(body) || body.trimStart().startsWith('@');
      const nested = isGroup ? parseCssRules(body) : { rules: [] };
      const declarations = isGroup ? [] : parseDeclarations(body);
      rules.push({ selectors: [], declarations, nested: nested.rules, atRule: prelude });
    } else {
      rules.push({ selectors: splitSelectors(prelude), declarations: parseDeclarations(body), nested: [] });
    }
    pos = blockEnd + 1;
  }
  return { rules };
}

/** Parse WXSS into the versioned blob representation used by container-ir. */
export function parseWxss(source: string) {
  const parsed = parseCssRules(stripCssComments(source));
  return { version: WXSS_IR_VERSION, imports: [], rules: parsed.rules };
}
