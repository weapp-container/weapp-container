
	const __container_webgl_handles = (function() {
		const MapCtor = WeakMap;
		const get = Function.call.bind(MapCtor.prototype.get), set = Function.call.bind(MapCtor.prototype.set);
		return function() {
			const handles = new MapCtor(), records = new MapCtor();
			function expose(record) {
				if (!record) return null;
				let handle = get(handles, record);
				if (!handle) {
					handle = {};
					set(handles, record, handle);
					set(records, handle, record);
				}
				return handle;
			}
			return {
				expose,
				lookup: (handle) => get(records, handle)
			};
		};
	})();
	function __container_create_webgl_context(canvas, presentation, version2, attributes) {
		const gl = {};
		const game = presentation?.id === "game";
		const dimensions = presentation ? presentation.size : canvas;
		const min = Math.min, max = Math.max;
		const premultiplied = !!(attributes?.premultipliedAlpha ?? (presentation && !game));
		const depthRequested = attributes?.depth !== false;
		let native = null;
		if (presentation && !attributes?.stencil && typeof __container_open_native_gl === "function") {
			native = __container_open_native_gl(presentation, premultiplied);
		}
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
			TEXTURE1: 33985,
			TEXTURE2: 33986,
			TEXTURE3: 33987,
			TEXTURE4: 33988,
			TEXTURE5: 33989,
			TEXTURE6: 33990,
			TEXTURE7: 33991,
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
			FLOAT_MAT2: 35674,
			FLOAT_MAT3: 35675,
			BOOL: 35670,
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
			FRAMEBUFFER_BINDING: 36006,
			RENDERBUFFER_BINDING: 36007,
			COLOR_ATTACHMENT0: 36064,
			DEPTH_ATTACHMENT: 36096,
			FRAMEBUFFER_INCOMPLETE_ATTACHMENT: 36054,
			FRAMEBUFFER_INCOMPLETE_DIMENSIONS: 36057,
			FRAMEBUFFER_UNSUPPORTED: 36061,
			FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE: 36048,
			FRAMEBUFFER_ATTACHMENT_OBJECT_NAME: 36049,
			FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL: 36050,
			FRAMEBUFFER_ATTACHMENT_TEXTURE_CUBE_MAP_FACE: 36051,
			TEXTURE: 5890,
			NONE: 0,
			DEPTH_COMPONENT16: 33189,
			RENDERBUFFER_WIDTH: 36162,
			RENDERBUFFER_HEIGHT: 36163,
			RENDERBUFFER_INTERNAL_FORMAT: 36164,
			RENDERBUFFER_DEPTH_SIZE: 36180,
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
			if (native) __container_canvas_intrinsics.define(gl, name, {
				__proto__: null,
				value: constants[name],
				enumerable: true
			});
			else gl[name] = constants[name];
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
		let bufferWidth = -1;
		let available = false;
		let bufferHeight = 0;
		let frameDirty = false;
		let scheduled = false;
		function markDirty() {
			if (!presentation) return;
			frameDirty = true;
			if (!game && !scheduled) {
				presentation.schedule(flushFrame);
				scheduled = true;
			}
		}
		function flushFrame(force) {
			const { width, height } = size();
			scheduled = false;
			if (!frameDirty && !force || !width || !height) return;
			if (native && available && (native.layer || native.present?.())) {
				if (native.layer) presentation.submit({
					__proto__: null,
					canvasId: presentation.id,
					width,
					height,
					reserve: false,
					commands: [],
					gpuLayer: true
				});
				frameDirty = false;
				return;
			}
			const bytes = native ? available && native.read() : buffer;
			if (!bytes) return fail(constants.INVALID_OPERATION);
			const frame = __container_gl_frame(presentation.id, width, height, bytes, premultiplied, typeof __container_native_encode === "function" ? __container_native_encode : undefined);
			const submission = presentation.submit(frame);
			frameDirty = false;
			if (game) submission.catch(function(error) {
				frameDirty = true;
				__container_report_error(error);
			});
		}
		if (game) presentation.flush = flushFrame;
		let program = null;
		let arrayBuffer = null;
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
		function vertexArray() {
			const attribs = [];
			for (let index = 0; index < 16; index += 1) {
				const slot = {
					enabled: false,
					buffer: null,
					size: 4,
					type: gl.FLOAT,
					normalized: false,
					stride: 0,
					offset: 0,
					divisor: 0,
					value: [
						0,
						0,
						0,
						1
					]
				};
				if (native) __container_canvas_intrinsics.append(attribs, slot);
				else attribs.push(slot);
			}
			return {
				__kind: "vertex-array",
				attribs,
				elementBuffer: null,
				deleted: false
			};
		}
		const defaultVAO = vertexArray();
		let vao = defaultVAO;
		let blendEnabled = false;
		let cullEnabled = false;
		let depthEnabled = false;
		let depthRange = [0, 1];
		let depthFunc = gl.LESS, depthMask = true, depthClear = 1;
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
		function complete() {
			return !targets || !boundFramebuffer || targets.status() === gl.FRAMEBUFFER_COMPLETE;
		}
		function extentOfTarget() {
			return native && boundFramebuffer ? boundFramebuffer.color : size();
		}
		function depthAvailable() {
			return native && boundFramebuffer ? !!boundFramebuffer.depth : hasDepth;
		}
		let unpackAlignment = 4;
		let unpackFlipY = false;
		let unpackPremultiply = false;
		function size() {
			const width = max(0, min(2048, dimensions.width | 0));
			const height = max(0, min(2048, dimensions.height | 0));
			if (width !== bufferWidth || height !== bufferHeight) {
				bufferWidth = width;
				bufferHeight = height;
				if (native) {
					available = !!width && !!height && native.resize(width, height);
					if (width && height && !available) {
						if (initializing) native = null;
						else fail(constants.INVALID_OPERATION);
					}
				}
				if (!native) buffer = new Uint8Array(width * height * 4);
				if (!initializing || game) markDirty();
			}
			return {
				width,
				height
			};
		}
		let initializing = true;
		const created = size();
		initializing = false;
		const hasDepth = !!native && depthRequested;
		const targets = native && native.installTargets(gl, fail, (fbo) => {
			boundFramebuffer = fbo;
		});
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
		const handles = native || version2 && __container_webgl_handles();
		const expose = handles ? handles.expose : (value) => value;
		const lookup = handles ? handles.lookup : expose;
		function finite(value) {
			const number = Number(value);
			return isFinite(number) ? number : 0;
		}
		function copyBytes(data) {
			if (data == null) return null;
			const length = data.byteLength ?? data.length;
			if (!Number.isSafeInteger(length) || length < 0 || length > 16777216) return null;
			if (ArrayBuffer.isView(data)) return new Uint8Array(new Uint8Array(data.buffer, data.byteOffset, length));
			if (data instanceof ArrayBuffer) return new Uint8Array(new Uint8Array(data));
			if (!Array.isArray(data)) return null;
			const copy = new Uint8Array(length);
			for (let i = 0; i < length; i++) copy[i] = data[i] & 255;
			return copy;
		}
		function defaultUniform(type, count) {
			if (native) {
				const width = type === "mat4" ? 16 : type === "mat3" ? 9 : type === "mat2" || type === "vec4" ? 4 : type === "vec3" ? 3 : type === "vec2" ? 2 : 1;
				return new Array(width * count).fill(0);
			}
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
			if (type === "mat2") return gl.FLOAT_MAT2;
			if (type === "mat3") return gl.FLOAT_MAT3;
			if (type === "bool") return gl.BOOL;
			if (type === "mat4") return gl.FLOAT_MAT4;
			if (type === "sampler2D") return gl.SAMPLER_2D;
			if (type === "int") return gl.INT;
			return gl.FLOAT;
		}
		function setUniform(location, type, data) {
			if (location == null) return;
			if (handles) {
				location = lookup(location);
				if (!location || location.linked !== program?.linked) return fail(gl.INVALID_OPERATION);
			}
			if (!program || location.__program !== program || !program.uniforms) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			const slot = program.uniforms[location.__name];
			if (!slot) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			if (native && type === "int" && data.length !== 1) return fail(gl.INVALID_OPERATION);
			if (type === "int" && slot.type === "sampler2D") {
				const unit = data[0] | 0;
				if (unit < 0 || unit >= 8) {
					fail(gl.INVALID_VALUE);
					return;
				}
				slot.unit = unit;
				return;
			}
			if (slot.type !== type && !(native && slot.type === "bool" && type === "int")) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			if (native) {
				const start = location.offset * slot.width;
				if (start + data.length > slot.data.length) return fail(gl.INVALID_OPERATION);
				for (let i = 0; i < data.length; i++) slot.data[start + i] = data[i];
			} else slot.data = data.slice();
		}
		function numbers(value, count) {
			if (!value || typeof value.length !== "number" || value.length < count) return null;
			const data = [];
			for (let index = 0; index < count; index += 1) data.push(finite(value[index]));
			return data;
		}
		function drawState(mode, first, count, indices) {
			const extent = extentOfTarget();
			const attribs = vao.attribs;
			const attribState = native ? attribs : [];
			if (!native) for (let index = 0; index < attribs.length; index += 1) {
				const attrib = attribs[index];
				attribState.push({
					enabled: attrib.enabled,
					divisor: attrib.divisor || 0,
					size: attrib.size,
					type: attrib.type,
					normalized: attrib.normalized,
					stride: attrib.stride,
					offset: attrib.offset,
					data: attrib.buffer ? attrib.buffer.data : null,
					value: attrib.value
				});
			}
			const textures = native ? textureUnits : textureUnits.slice();
			return {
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
				target: boundFramebuffer,
				instanceId: 0
			};
		}
		const boundsOnly = [];
		function paint(mode, first, count, indices, instances) {
			if (!complete()) return fail(gl.INVALID_FRAMEBUFFER_OPERATION);
			if (blendEnabled && blendEquation !== gl.FUNC_ADD) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			const state = drawState(mode, first, count, indices);
			if (count * (instances ?? 1) > 4194304) return fail(gl.INVALID_OPERATION);
			if (instances !== undefined && !state.linked) return fail(gl.INVALID_OPERATION);
			if (instances !== undefined && (!instances || !count)) return;
			if (webgl2 && !webgl2.prepareDraw(program)) return fail(gl.INVALID_OPERATION);
			if (instances !== undefined && !(native && version2)) {
				let perVertex = false;
				for (let i = 0; i < state.linked.attributes.length; i++) {
					const slot = state.attribs[state.linked.attributes[i].location];
					if (!slot.enabled) continue;
					if (!slot.divisor) perVertex = true;
					else if (!native && (!slot.data || !__webgl_read_attrib_into(slot, Math.floor((instances - 1) / slot.divisor), boundsOnly))) return fail(gl.INVALID_OPERATION);
				}
				if (!version2 && !perVertex) return fail(gl.INVALID_OPERATION);
			}
			const draws = instances === undefined ? 1 : instances;
			if (native) {
				if (!state.linked) return fail(gl.INVALID_OPERATION);
				if (!Number.isInteger(mode) || mode < gl.POINTS || mode > gl.TRIANGLE_FAN) return fail(gl.INVALID_ENUM);
				if (!count || !state.width || !state.height) return;
				state.depthFunc = depthAvailable() && depthEnabled ? depthFunc : null;
				state.depthMask = depthAvailable() && depthMask;
				state.depthRange = depthRange;
				if (boundFramebuffer) boundFramebuffer.color.sprite = 0;
				if (!boundFramebuffer && !available || !native.draw(state, draws)) return fail(gl.INVALID_OPERATION);
				if (!boundFramebuffer) markDirty();
				return;
			}
			if (webgl2) {
				webgl2.softwareTargets(state);
				state.depthTest = depthEnabled;
				state.depthFunc = depthFunc;
				state.depthMask = depthMask;
				state.depthNear = depthRange[0];
				state.depthFar = depthRange[1];
				state.stencilTest = stencilEnabled;
			}
			const instanceId = version2 && state.uniforms?.__container_instance_id;
			for (let i = 0; i < draws; i++) {
				state.instanceId = i;
				if (instanceId) instanceId.data[0] = i;
				const code = __container_webgl_draw(state);
				if (code) return fail(code);
			}
			if (count) markDirty();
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
			const needed = native ? stride * (height - 1) + row : stride * height;
			const source = bytes || new Uint8Array(needed);
			if (source.length < needed) {
				fail(gl.INVALID_OPERATION);
				return null;
			}
			if (native && channels === 4 && !unpackFlipY && !unpackPremultiply && stride === row && source.length === needed) return source;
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
			__containerResizeGameCanvas: { value: function() {
				bufferWidth = -1;
				buffer = null;
				markDirty();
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
				depth: hasDepth,
				failIfMajorPerformanceCaveat: false,
				powerPreference: "default",
				premultipliedAlpha: !!premultiplied,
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
		const angle = {
			VERTEX_ATTRIB_ARRAY_DIVISOR_ANGLE: 35070,
			vertexAttribDivisorANGLE: function(index, divisor) {
				const slot = vao.attribs[index >>> 0];
				if (!slot) return fail(gl.INVALID_VALUE);
				slot.divisor = divisor >>> 0;
			},
			drawArraysInstancedANGLE: function(mode, first, count, instances) {
				if ((first | 0) < 0 || (count | 0) < 0 || (instances | 0) < 0) return fail(gl.INVALID_VALUE);
				paint(mode, first | 0, count | 0, null, instances | 0);
			},
			drawElementsInstancedANGLE: function(mode, count, type, offset, instances) {
				if ((instances | 0) < 0) return fail(gl.INVALID_VALUE);
				elements(mode, count, type, offset, instances | 0);
			}
		};
		let nextBufferId = 1, nextTextureId = 1, floatTextureEnabled = false;
		const oesFloat = {};
		gl.getSupportedExtensions = function() {
			if (version2) return [];
			return native ? ["ANGLE_instanced_arrays", "OES_texture_float"] : ["ANGLE_instanced_arrays"];
		};
		gl.getExtension = function(name) {
			if (version2) return null;
			const lower = String(name).toLowerCase();
			if (lower === "angle_instanced_arrays") return angle;
			if (native && lower === "oes_texture_float") {
				floatTextureEnabled = true;
				return oesFloat;
			}
			return null;
		};
		gl.getVertexAttrib = function(index, name) {
			const slot = vao.attribs[index >>> 0];
			if (!slot) {
				fail(gl.INVALID_VALUE);
				return null;
			}
			if (name === 35070) return slot.divisor;
			fail(gl.INVALID_ENUM);
			return null;
		};
		gl.getParameter = function(name) {
			const extent = size();
			switch (name) {
				case gl.VERSION: return native ? "WebGL 1.0 (weapp-container native)" : "WebGL 1.0 (weapp-container software)";
				case gl.SHADING_LANGUAGE_VERSION: return native ? "WebGL GLSL ES 1.0 (weapp-container native subset)" : "WebGL GLSL ES 1.0 (weapp-container software subset)";
				case gl.VENDOR: return "weapp-container";
				case gl.RENDERER: return native ? native.renderer : "software-canvas";
				case gl.MAX_TEXTURE_SIZE: return native ? native.maxTextureSize : 2048;
				case gl.MAX_RENDERBUFFER_SIZE: return 2048;
				case gl.MAX_VIEWPORT_DIMS: return new Int32Array([2048, 2048]);
				case gl.MAX_VERTEX_ATTRIBS: return 16;
				case gl.MAX_VERTEX_UNIFORM_VECTORS: return 128;
				case gl.MAX_FRAGMENT_UNIFORM_VECTORS: return 128;
				case gl.MAX_VARYING_VECTORS: return 8;
				case gl.MAX_TEXTURE_IMAGE_UNITS: return 8;
				case gl.MAX_VERTEX_TEXTURE_IMAGE_UNITS: return native ? native.maxVertexTextureImageUnits : 0;
				case gl.MAX_COMBINED_TEXTURE_IMAGE_UNITS: return 8;
				case gl.ALIASED_LINE_WIDTH_RANGE: return new Float32Array([1, 1]);
				case gl.ALIASED_POINT_SIZE_RANGE: return new Float32Array([1, 1]);
				case gl.RED_BITS:
				case gl.GREEN_BITS:
				case gl.BLUE_BITS:
				case gl.ALPHA_BITS: return 8;
				case gl.FRAMEBUFFER_BINDING: return expose(boundFramebuffer);
				case gl.RENDERBUFFER_BINDING: return targets ? targets.depth() : null;
				case gl.DEPTH_BITS: return depthAvailable() ? boundFramebuffer ? 16 : 24 : 0;
				case gl.DEPTH_TEST: return depthEnabled;
				case gl.DEPTH_FUNC: return depthFunc;
				case gl.DEPTH_WRITEMASK: return depthMask;
				case gl.DEPTH_RANGE: return new Float32Array(depthRange);
				case gl.STENCIL_BITS: return 0;
				case gl.SUBPIXEL_BITS: return 4;
				case gl.VIEWPORT: return new Int32Array(viewport);
				case gl.SCISSOR_BOX: return new Int32Array(scissor);
				case gl.COLOR_CLEAR_VALUE: return new Float32Array(clear);
				case gl.COLOR_WRITEMASK: return colorMask.slice();
				case gl.DEPTH_CLEAR_VALUE: return depthClear;
				case gl.STENCIL_CLEAR_VALUE: return 0;
				case gl.ARRAY_BUFFER_BINDING: return expose(arrayBuffer);
				case gl.ELEMENT_ARRAY_BUFFER_BINDING: return expose(vao.elementBuffer);
				case gl.CURRENT_PROGRAM: return expose(program);
				case gl.TEXTURE_BINDING_2D: return expose(textureUnits[activeUnit]);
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
			mask |= 0;
			if (mask & ~(gl.COLOR_BUFFER_BIT | gl.STENCIL_BUFFER_BIT | gl.DEPTH_BUFFER_BIT)) return fail(gl.INVALID_VALUE);
			if (native) {
				if (!complete()) return fail(gl.INVALID_FRAMEBUFFER_OPERATION);
				mask &= gl.COLOR_BUFFER_BIT | (depthAvailable() ? gl.DEPTH_BUFFER_BIT : 0);
				const extent = extentOfTarget();
				if (!mask || !extent.width || !extent.height) return;
				if (boundFramebuffer && mask & gl.COLOR_BUFFER_BIT) boundFramebuffer.color.sprite = 0;
				if (!boundFramebuffer && !available || !native.clear(mask, clear, depthClear, depthMask, colorMask, scissorEnabled ? scissor : null, boundFramebuffer)) return fail(gl.INVALID_OPERATION);
				if (!boundFramebuffer && mask & gl.COLOR_BUFFER_BIT) markDirty();
				return;
			}
			if (webgl2) webgl2.clearSoftwareTargets(mask, depthClear, depthMask);
			if ((mask & gl.COLOR_BUFFER_BIT) === 0) return;
			const extent = size();
			markDirty();
			const pixel = [
				0,
				1,
				2,
				3
			].map(function(channel) {
				return Math.max(0, Math.min(255, Math.round(clear[channel] * 255)));
			});
			const left = scissorEnabled ? Math.max(0, scissor[0]) : 0;
			const bottom = scissorEnabled ? Math.max(0, scissor[1]) : 0;
			const right = scissorEnabled ? Math.min(extent.width, scissor[0] + scissor[2]) : extent.width;
			const top = scissorEnabled ? Math.min(extent.height, scissor[1] + scissor[3]) : extent.height;
			for (let y = bottom; y < top; y++) for (let x = left; x < right; x++) {
				const offset = (y * extent.width + x) * 4;
				if (colorMask[0]) buffer[offset] = pixel[0];
				if (colorMask[1]) buffer[offset + 1] = pixel[1];
				if (colorMask[2]) buffer[offset + 2] = pixel[2];
				if (colorMask[3]) buffer[offset + 3] = pixel[3];
			}
		};
		gl.readPixels = function(x, y, width, height, format, type, pixels) {
			if (!complete()) return fail(gl.INVALID_FRAMEBUFFER_OPERATION);
			const extent = extentOfTarget();
			if (format !== gl.RGBA || type !== gl.UNSIGNED_BYTE || !pixels) {
				fail(gl.INVALID_ENUM);
				return;
			}
			x |= 0;
			y |= 0;
			width |= 0;
			height |= 0;
			if (width < 0 || height < 0) return fail(gl.INVALID_VALUE);
			if (x < 0 || y < 0 || x + width > extent.width || y + height > extent.height || !(pixels instanceof Uint8Array) || pixels.length < width * height * 4) return fail(gl.INVALID_OPERATION);
			if (!width || !height) return;
			if (native) {
				const bytes = (boundFramebuffer || available) && native.read(boundFramebuffer, [
					x,
					y,
					width,
					height
				]);
				if (!bytes || bytes.byteLength !== width * height * 4) return fail(gl.INVALID_OPERATION);
				pixels.set(bytes);
				return;
			}
			for (let row = 0; row < height; row += 1) {
				const src = ((y + row) * extent.width + x) * 4;
				pixels.set(buffer.subarray(src, src + width * 4), row * width * 4);
			}
		};
		gl.createShader = function(type) {
			if (type !== gl.VERTEX_SHADER && type !== gl.FRAGMENT_SHADER) {
				fail(gl.INVALID_ENUM);
				return null;
			}
			return expose({
				__kind: "shader",
				type,
				source: "",
				log: "",
				compiled: null,
				lowered: null,
				deleteStatus: false
			});
		};
		gl.shaderSource = function(shader, source) {
			shader = lookup(shader);
			if (shader && shader.__kind === "shader") shader.source = String(source == null ? "" : source);
		};
		gl.compileShader = function(shader) {
			shader = lookup(shader);
			if (!shader || shader.__kind !== "shader") {
				fail(gl.INVALID_VALUE);
				return;
			}
			const stage = shader.type === gl.VERTEX_SHADER ? "vertex" : "fragment";
			const lowered = version2 ? __container_webgl_lower_glsl300(stage, shader.source, !!native) : null;
			const source = lowered ? lowered.source : shader.source;
			shader.compiled = lowered?.error ? {
				ok: false,
				log: lowered.error
			} : native ? native.compile(stage, source, !!lowered?.es300) : __container_webgl_compile_shader(stage, source);
			shader.lowered = lowered;
			shader.log = shader.compiled.log || "";
		};
		gl.getShaderParameter = function(shader, name) {
			shader = lookup(shader);
			if (!shader || shader.__kind !== "shader") return null;
			if (name === gl.COMPILE_STATUS) return !!(shader.compiled && shader.compiled.ok);
			if (name === gl.DELETE_STATUS) return !!shader.deleteStatus;
			if (name === gl.SHADER_TYPE) return shader.type;
			return null;
		};
		gl.getShaderInfoLog = function(shader) {
			return lookup(shader)?.log || "";
		};
		gl.getShaderSource = function(shader) {
			return lookup(shader)?.source || "";
		};
		gl.createProgram = function() {
			return expose({
				__kind: "program",
				shaders: [],
				attribBindings: Object.create(null),
				linked: null,
				uniformBlocks: null,
				log: "",
				uniforms: Object.create(null),
				deleteStatus: false,
				validateStatus: false
			});
		};
		gl.attachShader = function(prog, shader) {
			prog = lookup(prog);
			shader = lookup(shader);
			if (!prog || prog.__kind !== "program" || !shader || shader.__kind !== "shader") {
				fail(gl.INVALID_VALUE);
				return;
			}
			for (let i = 0; i < prog.shaders.length; i++) {
				if (prog.shaders[i] === shader) return fail(gl.INVALID_OPERATION);
			}
			if (native) __container_canvas_intrinsics.append(prog.shaders, shader);
			else prog.shaders.push(shader);
		};
		gl.detachShader = function(prog, shader) {
			prog = lookup(prog);
			shader = lookup(shader);
			if (prog?.__kind !== "program" || shader?.__kind !== "shader") return fail(gl.INVALID_VALUE);
			const list = prog.shaders;
			let i = 0;
			while (i < list.length && list[i] !== shader) i++;
			if (i === list.length) return fail(gl.INVALID_OPERATION);
			for (; i + 1 < list.length; i++) list[i] = list[i + 1];
			list.length--;
		};
		gl.bindAttribLocation = function(prog, index, name) {
			prog = lookup(prog);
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
			prog = lookup(prog);
			if (!prog || prog.__kind !== "program") {
				fail(gl.INVALID_VALUE);
				return;
			}
			if (handles && prog.deleteStatus) return fail(gl.INVALID_OPERATION);
			if (native && prog.linked) native.remove(prog.linked.id);
			prog.uniformBlocks = null;
			let vertex = null;
			let fragment = null;
			let vertexCount = 0;
			let fragmentCount = 0;
			for (let index = 0; index < prog.shaders.length; index += 1) {
				const shader = prog.shaders[index];
				if (!shader.compiled) continue;
				if (shader.type === gl.VERTEX_SHADER) {
					vertexCount += 1;
					vertex = shader;
				}
				if (shader.type === gl.FRAGMENT_SHADER) {
					fragmentCount += 1;
					fragment = shader;
				}
			}
			if (vertexCount !== 1 || fragmentCount !== 1) {
				prog.linked = null;
				prog.uniforms = Object.create(null);
				prog.log = "program needs one compiled vertex shader and one compiled fragment shader";
				return;
			}
			const layout = version2 ? __container_webgl2_layout(vertex.lowered, fragment.lowered, prog.attribBindings) : null;
			const bindings = layout ? layout.bindings : prog.attribBindings;
			const linked = layout?.log ? {
				ok: false,
				log: layout.log
			} : native ? native.link(vertex.compiled, fragment.compiled, bindings) : __container_webgl_link_shaders(vertex.compiled, fragment.compiled, bindings);
			prog.log = linked.log || "";
			if (!linked.ok) {
				prog.linked = null;
				prog.uniforms = Object.create(null);
				return;
			}
			prog.linked = linked;
			if (version2) prog.uniformBlocks = layout.blocks;
			prog.uniforms = Object.create(null);
			for (let index = 0; index < linked.uniforms.length; index += 1) {
				const uniform = linked.uniforms[index];
				const count = uniform.size || 1;
				const data = defaultUniform(uniform.type, count);
				prog.uniforms[uniform.name] = {
					type: uniform.type,
					data,
					width: data.length / count,
					unit: 0
				};
			}
		};
		gl.getProgramParameter = function(prog, name) {
			prog = lookup(prog);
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
			return lookup(prog)?.log || "";
		};
		gl.getActiveAttrib = function(prog, index) {
			prog = lookup(prog);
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
			prog = lookup(prog);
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
				name: uniform.size > 1 ? uniform.name + "[0]" : uniform.name,
				size: uniform.size || 1,
				type: glslEnum(uniform.type)
			};
		};
		gl.getAttribLocation = function(prog, name) {
			prog = lookup(prog);
			if (!prog || !prog.linked) return -1;
			for (let index = 0; index < prog.linked.attributes.length; index += 1) {
				if (prog.linked.attributes[index].name === name) return prog.linked.attributes[index].location;
			}
			return -1;
		};
		gl.getUniformLocation = function(prog, name) {
			prog = lookup(prog);
			if (!prog || prog.__kind !== "program" || !prog.linked) {
				fail(gl.INVALID_OPERATION);
				return null;
			}
			const key = String(name == null ? "" : name);
			const match = native && /\[(\d+)\]$/.exec(key);
			const base = match ? key.slice(0, match.index) : key.replace(/\[0\]$/, "");
			const slot = prog.uniforms[base];
			if (!slot || webgl2 && webgl2.hiddenUniform(prog, base)) return null;
			if (!handles) return {
				__program: prog,
				__name: base
			};
			const offset = match ? Number(match[1]) : 0;
			if (offset * slot.width >= slot.data.length) return null;
			return expose({
				__kind: "uniform-location",
				__program: prog,
				__name: base,
				offset,
				linked: prog.linked
			});
		};
		gl.getUniform = function(prog, location) {
			prog = lookup(prog);
			location = lookup(location);
			if (handles && location?.linked !== prog?.linked) {
				fail(gl.INVALID_OPERATION);
				return null;
			}
			if (!prog || !prog.linked || !location || location.__program !== prog) {
				fail(gl.INVALID_OPERATION);
				return null;
			}
			const slot = prog.uniforms[location.__name];
			if (!slot) {
				fail(gl.INVALID_OPERATION);
				return null;
			}
			if (native && slot.type !== "sampler2D") {
				const start = location.offset * slot.width;
				if (slot.type === "bool") return !!slot.data[start];
				return slot.width === 1 ? slot.data[start] : new Float32Array(slot.data.slice(start, start + slot.width));
			}
			if (slot.type === "sampler2D" || slot.type === "int" || slot.type === "float") return slot.type === "sampler2D" ? slot.unit : slot.data[0];
			return new Float32Array(slot.data);
		};
		gl.useProgram = function(next) {
			if (handles && next != null) {
				next = lookup(next);
				if (!next || next.deleteStatus) return fail(gl.INVALID_OPERATION);
			}
			if (next && (next.__kind !== "program" || !next.linked)) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			program = next || null;
		};
		gl.validateProgram = function(prog) {
			prog = lookup(prog);
			if (prog) prog.validateStatus = !!prog.linked;
		};
		gl.deleteShader = function(shader) {
			shader = lookup(shader);
			if (shader) shader.deleteStatus = true;
		};
		gl.deleteProgram = function(prog) {
			if (prog == null) return;
			prog = lookup(prog);
			if (handles && prog?.__kind !== "program") return fail(gl.INVALID_OPERATION);
			if (native && prog.linked && !prog.deleteStatus) native.remove(prog.linked.id);
			if (prog) prog.deleteStatus = true;
			if (program === prog) program = null;
		};
		gl.createBuffer = function() {
			return expose({
				__kind: "buffer",
				id: nextBufferId++,
				version: 0,
				data: null,
				deleted: false
			});
		};
		gl.createTexture = function() {
			return expose({
				__kind: "texture",
				id: nextTextureId++,
				allocVersion: 0,
				dataVersion: 0,
				sprite: 0,
				deleted: false,
				resident: false,
				format: 0,
				type: gl.UNSIGNED_BYTE,
				width: 0,
				height: 0,
				data: null,
				minFilter: gl.NEAREST_MIPMAP_LINEAR,
				magFilter: gl.LINEAR,
				wrapS: gl.REPEAT,
				wrapT: gl.REPEAT,
				mipmap: false
			});
		};
		if (!native) gl.createFramebuffer = () => expose({ __kind: "framebuffer" });
		if (!native) gl.createRenderbuffer = () => expose({ __kind: "renderbuffer" });
		gl.bindBuffer = function(target, buf) {
			if (buf != null) {
				buf = lookup(buf);
				if (buf?.__kind !== "buffer" || buf.deleted) return fail(gl.INVALID_OPERATION);
			}
			if (target === gl.ARRAY_BUFFER) arrayBuffer = buf || null;
			else if (target === gl.ELEMENT_ARRAY_BUFFER) vao.elementBuffer = buf || null;
			else if (webgl2 && target === gl.UNIFORM_BUFFER) webgl2.uniformTarget = buf || null;
			else fail(gl.INVALID_ENUM);
		};
		gl.bindTexture = function(target, texture) {
			if (handles && texture != null) {
				texture = lookup(texture);
				if (!texture || texture.deleted) return fail(gl.INVALID_OPERATION);
			}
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
		if (!native) gl.bindFramebuffer = function(target, framebuffer) {
			if (target !== gl.FRAMEBUFFER) {
				fail(gl.INVALID_ENUM);
				return;
			}
			const value = lookup(framebuffer);
			if (framebuffer != null && value?.__kind !== "framebuffer") return fail(gl.INVALID_OPERATION);
			boundFramebuffer = value || null;
		};
		if (!native) gl.bindRenderbuffer = function() {};
		function boundBuffer(target) {
			if (target === gl.ARRAY_BUFFER) return arrayBuffer;
			if (target === gl.ELEMENT_ARRAY_BUFFER) return vao.elementBuffer;
			if (webgl2 && target === gl.UNIFORM_BUFFER) return webgl2.uniformTarget;
			fail(gl.INVALID_ENUM);
			return null;
		}
		gl.bufferData = function(target, data, usage) {
			const buf = boundBuffer(target);
			if (!buf) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			if (usage !== gl.STATIC_DRAW && usage !== gl.DYNAMIC_DRAW && usage !== gl.STREAM_DRAW && !(webgl2 && webgl2.extraUsage(usage))) {
				fail(gl.INVALID_ENUM);
				return;
			}
			if (typeof data === "number") {
				const bytes = data;
				if (!Number.isSafeInteger(bytes) || bytes < 0) {
					fail(gl.INVALID_VALUE);
					return;
				}
				if (bytes > 16777216) {
					fail(gl.OUT_OF_MEMORY);
					return;
				}
				if (native && buf.data && buf.data.byteLength === bytes) buf.data.fill(0);
				else buf.data = new Uint8Array(bytes);
				buf.version += 1;
				return;
			}
			if (native && (data instanceof ArrayBuffer || ArrayBuffer.isView(data))) {
				const src = data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
				if (src.byteLength > 16777216) {
					fail(gl.OUT_OF_MEMORY);
					return;
				}
				if (buf.data && buf.data.byteLength === src.byteLength) buf.data.set(src);
				else {
					const owned = new Uint8Array(src.byteLength);
					owned.set(src);
					buf.data = owned;
				}
				buf.version += 1;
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
			buf.version += 1;
		};
		gl.bufferSubData = function(target, offset, data) {
			const buf = boundBuffer(target);
			if (!buf || !buf.data) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			const dest = offset | 0;
			const copy = native && ArrayBuffer.isView(data) ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength) : copyBytes(data);
			if (dest < 0 || !copy || dest + copy.length > buf.data.length) {
				fail(gl.INVALID_VALUE);
				return;
			}
			if (native) buf.data.set(copy, dest);
			else for (let index = 0; index < copy.length; index += 1) buf.data[dest + index] = copy[index];
			buf.version += 1;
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
			const fromImage = arguments.length <= 6;
			const sourceFormat = fromImage ? width : format, sourceType = fromImage ? height : type;
			let sourceWidth = width | 0, sourceHeight = height | 0;
			let source = pixels, sprite = 0;
			if (fromImage) {
				const reusable = native && internalFormat === gl.RGBA && sourceFormat === gl.RGBA && sourceType === gl.UNSIGNED_BYTE && unpackAlignment === 4 && !unpackFlipY && !unpackPremultiply && (!webgl2 || webgl2.defaultRows());
				const image = imageBytes(border, reusable ? texture : null);
				if (!image) {
					fail(gl.INVALID_OPERATION);
					return;
				}
				if (reusable && image.id) {
					sprite = image.id;
					if (sprite === texture.sprite) {
						texture.mipmap = false;
						return;
					}
				}
				sourceWidth = image.width;
				sourceHeight = image.height;
				source = image.bytes;
				if (sourceFormat !== gl.RGBA) {
					fail(gl.INVALID_ENUM);
					return;
				}
			}
			if (!fromImage && (border | 0) !== 0) {
				fail(gl.INVALID_VALUE);
				return;
			}
			if (!webgl2 && internalFormat !== sourceFormat) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			if (webgl2 && !webgl2.validFormat(internalFormat, sourceFormat, sourceType)) return fail(gl.INVALID_OPERATION);
			const maxTex = native ? native.maxTextureSize : 2048;
			texture.sprite = 0;
			if (native && floatTextureEnabled && sourceType === gl.FLOAT) {
				if (fromImage || sourceFormat !== gl.RGBA) {
					fail(gl.INVALID_ENUM);
					return;
				}
				if (sourceWidth < 0 || sourceHeight < 0 || sourceWidth > maxTex || sourceHeight > maxTex || sourceWidth * sourceHeight * 16 > 16777216) {
					fail(gl.INVALID_VALUE);
					return;
				}
				if (!sourceWidth || !sourceHeight) {
					texture.width = 0;
					texture.height = 0;
					texture.resident = false;
					texture.type = gl.FLOAT;
					texture.data = null;
					texture.mipmap = false;
					texture.allocVersion += 1;
					texture.dataVersion += 1;
					return;
				}
				const byteLen = sourceWidth * sourceHeight * 16;
				if (source != null && (!(source instanceof Float32Array) || source.length < sourceWidth * sourceHeight * 4)) {
					fail(gl.INVALID_OPERATION);
					return;
				}
				const same = texture.type === gl.FLOAT && texture.width === sourceWidth && texture.height === sourceHeight && texture.data?.byteLength === byteLen;
				const dest = same ? texture.data : new Uint8Array(byteLen);
				if (source) dest.set(new Uint8Array(source.buffer, source.byteOffset, byteLen));
				else if (same) dest.fill(0);
				texture.width = sourceWidth;
				texture.height = sourceHeight;
				texture.resident = false;
				texture.type = gl.FLOAT;
				texture.data = dest;
				texture.mipmap = false;
				if (!same) texture.allocVersion += 1;
				texture.dataVersion += 1;
				return;
			}
			if (!webgl2 && sourceType !== gl.UNSIGNED_BYTE) {
				fail(gl.INVALID_ENUM);
				return;
			}
			if (sourceWidth < 0 || sourceHeight < 0 || sourceWidth > maxTex || sourceHeight > maxTex || sourceWidth * sourceHeight > 4194304) {
				fail(gl.INVALID_VALUE);
				return;
			}
			if (!sourceWidth || !sourceHeight) {
				texture.width = 0;
				texture.height = 0;
				texture.resident = false;
				texture.type = gl.UNSIGNED_BYTE;
				texture.data = null;
				texture.mipmap = false;
				texture.allocVersion += 1;
				texture.dataVersion += 1;
				return;
			}
			const bytes = source == null ? null : fromImage ? source : webgl2 ? webgl2.viewBytes(source) : copyBytes(source);
			if (source != null && !bytes) return fail(gl.INVALID_OPERATION);
			const uploaded = webgl2 ? webgl2.unpack(sourceFormat, sourceType, sourceWidth, sourceHeight, bytes, unpackAlignment, unpackFlipY, unpackPremultiply, fromImage) : uploadTexture(sourceFormat, sourceWidth, sourceHeight, bytes);
			if (!uploaded) return;
			const same = texture.type === gl.UNSIGNED_BYTE && texture.width === sourceWidth && texture.height === sourceHeight && (texture.resident || texture.data?.byteLength === uploaded.byteLength);
			texture.width = sourceWidth;
			texture.height = sourceHeight;
			texture.type = gl.UNSIGNED_BYTE;
			texture.resident = false;
			texture.format = webgl2 ? gl.RGBA : sourceFormat;
			texture.data = uploaded;
			texture.sprite = sprite;
			texture.mipmap = false;
			if (!same) texture.allocVersion += 1;
			texture.dataVersion += 1;
		};
		function imageBytes(source, previous = null) {
			if (!source) return null;
			if (typeof __container_offscreen_image_bytes === "function") {
				const image = __container_offscreen_image_bytes(source);
				if (image !== undefined) return image;
			}
			if (source.data && source.width > 0 && source.height > 0) {
				const bytes = copyBytes(source.data);
				if (!bytes) return null;
				return {
					width: source.width | 0,
					height: source.height | 0,
					bytes,
					id: 0
				};
			}
			const bitmap = source.__containerBitmap;
			return bitmap && typeof __container_sprite_snapshot === "function" ? __container_sprite_snapshot(bitmap, previous, copyBytes) : null;
		}
		gl.texSubImage2D = function(target, level, xoffset, yoffset, width, height, format, type, pixels) {
			if (!native && !webgl2) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			if (target !== gl.TEXTURE_2D) {
				fail(gl.INVALID_ENUM);
				return;
			}
			const texture = textureUnits[activeUnit];
			if (!texture || !texture.data && !texture.resident) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			if ((level | 0) !== 0) {
				fail(gl.INVALID_VALUE);
				return;
			}
			if (webgl2 && arguments.length === 7) {
				const image = imageBytes(format);
				if (!image) return fail(gl.INVALID_OPERATION);
				format = width;
				type = height;
				width = image.width;
				height = image.height;
				pixels = image.bytes;
			}
			const x = xoffset | 0, y = yoffset | 0, w = width | 0, h = height | 0;
			if (x < 0 || y < 0 || w < 0 || h < 0 || x + w > texture.width || y + h > texture.height) {
				fail(gl.INVALID_VALUE);
				return;
			}
			if (!webgl2 && format !== gl.RGBA) {
				fail(gl.INVALID_ENUM);
				return;
			}
			if (type === gl.FLOAT) {
				if (!floatTextureEnabled || texture.type !== gl.FLOAT) {
					fail(gl.INVALID_OPERATION);
					return;
				}
				if (!w || !h) return;
				if (!(pixels instanceof Float32Array) || pixels.length < w * h * 4) {
					fail(gl.INVALID_OPERATION);
					return;
				}
				const src = new Uint8Array(pixels.buffer, pixels.byteOffset, w * h * 16);
				if (x === 0 && w === texture.width) texture.data.set(src, y * texture.width * 16);
				else for (let row = 0; row < h; row++) texture.data.set(src.subarray(row * w * 16, (row + 1) * w * 16), ((y + row) * texture.width + x) * 16);
				texture.dataVersion += 1;
				return;
			}
			if (!webgl2 && type !== gl.UNSIGNED_BYTE || texture.type !== gl.UNSIGNED_BYTE) {
				fail(gl.INVALID_OPERATION);
				return;
			}
			if (!w || !h) return;
			const bytes = webgl2 ? webgl2.viewBytes(pixels) : copyBytes(pixels);
			if (!bytes) return fail(gl.INVALID_OPERATION);
			const uploaded = webgl2 ? webgl2.unpack(format, type, w, h, bytes, unpackAlignment, unpackFlipY, unpackPremultiply, arguments.length === 7) : uploadTexture(format, w, h, bytes);
			if (!uploaded) return;
			texture.sprite = 0;
			if (targets && targets.uploaded(texture)) {
				if (!targets.patch(texture, x, y, w, h, uploaded)) fail(gl.INVALID_OPERATION);
				return;
			}
			if (x === 0 && w === texture.width) texture.data.set(uploaded, y * texture.width * 4);
			else for (let row = 0; row < h; row++) texture.data.set(uploaded.subarray(row * w * 4, (row + 1) * w * 4), ((y + row) * texture.width + x) * 4);
			texture.dataVersion += 1;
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
			if (!texture || !texture.data && !texture.resident) {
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
		gl.depthRange = function(near, far) {
			near = finite(near);
			far = finite(far);
			if (near > far) return fail(gl.INVALID_OPERATION);
			depthRange = [Math.min(1, Math.max(0, near)), Math.min(1, Math.max(0, far))];
		};
		gl.depthFunc = function(mode) {
			if (!Number.isInteger(mode) || mode < gl.NEVER || mode > gl.ALWAYS) return fail(gl.INVALID_ENUM);
			depthFunc = mode;
		};
		gl.depthMask = function(value) {
			depthMask = !!value;
		};
		gl.clearDepth = function(value) {
			depthClear = Math.max(0, Math.min(1, finite(value)));
		};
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
			vao.attribs[index | 0].enabled = true;
		};
		gl.disableVertexAttribArray = function(index) {
			if ((index | 0) < 0 || (index | 0) >= 16) {
				fail(gl.INVALID_VALUE);
				return;
			}
			vao.attribs[index | 0].enabled = false;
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
			const attrib = vao.attribs[index | 0];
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
			const current = vao.attribs[index | 0].value;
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
		function uploadUniform(location, type, width, data) {
			if (location == null) return;
			const count = native ? data?.length : width;
			if (!count || count % width || count > 2048) return fail(gl.INVALID_VALUE);
			const value = numbers(data, count);
			if (!value) return fail(gl.INVALID_VALUE);
			setUniform(location, type, value);
		}
		gl.uniform1fv = (loc, data) => uploadUniform(loc, "float", 1, data);
		gl.uniform2fv = (loc, data) => uploadUniform(loc, "vec2", 2, data);
		gl.uniform3fv = (loc, data) => uploadUniform(loc, "vec3", 3, data);
		gl.uniform4fv = (loc, data) => uploadUniform(loc, "vec4", 4, data);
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
		function matrix(loc, transpose, data, n) {
			if (!native && n !== 4) {
				if (loc) fail(gl.INVALID_OPERATION);
				return;
			}
			if (transpose) return fail(gl.INVALID_VALUE);
			uploadUniform(loc, "mat" + n, n * n, data);
		}
		gl.uniformMatrix2fv = (loc, transpose, data) => matrix(loc, transpose, data, 2);
		gl.uniformMatrix3fv = (loc, transpose, data) => matrix(loc, transpose, data, 3);
		gl.uniformMatrix4fv = (loc, transpose, data) => matrix(loc, transpose, data, 4);
		gl.drawArrays = function(mode, first, count) {
			if ((first | 0) < 0 || (count | 0) < 0) {
				fail(gl.INVALID_VALUE);
				return;
			}
			paint(mode, first | 0, count | 0, null);
		};
		function elements(mode, count, type, offset, instances) {
			if ((count | 0) < 0 || (offset | 0) < 0) {
				fail(gl.INVALID_VALUE);
				return;
			}
			if (type !== gl.UNSIGNED_SHORT && type !== gl.UNSIGNED_BYTE && !(version2 && type === gl.UNSIGNED_INT)) {
				fail(gl.INVALID_ENUM);
				return;
			}
			const elementBuffer = vao.elementBuffer;
			if (!elementBuffer?.data || (offset | 0) % (type === gl.UNSIGNED_INT ? 4 : type === gl.UNSIGNED_SHORT ? 2 : 1)) return fail(gl.INVALID_OPERATION);
			paint(mode, 0, count | 0, {
				buffer: elementBuffer,
				data: elementBuffer.data,
				type,
				offset: offset | 0
			}, instances);
		}
		gl.drawElements = (mode, count, type, offset) => elements(mode, count, type, offset);
		gl.finish = function() {
			if (native) native.finish();
		};
		gl.flush = function() {
			if (native) native.flush();
		};
		if (!native) gl.checkFramebufferStatus = function(target) {
			if (target !== gl.FRAMEBUFFER) {
				fail(gl.INVALID_ENUM);
				return 0;
			}
			if (!boundFramebuffer) return gl.FRAMEBUFFER_COMPLETE;
			return gl.FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT;
		};
		gl.deleteBuffer = function(handle) {
			const value = lookup(handle);
			if (!handles || !handle) return;
			if (value?.__kind !== "buffer") return fail(gl.INVALID_OPERATION);
			if (value.deleted) return;
			if (arrayBuffer === value) arrayBuffer = null;
			if (vao.elementBuffer === value) vao.elementBuffer = null;
			for (let i = 0; i < vao.attribs.length; i++) if (vao.attribs[i].buffer === value) vao.attribs[i].buffer = null;
			if (webgl2) webgl2.unbindUniform(value);
			if (native) native.deleteBuffer(value.id);
			value.deleted = true;
			value.data = null;
		};
		gl.deleteTexture = function(handle) {
			const value = lookup(handle);
			if (!handles || !handle) return;
			if (value?.__kind !== "texture") return fail(gl.INVALID_OPERATION);
			for (let i = 0; i < textureUnits.length; i++) if (textureUnits[i] === value) textureUnits[i] = null;
			if (value.deleted) return;
			if (boundFramebuffer && boundFramebuffer.color === value) {
				boundFramebuffer.color = null;
				boundFramebuffer.ready = false;
			}
			if (native) native.deleteTexture(value.id);
			value.deleted = true;
			value.data = null;
		};
		if (!native) gl.deleteFramebuffer = function(framebuffer) {
			if (boundFramebuffer === lookup(framebuffer)) boundFramebuffer = null;
		};
		if (!native) gl.deleteRenderbuffer = function() {};
		gl.isBuffer = function(value) {
			const v = lookup(value);
			return v?.__kind === "buffer" && !v.deleted;
		};
		gl.isTexture = function(value) {
			const v = lookup(value);
			return v?.__kind === "texture" && !v.deleted;
		};
		gl.isShader = function(value) {
			return lookup(value)?.__kind === "shader";
		};
		gl.isProgram = function(value) {
			const v = lookup(value);
			return v?.__kind === "program" && (!handles || !v.deleteStatus);
		};
		if (!native) gl.isFramebuffer = function(value) {
			return lookup(value)?.__kind === "framebuffer";
		};
		if (!native) gl.isRenderbuffer = function(value) {
			return lookup(value)?.__kind === "renderbuffer";
		};
		const webgl2 = version2 && __container_install_webgl2(gl, attributes, {
			native: !!native,
			fail,
			expose,
			lookup,
			copyBytes,
			angle,
			vertexArray,
			defaultVAO,
			currentVAO() {
				return vao;
			},
			bindVAO(next) {
				vao = next;
			}
		});
		return gl;
	}
