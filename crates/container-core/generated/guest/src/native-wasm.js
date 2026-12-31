
	const __container_wasm_asset = globalThis.__container_native_wasm_asset;
	delete globalThis.__container_native_wasm_asset;
	const __container_try_native_wasm = (function() {
		const open = globalThis.__container_native_wasm;
		if (typeof open !== "function") return null;
		delete globalThis.__container_native_wasm;
		const maxArgs = open.maxArgs;
		function eligible(info) {
			if (!Number.isSafeInteger(maxArgs) || maxArgs < 0) return false;
			if (info.imports.length || info.start != null || info.exports.length > 256) return false;
			if (info.tables.some(function(t) {
				return t.min > 1e5;
			})) return false;
			const limits = info.memories[0];
			if (limits && (limits.min !== limits.max || limits.min > 128)) return false;
			for (const item of info.exports) {
				if (item.kind === "memory") continue;
				if (item.kind === "global") {
					const g = info.globals[item.index];
					if (g.mutable || g.type !== 127 || g.init.op !== "const") return false;
				} else if (item.kind === "function") {
					const type = info.types[info.funcTypes[item.index]];
					if (type.params.length > maxArgs || type.results.length > 1 || type.params.includes(126) || type.results.includes(126)) return false;
				} else return false;
			}
			return true;
		}
		function wrap(api, invoke, index, arity, memory) {
			return function() {
				const args = [];
				for (let i = 0; i < arity; i++) args.push(Number(arguments[i]));
				const result = invoke(index, args, memory);
				if (result === null) throw new api.RuntimeError("native WebAssembly trap or execution limit exceeded");
				return result;
			};
		}
		return function(api, source, imports) {
			if (!(source instanceof ArrayBuffer || ArrayBuffer.isView(source)) || source.byteLength > 4 * 1024 * 1024) return null;
			const binary = source instanceof ArrayBuffer ? source : source.buffer.slice(source.byteOffset, source.byteOffset + source.byteLength);
			const module = new api.Module(binary);
			const info = module.__module;
			function fallback() {
				return {
					module,
					instance: new api.Instance(module, imports)
				};
			}
			if (!eligible(info)) return fallback();
			const limits = info.memories[0];
			const memory = info.exports.some(function(item) {
				return item.kind === "memory";
			}) ? new api.Memory({
				initial: limits.min,
				maximum: limits.max
			}) : null;
			const buffer = memory ? memory.buffer : new ArrayBuffer(0);
			const invoke = open(binary, buffer);
			if (!invoke) return fallback();
			const exports = Object.create(null);
			const functions = [];
			for (let i = 0; i < info.exports.length; i++) {
				const item = info.exports[i];
				if (item.kind === "memory") exports[item.name] = memory;
				else if (item.kind === "global") exports[item.name] = new api.Global({ value: "i32" }, info.globals[item.index].init.value);
				else {
					const type = info.types[info.funcTypes[item.index]];
					if (!functions[item.index]) functions[item.index] = wrap(api, invoke, i, type.params.length, buffer);
					exports[item.name] = functions[item.index];
				}
			}
			const instance = Object.create(api.Instance.prototype);
			Object.defineProperty(instance, "exports", {
				value: exports,
				enumerable: true
			});
			Object.defineProperty(instance, "nativeBackend", { value: invoke.nativeBackend || "jsc" });
			return {
				module,
				instance
			};
		};
	})();
