
	function __preview_cache_install() {
		const request = wx.request, scheduler = __container_turn_scheduler;
		const managers = new Set(), stringify = JSON.stringify, parse = JSON.parse;
		const allowed = () => __container_capability("wx.createCacheManager") !== "unsupported" && __container_capability("wx.request") !== "unsupported";
		if (!allowed()) return;
		let weak = false;
		function pattern(value, actual) {
			if (typeof value === "function") return !!value(actual);
			if (value instanceof RegExp) {
				value.lastIndex = 0;
				return value.test(actual);
			}
			if (Array.isArray(value)) return matches(value, actual);
			return value === undefined || String(actual) === value;
		}
		function schemaMatches(schema, value) {
			const type = schema.type;
			if (type.endsWith("[]")) return Array.isArray(value) && value.every((entry) => schemaMatches({
				...schema,
				type: type.slice(0, -2)
			}, entry));
			return (type === "any" || (value === null ? "null" : typeof value) === type) && pattern(schema.value, value);
		}
		function matches(schema, data) {
			return schema.every((field) => data != null && Object.prototype.hasOwnProperty.call(data, field.name) && [].concat(field.schema).some((entry) => schemaMatches(entry, data[field.name])));
		}
		function address(url) {
			const match = /^(https?:\/\/[^/?#@]+)?(\/[^#]*)$/i.exec(url);
			return match && {
				origin: (match[1] || "").toLowerCase(),
				uri: match[2]
			};
		}
		function uriPattern(url) {
			if (url instanceof RegExp) return (uri) => pattern(url, uri);
			if (typeof url !== "string" || !url.startsWith("/")) throw new TypeError("cache rule requires a URI");
			const [path, query] = url.split("?"), segments = path.split("/"), pairs = query ? query.split("&") : [];
			return (uri) => {
				const [actual, search] = uri.split("?"), parts = actual.split("/"), values = search ? search.split("&") : [];
				return parts.length === segments.length && segments.every((part, index) => part.startsWith(":") ? !!parts[index] : part === parts[index]) && pairs.every((pair) => values.some((value) => pair.includes("=") ? pair === value : pair === value.split("=")[0]));
			};
		}
		function age(value) {
			if (!Number.isFinite(value) || value < 0 || value > 2592e6) throw new RangeError("invalid cache age");
			return value;
		}
		function fire(listener, event) {
			return scheduler.withCapturedOwner(listener.owner, () => listener.fn(event));
		}
		function setWeak(value) {
			if (value === weak) return;
			weak = value;
			for (const manager of managers) manager.notify(value ? "enterWeakNetwork" : "exitWeakNetwork");
		}
		if (typeof wx.onNetworkStatusChange === "function" && __container_capability("wx.onNetworkStatusChange") !== "unsupported") {
			wx.onNetworkStatusChange((event) => setWeak(!event.isConnected || event.networkType === "2g"));
		}
		wx.createCacheManager = function({ mode = "weakNetwork", origin = "", maxAge = 6048e5, extra } = {}) {
			if (!allowed()) throw __container_error("wx.createCacheManager", "unsupported");
			if (managers.size >= 8) throw new RangeError("cache manager limit");
			if (![
				"always",
				"none",
				"weakNetwork"
			].includes(mode) || typeof origin !== "string" || origin && !/^https?:\/\/[^/?#@]+$/i.test(origin) || extra !== undefined) throw new TypeError("unsupported cache options");
			age(maxAge);
			let manual = false, next = 0, size = 0, epoch = 0;
			const rules = new Map(), entries = new Map(), callbacks = new Map();
			const active = () => mode === "always" || (mode === "none" ? manual : weak);
			function select(evt) {
				const target = address(evt.url);
				if (!target || origin && target.origin && origin.toLowerCase() !== target.origin) return;
				const method = (evt.method || "GET").toUpperCase();
				for (const rule of rules.values()) {
					if (rule.method && rule.method !== method) continue;
					if (!rule.test(target.uri) || !matches(rule.schema, evt.data)) continue;
					if (evt.responseType === "arraybuffer" || evt.data instanceof ArrayBuffer || ArrayBuffer.isView(evt.data)) return;
					const key = stringify([
						rule.id,
						method,
						evt.url,
						evt.data,
						evt.header,
						evt.dataType,
						evt.responseType
					]);
					if (key.length <= 8192) return {
						rule,
						key
					};
				}
			}
			function remove(key) {
				const record = entries.get(key);
				if (record) {
					size -= record.text.length + key.length;
					entries.delete(key);
				}
			}
			function match(evt) {
				const selection = select(evt);
				if (!selection) return {};
				const { rule, key } = selection, found = entries.get(key);
				if (!found) return {};
				if (Date.now() - found.createTime >= rule.age) {
					remove(key);
					return {};
				}
				const data = parse(found.text);
				data.fromCache = true;
				return {
					data,
					cacheId: found.id,
					createTime: found.createTime,
					maxAge: rule.age,
					ruleId: rule.id
				};
			}
			function writer(selection) {
				const generation = epoch;
				return (result) => {
					const { rule, key } = selection;
					if (epoch !== generation || rules.get(rule.id) !== rule || !rule.age || result.statusCode < 200 || result.statusCode >= 300) return;
					for (const [key, value] of Object.entries(result.header || {})) {
						if (/^set-cookie$/i.test(key) || /^cache-control$/i.test(key) && /no-store/i.test(value)) return;
					}
					const text = stringify(result);
					if (text.length > 262144) return;
					remove(key);
					size += text.length + key.length;
					entries.set(key, {
						id: "cache-" + ++next,
						createTime: Date.now(),
						text,
						rule
					});
					while (entries.size > 128 || size > 1048576) remove(entries.keys().next().value);
				};
			}
			function addRule(input) {
				const spec = typeof input === "string" || input instanceof RegExp ? { url: input } : input;
				if (rules.size >= 128) throw new RangeError("cache rule limit");
				const id = spec.id ?? "rule-" + ++next;
				if (!id || typeof id !== "string" || rules.has(id)) throw new TypeError("invalid or duplicate cache rule id");
				const prefixed = typeof spec.url === "string" && /^(GET|POST|PUT|PATCH|DELETE) +(\/.*)$/.exec(spec.url);
				const method = spec.method || prefixed && prefixed[1];
				if (method && ![
					"GET",
					"POST",
					"PUT",
					"PATCH",
					"DELETE"
				].includes(method)) throw new TypeError("unsupported cache method");
				rules.set(id, {
					id,
					method,
					test: uriPattern(prefixed ? prefixed[2] : spec.url),
					schema: spec.dataSchema ?? [],
					age: age(spec.maxAge ?? maxAge)
				});
				return id;
			}
			function clearCaches() {
				entries.clear();
				size = 0;
				epoch++;
			}
			function deleteCache(id) {
				for (const [key, item] of entries) if (item.id === id) remove(key);
			}
			function deleteRule(id) {
				rules.delete(id);
				for (const [key, item] of entries) if (item.rule.id === id) remove(key);
			}
			function live(event) {
				const group = callbacks.get(event);
				if (!group) return [];
				for (const [fn, listener] of group) if (listener.owner?.retired) group.delete(fn);
				return Array.from(group.values());
			}
			managers.add({
				select,
				writer,
				match,
				active,
				handler: () => live("request")[0],
				notify(event) {
					for (const listener of live(event)) {
						try {
							fire(listener);
						} catch (error) {
							__container_report_error(error);
						}
					}
				}
			});
			return {
				mode,
				origin,
				maxAge,
				get state() {
					return active() ? 1 : 0;
				},
				addRule,
				addRules: (inputs) => inputs.map(addRule),
				deleteCache,
				deleteCaches: (ids) => ids.forEach(deleteCache),
				deleteRule,
				deleteRules: (ids) => ids.forEach(deleteRule),
				clearRules() {
					rules.clear();
					clearCaches();
				},
				clearCaches,
				match,
				start() {
					if (mode === "none") manual = true;
				},
				stop() {
					if (mode === "none") manual = false;
				},
				on(event, fn) {
					if (![
						"request",
						"enterWeakNetwork",
						"exitWeakNetwork"
					].includes(event) || typeof fn !== "function") throw new TypeError("invalid cache listener");
					if (!callbacks.has(event)) callbacks.set(event, new Map());
					callbacks.get(event).set(fn, {
						fn,
						owner: scheduler.captureOwner()
					});
				},
				off(event, fn) {
					if (fn === undefined) callbacks.delete(event);
					else callbacks.get(event)?.delete(fn);
				}
			};
		};
		wx.request = function(options) {
			if (!managers.size || !allowed() || !options || typeof options.url !== "string") return request(options);
			const writers = [];
			let handler, hit;
			for (const manager of managers) {
				const match = manager.select(options);
				if (match) writers.push(manager.writer(match));
				if (manager.active() && !handler && !hit) {
					handler = manager.handler();
					if (!handler && match) hit = manager.match(options).data;
				}
			}
			const save = (result) => {
				for (const write of writers) write(result);
			};
			if (!handler && !hit) {
				if (!writers.length) return request(options);
				return request({
					...options,
					success(value) {
						save(value);
						options.success?.(value);
					}
				});
			}
			const owner = scheduler.captureOwner(), headers = new Set();
			let task, abort, done = false, network;
			const stop = new Promise((_, reject) => {
				abort = reject;
			});
			const run = () => {
				if (!handler) return hit;
				return fire(handler, {
					...options,
					method: options.method || "GET",
					request({ needUpdateCache } = {}) {
						if (done || network) throw new Error("request already consumed");
						network = request({
							...options,
							success: needUpdateCache ? save : undefined,
							fail: undefined,
							complete: undefined
						});
						return network;
					}
				});
			};
			function finish(value, kind) {
				done = true;
				if (kind === "success") for (const fn of headers) __container_deliver_api_callback({ success: fn }, "success", { header: value?.header || {} }, owner);
				__container_deliver_api_callback(options, kind, value, owner);
				__container_deliver_api_callback(options, "complete", value, owner);
				return value;
			}
			task = Promise.race([stop, Promise.resolve().then(() => done ? undefined : run())]).then((value) => finish(value, "success"), (error) => {
				throw finish(error, "fail");
			});
			task.abort = () => {
				if (!done) {
					done = true;
					network?.abort();
					abort({
						errMsg: "request:fail abort",
						code: "ERR_CANCELLED"
					});
				}
			};
			task.onHeadersReceived = (fn) => {
				if (typeof fn === "function") headers.add(fn);
				return task;
			};
			task.offHeadersReceived = (fn) => {
				if (fn) headers.delete(fn);
				else headers.clear();
				return task;
			};
			return task;
		};
		return setWeak;
	}
