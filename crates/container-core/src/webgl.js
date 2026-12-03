// Software WebGL 1 drawing buffer. clear and readPixels hit real pixels.
// Shader execution, textures and draw calls are present as methods and fail
// explicitly. This is not a GPU and not WebGL feature parity.
function __container_create_webgl_context(canvas) {
  const gl = {};
  const constants = {
    DEPTH_BUFFER_BIT: 256, STENCIL_BUFFER_BIT: 1024, COLOR_BUFFER_BIT: 16384,
    POINTS: 0, LINES: 1, LINE_LOOP: 2, LINE_STRIP: 3, TRIANGLES: 4, TRIANGLE_STRIP: 5, TRIANGLE_FAN: 6,
    ZERO: 0, ONE: 1, SRC_COLOR: 768, ONE_MINUS_SRC_COLOR: 769, SRC_ALPHA: 770, ONE_MINUS_SRC_ALPHA: 771,
    DST_ALPHA: 772, ONE_MINUS_DST_ALPHA: 773, DST_COLOR: 774, ONE_MINUS_DST_COLOR: 775, SRC_ALPHA_SATURATE: 776,
    FUNC_ADD: 32774, BLEND_EQUATION: 32777, BLEND_EQUATION_RGB: 32777, BLEND_EQUATION_ALPHA: 34877,
    FUNC_SUBTRACT: 32778, FUNC_REVERSE_SUBTRACT: 32779, BLEND_DST_RGB: 32968, BLEND_SRC_RGB: 32969,
    BLEND_DST_ALPHA: 32970, BLEND_SRC_ALPHA: 32971, CONSTANT_COLOR: 32769, ONE_MINUS_CONSTANT_COLOR: 32770,
    CONSTANT_ALPHA: 32771, ONE_MINUS_CONSTANT_ALPHA: 32772, BLEND_COLOR: 32773,
    ARRAY_BUFFER: 34962, ELEMENT_ARRAY_BUFFER: 34963, ARRAY_BUFFER_BINDING: 34964, ELEMENT_ARRAY_BUFFER_BINDING: 34965,
    STREAM_DRAW: 35040, STATIC_DRAW: 35044, DYNAMIC_DRAW: 35048,
    BUFFER_SIZE: 34660, BUFFER_USAGE: 34661, CURRENT_VERTEX_ATTRIB: 34342,
    FRONT: 1028, BACK: 1029, FRONT_AND_BACK: 1032,
    CULL_FACE: 2884, BLEND: 3042, DITHER: 3024, STENCIL_TEST: 2960, DEPTH_TEST: 2929, SCISSOR_TEST: 3089,
    POLYGON_OFFSET_FILL: 32823, SAMPLE_ALPHA_TO_COVERAGE: 32926, SAMPLE_COVERAGE: 32928,
    NO_ERROR: 0, INVALID_ENUM: 1280, INVALID_VALUE: 1281, INVALID_OPERATION: 1282, OUT_OF_MEMORY: 1285,
    INVALID_FRAMEBUFFER_OPERATION: 1286, CONTEXT_LOST_WEBGL: 37442,
    CW: 2304, CCW: 2305, LINE_WIDTH: 2849, ALIASED_POINT_SIZE_RANGE: 33901, ALIASED_LINE_WIDTH_RANGE: 33902,
    CULL_FACE_MODE: 2885, FRONT_FACE: 2886, DEPTH_RANGE: 2928, DEPTH_WRITEMASK: 2930, DEPTH_CLEAR_VALUE: 2931,
    DEPTH_FUNC: 2932, STENCIL_CLEAR_VALUE: 2961, STENCIL_FUNC: 2962, STENCIL_FAIL: 2964, STENCIL_PASS_DEPTH_FAIL: 2965,
    STENCIL_PASS_DEPTH_PASS: 2966, STENCIL_REF: 2967, STENCIL_VALUE_MASK: 2963, STENCIL_WRITEMASK: 2968,
    VIEWPORT: 2978, SCISSOR_BOX: 3088, COLOR_CLEAR_VALUE: 3106, COLOR_WRITEMASK: 3107,
    UNPACK_ALIGNMENT: 3317, PACK_ALIGNMENT: 3333, MAX_TEXTURE_SIZE: 3379, MAX_VIEWPORT_DIMS: 3386,
    SUBPIXEL_BITS: 3408, RED_BITS: 3410, GREEN_BITS: 3411, BLUE_BITS: 3412, ALPHA_BITS: 3413, DEPTH_BITS: 3414, STENCIL_BITS: 3415,
    TEXTURE_2D: 3553, TEXTURE0: 33984,
    BYTE: 5120, UNSIGNED_BYTE: 5121, SHORT: 5122, UNSIGNED_SHORT: 5123, INT: 5124, UNSIGNED_INT: 5125, FLOAT: 5126,
    RGBA: 6408, RGB: 6407, ALPHA: 6406, LUMINANCE: 6409, LUMINANCE_ALPHA: 6410,
    NEAREST: 9728, LINEAR: 9729, NEAREST_MIPMAP_NEAREST: 9984, LINEAR_MIPMAP_NEAREST: 9985,
    NEAREST_MIPMAP_LINEAR: 9986, LINEAR_MIPMAP_LINEAR: 9987,
    TEXTURE_MAG_FILTER: 10240, TEXTURE_MIN_FILTER: 10241, TEXTURE_WRAP_S: 10242, TEXTURE_WRAP_T: 10243,
    REPEAT: 10497, CLAMP_TO_EDGE: 33071, MIRRORED_REPEAT: 33648,
    VERTEX_SHADER: 35633, FRAGMENT_SHADER: 35632, COMPILE_STATUS: 35713, LINK_STATUS: 35714, SHADER_TYPE: 35663,
    DELETE_STATUS: 35712, VALIDATE_STATUS: 35715, ATTACHED_SHADERS: 35717, ACTIVE_UNIFORMS: 35718, ACTIVE_ATTRIBUTES: 35721,
    SHADING_LANGUAGE_VERSION: 35724, CURRENT_PROGRAM: 35725,
    MAX_VERTEX_ATTRIBS: 34921, MAX_VERTEX_UNIFORM_VECTORS: 36347, MAX_VARYING_VECTORS: 36348,
    MAX_COMBINED_TEXTURE_IMAGE_UNITS: 35661, MAX_VERTEX_TEXTURE_IMAGE_UNITS: 35660, MAX_TEXTURE_IMAGE_UNITS: 34930,
    MAX_FRAGMENT_UNIFORM_VECTORS: 36349, MAX_RENDERBUFFER_SIZE: 34024,
    VENDOR: 7936, RENDERER: 7937, VERSION: 7938,
    FRAMEBUFFER: 36160, RENDERBUFFER: 36161, FRAMEBUFFER_COMPLETE: 36053,
    UNPACK_FLIP_Y_WEBGL: 37440, UNPACK_PREMULTIPLY_ALPHA_WEBGL: 37441, UNPACK_COLORSPACE_CONVERSION_WEBGL: 37443,
    BROWSER_DEFAULT_WEBGL: 37444,
    NEVER: 512, LESS: 513, EQUAL: 514, LEQUAL: 515, GREATER: 516, NOTEQUAL: 517, GEQUAL: 518, ALWAYS: 519
  };
  Object.keys(constants).forEach(function(name) { gl[name] = constants[name]; });
  let clear = [0, 0, 0, 0];
  let error = 0;
  let buffer = null;
  let bufferWidth = 0;
  let bufferHeight = 0;
  const shaderLog = "software WebGL does not compile or execute GLSL";
  function size() {
    const width = Math.max(0, Math.min(2048, canvas.width | 0));
    const height = Math.max(0, Math.min(2048, canvas.height | 0));
    if (!buffer || width !== bufferWidth || height !== bufferHeight) {
      bufferWidth = width;
      bufferHeight = height;
      buffer = new Uint8Array(width * height * 4);
    }
    return { width: width, height: height };
  }
  function fail(code) { if (!error) error = code; }
  function resource(kind) { return { __kind: kind }; }
  gl.canvas = canvas;
  Object.defineProperties(gl, {
    drawingBufferWidth: { get: function() { return size().width; }, enumerable: true },
    drawingBufferHeight: { get: function() { return size().height; }, enumerable: true }
  });
  gl.getContextAttributes = function() {
    return { alpha: true, antialias: false, depth: true, failIfMajorPerformanceCaveat: false, powerPreference: "default", premultipliedAlpha: true, preserveDrawingBuffer: false, stencil: false, desynchronized: false };
  };
  gl.isContextLost = function() { return false; };
  gl.getError = function() { const value = error; error = 0; return value; };
  gl.getSupportedExtensions = function() { return []; };
  gl.getExtension = function() { return null; };
  gl.getParameter = function(name) {
    const extent = size();
    switch (name) {
      case gl.VERSION: return "WebGL 1.0 (weapp-container software)";
      case gl.SHADING_LANGUAGE_VERSION: return "WebGL GLSL ES 1.0 (weapp-container software, shaders are not executed)";
      case gl.VENDOR: return "weapp-container";
      case gl.RENDERER: return "software-canvas";
      case gl.MAX_TEXTURE_SIZE: return 2048;
      case gl.MAX_RENDERBUFFER_SIZE: return 2048;
      case gl.MAX_VIEWPORT_DIMS: return new Int32Array([2048, 2048]);
      case gl.MAX_VERTEX_ATTRIBS: return 16;
      case gl.MAX_VERTEX_UNIFORM_VECTORS: return 128;
      case gl.MAX_FRAGMENT_UNIFORM_VECTORS: return 128;
      case gl.MAX_VARYING_VECTORS: return 8;
      case gl.MAX_TEXTURE_IMAGE_UNITS: return 8;
      case gl.MAX_VERTEX_TEXTURE_IMAGE_UNITS: return 0;
      case gl.MAX_COMBINED_TEXTURE_IMAGE_UNITS: return 8;
      case gl.ALIASED_LINE_WIDTH_RANGE: return new Float32Array([1, 1]);
      case gl.ALIASED_POINT_SIZE_RANGE: return new Float32Array([1, 1]);
      case gl.RED_BITS: case gl.GREEN_BITS: case gl.BLUE_BITS: case gl.ALPHA_BITS: return 8;
      case gl.DEPTH_BITS: return 0;
      case gl.STENCIL_BITS: return 0;
      case gl.SUBPIXEL_BITS: return 4;
      case gl.VIEWPORT: return new Int32Array([0, 0, extent.width, extent.height]);
      case gl.SCISSOR_BOX: return new Int32Array([0, 0, extent.width, extent.height]);
      case gl.COLOR_CLEAR_VALUE: return new Float32Array(clear);
      case gl.COLOR_WRITEMASK: return [true, true, true, true];
      case gl.DEPTH_CLEAR_VALUE: return 1;
      case gl.STENCIL_CLEAR_VALUE: return 0;
      default: return null;
    }
  };
  gl.getShaderPrecisionFormat = function() { return { rangeMin: 127, rangeMax: 127, precision: 23 }; };
  gl.clearColor = function(red, green, blue, alpha) {
    clear = [Number(red) || 0, Number(green) || 0, Number(blue) || 0, Number(alpha) || 0];
  };
  gl.clear = function(mask) {
    if ((mask & gl.COLOR_BUFFER_BIT) === 0) return;
    const extent = size();
    const pixel = [0, 1, 2, 3].map(function(channel) {
      return Math.max(0, Math.min(255, Math.round(clear[channel] * 255)));
    });
    for (let index = 0; index < extent.width * extent.height; index += 1) {
      const offset = index * 4;
      buffer[offset] = pixel[0];
      buffer[offset + 1] = pixel[1];
      buffer[offset + 2] = pixel[2];
      buffer[offset + 3] = pixel[3];
    }
  };
  gl.readPixels = function(x, y, width, height, format, type, pixels) {
    const extent = size();
    if (format !== gl.RGBA || type !== gl.UNSIGNED_BYTE || !pixels) { fail(gl.INVALID_ENUM); return; }
    const clippedWidth = Math.max(0, Math.min(width | 0, extent.width - (x | 0)));
    const clippedHeight = Math.max(0, Math.min(height | 0, extent.height - (y | 0)));
    if ((x | 0) < 0 || (y | 0) < 0 || clippedWidth !== (width | 0) || clippedHeight !== (height | 0)) { fail(gl.INVALID_OPERATION); return; }
    for (let row = 0; row < clippedHeight; row += 1) {
      const src = ((y + row) * extent.width + x) * 4;
      const dest = row * clippedWidth * 4;
      for (let channel = 0; channel < clippedWidth * 4; channel += 1) pixels[dest + channel] = buffer[src + channel];
    }
  };
  gl.createShader = function(type) {
    if (type !== gl.VERTEX_SHADER && type !== gl.FRAGMENT_SHADER) { fail(gl.INVALID_ENUM); return null; }
    return { type: type, source: "", log: shaderLog };
  };
  gl.shaderSource = function(shader, source) { if (shader) shader.source = String(source || ""); };
  gl.compileShader = function(shader) { if (shader) shader.log = shaderLog; };
  gl.getShaderParameter = function(shader, name) {
    if (!shader) return null;
    if (name === gl.COMPILE_STATUS || name === gl.DELETE_STATUS) return false;
    if (name === gl.SHADER_TYPE) return shader.type;
    return null;
  };
  gl.getShaderInfoLog = function(shader) { return shader ? shader.log : ""; };
  gl.getShaderSource = function(shader) { return shader ? shader.source : ""; };
  gl.createProgram = function() { return resource("program"); };
  gl.attachShader = function() {};
  gl.bindAttribLocation = function() {};
  gl.linkProgram = function() {};
  gl.getProgramParameter = function(_program, name) {
    if (name === gl.LINK_STATUS || name === gl.VALIDATE_STATUS || name === gl.DELETE_STATUS) return false;
    if (name === gl.ATTACHED_SHADERS || name === gl.ACTIVE_UNIFORMS || name === gl.ACTIVE_ATTRIBUTES) return 0;
    return null;
  };
  gl.getProgramInfoLog = function() { return shaderLog; };
  gl.useProgram = function() {};
  gl.validateProgram = function() {};
  gl.deleteShader = function() {};
  gl.deleteProgram = function() {};
  gl.createBuffer = function() { return resource("buffer"); };
  gl.createTexture = function() { return resource("texture"); };
  gl.createFramebuffer = function() { return resource("framebuffer"); };
  gl.createRenderbuffer = function() { return resource("renderbuffer"); };
  gl.bindBuffer = function() {};
  gl.bindTexture = function() {};
  gl.bindFramebuffer = function() {};
  gl.bindRenderbuffer = function() {};
  gl.bufferData = function() {};
  gl.bufferSubData = function() {};
  gl.pixelStorei = function() {};
  gl.texParameteri = function() {};
  gl.texParameterf = function() {};
  gl.texImage2D = function() {};
  gl.texSubImage2D = function() {};
  gl.activeTexture = function() {};
  gl.generateMipmap = function() {};
  gl.enable = function() {};
  gl.disable = function() {};
  gl.blendFunc = function() {};
  gl.blendFuncSeparate = function() {};
  gl.blendEquation = function() {};
  gl.depthFunc = function() {};
  gl.depthMask = function() {};
  gl.colorMask = function() {};
  gl.cullFace = function() {};
  gl.frontFace = function() {};
  gl.viewport = function() {};
  gl.scissor = function() {};
  gl.lineWidth = function() {};
  gl.polygonOffset = function() {};
  gl.stencilFunc = function() {};
  gl.stencilOp = function() {};
  gl.stencilMask = function() {};
  gl.enableVertexAttribArray = function() {};
  gl.disableVertexAttribArray = function() {};
  gl.vertexAttribPointer = function() {};
  gl.vertexAttrib1f = function() {};
  gl.vertexAttrib2f = function() {};
  gl.vertexAttrib3f = function() {};
  gl.vertexAttrib4f = function() {};
  ["1i", "2i", "3i", "4i", "1f", "2f", "3f", "4f", "1iv", "2iv", "3iv", "4iv", "1fv", "2fv", "3fv", "4fv"].forEach(function(suffix) {
    gl["uniform" + suffix] = function() {};
  });
  ["2fv", "3fv", "4fv"].forEach(function(suffix) { gl["uniformMatrix" + suffix] = function() {}; });
  gl.getAttribLocation = function() { return -1; };
  gl.getUniformLocation = function() { return null; };
  gl.drawArrays = function() { fail(gl.INVALID_OPERATION); };
  gl.drawElements = function() { fail(gl.INVALID_OPERATION); };
  gl.finish = function() {};
  gl.flush = function() {};
  gl.checkFramebufferStatus = function() { return gl.FRAMEBUFFER_COMPLETE; };
  gl.deleteBuffer = function() {};
  gl.deleteTexture = function() {};
  gl.deleteFramebuffer = function() {};
  gl.deleteRenderbuffer = function() {};
  gl.isBuffer = function(value) { return !!(value && value.__kind === "buffer"); };
  gl.isTexture = function(value) { return !!(value && value.__kind === "texture"); };
  gl.isShader = function(value) { return !!(value && value.type); };
  gl.isProgram = function(value) { return !!(value && value.__kind === "program"); };
  gl.isFramebuffer = function(value) { return !!(value && value.__kind === "framebuffer"); };
  gl.isRenderbuffer = function(value) { return !!(value && value.__kind === "renderbuffer"); };
  gl.isEnabled = function() { return false; };
  return gl;
}
