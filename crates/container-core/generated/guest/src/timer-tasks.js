
	(function() {
		let reportError = typeof globalThis.__container_report_error === "function" ? globalThis.__container_report_error : null;
		let reporterBound = false;
		globalThis.__container_bind_timer_error_reporter = function(reporter) {
			if (reporterBound || typeof reporter !== "function") throw new TypeError("invalid timer error reporter");
			reportError = reporter;
			reporterBound = true;
		};
		function report(error) {
			if (!reportError) throw error;
			reportError(error);
		}
		const timers = new Map();
		const frames = new Map();
		let displayDriven = false;
		const schedulerApply = Reflect.apply;
		const schedulerValues = Map.prototype.values;
		const schedulerNext = Object.getPrototypeOf(timers.values()).next;
		const schedulerNow = Date.now;
		const schedulerFinite = Number.isFinite;
		const performance = globalThis.performance;
		const frameNow = performance && typeof performance.now === "function" ? performance.now.bind(performance) : globalThis.__container_host_performance_now;
		function ready(queue, current) {
			const iterator = schedulerApply(schedulerValues, queue, []);
			for (let index = 0; index < maximumTasks; index += 1) {
				const item = schedulerApply(schedulerNext, iterator, []);
				if (item.done) return false;
				if (item.value.due <= current) return true;
			}
			return true;
		}
		globalThis.__container_scheduler_timer_ready = function() {
			const current = schedulerApply(schedulerNow, undefined, []);
			if (typeof current !== "number" || !schedulerFinite(current)) return true;
			return ready(timers, current) || !displayDriven && ready(frames, current);
		};
		const maximumDelay = 0x7fffffff;
		const maximumTasks = 1e3;
		let nextId = 0;
		let turn = null;
		globalThis.__container_canvas_frame_clock = {
			now: function() {
				return displayDriven ? null : turn.now;
			},
			start: function(callback) {
				return enqueue(frames, callback, 16, true, null);
			}
		};
		function clock(value) {
			const current = value === undefined ? Date.now() : Number(value);
			if (!Number.isSafeInteger(current) || current < 0) {
				throw new RangeError("timer clock must be a non-negative safe integer in Unix milliseconds");
			}
			return current;
		}
		function addDelay(current, delay) {
			return Math.min(Number.MAX_SAFE_INTEGER, current + delay);
		}
		function enqueue(queue, callback, delay, repeat, args) {
			if (typeof callback !== "function") throw new TypeError("callback must be a function");
			if (nextId === Number.MAX_SAFE_INTEGER) throw new RangeError("timer identifiers exhausted");
			const requested = Number(delay);
			const duration = Number.isNaN(requested) ? 0 : Math.trunc(Math.min(maximumDelay, Math.max(0, requested)));
			const current = turn ? Math.max(clock(), turn.now) : clock();
			const id = ++nextId;
			queue.set(id, {
				id,
				queue,
				callback,
				args,
				due: addDelay(current, duration),
				delay: duration,
				repeat: !!repeat
			});
			return id;
		}
		function schedule(callback, delay, repeat, args) {
			return enqueue(timers, callback, delay, repeat, args || []);
		}
		function scheduleFrame(callback) {
			return enqueue(frames, callback, 16, false, null);
		}
		function cancelFrame(id) {
			return frames.delete(Number(id));
		}
		function cancel(id) {
			return timers.delete(Number(id));
		}
		function begin(now, budget, refreshed) {
			if (turn) throw new Error("timer turn is already active");
			const current = clock(now);
			const limit = budget === undefined ? maximumTasks : Number(budget);
			if (!Number.isSafeInteger(limit) || limit < 1 || limit > maximumTasks) {
				throw new RangeError("timer task budget must be an integer from 1 to 1000");
			}
			displayDriven = typeof refreshed === "boolean";
			const candidates = Array.from(timers.values()).filter(function(timer) {
				return timer.due <= current;
			});
			let timestamp;
			if (frames.size && refreshed !== false) {
				const timerCount = candidates.length;
				for (const frame of frames.values()) {
					if (refreshed === true || frame.due <= current) candidates.push(frame);
				}
				if (candidates.length !== timerCount) {
					timestamp = typeof frameNow === "function" ? frameNow() : current;
				}
			}
			candidates.sort(function(left, right) {
				return left.due - right.due || left.id - right.id;
			});
			turn = {
				now: current,
				limit,
				candidates,
				cursor: 0,
				count: 0,
				fired: [],
				timestamp,
				frameTasks: 0
			};
			return null;
		}
		function eligible(timer) {
			return timer.queue.get(timer.id) === timer;
		}
		function task() {
			if (!turn) throw new Error("timer turn is not active");
			while (turn.cursor < turn.candidates.length) {
				const timer = turn.candidates[turn.cursor];
				if (!eligible(timer)) {
					turn.cursor += 1;
					continue;
				}
				if (turn.count === turn.limit) return false;
				turn.cursor += 1;
				turn.count += 1;
				const frame = timer.queue === frames;
				if (timer.repeat) {
					const keepPhase = frame && !displayDriven && turn.now - timer.due < timer.delay / 2;
					timer.due = addDelay(keepPhase ? timer.due : turn.now, timer.delay);
				} else timer.queue.delete(timer.id);
				turn.fired.push(timer.id);
				if (frame) turn.frameTasks += 1;
				try {
					timer.callback.apply(globalThis, frame ? [turn.timestamp] : timer.args);
				} catch (error) {
					report(error);
				}
				return true;
			}
			return false;
		}
		function end() {
			if (!turn) throw new Error("timer turn is not active");
			let pending = 0;
			for (let index = turn.cursor; index < turn.candidates.length; index += 1) {
				if (eligible(turn.candidates[index])) pending += 1;
			}
			const completed = turn;
			turn = null;
			if (pending && completed.count === completed.limit) {
				__container_events.push({
					type: "timer.yield",
					reason: "task-budget",
					limit: completed.limit,
					pending
				});
			}
			if (displayDriven && (frames.size || completed.frameTasks)) {
				completed.fired.push({
					framePending: frames.size > 0,
					frameTasks: completed.frameTasks
				});
			}
			return completed.fired;
		}
		globalThis.__container_schedule = schedule;
		globalThis.__container_cancel_timer = cancel;
		globalThis.__container_schedule_frame = scheduleFrame;
		globalThis.__container_cancel_frame = cancelFrame;
		globalThis.__container_timer_begin = begin;
		globalThis.__container_timer_task = task;
		globalThis.__container_timer_end = end;
		globalThis.__container_drain_timers = function() {
			throw new Error("timer draining requires the native task driver");
		};
		globalThis.setTimeout = function(callback, delay) {
			return schedule(callback, delay, false, Array.prototype.slice.call(arguments, 2));
		};
		globalThis.setInterval = function(callback, delay) {
			return schedule(callback, delay, true, Array.prototype.slice.call(arguments, 2));
		};
		globalThis.clearTimeout = cancel;
		globalThis.clearInterval = cancel;
		globalThis.queueMicrotask = function(callback) {
			if (typeof callback !== "function") throw new TypeError("callback must be a function");
			Promise.resolve().then(function() {
				try {
					callback();
				} catch (error) {
					report(error);
				}
			});
		};
	})();
