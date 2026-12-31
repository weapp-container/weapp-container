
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
		const schedulerApply = Reflect.apply;
		const schedulerValues = Map.prototype.values;
		const schedulerNext = Object.getPrototypeOf(timers.values()).next;
		const schedulerNow = Date.now;
		const schedulerFinite = Number.isFinite;
		globalThis.__container_scheduler_timer_ready = function() {
			const current = schedulerApply(schedulerNow, undefined, []);
			if (typeof current !== "number" || !schedulerFinite(current)) return true;
			const iterator = schedulerApply(schedulerValues, timers, []);
			for (let index = 0; index < maximumTasks; index += 1) {
				const item = schedulerApply(schedulerNext, iterator, []);
				if (item.done) return false;
				if (item.value.due <= current) return true;
			}
			return true;
		};
		const maximumDelay = 0x7fffffff;
		const maximumTasks = 1e3;
		let nextId = 0;
		let turn = null;
		let canvasTimer = null;
		globalThis.__container_canvas_frame_clock = {
			now: function() {
				return turn.now;
			},
			start: function(callback) {
				canvasTimer = schedule(callback, 16, true, []);
				return canvasTimer;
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
		function schedule(callback, delay, repeat, args) {
			if (typeof callback !== "function") throw new TypeError("callback must be a function");
			if (nextId === Number.MAX_SAFE_INTEGER) throw new RangeError("timer identifiers exhausted");
			const requested = Number(delay);
			const duration = Number.isNaN(requested) ? 0 : Math.trunc(Math.min(maximumDelay, Math.max(0, requested)));
			const current = turn ? Math.max(clock(), turn.now) : clock();
			const id = ++nextId;
			timers.set(id, {
				id,
				callback,
				args: args || [],
				due: addDelay(current, duration),
				delay: duration,
				repeat: !!repeat
			});
			return id;
		}
		function cancel(id) {
			return timers.delete(Number(id));
		}
		function begin(now, budget) {
			if (turn) throw new Error("timer turn is already active");
			const current = clock(now);
			const limit = budget === undefined ? maximumTasks : Number(budget);
			if (!Number.isSafeInteger(limit) || limit < 1 || limit > maximumTasks) {
				throw new RangeError("timer task budget must be an integer from 1 to 1000");
			}
			const candidates = Array.from(timers.values()).filter(function(timer) {
				return timer.due <= current;
			});
			candidates.sort(function(left, right) {
				return left.due - right.due || left.id - right.id;
			});
			turn = {
				now: current,
				limit,
				candidates,
				cursor: 0,
				count: 0,
				fired: []
			};
			return null;
		}
		function eligible(timer) {
			return timers.get(timer.id) === timer && timer.due <= turn.now;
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
				if (timer.repeat) {
					const keepPhase = timer.id === canvasTimer && turn.now - timer.due < timer.delay / 2;
					timer.due = addDelay(keepPhase ? timer.due : turn.now, timer.delay);
				} else timers.delete(timer.id);
				turn.fired.push(timer.id);
				try {
					timer.callback.apply(globalThis, timer.args);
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
			return completed.fired;
		}
		globalThis.__container_schedule = schedule;
		globalThis.__container_cancel_timer = cancel;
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
