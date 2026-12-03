import type { WxmlDocument, WxmlNode, WxmlDirectives, ViewExpression } from "../types.ts";
import { compareUtf8 } from "../json-integrity.mjs";

export const WXML_IR_VERSION = 1;

function markupWhitespace(value: string) {
  return value === ' ' || value === '\n' || value === '\r' || value === '\t';
}

function interpolationExpressions(value: string, metadataOnly = false) {
  const bindings = [];
  let cursor = 0;
  while (cursor < value.length) {
    const start = value.indexOf('{{', cursor);
    if (start < 0) break;
    let quote = '', escaped = false, braces = 0, end = -1;
    for (let index = start + 2; index < value.length; index++) {
      const character = value[index];
      if (quote) {
        if (escaped) escaped = false;
        else if (character === '\\') escaped = true;
        else if (character === quote) quote = '';
      } else if (character === "'" || character === '"' || character === '`') quote = character;
      else if (character === '{') braces++;
      else if (character === '}' && braces) braces--;
      else if (character === '}' && value[index + 1] === '}') { end = index; break; }
    }
    if (end < 0) {
      if (metadataOnly) break;
      throw new Error('Unterminated WXML expression');
    }
    const expression = value.slice(start + 2, end).trim();
    if (!expression && !metadataOnly) throw new Error('Empty WXML expression');
    if (expression) bindings.push(expression);
    cursor = end + 2;
  }
  return bindings;
}

function bindingsIn(value: string) {
  return [...new Set(interpolationExpressions(value, true))].sort(compareUtf8);
}

export function viewExpressions(ast: WxmlDocument) {
  const result = new Map<string, ViewExpression>();
  const add = (source: string | undefined, shorthand = false) => {
    if (source) result.set(JSON.stringify([source, shorthand]), { source, shorthand });
  };
  const interpolate = (value: string) => interpolationExpressions(value).forEach(source => add(source));
  const visit = (nodes: WxmlNode[]) => {
    for (const node of nodes) {
      if (node.kind === 'text') interpolate(node.value);
      if (node.kind !== 'element' || node.tag === 'wxs') continue;
      for (const name of (['ifExpr', 'elifExpr', 'forExpr'] as const)) add(node.directives?.[name]);
      const key = node.directives?.forKey;
      // wx:key names an item property, not a JavaScript expression. Keywords
      // and punctuation in a bare name must stay lossless literal metadata.
      // Keep the existing dotted loop-scope expression extension aligned with
      // View validation/evaluation; it remains separate from official parity.
      if (key && key !== '*this' && key.includes('.')) add(key);
      for (const [name, value] of Object.entries(node.attrs)) {
        if (name.startsWith('wx:') || Object.hasOwn(node.boundValues ?? {}, name)) continue;
        if (node.tag === 'template' && name === 'data') {
          const trimmed = value.trim();
          add(trimmed.startsWith('{{') && trimmed.endsWith('}}') ? trimmed.slice(2, -2).trim() : trimmed, true);
        } else interpolate(value);
      }
      visit(node.children);
    }
  };
  visit(ast.nodes);
  return [...result.values()].sort((a, b) => compareUtf8(a.source, b.source) || Number(a.shorthand) - Number(b.shorthand));
}

