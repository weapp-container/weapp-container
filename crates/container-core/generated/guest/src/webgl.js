
	function __container_create_webgl_context(canvas) {
		const gl = {};
		const constants = {
			DEPTH_BUFFER_BIT: 256,
			STENCIL_BUFFER_BIT: 1024,
			COLOR_BUFFER_BIT: 16384,
			POINTS: 0,
			LINES: 1,
			LINE_LOOP: 2,
			LINE_STRIP: 3,
			TRIANGLES: 4,
			TRIANGLE_STRIP: 5,
			TRIANGLE_FAN: 6,
			ZERO: 0,
			ONE: 1,
			SRC_COLOR: 768,
			ONE_MINUS_SRC_COLOR: 769,
			SRC_ALPHA: 770,
			ONE_MINUS_SRC_ALPHA: 771,
			DST_ALPHA: 772,
			ONE_MINUS_DST_ALPHA: 773,
			DST_COLOR: 774,
			ONE_MINUS_DST_COLOR: 775,
			SRC_ALPHA_SATURATE: 776,
			FUNC_ADD: 32774,
			BLEND_EQUATION: 32777,
			BLEND_EQUATION_RGB: 32777,
			BLEND_EQUATION_ALPHA: 34877,
			FUNC_SUBTRACT: 32778,
			FUNC_REVERSE_SUBTRACT: 32779,
			BLEND_DST_RGB: 32968,
			BLEND_SRC_RGB: 32969,
			BLEND_DST_ALPHA: 32970,
			BLEND_SRC_ALPHA: 32971,
			CONSTANT_COLOR: 32769,
			ONE_MINUS_CONSTANT_COLOR: 32770,
			CONSTANT_ALPHA: 32771,
			ONE_MINUS_CONSTANT_ALPHA: 32772,
			BLEND_COLOR: 32773,
			ARRAY_BUFFER: 34962,
			ELEMENT_ARRAY_BUFFER: 34963,
			ARRAY_BUFFER_BINDING: 34964,
			ELEMENT_ARRAY_BUFFER_BINDING: 34965,
			STREAM_DRAW: 35040,
			STATIC_DRAW: 35044,
			DYNAMIC_DRAW: 35048,
			BUFFER_SIZE: 34660,
			BUFFER_USAGE: 34661,
			CURRENT_VERTEX_ATTRIB: 34342,
			FRONT: 1028,
			BACK: 1029,
			FRONT_AND_BACK: 1032,
			CULL_FACE: 2884,
			BLEND: 3042,
			DITHER: 3024,
			STENCIL_TEST: 2960,
			DEPTH_TEST: 2929,
			SCISSOR_TEST: 3089,
			POLYGON_OFFSET_FILL: 32823,
			SAMPLE_ALPHA_TO_COVERAGE: 32926,
			SAMPLE_COVERAGE: 32928,
			NO_ERROR: 0,
			INVALID_ENUM: 1280,
			INVALID_VALUE: 1281,
			INVALID_OPERATION: 1282,
			OUT_OF_MEMORY: 1285,
			INVALID_FRAMEBUFFER_OPERATION: 1286,
			CONTEXT_LOST_WEBGL: 37442,
			CW: 2304,
			CCW: 2305,
			LINE_WIDTH: 2849,
			ALIASED_POINT_SIZE_RANGE: 33901,
			ALIASED_LINE_WIDTH_RANGE: 33902,
			CULL_FACE_MODE: 2885,
			FRONT_FACE: 2886,
			DEPTH_RANGE: 2928,
			DEPTH_WRITEMASK: 2930,
			DEPTH_CLEAR_VALUE: 2931,
			DEPTH_FUNC: 2932,
			STENCIL_CLEAR_VALUE: 2961,
			STENCIL_FUNC: 2962,
			STENCIL_FAIL: 2964,
			STENCIL_PASS_DEPTH_FAIL: 2965,
			STENCIL_PASS_DEPTH_PASS: 2966,
			STENCIL_REF: 2967,
			STENCIL_VALUE_MASK: 2963,
			STENCIL_WRITEMASK: 2968,
			VIEWPORT: 2978,
			SCISSOR_BOX: 3088,
			COLOR_CLEAR_VALUE: 3106,
			COLOR_WRITEMASK: 3107,
			UNPACK_ALIGNMENT: 3317,
			PACK_ALIGNMENT: 3333,
			MAX_TEXTURE_SIZE: 3379,
			MAX_VIEWPORT_DIMS: 3386,
			SUBPIXEL_BITS: 3408,
			RED_BITS: 3410,
			GREEN_BITS: 3411,
			BLUE_BITS: 3412,
			ALPHA_BITS: 3413,
			DEPTH_BITS: 3414,
			STENCIL_BITS: 3415,
			TEXTURE_2D: 3553,
			TEXTURE0: 33984,
			TEXTURE_BINDING_2D: 32873,
			BYTE: 5120,
			UNSIGNED_BYTE: 5121,
			SHORT: 5122,
			UNSIGNED_SHORT: 5123,
			INT: 5124,
			UNSIGNED_INT: 5125,
			FLOAT: 5126,
			FLOAT_VEC2: 35664,
			FLOAT_VEC3: 35665,
			FLOAT_VEC4: 35666,
			FLOAT_MAT4: 35676,
			SAMPLER_2D: 35678,
			RGBA: 6408,
			RGB: 6407,
			ALPHA: 6406,
			LUMINANCE: 6409,
			LUMINANCE_ALPHA: 6410,
			NEAREST: 9728,
			LINEAR: 9729,
			NEAREST_MIPMAP_NEAREST: 9984,
			LINEAR_MIPMAP_NEAREST: 9985,
			NEAREST_MIPMAP_LINEAR: 9986,
			LINEAR_MIPMAP_LINEAR: 9987,
			TEXTURE_MAG_FILTER: 10240,
			TEXTURE_MIN_FILTER: 10241,
			TEXTURE_WRAP_S: 10242,
			TEXTURE_WRAP_T: 10243,
			REPEAT: 10497,
			CLAMP_TO_EDGE: 33071,
			MIRRORED_REPEAT: 33648,
			VERTEX_SHADER: 35633,
			FRAGMENT_SHADER: 35632,
			COMPILE_STATUS: 35713,
			LINK_STATUS: 35714,
			SHADER_TYPE: 35663,
			DELETE_STATUS: 35712,
			VALIDATE_STATUS: 35715,
			ATTACHED_SHADERS: 35717,
			ACTIVE_UNIFORMS: 35718,
			ACTIVE_ATTRIBUTES: 35721,
			SHADING_LANGUAGE_VERSION: 35724,
			CURRENT_PROGRAM: 35725,
			MAX_VERTEX_ATTRIBS: 34921,
			MAX_VERTEX_UNIFORM_VECTORS: 36347,
			MAX_VARYING_VECTORS: 36348,
			MAX_COMBINED_TEXTURE_IMAGE_UNITS: 35661,
			MAX_VERTEX_TEXTURE_IMAGE_UNITS: 35660,
			MAX_TEXTURE_IMAGE_UNITS: 34930,
			MAX_FRAGMENT_UNIFORM_VECTORS: 36349,
			MAX_RENDERBUFFER_SIZE: 34024,
			VENDOR: 7936,
			RENDERER: 7937,
			VERSION: 7938,
			FRAMEBUFFER: 36160,
			RENDERBUFFER: 36161,
			FRAMEBUFFER_COMPLETE: 36053,
			FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT: 36055,
			UNPACK_FLIP_Y_WEBGL: 37440,
			UNPACK_PREMULTIPLY_ALPHA_WEBGL: 37441,
			UNPACK_COLORSPACE_CONVERSION_WEBGL: 37443,
			BROWSER_DEFAULT_WEBGL: 37444,
			NEVER: 512,
			LESS: 513,
			EQUAL: 514,
			LEQUAL: 515,
			GREATER: 516,
			NOTEQUAL: 517,
			GEQUAL: 518,
			ALWAYS: 519
		};
		Object.keys(constants).forEach(function(name) {
			gl[name] = constants[name];
		});
		const blendFactors = {};
		[
			gl.ZERO,
			gl.ONE,
			gl.SRC_COLOR,
			gl.ONE_MINUS_SRC_COLOR,
			gl.SRC_ALPHA,
			gl.ONE_MINUS_SRC_ALPHA,
			gl.DST_ALPHA,
			gl.ONE_MINUS_DST_ALPHA,
			gl.DST_COLOR,
			gl.ONE_MINUS_DST_COLOR
		].forEach(function(value) {
			blendFactors[value] = true;
		});
		const minFilters = {};
		[
			gl.NEAREST,
			gl.LINEAR,
			gl.NEAREST_MIPMAP_NEAREST,
			gl.LINEAR_MIPMAP_NEAREST,
			gl.NEAREST_MIPMAP_LINEAR,
			gl.LINEAR_MIPMAP_LINEAR
		].forEach(function(value) {
			minFilters[value] = true;
		});
		const wraps = {};
		[
			gl.REPEAT,
			gl.CLAMP_TO_EDGE,
			gl.MIRRORED_REPEAT
		].forEach(function(value) {
			wraps[value] = true;
		});
		let clear = [
			0,
			0,
			0,
			0
		];
		let error = 0;
		let buffer = null;
		let bufferWidth = 0;
		let bufferHeight = 0;
		let frameDirty = false;
		let program = null;
		let arrayBuffer = null;
		let elementBuffer = null;
		let activeUnit = 0;
		const textureUnits = [
			null,
			null,
			null,
			null,
			null,
			null,
			null,
			null
		];
		const attribs = [];
		for (let index = 0; index < 16; index += 1) {
			attribs.push({
				enabled: false,
				buffer: null,
				size: 4,
				type: gl.FLOAT,
				normalized: false,
				stride: 0,
				offset: 0,
				value: [
					0,
					0,
					0,
					1
				]
			});
		}
		let blendEnabled = false;
		let cullEnabled = false;
		let depthEnabled = false;
		let stencilEnabled = false;
		let scissorEnabled = false;
		let ditherEnabled = true;
		let polygonOffset = false;
		let sampleAlpha = false;
		let sampleCoverage = false;
		let cullFaceMode = gl.BACK;
		let frontFaceMode = gl.CCW;
		let blendEquation = gl.FUNC_ADD;
		let blendSrcRgb = gl.ONE, blendDstRgb = gl.ZERO, blendSrcA = gl.ONE, blendDstA = gl.ZERO;
		let colorMask = [
			true,
			true,
			true,
			true
		];
		let boundFramebuffer = null;
		let unpackAlignment = 4;
		let unpackFlipY = false;
		let unpackPremultiply = false;
		function size() {
			const width = Math.max(0, Math.min(2048, canvas.width | 0));
			const height = Math.max(0, Math.min(2048, canvas.height | 0));
			if (!buffer || width !== bufferWidth || height !== bufferHeight) {
				bufferWidth = width;
				bufferHeight = height;
				buffer = new Uint8Array(width * height * 4);
				frameDirty = true;
			}
			return {
				width,
				height
			};
		}
		const created = size();
		let viewport = [
			0,
			0,
			created.width,
			created.height
		];
		let scissor = [
			0,
			0,
			created.width,
			created.height
		];
		function fail(code) {
			if (!error) error = code;
		}
		function resource(kind) {
			return { __kind: kind };
		}
		function finite(value) {
			const number = Number(value);
			return isFinite(number) ? number : 0;
		}
		function copyBytes(data) {
			if (data == null) return null;
			if (typeof data.byteLength === "number" && !data.length && data.byteLength >= 0 && typeof data !== "number") {
				const view = new Uint8Array(data);
				const copy = new Uint8Array(view.length);
				for (let index = 0; index < view.length; index += 1) copy[index] = view[index];
				return copy;
			}
			if (typeof data.length === "number") {
				if (data.buffer && typeof data.byteLength === "number" && typeof data.byteOffset === "number") {
					const view = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
					const copy = new Uint8Array(view.length);
					for (let index = 0; index < view.length; index += 1) copy[index] = view[index];
					return copy;
				}
				const copy = new Uint8Array(data.length);
				for (let index = 0; index < data.length; index += 1) copy[index] = data[index] & 255;
				return copy;
			}
			return null;
		}
		function defaultUniform(type) {
			if (type === "mat4") return [
				1,
				0,
				0,
				0,
				0,
				1,
				0,
				0,
				0,
				0,
				1,
				0,
				0,
				0,
				0,
				1
			];
			const size = type === "vec2" ? 2 : type === "vec3" ? 3 : type === "vec4" ? 4 : 1;
			const data = [];
			for (let index = 0; index < size; index += 1) data.push(0);
			return data;
		}
		function glslEnum(type) {
			if (type === "vec2") return gl.FLOAT_VEC2;
			if (type === "vec3") return gl.FLOAT_VEC3;
			if (type === "vec4") return gl.FLOAT_VEC4;
			if (type === "mat4") return gl.FLOAT_MAT4;
			if (type === "sampler2D") return gl.SAMPLER_2D;
			if (type === "int") return gl.INT;
			return gl.FLOAT;
		}
		function setUniform(location, type, data) {
			if (!location) return;
			if (!program || location.__program !== program || !program.uniforms) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			const slot = program.uniforms[location.__name];
			if (!slot) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			if (type === "int" && slot.type === "sampler2D") {
				const unit = data[0] | 0;
				if (unit < 0 || unit >= 8) {
					fail(gl.INVALID_VALUE);
					return;
				}
				slot.unit = unit;
				return;
			}
			if (slot.type !== type) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			slot.data = data.slice();
		}
		function numbers(value, count) {
			if (!value || typeof value.length !== "number" || value.length < count) return null;
			const data = [];
			for (let index = 0; index < count; index += 1) data.push(finite(value[index]));
			return data;
		}
		function drawState(mode, first, count, indices) {
			const extent = size();
			const attribState = [];
			for (let index = 0; index < attribs.length; index += 1) {
				const attrib = attribs[index];
				attribState.push({
					enabled: attrib.enabled,
					size: attrib.size,
					type: attrib.type,
					normalized: attrib.normalized,
					stride: attrib.stride,
					offset: attrib.offset,
					data: attrib.buffer ? attrib.buffer.data : null,
					value: attrib.value
				});
			}
			const textures = [];
			for (let index = 0; index < textureUnits.length; index += 1) textures.push(textureUnits[index]);
			const drawn = {
				mode,
				first,
				count,
				indices,
				framebuffer: buffer,
				width: extent.width,
				height: extent.height,
				linked: program ? program.linked : null,
				uniforms: program ? program.uniforms : null,
				attribs: attribState,
				textures,
				viewport,
				scissor,
				scissorEnabled,
				blendEnabled,
				blendSrcRgb,
				blendDstRgb,
				blendSrcA,
				blendDstA,
				cullEnabled,
				cullFace: cullFaceMode,
				frontFace: frontFaceMode,
				colorMask,
				framebufferBound: !!boundFramebuffer,
				instanceId: gl.__webgl2InstanceId | 0
			};
			if (typeof gl.__webgl2Annotate === "function") gl.__webgl2Annotate(drawn);
			return drawn;
		}
		function paint(mode, first, count, indices) {
			if (blendEnabled && blendEquation !== gl.FUNC_ADD) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			const code = __container_webgl_draw(drawState(mode, first, count, indices));
			if (code) fail(code);
			else frameDirty = true;
		}
		function formatChannels(format) {
			if (format === gl.RGBA) return 4;
			if (format === gl.RGB) return 3;
			if (format === gl.LUMINANCE_ALPHA) return 2;
			if (format === gl.ALPHA || format === gl.LUMINANCE) return 1;
			return 0;
		}
		function uploadTexture(format, width, height, bytes) {
			const channels = formatChannels(format);
			if (!channels) {
				fail(gl.INVALID_ENUM);
				return null;
			}
			const row = width * channels;
			const stride = Math.ceil(row / unpackAlignment) * unpackAlignment;
			const needed = stride * height;
			const source = bytes || new Uint8Array(needed);
			if (source.length < needed) {
				fail(gl.INVALID_OPERATION);
				return null;
			}
			const rgba = new Uint8Array(width * height * 4);
			for (let y = 0; y < height; y += 1) {
				const inputRow = unpackFlipY ? height - 1 - y : y;
				for (let x = 0; x < width; x += 1) {
					const src = inputRow * stride + x * channels;
					const dst = (y * width + x) * 4;
					let pixel = [
						0,
						0,
						0,
						255
					];
					if (format === gl.RGBA) pixel = [
						source[src],
						source[src + 1],
						source[src + 2],
						source[src + 3]
					];
					else if (format === gl.RGB) pixel = [
						source[src],
						source[src + 1],
						source[src + 2],
						255
					];
					else if (format === gl.ALPHA) pixel = [
						0,
						0,
						0,
						source[src]
					];
					else if (format === gl.LUMINANCE) pixel = [
						source[src],
						source[src],
						source[src],
						255
					];
					else pixel = [
						source[src],
						source[src],
						source[src],
						source[src + 1]
					];
					if (unpackPremultiply && pixel[3] !== 255) {
						const alpha = pixel[3] / 255;
						pixel[0] = Math.round(pixel[0] * alpha);
						pixel[1] = Math.round(pixel[1] * alpha);
						pixel[2] = Math.round(pixel[2] * alpha);
					}
					rgba[dst] = pixel[0];
					rgba[dst + 1] = pixel[1];
					rgba[dst + 2] = pixel[2];
					rgba[dst + 3] = pixel[3];
				}
			}
			return rgba;
		}
		gl.canvas = canvas;
		Object.defineProperties(gl, {
			__containerFlushGameFrame: { value: function(force) {
				const { width, height } = size();
				if (!frameDirty && !force || !width || !height) return;
				const submission = __container_submit_game_gl(canvas.__containerCanvasId, width, height, buffer);
				frameDirty = false;
				submission.catch(function(error) {
					frameDirty = true;
					__container_report_error(error);
				});
			} },
			drawingBufferWidth: {
				get: function() {
					return size().width;
				},
				enumerable: true
			},
			drawingBufferHeight: {
				get: function() {
					return size().height;
				},
				enumerable: true
			}
		});
		gl.getContextAttributes = function() {
			return {
				alpha: true,
				antialias: false,
				depth: false,
				failIfMajorPerformanceCaveat: false,
				powerPreference: "default",
				premultipliedAlpha: false,
				preserveDrawingBuffer: true,
				stencil: false,
				desynchronized: false
			};
		};
		gl.isContextLost = function() {
			return false;
		};
		gl.getError = function() {
			const value = error;
			error = 0;
			return value;
		};
		gl.getSupportedExtensions = function() {
			return [];
		};
		gl.getExtension = function() {
			return null;
		};
		gl.getParameter = function(name) {
			const extent = size();
			switch (name) {
				case gl.VERSION: return "WebGL 1.0 (weapp-container software)";
				case gl.SHADING_LANGUAGE_VERSION: return "WebGL GLSL ES 1.0 (weapp-container software subset)";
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
				case gl.RED_BITS:
				case gl.GREEN_BITS:
				case gl.BLUE_BITS:
				case gl.ALPHA_BITS: return 8;
				case gl.DEPTH_BITS: return 0;
				case gl.STENCIL_BITS: return 0;
				case gl.SUBPIXEL_BITS: return 4;
				case gl.VIEWPORT: return new Int32Array(viewport);
				case gl.SCISSOR_BOX: return new Int32Array(scissor);
				case gl.COLOR_CLEAR_VALUE: return new Float32Array(clear);
				case gl.COLOR_WRITEMASK: return colorMask.slice();
				case gl.DEPTH_CLEAR_VALUE: return 1;
				case gl.STENCIL_CLEAR_VALUE: return 0;
				case gl.ARRAY_BUFFER_BINDING: return arrayBuffer;
				case gl.ELEMENT_ARRAY_BUFFER_BINDING: return elementBuffer;
				case gl.CURRENT_PROGRAM: return program;
				case gl.TEXTURE_BINDING_2D: return textureUnits[activeUnit];
				default: return null;
			}
		};
		gl.getShaderPrecisionFormat = function() {
			return {
				rangeMin: 127,
				rangeMax: 127,
				precision: 23
			};
		};
		gl.clearColor = function(red, green, blue, alpha) {
			clear = [
				finite(red),
				finite(green),
				finite(blue),
				finite(alpha)
			];
		};
		gl.clear = function(mask) {
			if ((mask & gl.COLOR_BUFFER_BIT) === 0) return;
			const extent = size();
			frameDirty = true;
			const pixel = [
				0,
				1,
				2,
				3
			].map(function(channel) {
				return Math.max(0, Math.min(255, Math.round(clear[channel] * 255)));
			});
			for (let index = 0; index < extent.width * extent.height; index += 1) {
				const offset = index * 4;
				if (colorMask[0]) buffer[offset] = pixel[0];
				if (colorMask[1]) buffer[offset + 1] = pixel[1];
				if (colorMask[2]) buffer[offset + 2] = pixel[2];
				if (colorMask[3]) buffer[offset + 3] = pixel[3];
			}
		};
		gl.readPixels = function(x, y, width, height, format, type, pixels) {
			const extent = size();
			if (format !== gl.RGBA || type !== gl.UNSIGNED_BYTE || !pixels) {
				fail(gl.INVALID_ENUM);
				return;
			}
			const clippedWidth = Math.max(0, Math.min(width | 0, extent.width - (x | 0)));
			const clippedHeight = Math.max(0, Math.min(height | 0, extent.height - (y | 0)));
			if ((x | 0) < 0 || (y | 0) < 0 || clippedWidth !== (width | 0) || clippedHeight !== (height | 0)) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			for (let row = 0; row < clippedHeight; row += 1) {
				const src = ((y + row) * extent.width + x) * 4;
				const dest = row * clippedWidth * 4;
				for (let channel = 0; channel < clippedWidth * 4; channel += 1) pixels[dest + channel] = buffer[src + channel];
			}
		};
		gl.createShader = function(type) {
			if (type !== gl.VERTEX_SHADER && type !== gl.FRAGMENT_SHADER) {
				fail(gl.INVALID_ENUM);
				return null;
			}
			return {
				__kind: "shader",
				type,
				source: "",
				log: "",
				compiled: null,
				deleteStatus: false
			};
		};
		gl.shaderSource = function(shader, source) {
			if (shader) shader.source = String(source == null ? "" : source);
		};
		gl.compileShader = function(shader) {
			if (!shader || shader.__kind !== "shader") {
				fail(gl.INVALID_VALUE);
				return;
			}
			const compiled = __container_webgl_compile_shader(shader.type === gl.VERTEX_SHADER ? "vertex" : "fragment", shader.source);
			shader.compiled = compiled;
			shader.log = compiled.log || "";
		};
		gl.getShaderParameter = function(shader, name) {
			if (!shader || shader.__kind !== "shader") return null;
			if (name === gl.COMPILE_STATUS) return !!(shader.compiled && shader.compiled.ok);
			if (name === gl.DELETE_STATUS) return !!shader.deleteStatus;
			if (name === gl.SHADER_TYPE) return shader.type;
			return null;
		};
		gl.getShaderInfoLog = function(shader) {
			return shader && shader.log ? shader.log : "";
		};
		gl.getShaderSource = function(shader) {
			return shader ? shader.source : "";
		};
		gl.createProgram = function() {
			return {
				__kind: "program",
				shaders: [],
				attribBindings: Object.create(null),
				linked: null,
				log: "",
				uniforms: Object.create(null),
				deleteStatus: false,
				validateStatus: false
			};
		};
		gl.attachShader = function(prog, shader) {
			if (!prog || prog.__kind !== "program" || !shader || shader.__kind !== "shader") {
				fail(gl.INVALID_VALUE);
				return;
			}
			if (prog.shaders.indexOf(shader) >= 0) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			prog.shaders.push(shader);
		};
		gl.bindAttribLocation = function(prog, index, name) {
			if (!prog || prog.__kind !== "program") {
				fail(gl.INVALID_VALUE);
				return;
			}
			if ((index | 0) < 0 || (index | 0) >= 16) {
				fail(gl.INVALID_VALUE);
				return;
			}
			prog.attribBindings[String(name)] = index | 0;
		};
		gl.linkProgram = function(prog) {
			if (!prog || prog.__kind !== "program") {
				fail(gl.INVALID_VALUE);
				return;
			}
			let vertex = null;
			let fragment = null;
			let vertexCount = 0;
			let fragmentCount = 0;
			for (let index = 0; index < prog.shaders.length; index += 1) {
				const shader = prog.shaders[index];
				if (!shader.compiled) continue;
				if (shader.type === gl.VERTEX_SHADER) {
					vertexCount += 1;
					vertex = shader.compiled;
				}
				if (shader.type === gl.FRAGMENT_SHADER) {
					fragmentCount += 1;
					fragment = shader.compiled;
				}
			}
			if (vertexCount !== 1 || fragmentCount !== 1) {
				prog.linked = null;
				prog.uniforms = Object.create(null);
				prog.log = "program needs one compiled vertex shader and one compiled fragment shader";
				return;
			}
			const linked = __container_webgl_link_shaders(vertex, fragment, prog.attribBindings);
			prog.log = linked.log || "";
			if (!linked.ok) {
				prog.linked = null;
				prog.uniforms = Object.create(null);
				return;
			}
			prog.linked = linked;
			prog.uniforms = Object.create(null);
			for (let index = 0; index < linked.uniforms.length; index += 1) {
				const uniform = linked.uniforms[index];
				prog.uniforms[uniform.name] = {
					type: uniform.type,
					data: defaultUniform(uniform.type),
					unit: 0
				};
			}
		};
		gl.getProgramParameter = function(prog, name) {
			if (!prog || prog.__kind !== "program") return null;
			if (name === gl.LINK_STATUS) return !!prog.linked;
			if (name === gl.VALIDATE_STATUS) return !!prog.validateStatus && !!prog.linked;
			if (name === gl.DELETE_STATUS) return !!prog.deleteStatus;
			if (name === gl.ATTACHED_SHADERS) return prog.shaders.length;
			if (name === gl.ACTIVE_UNIFORMS) return prog.linked ? prog.linked.uniforms.length : 0;
			if (name === gl.ACTIVE_ATTRIBUTES) return prog.linked ? prog.linked.attributes.length : 0;
			return null;
		};
		gl.getProgramInfoLog = function(prog) {
			return prog && prog.log ? prog.log : "";
		};
		gl.getActiveAttrib = function(prog, index) {
			if (!prog || !prog.linked) {
				fail(gl.INVALID_OPERATION);
				return null;
			}
			const attrib = prog.linked.attributes[index | 0];
			if (!attrib) {
				fail(gl.INVALID_VALUE);
				return null;
			}
			return {
				name: attrib.name,
				size: 1,
				type: glslEnum(attrib.type)
			};
		};
		gl.getActiveUniform = function(prog, index) {
			if (!prog || !prog.linked) {
				fail(gl.INVALID_OPERATION);
				return null;
			}
			const uniform = prog.linked.uniforms[index | 0];
			if (!uniform) {
				fail(gl.INVALID_VALUE);
				return null;
			}
			return {
				name: uniform.name,
				size: 1,
				type: glslEnum(uniform.type)
			};
		};
		gl.getAttribLocation = function(prog, name) {
			if (!prog || !prog.linked) return -1;
			for (let index = 0; index < prog.linked.attributes.length; index += 1) {
				if (prog.linked.attributes[index].name === name) return prog.linked.attributes[index].location;
			}
			return -1;
		};
		gl.getUniformLocation = function(prog, name) {
			if (!prog || prog.__kind !== "program" || !prog.linked) {
				fail(gl.INVALID_OPERATION);
				return null;
			}
			const base = String(name == null ? "" : name).replace(/\[0\]$/, "");
			if (!prog.uniforms[base]) return null;
			return {
				__program: prog,
				__name: base
			};
		};
		gl.getUniform = function(prog, location) {
			if (!prog || !prog.linked || !location || location.__program !== prog) {
				fail(gl.INVALID_OPERATION);
				return null;
			}
			const slot = prog.uniforms[location.__name];
			if (!slot) {
				fail(gl.INVALID_OPERATION);
				return null;
			}
			if (slot.type === "sampler2D" || slot.type === "int" || slot.type === "float") return slot.type === "sampler2D" ? slot.unit : slot.data[0];
			return new Float32Array(slot.data);
		};
		gl.useProgram = function(next) {
			if (next && (next.__kind !== "program" || !next.linked)) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			program = next || null;
		};
		gl.validateProgram = function(prog) {
			if (prog) prog.validateStatus = !!prog.linked;
		};
		gl.deleteShader = function(shader) {
			if (shader) shader.deleteStatus = true;
		};
		gl.deleteProgram = function(prog) {
			if (prog) prog.deleteStatus = true;
			if (program === prog) program = null;
		};
		gl.createBuffer = function() {
			return {
				__kind: "buffer",
				data: null
			};
		};
		gl.createTexture = function() {
			return {
				__kind: "texture",
				width: 0,
				height: 0,
				data: null,
				minFilter: gl.NEAREST_MIPMAP_LINEAR,
				magFilter: gl.LINEAR,
				wrapS: gl.REPEAT,
				wrapT: gl.REPEAT,
				mipmap: false
			};
		};
		gl.createFramebuffer = function() {
			return resource("framebuffer");
		};
		gl.createRenderbuffer = function() {
			return resource("renderbuffer");
		};
		gl.bindBuffer = function(target, buf) {
			if (target === gl.ARRAY_BUFFER) arrayBuffer = buf && buf.__kind === "buffer" ? buf : null;
			else if (target === gl.ELEMENT_ARRAY_BUFFER) elementBuffer = buf && buf.__kind === "buffer" ? buf : null;
			else fail(gl.INVALID_ENUM);
			if (buf && buf.__kind !== "buffer") fail(gl.INVALID_OPERATION);
		};
		gl.bindTexture = function(target, texture) {
			if (target !== gl.TEXTURE_2D) {
				fail(gl.INVALID_ENUM);
				return;
			}
			if (texture && texture.__kind !== "texture") {
				fail(gl.INVALID_OPERATION);
				return;
			}
			textureUnits[activeUnit] = texture || null;
		};
		gl.bindFramebuffer = function(target, framebuffer) {
			if (target !== gl.FRAMEBUFFER) {
				fail(gl.INVALID_ENUM);
				return;
			}
			if (framebuffer && framebuffer.__kind !== "framebuffer") {
				fail(gl.INVALID_OPERATION);
				return;
			}
			boundFramebuffer = framebuffer || null;
		};
		gl.bindRenderbuffer = function() {};
		gl.bufferData = function(target, data, usage) {
			const buf = target === gl.ARRAY_BUFFER ? arrayBuffer : target === gl.ELEMENT_ARRAY_BUFFER ? elementBuffer : null;
			if (target !== gl.ARRAY_BUFFER && target !== gl.ELEMENT_ARRAY_BUFFER) {
				fail(gl.INVALID_ENUM);
				return;
			}
			if (!buf) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			if (usage !== gl.STATIC_DRAW && usage !== gl.DYNAMIC_DRAW && usage !== gl.STREAM_DRAW) {
				fail(gl.INVALID_ENUM);
				return;
			}
			if (typeof data === "number") {
				const bytes = data | 0;
				if (bytes < 0) {
					fail(gl.INVALID_VALUE);
					return;
				}
				if (bytes > 16777216) {
					fail(gl.OUT_OF_MEMORY);
					return;
				}
				buf.data = new Uint8Array(bytes);
				return;
			}
			const copy = copyBytes(data);
			if (!copy) {
				fail(gl.INVALID_VALUE);
				return;
			}
			if (copy.length > 16777216) {
				fail(gl.OUT_OF_MEMORY);
				return;
			}
			buf.data = copy;
		};
		gl.bufferSubData = function(target, offset, data) {
			const buf = target === gl.ARRAY_BUFFER ? arrayBuffer : target === gl.ELEMENT_ARRAY_BUFFER ? elementBuffer : null;
			if (!buf || !buf.data) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			const dest = offset | 0;
			const copy = copyBytes(data);
			if (dest < 0 || !copy || dest + copy.length > buf.data.length) {
				fail(gl.INVALID_VALUE);
				return;
			}
			for (let index = 0; index < copy.length; index += 1) buf.data[dest + index] = copy[index];
		};
		gl.pixelStorei = function(pname, param) {
			if (pname === gl.UNPACK_ALIGNMENT) {
				if (param !== 1 && param !== 2 && param !== 4 && param !== 8) {
					fail(gl.INVALID_VALUE);
					return;
				}
				unpackAlignment = param;
				return;
			}
			if (pname === gl.UNPACK_FLIP_Y_WEBGL) {
				unpackFlipY = !!param;
				return;
			}
			if (pname === gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL) {
				unpackPremultiply = !!param;
				return;
			}
			if (pname === gl.PACK_ALIGNMENT) {
				if (param !== 1 && param !== 2 && param !== 4 && param !== 8) fail(gl.INVALID_VALUE);
				return;
			}
			fail(gl.INVALID_ENUM);
		};
		gl.texParameteri = function(target, pname, param) {
			if (target !== gl.TEXTURE_2D) {
				fail(gl.INVALID_ENUM);
				return;
			}
			const texture = textureUnits[activeUnit];
			if (!texture) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			if (pname === gl.TEXTURE_MIN_FILTER) {
				if (!minFilters[param]) {
					fail(gl.INVALID_ENUM);
					return;
				}
				texture.minFilter = param;
			} else if (pname === gl.TEXTURE_MAG_FILTER) {
				if (param !== gl.NEAREST && param !== gl.LINEAR) {
					fail(gl.INVALID_ENUM);
					return;
				}
				texture.magFilter = param;
			} else if (pname === gl.TEXTURE_WRAP_S) {
				if (!wraps[param]) {
					fail(gl.INVALID_ENUM);
					return;
				}
				texture.wrapS = param;
			} else if (pname === gl.TEXTURE_WRAP_T) {
				if (!wraps[param]) {
					fail(gl.INVALID_ENUM);
					return;
				}
				texture.wrapT = param;
			} else fail(gl.INVALID_ENUM);
		};
		gl.texParameterf = function(target, pname, param) {
			gl.texParameteri(target, pname, param);
		};
		gl.texImage2D = function(target, level, internalFormat, width, height, border, format, type, pixels) {
			if (target !== gl.TEXTURE_2D) {
				fail(gl.INVALID_ENUM);
				return;
			}
			const texture = textureUnits[activeUnit];
			if (!texture) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			if ((level | 0) !== 0) {
				fail(gl.INVALID_VALUE);
				return;
			}
			let sourceFormat = format;
			let sourceType = type;
			let sourceWidth = width | 0;
			let sourceHeight = height | 0;
			let source = pixels;
			if (arguments.length <= 6) {
				sourceFormat = width;
				sourceType = height;
				source = border;
				const image = imageBytes(source);
				if (!image) {
					fail(gl.INVALID_OPERATION);
					return;
				}
				sourceWidth = image.width;
				sourceHeight = image.height;
				source = image.bytes;
				if (sourceFormat !== gl.RGBA) {
					fail(gl.INVALID_ENUM);
					return;
				}
			}
			if ((border | 0) !== 0 && arguments.length > 6) {
				fail(gl.INVALID_VALUE);
				return;
			}
			if (internalFormat !== sourceFormat) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			if (sourceType !== gl.UNSIGNED_BYTE) {
				fail(gl.INVALID_ENUM);
				return;
			}
			if (sourceWidth < 0 || sourceHeight < 0 || sourceWidth > 2048 || sourceHeight > 2048) {
				fail(gl.INVALID_VALUE);
				return;
			}
			if (!sourceWidth || !sourceHeight) {
				texture.width = 0;
				texture.height = 0;
				texture.data = null;
				texture.mipmap = false;
				return;
			}
			const bytes = source ? copyBytes(source) : null;
			const uploaded = uploadTexture(sourceFormat, sourceWidth, sourceHeight, bytes);
			if (!uploaded) return;
			texture.width = sourceWidth;
			texture.height = sourceHeight;
			texture.data = uploaded;
			texture.mipmap = false;
		};
		function imageBytes(source) {
			if (!source) return null;
			if (source.data && source.width > 0 && source.height > 0) {
				const bytes = copyBytes(source.data);
				if (!bytes) return null;
				return {
					width: source.width | 0,
					height: source.height | 0,
					bytes
				};
			}
			const bitmap = source.__containerBitmap;
			if (bitmap && bitmap.width > 0 && bitmap.height > 0 && typeof bitmap.rgba === "string" && typeof decodeBase64 === "function") {
				const decoded = decodeBase64(bitmap.rgba);
				if (!decoded) return null;
				const bytes = copyBytes(decoded);
				if (!bytes || bytes.length !== bitmap.width * bitmap.height * 4) return null;
				return {
					width: bitmap.width,
					height: bitmap.height,
					bytes
				};
			}
			return null;
		}
		gl.texSubImage2D = function() {
			fail(gl.INVALID_OPERATION);
		};
		gl.activeTexture = function(unit) {
			const index = (unit | 0) - gl.TEXTURE0;
			if (index < 0 || index >= textureUnits.length) {
				fail(gl.INVALID_ENUM);
				return;
			}
			activeUnit = index;
		};
		gl.generateMipmap = function(target) {
			if (target !== gl.TEXTURE_2D) {
				fail(gl.INVALID_ENUM);
				return;
			}
			const texture = textureUnits[activeUnit];
			if (!texture || !texture.data) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			const pot = function(value) {
				return value > 0 && (value & value - 1) === 0;
			};
			if (!pot(texture.width) || !pot(texture.height)) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			texture.mipmap = true;
		};
		gl.enable = function(cap) {
			if (cap === gl.BLEND) blendEnabled = true;
			else if (cap === gl.CULL_FACE) cullEnabled = true;
			else if (cap === gl.SCISSOR_TEST) scissorEnabled = true;
			else if (cap === gl.DEPTH_TEST) depthEnabled = true;
			else if (cap === gl.STENCIL_TEST) stencilEnabled = true;
			else if (cap === gl.DITHER) ditherEnabled = true;
			else if (cap === gl.POLYGON_OFFSET_FILL) polygonOffset = true;
			else if (cap === gl.SAMPLE_ALPHA_TO_COVERAGE) sampleAlpha = true;
			else if (cap === gl.SAMPLE_COVERAGE) sampleCoverage = true;
			else fail(gl.INVALID_ENUM);
		};
		gl.disable = function(cap) {
			if (cap === gl.BLEND) blendEnabled = false;
			else if (cap === gl.CULL_FACE) cullEnabled = false;
			else if (cap === gl.SCISSOR_TEST) scissorEnabled = false;
			else if (cap === gl.DEPTH_TEST) depthEnabled = false;
			else if (cap === gl.STENCIL_TEST) stencilEnabled = false;
			else if (cap === gl.DITHER) ditherEnabled = false;
			else if (cap === gl.POLYGON_OFFSET_FILL) polygonOffset = false;
			else if (cap === gl.SAMPLE_ALPHA_TO_COVERAGE) sampleAlpha = false;
			else if (cap === gl.SAMPLE_COVERAGE) sampleCoverage = false;
			else fail(gl.INVALID_ENUM);
		};
		gl.isEnabled = function(cap) {
			if (cap === gl.BLEND) return blendEnabled;
			if (cap === gl.CULL_FACE) return cullEnabled;
			if (cap === gl.SCISSOR_TEST) return scissorEnabled;
			if (cap === gl.DEPTH_TEST) return depthEnabled;
			if (cap === gl.STENCIL_TEST) return stencilEnabled;
			if (cap === gl.DITHER) return ditherEnabled;
			if (cap === gl.POLYGON_OFFSET_FILL) return polygonOffset;
			if (cap === gl.SAMPLE_ALPHA_TO_COVERAGE) return sampleAlpha;
			if (cap === gl.SAMPLE_COVERAGE) return sampleCoverage;
			return false;
		};
		function blendFunc(srcRgb, dstRgb, srcA, dstA) {
			if (!blendFactors[srcRgb] || !blendFactors[dstRgb] || !blendFactors[srcA] || !blendFactors[dstA]) {
				fail(gl.INVALID_ENUM);
				return;
			}
			blendSrcRgb = srcRgb;
			blendDstRgb = dstRgb;
			blendSrcA = srcA;
			blendDstA = dstA;
		}
		gl.blendFunc = function(src, dst) {
			blendFunc(src, dst, src, dst);
		};
		gl.blendFuncSeparate = function(srcRgb, dstRgb, srcA, dstA) {
			blendFunc(srcRgb, dstRgb, srcA, dstA);
		};
		gl.blendEquation = function(mode) {
			if (mode !== gl.FUNC_ADD && mode !== gl.FUNC_SUBTRACT && mode !== gl.FUNC_REVERSE_SUBTRACT) {
				fail(gl.INVALID_ENUM);
				return;
			}
			blendEquation = mode;
		};
		gl.depthFunc = function() {};
		gl.depthMask = function() {};
		gl.colorMask = function(red, green, blue, alpha) {
			colorMask = [
				!!red,
				!!green,
				!!blue,
				!!alpha
			];
		};
		gl.cullFace = function(mode) {
			if (mode !== gl.FRONT && mode !== gl.BACK && mode !== gl.FRONT_AND_BACK) {
				fail(gl.INVALID_ENUM);
				return;
			}
			cullFaceMode = mode;
		};
		gl.frontFace = function(mode) {
			if (mode !== gl.CW && mode !== gl.CCW) {
				fail(gl.INVALID_ENUM);
				return;
			}
			frontFaceMode = mode;
		};
		gl.viewport = function(x, y, width, height) {
			if ((width | 0) < 0 || (height | 0) < 0) {
				fail(gl.INVALID_VALUE);
				return;
			}
			viewport = [
				x | 0,
				y | 0,
				width | 0,
				height | 0
			];
		};
		gl.scissor = function(x, y, width, height) {
			if ((width | 0) < 0 || (height | 0) < 0) {
				fail(gl.INVALID_VALUE);
				return;
			}
			scissor = [
				x | 0,
				y | 0,
				width | 0,
				height | 0
			];
		};
		gl.lineWidth = function() {};
		gl.polygonOffset = function() {};
		gl.stencilFunc = function() {};
		gl.stencilOp = function() {};
		gl.stencilMask = function() {};
		gl.enableVertexAttribArray = function(index) {
			if ((index | 0) < 0 || (index | 0) >= 16) {
				fail(gl.INVALID_VALUE);
				return;
			}
			attribs[index | 0].enabled = true;
		};
		gl.disableVertexAttribArray = function(index) {
			if ((index | 0) < 0 || (index | 0) >= 16) {
				fail(gl.INVALID_VALUE);
				return;
			}
			attribs[index | 0].enabled = false;
		};
		gl.vertexAttribPointer = function(index, size, type, normalized, stride, offset) {
			if ((index | 0) < 0 || (index | 0) >= 16 || (size | 0) < 1 || (size | 0) > 4 || (stride | 0) < 0 || (stride | 0) > 255 || (offset | 0) < 0) {
				fail(gl.INVALID_VALUE);
				return;
			}
			if (type !== gl.FLOAT && type !== gl.UNSIGNED_BYTE && type !== gl.UNSIGNED_SHORT && type !== gl.BYTE) {
				fail(gl.INVALID_ENUM);
				return;
			}
			if (!arrayBuffer) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			const attrib = attribs[index | 0];
			attrib.size = size | 0;
			attrib.type = type;
			attrib.normalized = !!normalized;
			attrib.stride = stride | 0;
			attrib.offset = offset | 0;
			attrib.buffer = arrayBuffer;
		};
		function attribValue(index, values) {
			if ((index | 0) < 0 || (index | 0) >= 16) {
				fail(gl.INVALID_VALUE);
				return;
			}
			const current = attribs[index | 0].value;
			for (let channel = 0; channel < values.length && channel < 4; channel += 1) current[channel] = finite(values[channel]);
		}
		gl.vertexAttrib1f = function(index, x) {
			attribValue(index, [
				x,
				0,
				0,
				1
			]);
		};
		gl.vertexAttrib2f = function(index, x, y) {
			attribValue(index, [
				x,
				y,
				0,
				1
			]);
		};
		gl.vertexAttrib3f = function(index, x, y, z) {
			attribValue(index, [
				x,
				y,
				z,
				1
			]);
		};
		gl.vertexAttrib4f = function(index, x, y, z, w) {
			attribValue(index, [
				x,
				y,
				z,
				w
			]);
		};
		gl.uniform1f = function(location, x) {
			setUniform(location, "float", [finite(x)]);
		};
		gl.uniform2f = function(location, x, y) {
			setUniform(location, "vec2", [finite(x), finite(y)]);
		};
		gl.uniform3f = function(location, x, y, z) {
			setUniform(location, "vec3", [
				finite(x),
				finite(y),
				finite(z)
			]);
		};
		gl.uniform4f = function(location, x, y, z, w) {
			setUniform(location, "vec4", [
				finite(x),
				finite(y),
				finite(z),
				finite(w)
			]);
		};
		gl.uniform1i = function(location, x) {
			setUniform(location, "int", [x | 0]);
		};
		gl.uniform2i = function(location, x, y) {
			setUniform(location, "int", [x | 0, y | 0]);
		};
		gl.uniform3i = function(location, x, y, z) {
			setUniform(location, "int", [
				x | 0,
				y | 0,
				z | 0
			]);
		};
		gl.uniform4i = function(location, x, y, z, w) {
			setUniform(location, "int", [
				x | 0,
				y | 0,
				z | 0,
				w | 0
			]);
		};
		gl.uniform1fv = function(location, data) {
			const value = numbers(data, 1);
			if (!value) {
				fail(gl.INVALID_VALUE);
				return;
			}
			setUniform(location, "float", value);
		};
		gl.uniform2fv = function(location, data) {
			const value = numbers(data, 2);
			if (!value) {
				fail(gl.INVALID_VALUE);
				return;
			}
			setUniform(location, "vec2", value);
		};
		gl.uniform3fv = function(location, data) {
			const value = numbers(data, 3);
			if (!value) {
				fail(gl.INVALID_VALUE);
				return;
			}
			setUniform(location, "vec3", value);
		};
		gl.uniform4fv = function(location, data) {
			const value = numbers(data, 4);
			if (!value) {
				fail(gl.INVALID_VALUE);
				return;
			}
			setUniform(location, "vec4", value);
		};
		gl.uniform1iv = function(location, data) {
			const value = numbers(data, 1);
			if (!value) {
				fail(gl.INVALID_VALUE);
				return;
			}
			setUniform(location, "int", [value[0] | 0]);
		};
		gl.uniform2iv = function(location, data) {
			const value = numbers(data, 2);
			if (!value) {
				fail(gl.INVALID_VALUE);
				return;
			}
			setUniform(location, "int", [value[0] | 0, value[1] | 0]);
		};
		gl.uniform3iv = function(location, data) {
			const value = numbers(data, 3);
			if (!value) {
				fail(gl.INVALID_VALUE);
				return;
			}
			setUniform(location, "int", [
				value[0] | 0,
				value[1] | 0,
				value[2] | 0
			]);
		};
		gl.uniform4iv = function(location, data) {
			const value = numbers(data, 4);
			if (!value) {
				fail(gl.INVALID_VALUE);
				return;
			}
			setUniform(location, "int", [
				value[0] | 0,
				value[1] | 0,
				value[2] | 0,
				value[3] | 0
			]);
		};
		gl.uniformMatrix2fv = function(location) {
			if (location) fail(gl.INVALID_OPERATION);
		};
		gl.uniformMatrix3fv = function(location) {
			if (location) fail(gl.INVALID_OPERATION);
		};
		gl.uniformMatrix4fv = function(location, transpose, data) {
			if (transpose) {
				fail(gl.INVALID_VALUE);
				return;
			}
			const value = numbers(data, 16);
			if (!value) {
				fail(gl.INVALID_VALUE);
				return;
			}
			setUniform(location, "mat4", value);
		};
		gl.drawArrays = function(mode, first, count) {
			if ((first | 0) < 0 || (count | 0) < 0) {
				fail(gl.INVALID_VALUE);
				return;
			}
			paint(mode, first | 0, count | 0, null);
		};
		gl.drawElements = function(mode, count, type, offset) {
			if ((count | 0) < 0 || (offset | 0) < 0) {
				fail(gl.INVALID_VALUE);
				return;
			}
			if (type !== gl.UNSIGNED_SHORT && type !== gl.UNSIGNED_BYTE && !(type === 5125 && gl.__webgl2UintIndices)) {
				fail(gl.INVALID_ENUM);
				return;
			}
			if (!elementBuffer || !elementBuffer.data) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			paint(mode, 0, count | 0, {
				data: elementBuffer.data,
				type,
				offset: offset | 0
			});
		};
		gl.finish = function() {};
		gl.flush = function() {};
		gl.checkFramebufferStatus = function(target) {
			if (target !== gl.FRAMEBUFFER) {
				fail(gl.INVALID_ENUM);
				return 0;
			}
			if (!boundFramebuffer) return gl.FRAMEBUFFER_COMPLETE;
			return gl.FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT;
		};
		gl.deleteBuffer = function() {};
		gl.deleteTexture = function() {};
		gl.deleteFramebuffer = function(framebuffer) {
			if (boundFramebuffer === framebuffer) boundFramebuffer = null;
		};
		gl.deleteRenderbuffer = function() {};
		gl.isBuffer = function(value) {
			return !!(value && value.__kind === "buffer");
		};
		gl.isTexture = function(value) {
			return !!(value && value.__kind === "texture");
		};
		gl.isShader = function(value) {
			return !!(value && value.__kind === "shader");
		};
		gl.isProgram = function(value) {
			return !!(value && value.__kind === "program");
		};
		gl.isFramebuffer = function(value) {
			return !!(value && value.__kind === "framebuffer");
		};
		gl.isRenderbuffer = function(value) {
			return !!(value && value.__kind === "renderbuffer");
		};
		Object.defineProperty(gl, "__webgl2Fail", { value: fail });
		return gl;
	}
