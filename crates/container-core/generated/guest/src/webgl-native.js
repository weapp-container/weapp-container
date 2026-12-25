
	const __container_native_webgl = globalThis.__container_host_webgl;
	const __container_native_encode = globalThis.__container_host_encode;
	delete globalThis.__container_host_webgl;
	delete globalThis.__container_host_encode;
	const __container_open_native_gl = (function() {
		const Bytes = Uint8Array;
		const parse = JSON.parse;
		const MapCtor = WeakMap;
		const NativeMap = Map;
		const get = Function.call.bind(WeakMap.prototype.get);
		const set = Function.call.bind(WeakMap.prototype.set);
		const mapGet = Function.call.bind(Map.prototype.get);
		const mapSet = Function.call.bind(Map.prototype.set);
		const mapDelete = Function.call.bind(Map.prototype.delete);
		const min = Math.min, max = Math.max;
		const black = {
			id: 0,
			allocVersion: 1,
			dataVersion: 1,
			type: 5121,
			width: 1,
			height: 1,
			data: new Bytes([
				0,
				0,
				0,
				255
			]),
			minFilter: 9728,
			magFilter: 9728,
			wrapS: 33071,
			wrapT: 33071
		};
		return function(presentation, premultiplied) {
			const size = presentation.size;
			const host = __container_native_webgl(presentation.context, presentation.layer, !!premultiplied);
			if (!host) return null;
			const invoke = host.invoke;
			const push = __container_canvas_intrinsics.append;
			const handles = new MapCtor(), records = new MapCtor();
			const sources = new MapCtor();
			const uploadedBuffers = new NativeMap();
			const uploadedTextures = new NativeMap();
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
			function compile(stage, source) {
				try {
					const prepared = __webgl_preprocess(source);
					if (prepared.error) return {
						ok: false,
						log: prepared.error
					};
					const compiled = parse(invoke(__receiver_snapshot_json({
						op: "compile",
						vertex: stage === "vertex",
						source: prepared.text
					}), []));
					if (compiled.ok) set(sources, compiled, prepared.text);
					return compiled;
				} catch (error) {
					return {
						ok: false,
						log: error?.message || "GLSL compilation failed"
					};
				}
			}
			function link(vertex, fragment, bindings) {
				if (!vertex.ok || !fragment.ok) return {
					ok: false,
					log: "Cannot link an uncompiled shader"
				};
				return parse(invoke(__receiver_snapshot_json({
					op: "link",
					vertex: get(sources, vertex),
					fragment: get(sources, fragment),
					bindings
				}), []));
			}
			function draw(state, instances) {
				const buffers = [];
				const pendingBuffers = [];
				const pendingTextures = [];
				function upload(bytes) {
					const raw = bytes.buffer;
					for (let i = 0; i < buffers.length; i++) if (buffers[i] === raw) return i;
					push(buffers, raw);
					return buffers.length - 1;
				}
				function bufferRef(buf) {
					if (!buf?.data || !buf.id || !buf.version) return null;
					if (mapGet(uploadedBuffers, buf.id) === buf.version) {
						return {
							id: buf.id,
							version: buf.version,
							upload: null
						};
					}
					const slot = upload(buf.data);
					push(pendingBuffers, [buf.id, buf.version]);
					return {
						id: buf.id,
						version: buf.version,
						upload: slot
					};
				}
				const attributes = [], uniforms = [], textures = [];
				for (let i = 0; i < state.linked.attributes.length; i++) {
					const input = state.linked.attributes[i];
					const a = state.attribs[input.location];
					let ref = null;
					if (a.enabled) {
						ref = bufferRef(a.buffer);
						if (!ref) return false;
					}
					push(attributes, {
						name: input.name,
						location: input.location,
						buffer: ref,
						size: a.size,
						type: a.type,
						normalized: a.normalized,
						stride: a.stride,
						offset: a.offset,
						divisor: a.divisor || 0,
						value: a.value
					});
				}
				let units = 0;
				for (let i = 0; i < state.linked.uniforms.length; i++) {
					const input = state.linked.uniforms[i];
					const { data, unit } = state.uniforms[input.name];
					push(uniforms, {
						name: input.name,
						type: input.type,
						data,
						unit
					});
					if (input.type !== "sampler2D" || units & 1 << unit) continue;
					units |= 1 << unit;
					const bound = state.textures[unit];
					const isFloat = bound?.type === 5126;
					const complete = __webgl_texture_complete(bound) && (!isFloat || bound.minFilter === 9728 && bound.magFilter === 9728);
					const texture = complete ? bound : black;
					const floatTex = texture.type === 5126;
					const cached = mapGet(uploadedTextures, texture.id);
					const ready = cached && cached.allocVersion === texture.allocVersion && cached.dataVersion === texture.dataVersion;
					let uploadSlot = null;
					if (!ready) {
						uploadSlot = upload(texture.data);
						push(pendingTextures, [
							texture.id,
							texture.allocVersion,
							texture.dataVersion
						]);
					}
					push(textures, {
						unit,
						id: texture.id,
						allocVersion: texture.allocVersion,
						dataVersion: texture.dataVersion,
						upload: uploadSlot,
						float: floatTex,
						width: texture.width,
						height: texture.height,
						min: floatTex ? 9728 : 9728 + (texture.minFilter & 1),
						mag: floatTex ? 9728 : texture.magFilter,
						wrapS: texture.wrapS,
						wrapT: texture.wrapT
					});
				}
				const index = state.indices;
				let indexRef = null;
				if (index) {
					const ref = bufferRef(index.buffer);
					if (!ref) return false;
					indexRef = {
						buffer: ref,
						offset: index.offset,
						type: index.type
					};
				}
				const ok = invoke(__receiver_snapshot_json({
					op: "draw",
					program: state.linked.id,
					depthRange: state.depthRange,
					mode: state.mode,
					first: state.first,
					count: state.count,
					instances,
					indices: indexRef,
					viewport: state.viewport,
					scissor: state.scissorEnabled ? state.scissor : null,
					colorMask: state.colorMask,
					depthFunc: state.depthFunc,
					depthMask: state.depthMask,
					cullFace: state.cullEnabled ? state.cullFace : null,
					frontFace: state.frontFace,
					blend: state.blendEnabled ? [
						state.blendSrcRgb,
						state.blendDstRgb,
						state.blendSrcA,
						state.blendDstA
					] : null,
					attributes,
					uniforms,
					textures
				}), buffers);
				if (ok) {
					for (let i = 0; i < pendingBuffers.length; i++) mapSet(uploadedBuffers, pendingBuffers[i][0], pendingBuffers[i][1]);
					for (let i = 0; i < pendingTextures.length; i++) {
						mapSet(uploadedTextures, pendingTextures[i][0], {
							allocVersion: pendingTextures[i][1],
							dataVersion: pendingTextures[i][2]
						});
					}
				}
				return ok;
			}
			return {
				renderer: host.renderer,
				layer: host.layer,
				maxVertexTextureImageUnits: host.maxVertexTextureImageUnits | 0,
				maxTextureSize: host.maxTextureSize | 0 || 2048,
				expose,
				compile,
				link,
				draw,
				remove(program) {
					invoke(__receiver_snapshot_json({
						op: "delete",
						program
					}), []);
				},
				deleteBuffer(id) {
					mapDelete(uploadedBuffers, id);
					invoke(__receiver_snapshot_json({
						op: "deletebuffer",
						id
					}), []);
				},
				deleteTexture(id) {
					mapDelete(uploadedTextures, id);
					invoke(__receiver_snapshot_json({
						op: "deletetexture",
						id
					}), []);
				},
				finish() {
					invoke("{\"op\":\"finish\"}", []);
				},
				flush() {
					invoke("{\"op\":\"flush\"}", []);
				},
				lookup(handle) {
					return get(records, handle);
				},
				width() {
					return max(0, min(2048, size.width | 0));
				},
				height() {
					return max(0, min(2048, size.height | 0));
				},
				resize(width, height) {
					return invoke(__receiver_snapshot_json({
						op: "resize",
						width,
						height
					}), []);
				},
				clear(mask, color, depth, depthMask, colorMask, scissor) {
					return invoke(__receiver_snapshot_json({
						op: "clear",
						mask,
						color,
						depth,
						depthMask,
						colorMask,
						scissor
					}), []);
				},
				read() {
					const bytes = invoke("{\"op\":\"read\"}", []);
					return bytes ? new Bytes(bytes) : null;
				}
			};
		};
	})();
