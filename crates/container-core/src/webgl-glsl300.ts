// Normalize ES 3.00 declarations for the existing ES 1.00 front ends. The
// native compiler still preprocesses and validates the result before CGL.
//
// Accepted from 3.00: in/out (including layout(location=N) on vertex inputs),
// one fragment `out vec4` rewritten to gl_FragColor, texture() rewritten to
// texture2D, and one or more std140 uniform blocks whose members become
// ordinary uniforms in software only. Native uses the real gl_InstanceID.
function __container_webgl2_compile(stage, source, compile, native) {
  if (source.length > 262144) return { ok: false, log: "shader source is too large" };
  const lowered = __container_webgl_lower_glsl300(stage, source, native);
  if (lowered.error) return { ok: false, log: lowered.error };
  const modern = lowered.attribLocations !== null;
  const compiled = compile(stage, lowered.source, modern);
  if (compiled.ok) {
    compiled.attribLocations = lowered.attribLocations;
    if (!native) compiled.uniformBlocks = lowered.blocks;
  }
  return compiled;
}
function __container_webgl_lower_glsl300(stage, source, native) {
  const original = String(source == null ? "" : source);
  const empty = { source: original, blocks: [], attribLocations: null, error: "" };
  const stripped = __webgl300_strip(original);
  const version = /^\s*#\s*version\s+300\s+es\s*(?:\n|$)/.exec(stripped);
  if (!version) {
    if (/#\s*version\b/.test(stripped) && !/^\s*#\s*version\s+100\s*(?:\n|$)/.test(stripped)) {
      empty.error = "expected a leading #version 300 es or #version 100";
      empty.source = "";
    }
    return empty;
  }
  let text = stripped.slice(version[0].length);
  if (/#\s*version\b|\b(?:attribute|varying|gl_FragColor)\b/.test(text)) {
    return { error: "invalid GLSL ES 3.00 declaration" };
  }
  if (/\b(?:flat|centroid|noperspective)\b/.test(text)) {
    return { error: "GLSL subset: interpolation qualifiers are not supported" };
  }
  text = text.replace(/\bsmooth\s+/g, "");
  const blocks = __webgl300_blocks(text);
  if (blocks.error) return blocks;
  if (native && blocks.blocks.length) return { error: "native WebGL 2 does not support uniform blocks" };
  const lowered = __webgl300_io(stage, blocks.source);
  if (lowered.error) return lowered;
  text = lowered.source;
  if (!native && /\bgl_InstanceID\b/.test(text)) {
    if (stage !== "vertex") return { source: "", blocks: [], attribLocations: null, error: "software GLSL subset: gl_InstanceID is a vertex built-in" };
    if (/\b__container_instance_id\b/.test(text)) return { source: "", blocks: [], attribLocations: null, error: "software GLSL subset: __container_instance_id is reserved" };
    text = "uniform int __container_instance_id;\n" + text.replace(/\bgl_InstanceID\b/g, "__container_instance_id");
  }
  text = text.replace(/\btexture\s*\(/g, "texture2D(");
  return { source: text, blocks: blocks.blocks, attribLocations: lowered.locations, error: "" };
}
function __webgl300_strip(source) {
  let out = "";
  let i = 0;
  while (i < source.length) {
    const c = source.charAt(i);
    const n = source.charAt(i + 1);
    if (c === "/" && n === "/") {
      i += 2;
      while (i < source.length && source.charAt(i) !== "\n") i += 1;
      continue;
    }
    if (c === "/" && n === "*") {
      i += 2;
      while (i < source.length && !(source.charAt(i) === "*" && source.charAt(i + 1) === "/")) i += 1;
      i += 2;
      out += " ";
      continue;
    }
    out += c;
    i += 1;
  }
  return out;
}
function __webgl300_blocks(source) {
  const blocks = [];
  let result = "";
  let cursor = 0;
  const re = /(?:layout\s*\(([^)]*)\)\s*)?uniform\s+([A-Za-z_][A-Za-z0-9_]*)\s*\{/g;
  let match = re.exec(source);
  while (match) {
    const layout = match[1] || "";
    if (/\b(?:packed|shared)\b/.test(layout)) return { error: "software GLSL subset: only std140 uniform blocks are supported" };
    const open = match.index + match[0].length;
    const close = source.indexOf("}", open);
    if (close < 0) return { error: "software GLSL subset: unclosed uniform block " + match[2] };
    const tail = /^\s*([A-Za-z_][A-Za-z0-9_]*)?\s*;/.exec(source.slice(close + 1));
    if (!tail) return { error: "software GLSL subset: uniform block " + match[2] + " must end with a semicolon" };
    if (tail[1]) return { error: "software GLSL subset: uniform block instance names are not supported" };
    const bindingMatch = /binding\s*=\s*(\d+)/.exec(layout);
    const parsed = __webgl300_members(source.slice(open, close));
    if (parsed.error) return parsed;
    blocks.push({
      name: match[2],
      binding: bindingMatch ? bindingMatch[1] | 0 : 0,
      members: parsed.members,
      dataSize: parsed.dataSize
    });
    const lines = [];
    for (let i = 0; i < parsed.members.length; i += 1) lines.push("uniform " + parsed.members[i].type + " " + parsed.members[i].name + ";");
    result += source.slice(cursor, match.index) + lines.join("\n");
    cursor = close + 1 + tail[0].length;
    re.lastIndex = cursor;
    match = re.exec(source);
  }
  return { source: result + source.slice(cursor), blocks: blocks, error: "" };
}
function __webgl300_members(body) {
  const members = [];
  let offset = 0;
  const parts = body.split(";");
  for (let i = 0; i < parts.length; i += 1) {
    const text = parts[i].replace(/\s+/g, " ").trim();
    if (!text) continue;
    if (text.indexOf("[") >= 0 || text.indexOf("{") >= 0) return { error: "software GLSL subset: uniform block arrays and structs are not supported" };
    const member = /^(?:(?:lowp|mediump|highp) )?(float|int|vec2|vec3|vec4|mat4) ([A-Za-z_][A-Za-z0-9_]*)$/.exec(text);
    if (!member) return { error: "software GLSL subset: unsupported uniform block member '" + text + "'" };
    const type = member[1];
    const align = type === "float" || type === "int" ? 4 : type === "vec2" ? 8 : 16;
    const size = type === "mat4" ? 64 : type === "vec3" ? 12 : type === "vec2" ? 8 : type === "vec4" ? 16 : 4;
    offset = Math.ceil(offset / align) * align;
    members.push({ name: member[2], type: type, offset: offset });
    offset += size;
  }
  if (!members.length) return { error: "software GLSL subset: uniform block has no members" };
  return { members: members, dataSize: Math.ceil(offset / 16) * 16, error: "" };
}
function __webgl300_io(stage, source) {
  const locations = Object.create(null);
  let fragOut = "";
  let error = "";
  const types = "float|int|vec2|vec3|vec4|mat4|sampler2D";
  const prec = "(?:(?:lowp|mediump|highp)\\s+)?";
  function qualify(qual, type, name, location) {
    // Fragment outputs disappear during lowering; reject reserved names
    // before they can turn a read-only built-in into gl_FragColor.
    if (name.startsWith("gl_") || name === "discard") error = "cannot declare " + name;
    if (qual === "in" && stage === "vertex") {
      if (location != null) {
        if (Number(location) >= 16) error = "attribute location exceeds MAX_VERTEX_ATTRIBS";
        locations[name] = Number(location);
      }
      return "attribute " + type + " " + name + ";";
    }
    if (location != null && (stage !== "fragment" || qual !== "out" || Number(location) !== 0)) {
      error = "only fragment output location 0 is supported";
    }
    if (qual === "out" && stage === "vertex") return "varying " + type + " " + name + ";";
    if (qual === "in" && stage === "fragment") return "varying " + type + " " + name + ";";
    if (qual === "out" && stage === "fragment") {
      if (type !== "vec4") error = "software GLSL subset: the fragment output must be vec4";
      else if (fragOut) error = "software GLSL subset: only one fragment output is supported";
      else fragOut = name;
      return "";
    }
    error = "software GLSL subset: unsupported " + qual + " declaration";
    return qual + " " + type + " " + name;
  }
  const layout = "(?:layout\\s*\\(\\s*location\\s*=\\s*(\\d+)\\s*\\)\\s*)?";
  const declaration = new RegExp("\\b" + layout + prec + "(in|out)\\s+" + prec + "(" + types + ")\\s+([A-Za-z_]\\w*)\\s*;", "g");
  let text = source.replace(declaration, function(_all, loc, qual, type, name) {
    return qualify(qual, type, name, loc);
  });
  if (fragOut) {
    // An output called 'a' must not turn a tint.a swizzle into tint.gl_FragColor.
    text = text.replace(new RegExp("(\\.\\s*)?\\b" + fragOut + "\\b", "g"), (word, member) => member ? word : "gl_FragColor");
  }
  return { source: text, locations: locations, error: error };
}
