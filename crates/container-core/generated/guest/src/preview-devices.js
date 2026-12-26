
	function __preview_device_install(call, fixtures) {
		const scheduler = __container_turn_scheduler;
		const listeners = new Map(), recorder = {};
		let legacy = null, stopping = null, pictureInPicture = false;
		const allowed = (name) => __container_capability(name) !== "unsupported";
		function expose(target, key, name, fn) {
			if (__receiver_value(fixtures, name)) return;
			Object.defineProperty(target, key, {
				__proto__: null,
				enumerable: true,
				configurable: true,
				get() {
					return allowed(name) ? fn : undefined;
				},
				set(value) {
					Object.defineProperty(target, key, {
						__proto__: null,
						value,
						enumerable: true,
						writable: true,
						configurable: true
					});
				}
			});
		}
		function listen(target, prefix, name, off) {
			const key = "on" + name, api = prefix + key, group = new Map();
			listeners.set(api, group);
			expose(target, key, api, function(listener) {
				if (!allowed(api)) throw __container_error(api, "unsupported");
				if (typeof listener !== "function") throw new TypeError("listener required");
				if (!group.has(listener) && group.size >= 128) throw new RangeError("listener limit");
				group.set(listener, scheduler.captureOwner());
			});
			if (off) expose(target, "off" + name, prefix + "off" + name, function(listener) {
				if (listener === undefined) group.clear();
				else group.delete(listener);
			});
		}
		function emit(api, value) {
			if (!allowed(api)) return;
			const group = listeners.get(api);
			if (!group) return;
			for (const [listener, owner] of Array.from(group)) {
				if (owner?.retired) group.delete(listener);
				else if (group.has(listener)) __container_deliver_api_callback({ success: listener }, "success", value, owner);
			}
		}
		const pip = "wx.checkIsPictureInPictureActive";
		expose(wx, "checkIsPictureInPictureActive", pip, function() {
			if (!allowed(pip)) throw __container_error(pip, "unsupported");
			return pictureInPicture;
		});
		for (const sensor of [
			"Accelerometer",
			"Gyroscope",
			"Compass",
			"DeviceMotion"
		]) listen(wx, "wx.", sensor + "Change", true);
		for (const event of [
			"Start",
			"Stop",
			"Pause",
			"Resume",
			"InterruptionBegin",
			"Error"
		]) listen(recorder, "object:RecorderManager.", event, false);
		expose(wx, "getRecorderManager", "wx.getRecorderManager", function() {
			if (!allowed("wx.getRecorderManager")) throw __container_error("wx.getRecorderManager", "unsupported");
			return recorder;
		});
		function finish(value, error) {
			emit("object:RecorderManager.on" + (error ? "Error" : "Stop"), value);
			const pending = legacy;
			legacy = null;
			if (pending) {
				const result = {
					...value,
					errMsg: error ? "startRecord:fail " + (value.errMsg || value.message) : "startRecord:ok"
				};
				__container_deliver_api_callback(pending.options, error ? "fail" : "success", result, pending.owner);
				__container_deliver_api_callback(pending.options, "complete", result, pending.owner);
				if (error) pending.reject(result);
				else pending.resolve(result);
			}
		}
		function control(action, options) {
			if (action === "stop" && stopping) return stopping;
			const grant = "object:RecorderManager." + action;
			if (!allowed(grant)) throw __container_error(grant, "unsupported");
			const task = call("wx.previewRecorder", {
				...options,
				action
			});
			if (action === "stop") {
				stopping = task;
				task.then((value) => {
					stopping = null;
					finish(value, false);
				}, (error) => {
					stopping = null;
					finish(error, true);
				});
			} else task.catch((error) => {
				if (action === "start") finish(error, true);
				else emit("object:RecorderManager.onError", error);
			});
			return task;
		}
		for (const action of [
			"start",
			"pause",
			"resume",
			"stop"
		]) {
			expose(recorder, action, "object:RecorderManager." + action, function(options) {
				control(action, options);
			});
		}
		expose(wx, "startRecord", "wx.startRecord", function(options) {
			if (legacy || !allowed("wx.startRecord")) return __container_async_result(options, null, __container_error("wx.startRecord", "unavailable"));
			const owner = scheduler.captureOwner();
			return new Promise((resolve, reject) => {
				legacy = {
					resolve,
					reject,
					options: __container_options(options),
					owner
				};
				try {
					control("start", { format: "wav" });
				} catch (error) {
					finish(error, true);
				}
			});
		});
		expose(wx, "stopRecord", "wx.stopRecord", function(options) {
			if (!allowed("wx.stopRecord")) return __container_async_result(options, null, __container_error("wx.stopRecord", "unsupported"));
			const owner = scheduler.captureOwner();
			const deliver = (kind, result) => {
				__container_deliver_api_callback(options || {}, kind, result, owner);
				__container_deliver_api_callback(options || {}, "complete", result, owner);
				return result;
			};
			return control("stop").then(() => deliver("success", { errMsg: "stopRecord:ok" }), (error) => {
				throw deliver("fail", error);
			});
		});
		return function receive(event) {
			if (event.retired) {
				pictureInPicture = false;
				for (const group of listeners.values()) group.clear();
				if (legacy) finish({ errMsg: "recording interrupted" }, true);
				return;
			}
			if (event.api === pip) {
				pictureInPicture = event.active === true;
				return;
			}
			if (event.api !== "wx.getRecorderManager") {
				emit(event.api, event.value);
				return;
			}
			if (event.kind === "finished") control("stop");
			else if (event.kind === "error") finish(event.value, true);
			else if (event.kind === "interrupted") {
				emit("object:RecorderManager.onInterruptionBegin", {});
				finish({ errMsg: "recording interrupted" }, true);
			} else if ([
				"start",
				"pause",
				"resume"
			].includes(event.kind)) {
				emit("object:RecorderManager.on" + event.kind[0].toUpperCase() + event.kind.slice(1), {});
			}
		};
	}
