// Lower common GLSL ES 3.00 declarations for the software and CGL compilers.
// Shaders without a leading `#version 300 es` are returned
// unchanged, so WebGL 1 compilation is the same as before.
//
// Accepted from 3.00: in/out (including layout(location=N) on vertex inputs),
// one fragment `out vec4` rewritten to gl_FragColor, texture() rewritten to
// texture2D, and one or more std140 uniform blocks whose members become
// ordinary uniforms. Only software lowers gl_InstanceID to the reserved uniform
// __container_instance_id. flat, centroid, noperspective, block instance
// names, arrays, structs, and interface blocks other than std140 fail.
function __container_webgl_lower_glsl300(stage, source, native) {
  const original = String(source == null ? "" : source);
  const empty = { source: original, blocks: [], attribLocations: null, es300: false, error: "" };
  if (original.length > 262144) return { ...empty, error: "shader source is too large" };
  const stripped = __webgl300_strip(original);
  const version = /^\s*#\s*version\s+300\s+es\s*(?:\n|$)/.exec(stripped);
  if (!version) {
    if (/#\s*version\s+300\s+es\b/.test(stripped)) {
      empty.error = "software GLSL subset: #version 300 es must be the first statement";
      empty.source = "";
    }
    return empty;
  }
  let text = stripped.slice(version[0].length);
  if (/\b(?:flat|centroid|noperspective)\b/.test(text)) {
    return { source: "", blocks: [], attribLocations: null, error: "software GLSL subset: interpolation qualifiers are not supported" };
  }
  text = text.replace(/\bsmooth\s+/g, "");
  const blocks = __webgl300_blocks(text);
  if (blocks.error) return { source: "", blocks: [], attribLocations: null, error: blocks.error };
  text = blocks.source;
  const lowered = __webgl300_io(stage, text);
  if (lowered.error) return { source: "", blocks: [], attribLocations: null, error: lowered.error };
  text = lowered.source;
  if (stage !== "vertex" && /\bgl_(?:InstanceID|VertexID)\b/.test(text)) return { ...empty, error: "vertex built-in used in fragment shader" };
  if (/\b__container_instance_id\b/.test(text)) return { ...empty, error: "__container_instance_id is reserved" };
  if (!native && /\bgl_InstanceID\b/.test(text)) {
    text = "uniform int __container_instance_id;\n" + text.replace(/\bgl_InstanceID\b/g, "__container_instance_id");
  }
  text = text.replace(/\btexture\s*\(/g, "texture2D(");
  return { source: text, blocks: blocks.blocks, attribLocations: lowered.locations, es300: true, error: "" };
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
    if (blocks.length >= 12 || parsed.dataSize > 16384 || (bindingMatch && Number(bindingMatch[1]) >= 24)) {
      return { error: "uniform block exceeds supported limits" };
    }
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
    if (qual === "in" && stage === "vertex") {
      if (location != null) {
        if (Number(location) >= 16) error = "vertex input location out of range";
        locations[name] = Number(location);
      }
      return "attribute " + type + " " + name + ";";
    }
    if (qual === "out" && stage === "vertex") return "varying " + type + " " + name + ";";
    if (qual === "in" && stage === "fragment") return "varying " + type + " " + name + ";";
    if (qual === "out" && stage === "fragment") {
      if (location != null && Number(location) !== 0) error = "only fragment output location 0 is supported";
      else if (type !== "vec4") error = "software GLSL subset: the fragment output must be vec4";
      else if (fragOut) error = "software GLSL subset: only one fragment output is supported";
      else fragOut = name;
      return "";
    }
    error = "software GLSL subset: unsupported " + qual + " declaration";
    return qual + " " + type + " " + name;
  }
  const declaration = prec + "(in|out)\\s+" + prec + "(" + types + ")\\s+([A-Za-z_]\\w*)\\s*;";
  let text = source.replace(new RegExp("layout\\s*\\(\\s*location\\s*=\\s*(\\d+)\\s*\\)\\s*" + declaration, "g"), function(_all, loc, qual, type, name) {
    return qualify(qual, type, name, loc);
  });
  text = text.replace(new RegExp("\\b" + declaration, "g"), function(_all, qual, type, name) {
    return qualify(qual, type, name, null);
  });
  if (fragOut) text = text.replace(new RegExp("\\b" + fragOut + "\\b", "g"), "gl_FragColor");
  return { source: text, locations: locations, error: error };
}