// Keep this wire view aligned with WxmlDirectives::from_attrs in container-ir.
// Attributes remain lossless; runtime control flow reads the normalized view.
function wxmlDirectives(attrs: Record<string, string>): WxmlDirectives {
  const directives: WxmlDirectives = {};
  const trimmed = (value: string) => value.trim() || undefined;
  const unwrapped = (value: string) => {
    const source = value.trim();
    return trimmed(source.startsWith('{{') && source.endsWith('}}') ? source.slice(2, -2) : source);
  };
  const expressions: Record<string, 'ifExpr' | 'elifExpr' | 'forExpr' | 'forKey'> = { 'wx:if': 'ifExpr', 'wx:elif': 'elifExpr', 'wx:for': 'forExpr', 'wx:key': 'forKey' };
  const names: Record<string, 'forItem' | 'forIndex'> = { 'wx:for-item': 'forItem', 'wx:for-index': 'forIndex' };
  for (const [name, value] of Object.entries(attrs)) {
    const expression = Object.hasOwn(expressions, name);
    const field = expression ? expressions[name] : Object.hasOwn(names, name) ? names[name] : undefined;
    if (field) {
      const normalized = expression ? unwrapped(value) : trimmed(value);
      if (normalized !== undefined) directives[field] = normalized;
    } else if (name === 'wx:else') directives.elseBranch = true;
    else if (['bind', 'catch', 'capture-bind', 'capture-catch'].some(prefix => name.startsWith(prefix))) {
      (directives.events ??= {})[name] = value;
    }
  }
  return directives;
}

class WxmlParser {
  source: string;
  pos: number;
  constructor(source: string) {
    this.source = source;
    this.pos = 0;
  }

  parseNodes(closing: string | null = null): WxmlNode[] {
    const nodes: WxmlNode[] = [];
    while (this.pos < this.source.length) {
      if (this.source.startsWith('</', this.pos)) {
        const close = this.parseCloseTag();
        if (closing === null) throw new Error(`unexpected closing tag </${close.name}>`);
        if (close.name !== closing) throw new Error(`mismatched closing tag: expected </${closing}>, got </${close.name}>`);
        this.pos = close.end;
        return nodes;
      }
      if (this.source[this.pos] !== '<') {
        const start = this.pos;
        const next = this.source.indexOf('<', start);
        this.pos = next < 0 ? this.source.length : next;
        const value = this.source.slice(start, this.pos);
        if (value) nodes.push({ kind: 'text', value, bindings: bindingsIn(value) });
        continue;
      }
      if (this.source.startsWith('<!--', this.pos)) {
        const start = this.pos + 4;
        const end = this.source.indexOf('-->', start);
        if (end < 0) throw new Error('unterminated WXML comment');
        nodes.push({ kind: 'comment', value: this.source.slice(start, end) });
        this.pos = end + 3;
        continue;
      }
      const open = this.parseOpenTag();
      this.pos = open.end;
      const values = Object.values(open.attrs).flatMap((value) => bindingsIn(value));
      const bindings = [...new Set(values)].sort(compareUtf8);
      let children: WxmlNode[];
      if (open.selfClosing) children = [];
      else if (isVoidWxmlTag(open.tag)) {
        // WeChat accepts paired forms for native controls even when their
        // contents are ignored by the renderer.
        if (this.source.startsWith(`</${open.tag}`, this.pos)) {
          const close = this.parseCloseTag();
          if (close.name !== open.tag) throw new Error(`mismatched closing tag: expected </${open.tag}>, got </${close.name}>`);
          this.pos = close.end;
        }
        children = [];
      } else children = open.tag === 'wxs' ? this.parseRawText(open.tag) : this.parseNodes(open.tag);
      const directives = wxmlDirectives(open.attrs);
      nodes.push({ kind: 'element', tag: open.tag, attrs: open.attrs, bindings,
        ...(Object.keys(directives).length ? { directives } : {}), children });
    }
    if (closing !== null) throw new Error(`unexpected end of input while parsing WXML element </${closing}>`);
    return nodes;
  }

  parseRawText(closing: string): WxmlNode[] {
    const start = this.pos;
    let search = start;
    for (;;) {
      const end = this.source.indexOf('</', search);
      if (end < 0) throw new Error(`unexpected end of input while parsing WXML raw text element </${closing}>`);
      let cursor = end + 2;
      while (cursor < this.source.length && markupWhitespace(this.source[cursor])) cursor += 1;
      if (this.source.startsWith(closing, cursor)) {
        cursor += closing.length;
        while (cursor < this.source.length && markupWhitespace(this.source[cursor])) cursor += 1;
        if (this.source[cursor] === '>') {
          // Preserve script bytes; tags and moustache inside WXS are not WXML.
          const value = this.source.slice(start, end);
          this.pos = cursor + 1;
          return value ? [{ kind: 'text', value, bindings: [] }] : [];
        }
      }
      search = end + 2;
    }
  }

  parseOpenTag() {
    const source = this.source;
    let cursor = this.pos + 1;
    while (cursor < source.length && markupWhitespace(source[cursor])) cursor += 1;
    const nameStart = cursor;
    while (cursor < source.length && !markupWhitespace(source[cursor]) && !['/', '>'].includes(source[cursor])) cursor += 1;
    if (cursor === nameStart) throw new Error(`missing WXML tag name at ${this.pos}`);
    const tag = source.slice(nameStart, cursor);
    const attrs: Record<string, string> = {};
    let selfClosing = false;
    while (cursor < source.length) {
      while (cursor < source.length && markupWhitespace(source[cursor])) cursor += 1;
      if (cursor >= source.length) throw new Error('unterminated WXML opening tag');
      if (source[cursor] === '>') {
        cursor += 1;
        break;
      }
      if (source.startsWith('/>', cursor)) {
        cursor += 2;
        selfClosing = true;
        break;
      }
      const attrStart = cursor;
      while (cursor < source.length && !markupWhitespace(source[cursor]) && !['=', '/', '>'].includes(source[cursor])) cursor += 1;
      if (cursor === attrStart) throw new Error(`invalid WXML attribute at ${cursor}`);
      const name = source.slice(attrStart, cursor);
      while (cursor < source.length && markupWhitespace(source[cursor])) cursor += 1;
      let value = '';
      if (source[cursor] === '=') {
        cursor += 1;
        while (cursor < source.length && markupWhitespace(source[cursor])) cursor += 1;
        if (cursor >= source.length) throw new Error('unterminated WXML attribute value');
        const quote = source[cursor];
        if (quote === '"' || quote === "'") {
          cursor += 1;
          const valueStart = cursor;
          while (cursor < source.length && source[cursor] !== quote) cursor += 1;
          if (cursor >= source.length) throw new Error('unterminated WXML quoted attribute');
          value = source.slice(valueStart, cursor);
          cursor += 1;
        } else {
          const valueStart = cursor;
          while (cursor < source.length && !markupWhitespace(source[cursor]) && source[cursor] !== '>') cursor += 1;
          value = source.slice(valueStart, cursor);
        }
      }
      if (Object.hasOwn(attrs, name)) throw new Error(`duplicate WXML attribute: ${name}`);
      attrs[name] = value;
    }
    if (cursor > source.length || source[cursor - 1] !== '>') throw new Error('unterminated WXML opening tag');
    return { tag, attrs, selfClosing, end: cursor };
  }

  parseCloseTag() {
    const source = this.source;
    let cursor = this.pos + 2;
    while (cursor < source.length && markupWhitespace(source[cursor])) cursor += 1;
    const start = cursor;
    while (cursor < source.length && source[cursor] !== '>' && !markupWhitespace(source[cursor])) cursor += 1;
    if (cursor === start) throw new Error('missing WXML closing tag name');
    const name = source.slice(start, cursor);
    while (cursor < source.length && source[cursor] !== '>') cursor += 1;
    if (cursor >= source.length) throw new Error('unterminated WXML closing tag');
    return { name, end: cursor + 1 };
  }
}

function isVoidWxmlTag(tag: string) {
  // Keep this set aligned with container-ir's is_void_wxml_tag. A button is
  // a container: its label, nested elements, bindings and events must survive.
  return new Set(['input', 'image', 'icon', 'progress', 'checkbox', 'radio', 'switch', 'slider', 'camera', 'live-player', 'live-pusher']).has(tag);
}

/** Parse WXML into the versioned blob representation used by container-ir. */
export function parseWxml(source: string): WxmlDocument {
  const parser = new WxmlParser(source);
  return { version: WXML_IR_VERSION, nodes: parser.parseNodes() };
}
