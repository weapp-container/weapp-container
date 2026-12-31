
	const __container_install_webassembly = (function() {
		const I32 = 127, I64 = 126, F32 = 125, F64 = 124, FUNCREF = 112, EMPTY = 64;
		const PAGE = 65536;
		const MAX_PAGES = 1024;
		const MAX_TABLE = 1e5;
		const MAX_BYTES = 16 * 1024 * 1024;
		const MAX_FUNCS = 1e5;
		const MAX_DEPTH = 128;
		const MAX_STEPS = 8e6;
		const MAX_INSTR = 1e6;
		const ORDER = [
			1,
			2,
			3,
			4,
			5,
			6,
			7,
			8,
			9,
			12,
			10,
			11
		];
		const TYPE_NAME = {
			127: "i32",
			126: "i64",
			125: "f32",
			124: "f64"
		};
		const NAME_TYPE = {
			i32: I32,
			i64: I64,
			f32: F32,
			f64: F64
		};
		let active = null;
		function makeError(name) {
			function WasmError(message) {
				if (!(this instanceof WasmError)) return new WasmError(message);
				this.name = name;
				this.message = message == null ? "" : String(message);
			}
			WasmError.prototype = Object.create(Error.prototype);
			WasmError.prototype.constructor = WasmError;
			WasmError.prototype.toString = function() {
				return this.name + ": " + this.message;
			};
			return WasmError;
		}
		function withActive(ctx, run) {
			const previous = active;
			active = ctx;
			try {
				return run();
			} finally {
				active = previous;
			}
		}
		function trap(message) {
			throw new active.RuntimeError(message);
		}
		function zero(type) {
			return type === I64 ? 0n : 0;
		}
		function isValType(byte) {
			return byte === I32 || byte === I64 || byte === F32 || byte === F64;
		}
		function Reader(data, pc, end) {
			this.data = data;
			this.pc = pc || 0;
			this.end = end == null ? data.length : end;
		}
		Reader.prototype.remaining = function() {
			return this.end - this.pc;
		};
		Reader.prototype.u8 = function() {
			if (this.pc >= this.end) throw this.fail;
			return this.data[this.pc++];
		};
		Reader.prototype.peek = function() {
			if (this.pc >= this.end) throw this.fail;
			return this.data[this.pc];
		};
		Reader.prototype.take = function(n) {
			if (n < 0 || this.pc + n > this.end) throw this.fail;
			const out = this.data.subarray(this.pc, this.pc + n);
			this.pc += n;
			return out;
		};
		Reader.prototype.sub = function(n) {
			if (n < 0 || this.pc + n > this.end) throw this.fail;
			const child = new Reader(this.data, this.pc, this.pc + n);
			child.fail = this.fail;
			this.pc += n;
			return child;
		};
		function readLeb(reader, signed, bits) {
			let result = 0n;
			let shift = 0n;
			const maxBytes = Math.ceil(bits / 7);
			for (let i = 0; i < maxBytes; i++) {
				const byte = reader.u8();
				result |= BigInt(byte & 127) << shift;
				shift += 7n;
				if ((byte & 128) === 0) {
					if (signed && (byte & 64) !== 0 && shift < BigInt(bits)) result |= -1n << shift;
					const value = signed ? BigInt.asIntN(bits, result) : BigInt.asUintN(bits, result);
					return bits <= 32 ? Number(value) : value;
				}
			}
			throw reader.fail;
		}
		function u32(reader) {
			return readLeb(reader, false, 32);
		}
		function s32(reader) {
			return readLeb(reader, true, 32);
		}
		function s64(reader) {
			return readLeb(reader, true, 64);
		}
		function readVec(reader, item) {
			const count = u32(reader);
			if (count > MAX_FUNCS) throw reader.fail;
			const out = [];
			for (let i = 0; i < count; i++) out.push(item(reader, i));
			return out;
		}
		function readName(reader) {
			const bytes = reader.take(u32(reader));
			let out = "";
			for (let i = 0; i < bytes.length; i++) {
				const c = bytes[i];
				if (c < 128) {
					out += String.fromCharCode(c);
					continue;
				}
				if ((c & 224) === 192 && i + 1 < bytes.length) {
					out += String.fromCharCode((c & 31) << 6 | bytes[++i] & 63);
					continue;
				}
				if ((c & 240) === 224 && i + 2 < bytes.length) {
					const code = (c & 15) << 12 | (bytes[++i] & 63) << 6 | bytes[++i] & 63;
					out += String.fromCharCode(code);
					continue;
				}
				if ((c & 248) === 240 && i + 3 < bytes.length) {
					let code = (c & 7) << 18 | (bytes[++i] & 63) << 12 | (bytes[++i] & 63) << 6 | bytes[++i] & 63;
					code -= 65536;
					out += String.fromCharCode(55296 + (code >> 10), 56320 + (code & 1023));
					continue;
				}
				throw reader.fail;
			}
			return out;
		}
		function readLimits(reader) {
			const flags = reader.u8();
			if ((flags & 2) !== 0) throw new reader.fail.constructor("shared memories are not supported");
			if (flags !== 0 && flags !== 1) throw new reader.fail.constructor("unsupported limit flags " + flags);
			const min = u32(reader);
			const max = flags === 1 ? u32(reader) : null;
			if (min > 65536 || max != null && (max < min || max > 65536)) throw reader.fail;
			return {
				min,
				max
			};
		}
		function readValType(reader) {
			const byte = reader.u8();
			if (!isValType(byte)) throw reader.fail;
			return byte;
		}
		function readBlockType(reader, types) {
			const byte = reader.peek();
			if (byte === EMPTY) {
				reader.u8();
				return {
					params: [],
					results: []
				};
			}
			if (isValType(byte)) {
				reader.u8();
				return {
					params: [],
					results: [byte]
				};
			}
			const index = s32(reader);
			if (index < 0 || index >= types.length) throw reader.fail;
			return types[index];
		}
		const scratch = new DataView(new ArrayBuffer(8));
		function readF32(reader) {
			const bytes = reader.take(4);
			for (let i = 0; i < 4; i++) scratch.setUint8(i, bytes[i]);
			return scratch.getFloat32(0, true);
		}
		function readF64(reader) {
			const bytes = reader.take(8);
			for (let i = 0; i < 8; i++) scratch.setUint8(i, bytes[i]);
			return scratch.getFloat64(0, true);
		}
		const typeOf = new Array(256);
		const exec = new Array(256);
		function def(op, pop, push, fn) {
			typeOf[op] = {
				pop,
				push
			};
			exec[op] = fn;
		}
		function i32bin(fn) {
			return function(stack) {
				const b = stack.pop() | 0;
				const a = stack.pop() | 0;
				stack.push(fn(a, b) | 0);
			};
		}
		function i32cmp(fn) {
			return function(stack) {
				const b = stack.pop() | 0;
				const a = stack.pop() | 0;
				stack.push(fn(a, b) ? 1 : 0);
			};
		}
		function i64bin(fn) {
			return function(stack) {
				const b = stack.pop();
				const a = stack.pop();
				stack.push(fn(BigInt.asIntN(64, a), BigInt.asIntN(64, b)));
			};
		}
		function i64cmp(fn) {
			return function(stack) {
				const b = BigInt.asIntN(64, stack.pop());
				const a = BigInt.asIntN(64, stack.pop());
				stack.push(fn(a, b) ? 1 : 0);
			};
		}
		function f32un(fn) {
			return function(stack) {
				stack.push(Math.fround(fn(stack.pop())));
			};
		}
		function f32bin(fn) {
			return function(stack) {
				const b = stack.pop();
				const a = stack.pop();
				stack.push(Math.fround(fn(a, b)));
			};
		}
		function f64un(fn) {
			return function(stack) {
				stack.push(fn(stack.pop()));
			};
		}
		function f64bin(fn) {
			return function(stack) {
				const b = stack.pop();
				const a = stack.pop();
				stack.push(fn(a, b));
			};
		}
		function rotl32(a, b) {
			const n = b & 31;
			const u = a >>> 0;
			if (n === 0) return a | 0;
			return u << n | u >>> 32 - n | 0;
		}
		function rotr32(a, b) {
			const n = b & 31;
			const u = a >>> 0;
			if (n === 0) return a | 0;
			return u >>> n | u << 32 - n | 0;
		}
		function clz64(value) {
			let u = BigInt.asUintN(64, value);
			if (u === 0n) return 64;
			let count = 0;
			for (let bit = 63; bit >= 0; bit--) {
				if ((u >> BigInt(bit) & 1n) !== 0n) break;
				count++;
			}
			return count;
		}
		function ctz32(value) {
			const u = value >>> 0;
			if (u === 0) return 32;
			return 31 - Math.clz32(u & -u);
		}
		function ctz64(value) {
			let u = BigInt.asUintN(64, value);
			if (u === 0n) return 64;
			let count = 0;
			while ((u & 1n) === 0n) {
				u >>= 1n;
				count++;
			}
			return count;
		}
		function popcnt32(value) {
			let u = value >>> 0;
			let count = 0;
			while (u) {
				u &= u - 1;
				count++;
			}
			return count;
		}
		function popcnt64(value) {
			let u = BigInt.asUintN(64, value);
			let count = 0;
			while (u) {
				u &= u - 1n;
				count++;
			}
			return count;
		}
		function rotl64(a, b) {
			const n = BigInt.asUintN(64, b) & 63n;
			const u = BigInt.asUintN(64, a);
			if (n === 0n) return BigInt.asIntN(64, u);
			return BigInt.asIntN(64, (u << n | u >> 64n - n) & (1n << 64n) - 1n);
		}
		function rotr64(a, b) {
			const n = BigInt.asUintN(64, b) & 63n;
			const u = BigInt.asUintN(64, a);
			if (n === 0n) return BigInt.asIntN(64, u);
			return BigInt.asIntN(64, (u >> n | u << 64n - n) & (1n << 64n) - 1n);
		}
		function divs32(a, b) {
			if (b === 0 || a === -0x80000000 && b === -1) trap("integer divide by zero");
			return a / b | 0;
		}
		function divu32(a, b) {
			const ua = a >>> 0;
			const ub = b >>> 0;
			if (ub === 0) trap("integer divide by zero");
			return Math.floor(ua / ub) | 0;
		}
		function rems32(a, b) {
			if (b === 0) trap("integer divide by zero");
			if (a === -0x80000000 && b === -1) return 0;
			return a % b | 0;
		}
		function remu32(a, b) {
			const ua = a >>> 0;
			const ub = b >>> 0;
			if (ub === 0) trap("integer divide by zero");
			return ua % ub | 0;
		}
		function divs64(a, b) {
			if (b === 0n || a === -9223372036854775808n && b === -1n) trap("integer divide by zero");
			return a / b;
		}
		function divu64(a, b) {
			const ua = BigInt.asUintN(64, a);
			const ub = BigInt.asUintN(64, b);
			if (ub === 0n) trap("integer divide by zero");
			return BigInt.asIntN(64, ua / ub);
		}
		function rems64(a, b) {
			if (b === 0n) trap("integer divide by zero");
			if (a === -9223372036854775808n && b === -1n) return 0n;
			return a % b;
		}
		function remu64(a, b) {
			const ua = BigInt.asUintN(64, a);
			const ub = BigInt.asUintN(64, b);
			if (ub === 0n) trap("integer divide by zero");
			return BigInt.asIntN(64, ua % ub);
		}
		function nearest(value) {
			if (!Number.isFinite(value)) return value;
			const negative = value < 0 || Object.is(value, -0);
			const magnitude = Math.abs(value);
			const floor = Math.floor(magnitude);
			const diff = magnitude - floor;
			let rounded = diff > .5 ? floor + 1 : diff < .5 ? floor : floor % 2 === 0 ? floor : floor + 1;
			if (rounded === 0) return negative ? -0 : 0;
			return negative ? -rounded : rounded;
		}
		function copysign(magnitude, sign) {
			const negative = sign < 0 || Object.is(sign, -0) || Number.isNaN(sign) && Object.is(sign, -Math.abs(sign));
			const abs = Math.abs(magnitude);
			if (Number.isNaN(magnitude)) return negative ? -abs : abs;
			if (abs === 0) return negative ? -0 : 0;
			return negative ? -abs : abs;
		}
		function fmin(a, b) {
			if (Number.isNaN(a) || Number.isNaN(b)) return NaN;
			return Math.min(a, b);
		}
		function fmax(a, b) {
			if (Number.isNaN(a) || Number.isNaN(b)) return NaN;
			return Math.max(a, b);
		}
		function truncSigned32(value) {
			if (!Number.isFinite(value) || value <= -0x80000001 || value >= 0x80000000) trap("integer overflow");
			return Math.trunc(value) | 0;
		}
		function truncUnsigned32(value) {
			if (!Number.isFinite(value) || value <= -1 || value >= 4294967296) trap("integer overflow");
			return Math.trunc(value) >>> 0;
		}
		function truncSigned64(value) {
			if (!Number.isFinite(value) || value < -0x8000000000000000 || value >= 0x8000000000000000) trap("integer overflow");
			return BigInt(Math.trunc(value));
		}
		function truncUnsigned64(value) {
			if (!Number.isFinite(value) || value <= -1 || value >= 0x10000000000000000) trap("integer overflow");
			return BigInt.asIntN(64, BigInt(Math.trunc(value < 0 ? 0 : value)));
		}
		(function installNumeric() {
			def(69, [I32], [I32], function(stack) {
				stack.push((stack.pop() | 0) === 0 ? 1 : 0);
			});
			for (let op = 70; op <= 79; op++) def(op, [I32, I32], [I32], null);
			exec[70] = i32cmp(function(a, b) {
				return a === b;
			});
			exec[71] = i32cmp(function(a, b) {
				return a !== b;
			});
			exec[72] = i32cmp(function(a, b) {
				return a < b;
			});
			exec[73] = i32cmp(function(a, b) {
				return a >>> 0 < b >>> 0;
			});
			exec[74] = i32cmp(function(a, b) {
				return a > b;
			});
			exec[75] = i32cmp(function(a, b) {
				return a >>> 0 > b >>> 0;
			});
			exec[76] = i32cmp(function(a, b) {
				return a <= b;
			});
			exec[77] = i32cmp(function(a, b) {
				return a >>> 0 <= b >>> 0;
			});
			exec[78] = i32cmp(function(a, b) {
				return a >= b;
			});
			exec[79] = i32cmp(function(a, b) {
				return a >>> 0 >= b >>> 0;
			});
			def(80, [I64], [I32], function(stack) {
				stack.push(stack.pop() === 0n ? 1 : 0);
			});
			for (let op = 81; op <= 90; op++) def(op, [I64, I64], [I32], null);
			exec[81] = i64cmp(function(a, b) {
				return a === b;
			});
			exec[82] = i64cmp(function(a, b) {
				return a !== b;
			});
			exec[83] = i64cmp(function(a, b) {
				return a < b;
			});
			exec[84] = i64cmp(function(a, b) {
				return BigInt.asUintN(64, a) < BigInt.asUintN(64, b);
			});
			exec[85] = i64cmp(function(a, b) {
				return a > b;
			});
			exec[86] = i64cmp(function(a, b) {
				return BigInt.asUintN(64, a) > BigInt.asUintN(64, b);
			});
			exec[87] = i64cmp(function(a, b) {
				return a <= b;
			});
			exec[88] = i64cmp(function(a, b) {
				return BigInt.asUintN(64, a) <= BigInt.asUintN(64, b);
			});
			exec[89] = i64cmp(function(a, b) {
				return a >= b;
			});
			exec[90] = i64cmp(function(a, b) {
				return BigInt.asUintN(64, a) >= BigInt.asUintN(64, b);
			});
			for (let op = 91; op <= 96; op++) def(op, [F32, F32], [I32], null);
			exec[91] = function(stack) {
				const b = stack.pop(), a = stack.pop();
				stack.push(a === b ? 1 : 0);
			};
			exec[92] = function(stack) {
				const b = stack.pop(), a = stack.pop();
				stack.push(a !== b ? 1 : 0);
			};
			exec[93] = function(stack) {
				const b = stack.pop(), a = stack.pop();
				stack.push(a < b ? 1 : 0);
			};
			exec[94] = function(stack) {
				const b = stack.pop(), a = stack.pop();
				stack.push(a > b ? 1 : 0);
			};
			exec[95] = function(stack) {
				const b = stack.pop(), a = stack.pop();
				stack.push(a <= b ? 1 : 0);
			};
			exec[96] = function(stack) {
				const b = stack.pop(), a = stack.pop();
				stack.push(a >= b ? 1 : 0);
			};
			for (let op = 97; op <= 102; op++) def(op, [F64, F64], [I32], null);
			exec[97] = function(stack) {
				const b = stack.pop(), a = stack.pop();
				stack.push(a === b ? 1 : 0);
			};
			exec[98] = function(stack) {
				const b = stack.pop(), a = stack.pop();
				stack.push(a !== b ? 1 : 0);
			};
			exec[99] = function(stack) {
				const b = stack.pop(), a = stack.pop();
				stack.push(a < b ? 1 : 0);
			};
			exec[100] = function(stack) {
				const b = stack.pop(), a = stack.pop();
				stack.push(a > b ? 1 : 0);
			};
			exec[101] = function(stack) {
				const b = stack.pop(), a = stack.pop();
				stack.push(a <= b ? 1 : 0);
			};
			exec[102] = function(stack) {
				const b = stack.pop(), a = stack.pop();
				stack.push(a >= b ? 1 : 0);
			};
			def(103, [I32], [I32], function(stack) {
				stack.push(Math.clz32(stack.pop() >>> 0));
			});
			def(104, [I32], [I32], function(stack) {
				stack.push(ctz32(stack.pop()));
			});
			def(105, [I32], [I32], function(stack) {
				stack.push(popcnt32(stack.pop()));
			});
			def(106, [I32, I32], [I32], i32bin(function(a, b) {
				return a + b;
			}));
			def(107, [I32, I32], [I32], i32bin(function(a, b) {
				return a - b;
			}));
			def(108, [I32, I32], [I32], i32bin(function(a, b) {
				return Math.imul(a, b);
			}));
			def(109, [I32, I32], [I32], i32bin(divs32));
			def(110, [I32, I32], [I32], i32bin(divu32));
			def(111, [I32, I32], [I32], i32bin(rems32));
			def(112, [I32, I32], [I32], i32bin(remu32));
			def(113, [I32, I32], [I32], i32bin(function(a, b) {
				return a & b;
			}));
			def(114, [I32, I32], [I32], i32bin(function(a, b) {
				return a | b;
			}));
			def(115, [I32, I32], [I32], i32bin(function(a, b) {
				return a ^ b;
			}));
			def(116, [I32, I32], [I32], i32bin(function(a, b) {
				return a << b;
			}));
			def(117, [I32, I32], [I32], i32bin(function(a, b) {
				return a >> b;
			}));
			def(118, [I32, I32], [I32], i32bin(function(a, b) {
				return a >>> b;
			}));
			def(119, [I32, I32], [I32], i32bin(rotl32));
			def(120, [I32, I32], [I32], i32bin(rotr32));
			def(121, [I64], [I64], function(stack) {
				stack.push(BigInt(clz64(stack.pop())));
			});
			def(122, [I64], [I64], function(stack) {
				stack.push(BigInt(ctz64(stack.pop())));
			});
			def(123, [I64], [I64], function(stack) {
				stack.push(BigInt(popcnt64(stack.pop())));
			});
			def(124, [I64, I64], [I64], i64bin(function(a, b) {
				return BigInt.asIntN(64, a + b);
			}));
			def(125, [I64, I64], [I64], i64bin(function(a, b) {
				return BigInt.asIntN(64, a - b);
			}));
			def(126, [I64, I64], [I64], i64bin(function(a, b) {
				return BigInt.asIntN(64, a * b);
			}));
			def(127, [I64, I64], [I64], i64bin(divs64));
			def(128, [I64, I64], [I64], i64bin(divu64));
			def(129, [I64, I64], [I64], i64bin(rems64));
			def(130, [I64, I64], [I64], i64bin(remu64));
			def(131, [I64, I64], [I64], i64bin(function(a, b) {
				return a & b;
			}));
			def(132, [I64, I64], [I64], i64bin(function(a, b) {
				return a | b;
			}));
			def(133, [I64, I64], [I64], i64bin(function(a, b) {
				return a ^ b;
			}));
			def(134, [I64, I64], [I64], i64bin(function(a, b) {
				return BigInt.asIntN(64, a << (BigInt.asUintN(64, b) & 63n));
			}));
			def(135, [I64, I64], [I64], i64bin(function(a, b) {
				return a >> (BigInt.asUintN(64, b) & 63n);
			}));
			def(136, [I64, I64], [I64], i64bin(function(a, b) {
				return BigInt.asIntN(64, BigInt.asUintN(64, a) >> (BigInt.asUintN(64, b) & 63n));
			}));
			def(137, [I64, I64], [I64], i64bin(rotl64));
			def(138, [I64, I64], [I64], i64bin(rotr64));
			def(139, [F32], [F32], f32un(Math.abs));
			def(140, [F32], [F32], f32un(function(a) {
				return -a;
			}));
			def(141, [F32], [F32], f32un(Math.ceil));
			def(142, [F32], [F32], f32un(Math.floor));
			def(143, [F32], [F32], f32un(Math.trunc));
			def(144, [F32], [F32], f32un(nearest));
			def(145, [F32], [F32], f32un(Math.sqrt));
			def(146, [F32, F32], [F32], f32bin(function(a, b) {
				return a + b;
			}));
			def(147, [F32, F32], [F32], f32bin(function(a, b) {
				return a - b;
			}));
			def(148, [F32, F32], [F32], f32bin(function(a, b) {
				return a * b;
			}));
			def(149, [F32, F32], [F32], f32bin(function(a, b) {
				return a / b;
			}));
			def(150, [F32, F32], [F32], f32bin(fmin));
			def(151, [F32, F32], [F32], f32bin(fmax));
			def(152, [F32, F32], [F32], f32bin(copysign));
			def(153, [F64], [F64], f64un(Math.abs));
			def(154, [F64], [F64], f64un(function(a) {
				return -a;
			}));
			def(155, [F64], [F64], f64un(Math.ceil));
			def(156, [F64], [F64], f64un(Math.floor));
			def(157, [F64], [F64], f64un(Math.trunc));
			def(158, [F64], [F64], f64un(nearest));
			def(159, [F64], [F64], f64un(Math.sqrt));
			def(160, [F64, F64], [F64], f64bin(function(a, b) {
				return a + b;
			}));
			def(161, [F64, F64], [F64], f64bin(function(a, b) {
				return a - b;
			}));
			def(162, [F64, F64], [F64], f64bin(function(a, b) {
				return a * b;
			}));
			def(163, [F64, F64], [F64], f64bin(function(a, b) {
				return a / b;
			}));
			def(164, [F64, F64], [F64], f64bin(fmin));
			def(165, [F64, F64], [F64], f64bin(fmax));
			def(166, [F64, F64], [F64], f64bin(copysign));
			def(167, [I64], [I32], function(stack) {
				stack.push(Number(BigInt.asIntN(64, stack.pop()) & 4294967295n) | 0);
			});
			def(168, [F32], [I32], function(stack) {
				stack.push(truncSigned32(Math.fround(stack.pop())));
			});
			def(169, [F32], [I32], function(stack) {
				stack.push(truncUnsigned32(Math.fround(stack.pop())));
			});
			def(170, [F64], [I32], function(stack) {
				stack.push(truncSigned32(stack.pop()));
			});
			def(171, [F64], [I32], function(stack) {
				stack.push(truncUnsigned32(stack.pop()));
			});
			def(172, [I32], [I64], function(stack) {
				stack.push(BigInt(stack.pop() | 0));
			});
			def(173, [I32], [I64], function(stack) {
				stack.push(BigInt(stack.pop() >>> 0));
			});
			def(174, [F32], [I64], function(stack) {
				stack.push(truncSigned64(Math.fround(stack.pop())));
			});
			def(175, [F32], [I64], function(stack) {
				stack.push(truncUnsigned64(Math.fround(stack.pop())));
			});
			def(176, [F64], [I64], function(stack) {
				stack.push(truncSigned64(stack.pop()));
			});
			def(177, [F64], [I64], function(stack) {
				stack.push(truncUnsigned64(stack.pop()));
			});
			def(178, [I32], [F32], function(stack) {
				stack.push(Math.fround(stack.pop() | 0));
			});
			def(179, [I32], [F32], function(stack) {
				stack.push(Math.fround(stack.pop() >>> 0));
			});
			def(180, [I64], [F32], function(stack) {
				stack.push(Math.fround(Number(BigInt.asIntN(64, stack.pop()))));
			});
			def(181, [I64], [F32], function(stack) {
				stack.push(Math.fround(Number(BigInt.asUintN(64, stack.pop()))));
			});
			def(182, [F64], [F32], function(stack) {
				stack.push(Math.fround(stack.pop()));
			});
			def(183, [I32], [F64], function(stack) {
				stack.push(stack.pop() | 0);
			});
			def(184, [I32], [F64], function(stack) {
				stack.push(stack.pop() >>> 0);
			});
			def(185, [I64], [F64], function(stack) {
				stack.push(Number(BigInt.asIntN(64, stack.pop())));
			});
			def(186, [I64], [F64], function(stack) {
				stack.push(Number(BigInt.asUintN(64, stack.pop())));
			});
			def(187, [F32], [F64], function(stack) {
				stack.push(Math.fround(stack.pop()));
			});
			def(188, [F32], [I32], function(stack) {
				scratch.setFloat32(0, stack.pop(), true);
				stack.push(scratch.getInt32(0, true));
			});
			def(189, [F64], [I64], function(stack) {
				scratch.setFloat64(0, stack.pop(), true);
				const lo = BigInt(scratch.getUint32(0, true));
				const hi = BigInt(scratch.getUint32(4, true));
				stack.push(BigInt.asIntN(64, lo | hi << 32n));
			});
			def(190, [I32], [F32], function(stack) {
				scratch.setInt32(0, stack.pop() | 0, true);
				stack.push(scratch.getFloat32(0, true));
			});
			def(191, [I64], [F64], function(stack) {
				const u = BigInt.asUintN(64, stack.pop());
				scratch.setUint32(0, Number(u & 4294967295n), true);
				scratch.setUint32(4, Number(u >> 32n & 4294967295n), true);
				stack.push(scratch.getFloat64(0, true));
			});
			def(192, [I32], [I32], function(stack) {
				stack.push(stack.pop() << 24 >> 24);
			});
			def(193, [I32], [I32], function(stack) {
				stack.push(stack.pop() << 16 >> 16);
			});
			def(194, [I64], [I64], function(stack) {
				stack.push(BigInt.asIntN(64, BigInt.asIntN(8, stack.pop())));
			});
			def(195, [I64], [I64], function(stack) {
				stack.push(BigInt.asIntN(64, BigInt.asIntN(16, stack.pop())));
			});
			def(196, [I64], [I64], function(stack) {
				stack.push(BigInt.asIntN(64, BigInt.asIntN(32, stack.pop())));
			});
		})();
		function toBytes(source, ctx) {
			if (source instanceof ArrayBuffer) return new Uint8Array(source.slice(0));
			if (ArrayBuffer.isView(source)) return new Uint8Array(source.buffer.slice(source.byteOffset, source.byteOffset + source.byteLength));
			throw new TypeError("WebAssembly expects a BufferSource");
		}
		function compileBytes(ctx, source, metadataOnly = false) {
			const bytes = toBytes(source, ctx);
			if (bytes.length > MAX_BYTES) ctx.fail("module exceeds the 16 MiB software WebAssembly limit");
			if (bytes.length < 8 || bytes[0] !== 0 || bytes[1] !== 97 || bytes[2] !== 115 || bytes[3] !== 109 || bytes[4] !== 1 || bytes[5] !== 0 || bytes[6] !== 0 || bytes[7] !== 0) {
				ctx.fail("invalid WebAssembly magic or version");
			}
			const reader = new Reader(bytes, 8, bytes.length);
			reader.fail = new ctx.CompileError("unexpected end");
			const types = [];
			const imports = [];
			const funcTypes = [];
			const tables = [];
			const memories = [];
			const globals = [];
			const exports = [];
			const elements = [];
			const codes = [];
			const datas = [];
			const custom = [];
			let start = null;
			let dataCount = null;
			let cursor = 0;
			const seen = Object.create(null);
			function fail(message) {
				ctx.fail(message);
			}
			function accept(id) {
				if (seen[id]) fail("duplicate section " + id);
				let found = -1;
				for (let i = cursor; i < ORDER.length; i++) if (ORDER[i] === id) {
					found = i;
					break;
				}
				if (found < 0) fail("unexpected section " + id);
				seen[id] = true;
				cursor = found + 1;
			}
			function readInit(body) {
				const op = body.u8();
				let expr;
				if (op === 65) expr = {
					op: "const",
					type: I32,
					value: s32(body)
				};
				else if (op === 66) expr = {
					op: "const",
					type: I64,
					value: s64(body)
				};
				else if (op === 67) expr = {
					op: "const",
					type: F32,
					value: readF32(body)
				};
				else if (op === 68) expr = {
					op: "const",
					type: F64,
					value: readF64(body)
				};
				else if (op === 35) expr = {
					op: "global",
					index: u32(body)
				};
				else fail("illegal constant opcode 0x" + op.toString(16));
				if (body.u8() !== 11) fail("constant expression");
				return expr;
			}
			function importGlobalType(index) {
				let seenGlobals = 0;
				for (let i = 0; i < imports.length; i++) {
					if (imports[i].kind !== "global") continue;
					if (seenGlobals === index) return imports[i];
					seenGlobals++;
				}
				return null;
			}
			function checkInit(expr, expected, globalIndex) {
				if (expr.op === "const") {
					if (expr.type !== expected) fail("constant type");
					return;
				}
				const imported = importGlobalType(expr.index);
				const defined = expr.index - imports.filter(function(item) {
					return item.kind === "global";
				}).length;
				const target = imported || (defined >= 0 && defined < globalIndex ? globals[defined] : null);
				if (!target || target.mutable || target.type !== expected && target.valueType !== expected) fail("illegal global.get in constant");
			}
			function decodeFunction(type, body) {
				const groups = readVec(body, function(r) {
					return {
						count: u32(r),
						type: readValType(r)
					};
				});
				const localTypes = type.params.slice();
				for (let g = 0; g < groups.length; g++) {
					if (localTypes.length + groups[g].count > MAX_INSTR) fail("too many locals");
					for (let n = 0; n < groups[g].count; n++) localTypes.push(groups[g].type);
				}
				if (!type) fail("function is missing a type");
				const code = [];
				const controls = [{
					kind: "func",
					params: [],
					results: type.results,
					height: 0,
					unreachable: false,
					ins: null
				}];
				const values = [];
				function frame() {
					return controls[controls.length - 1];
				}
				function popVal(expected) {
					const current = frame();
					if (values.length === current.height) {
						if (!current.unreachable) fail("type stack underflow");
						return expected == null ? 0 : expected;
					}
					const actual = values.pop();
					if (expected != null && actual !== 0 && actual !== expected) fail("type mismatch");
					return expected != null && actual === 0 ? expected : actual;
				}
				function pushVal(type) {
					values.push(type);
				}
				function markUnreachable() {
					const current = frame();
					values.length = current.height;
					current.unreachable = true;
				}
				function popCtrl() {
					const current = frame();
					if (current.unreachable) values.length = current.height;
					for (let i = current.results.length - 1; i >= 0; i--) popVal(current.results[i]);
					if (values.length !== current.height) fail("stack height mismatch");
					controls.pop();
					return current;
				}
				function labelTypes(depth) {
					if (depth < 0 || depth >= controls.length) fail("unknown label");
					const target = controls[controls.length - 1 - depth];
					return target.kind === "loop" ? target.params : target.results;
				}
				function sameTypes(left, right) {
					if (left.length !== right.length) return false;
					for (let i = 0; i < left.length; i++) if (left[i] !== right[i]) return false;
					return true;
				}
				function enter(kind, block, ins) {
					for (let i = block.params.length - 1; i >= 0; i--) popVal(block.params[i]);
					controls.push({
						kind,
						params: block.params,
						results: block.results,
						height: values.length,
						unreachable: false,
						ins
					});
					for (let i = 0; i < block.params.length; i++) values.push(block.params[i]);
				}
				while (body.remaining()) {
					if (code.length > MAX_INSTR) fail("function exceeds the software instruction limit");
					const op = body.u8();
					if (op === 0) {
						markUnreachable();
						code.push({ op });
						continue;
					}
					if (op === 1) {
						code.push({ op });
						continue;
					}
					if (op === 2 || op === 3 || op === 4) {
						const block = readBlockType(body, types);
						const ins = {
							op,
							paramCount: block.params.length,
							resultCount: block.results.length,
							end: 0,
							elsePc: null
						};
						if (op === 4) popVal(I32);
						enter(op === 2 ? "block" : op === 3 ? "loop" : "if", block, ins);
						code.push(ins);
						continue;
					}
					if (op === 5) {
						if (frame().kind !== "if") fail("else without if");
						const saved = popCtrl();
						const elseIns = {
							op: 5,
							end: 0
						};
						code.push(elseIns);
						saved.ins.elsePc = code.length;
						controls.push({
							kind: "else",
							params: saved.params,
							results: saved.results,
							height: values.length,
							unreachable: false,
							ins: saved.ins,
							elseIns
						});
						for (let i = 0; i < saved.params.length; i++) values.push(saved.params[i]);
						continue;
					}
					if (op === 11) {
						if (frame().kind === "if" && (frame().params.length || frame().results.length)) fail("if without else");
						const done = popCtrl();
						for (let i = 0; i < done.results.length; i++) values.push(done.results[i]);
						if (done.ins) done.ins.end = code.length;
						if (done.elseIns) done.elseIns.end = code.length;
						code.push({ op: 11 });
						if (!controls.length) {
							if (body.remaining()) fail("trailing opcode");
							if (values.length !== type.results.length) fail("function result");
							return {
								typeIndex: type.index,
								localTypes,
								code
							};
						}
						continue;
					}
					if (op === 12 || op === 13) {
						const depth = u32(body);
						const typesOut = labelTypes(depth);
						if (op === 13) popVal(I32);
						for (let i = typesOut.length - 1; i >= 0; i--) popVal(typesOut[i]);
						if (op === 13) for (let i = 0; i < typesOut.length; i++) values.push(typesOut[i]);
						else markUnreachable();
						code.push({
							op,
							label: depth
						});
						continue;
					}
					if (op === 14) {
						const count = u32(body);
						if (count > MAX_INSTR) fail("br_table");
						const labels = [];
						for (let i = 0; i < count; i++) labels.push(u32(body));
						const def = u32(body);
						const expected = labelTypes(def);
						for (let i = 0; i < labels.length; i++) if (!sameTypes(expected, labelTypes(labels[i]))) fail("br_table type");
						popVal(I32);
						for (let i = expected.length - 1; i >= 0; i--) popVal(expected[i]);
						markUnreachable();
						code.push({
							op,
							labels,
							defaultLabel: def
						});
						continue;
					}
					if (op === 15) {
						const typesOut = labelTypes(controls.length - 1);
						for (let i = typesOut.length - 1; i >= 0; i--) popVal(typesOut[i]);
						markUnreachable();
						code.push({ op });
						continue;
					}
					if (op === 16 || op === 17) {
						const index = u32(body);
						let callee;
						if (op === 16) {
							if (index >= funcTypes.length) fail("unknown function");
							callee = types[funcTypes[index]];
						} else {
							if (index >= types.length) fail("unknown type");
							if (body.u8() !== 0) fail("multi-table call_indirect is not supported");
							callee = types[index];
						}
						if (op === 17) popVal(I32);
						for (let i = callee.params.length - 1; i >= 0; i--) popVal(callee.params[i]);
						for (let i = 0; i < callee.results.length; i++) pushVal(callee.results[i]);
						code.push(op === 16 ? {
							op,
							func: index
						} : {
							op,
							type: index
						});
						continue;
					}
					if (op === 26) {
						popVal(null);
						code.push({ op });
						continue;
					}
					if (op === 27 || op === 28) {
						if (op === 28) {
							const count = u32(body);
							if (count !== 1) fail("typed select");
							readValType(body);
						}
						popVal(I32);
						const right = popVal(null);
						const left = popVal(null);
						if (left !== 0 && right !== 0 && left !== right) fail("select type");
						pushVal(left !== 0 ? left : right);
						code.push({ op: 27 });
						continue;
					}
					if (op >= 32 && op <= 36) {
						const index = u32(body);
						if (op <= 34) {
							if (index >= localTypes.length) fail("unknown local");
							if (op === 32) pushVal(localTypes[index]);
							else popVal(localTypes[index]);
							if (op === 34) pushVal(localTypes[index]);
						} else {
							const globalIndex = index;
							const imported = importGlobalType(globalIndex);
							const definedIndex = globalIndex - imports.filter(function(item) {
								return item.kind === "global";
							}).length;
							const global = imported || globals[definedIndex];
							if (!global) fail("unknown global");
							const gtype = global.type || global.valueType;
							if (op === 36 && !global.mutable) fail("immutable global");
							if (op === 35) pushVal(gtype);
							else popVal(gtype);
						}
						code.push({
							op,
							index
						});
						continue;
					}
					if (op >= 40 && op <= 62) {
						if (!memories.length && !imports.some(function(item) {
							return item.kind === "memory";
						})) fail("unknown memory");
						const align = u32(body);
						const offset = u32(body);
						const access = memoryAccess(op);
						if (align > access.align) fail("alignment must not exceed the natural alignment");
						if (access.store) popVal(access.type);
						popVal(I32);
						if (!access.store) pushVal(access.type);
						code.push({
							op,
							offset,
							size: access.size,
							kind: access.kind
						});
						continue;
					}
					if (op === 63 || op === 64) {
						if (body.u8() !== 0) fail("multi-memory is not supported");
						if (!memories.length && !imports.some(function(item) {
							return item.kind === "memory";
						})) fail("unknown memory");
						if (op === 64) popVal(I32);
						pushVal(I32);
						code.push({ op });
						continue;
					}
					if (op >= 65 && op <= 68) {
						const value = op === 65 ? s32(body) : op === 66 ? s64(body) : op === 67 ? readF32(body) : readF64(body);
						const produced = op === 65 ? I32 : op === 66 ? I64 : op === 67 ? F32 : F64;
						pushVal(produced);
						code.push({
							op,
							value
						});
						continue;
					}
					if (op === 252) {
						const sub = u32(body);
						if (sub <= 7) {
							const map = [
								[F32, I32],
								[F32, I32],
								[F64, I32],
								[F64, I32],
								[F32, I64],
								[F32, I64],
								[F64, I64],
								[F64, I64]
							];
							popVal(map[sub][0]);
							pushVal(map[sub][1]);
							code.push({
								op,
								sub
							});
							continue;
						}
						if (sub === 10) {
							if (body.u8() !== 0 || body.u8() !== 0) fail("multi-memory is not supported");
							popVal(I32);
							popVal(I32);
							popVal(I32);
							code.push({
								op,
								sub
							});
							continue;
						}
						if (sub === 11) {
							if (body.u8() !== 0) fail("multi-memory is not supported");
							popVal(I32);
							popVal(I32);
							popVal(I32);
							code.push({
								op,
								sub
							});
							continue;
						}
						fail("bulk-memory opcode 0xfc " + sub + " is not supported");
					}
					if (op === 253) fail("SIMD (opcode 0xfd) is not supported");
					if (op === 254) fail("threads and atomics (opcode 0xfe) are not supported");
					if (op === 208 || op === 209 || op === 210) fail("reference-type opcode 0x" + op.toString(16) + " is not supported");
					const simple = typeOf[op];
					if (!simple || !exec[op]) fail("opcode 0x" + op.toString(16) + " is not in the software WebAssembly subset");
					for (let i = simple.pop.length - 1; i >= 0; i--) popVal(simple.pop[i]);
					for (let i = 0; i < simple.push.length; i++) pushVal(simple.push[i]);
					code.push({ op });
				}
				fail("missing end");
			}
			try {
				while (reader.remaining()) {
					const id = reader.u8();
					const size = u32(reader);
					const body = reader.sub(size);
					if (id === 0) {
						custom.push({
							name: readName(body),
							bytes: body.take(body.remaining())
						});
						continue;
					}
					accept(id);
					if (id === 1) {
						const items = readVec(body, function(r) {
							if (r.u8() !== 96) fail("expected function type");
							return {
								params: readVec(r, readValType),
								results: readVec(r, readValType),
								index: types.length
							};
						});
						for (let i = 0; i < items.length; i++) {
							items[i].index = i;
							types.push(items[i]);
						}
					} else if (id === 2) {
						readVec(body, function(r) {
							const module = readName(r);
							const name = readName(r);
							const kindByte = r.u8();
							const kind = [
								"function",
								"table",
								"memory",
								"global"
							][kindByte];
							if (!kind) fail("unsupported import kind");
							const entry = {
								module,
								name,
								kind
							};
							if (kindByte === 0) {
								const index = u32(r);
								if (index >= types.length) fail("import type");
								entry.typeIndex = index;
								funcTypes.push(index);
							} else if (kindByte === 1) {
								if (r.u8() !== FUNCREF) fail("only funcref tables are supported");
								entry.limits = readLimits(r);
								if (tables.length || imports.some(function(item) {
									return item.kind === "table";
								})) fail("multiple tables are not supported");
							} else if (kindByte === 2) {
								entry.limits = readLimits(r);
								if (memories.length || imports.some(function(item) {
									return item.kind === "memory";
								})) fail("multiple memories are not supported");
							} else {
								entry.valueType = readValType(r);
								const mut = r.u8();
								if (mut !== 0 && mut !== 1) fail("global mutability");
								entry.mutable = mut === 1;
								entry.type = entry.valueType;
							}
							imports.push(entry);
							return entry;
						});
					} else if (id === 3) {
						readVec(body, function(r) {
							const index = u32(r);
							if (index >= types.length) fail("function type");
							funcTypes.push(index);
							return index;
						});
					} else if (id === 4) {
						readVec(body, function(r) {
							if (r.u8() !== FUNCREF) fail("only funcref tables are supported");
							if (tables.length || imports.some(function(item) {
								return item.kind === "table";
							})) fail("multiple tables are not supported");
							const limits = readLimits(r);
							tables.push(limits);
							return limits;
						});
					} else if (id === 5) {
						readVec(body, function(r) {
							if (memories.length || imports.some(function(item) {
								return item.kind === "memory";
							})) fail("multiple memories are not supported");
							const limits = readLimits(r);
							memories.push(limits);
							return limits;
						});
					} else if (id === 6) {
						readVec(body, function(r) {
							const valueType = readValType(r);
							const mut = r.u8();
							if (mut !== 0 && mut !== 1) fail("global mutability");
							const init = readInit(r);
							checkInit(init, valueType, globals.length);
							const global = {
								type: valueType,
								valueType,
								mutable: mut === 1,
								init
							};
							globals.push(global);
							return global;
						});
					} else if (id === 7) {
						const names = Object.create(null);
						readVec(body, function(r) {
							const name = readName(r);
							if (names[name]) fail("duplicate export");
							names[name] = true;
							const kindByte = r.u8();
							const kind = [
								"function",
								"table",
								"memory",
								"global"
							][kindByte];
							if (!kind) fail("unsupported export kind");
							const index = u32(r);
							exports.push({
								name,
								kind,
								index
							});
							return name;
						});
					} else if (id === 8) {
						start = u32(body);
					} else if (id === 9) {
						readVec(body, function(r) {
							const flags = r.u8();
							if (flags !== 0) fail("only active MVP element segments are supported");
							const offset = readInit(r);
							checkInit(offset, I32, globals.length);
							const items = readVec(r, function(inner) {
								return u32(inner);
							});
							elements.push({
								offset,
								items
							});
							return items;
						});
					} else if (id === 12) {
						dataCount = u32(body);
					} else if (id === 10) {
						const imported = imports.filter(function(item) {
							return item.kind === "function";
						}).length;
						const defined = funcTypes.length - imported;
						const bodies = readVec(body, function(r, index) {
							const size = u32(r);
							const fnBody = r.sub(size);
							if (metadataOnly) return null;
							const type = types[funcTypes[imported + index]];
							return decodeFunction(type, fnBody);
						});
						if (bodies.length !== defined) fail("function and code counts differ");
						for (let i = 0; i < bodies.length; i++) codes.push(bodies[i]);
					} else if (id === 11) {
						readVec(body, function(r) {
							const flags = r.u8();
							if (flags !== 0) fail("passive and explicit-memory data segments are not supported");
							const offset = readInit(r);
							checkInit(offset, I32, globals.length);
							const init = r.take(u32(r));
							datas.push({
								offset,
								bytes: init
							});
							return init;
						});
					}
					if (body.remaining()) fail("section size mismatch");
				}
			} catch (error) {
				if (error instanceof ctx.CompileError) throw error;
				if (error instanceof ctx.CompileError || error === reader.fail) ctx.fail(error.message || "malformed module");
				throw error;
			}
			if (codes.length !== funcTypes.length - imports.filter(function(item) {
				return item.kind === "function";
			}).length) fail("missing code");
			if (dataCount != null && dataCount !== datas.length) fail("data count mismatch");
			for (let i = 0; i < exports.length; i++) {
				const item = exports[i];
				const count = item.kind === "function" ? funcTypes.length : item.kind === "table" ? tables.length + (imports.some(function(imp) {
					return imp.kind === "table";
				}) ? 1 : 0) : item.kind === "memory" ? memories.length + (imports.some(function(imp) {
					return imp.kind === "memory";
				}) ? 1 : 0) : globals.length + imports.filter(function(imp) {
					return imp.kind === "global";
				}).length;
				if (item.index >= count) fail("export index out of range");
			}
			if (start != null && (start >= funcTypes.length || types[funcTypes[start]].params.length || types[funcTypes[start]].results.length)) fail("invalid start function");
			for (let i = 0; i < elements.length; i++) {
				if (!tables.length && !imports.some(function(item) {
					return item.kind === "table";
				})) fail("element segment without a table");
				for (let n = 0; n < elements[i].items.length; n++) if (elements[i].items[n] >= funcTypes.length) fail("element function index");
			}
			if (datas.length && !memories.length && !imports.some(function(item) {
				return item.kind === "memory";
			})) fail("data segment without a memory");
			return {
				types,
				imports,
				funcTypes,
				tables,
				memories,
				globals,
				exports,
				elements,
				codes,
				datas,
				custom,
				start
			};
		}
		function memoryAccess(op) {
			const table = {
				40: {
					type: I32,
					size: 4,
					align: 2,
					kind: "i32",
					store: false
				},
				41: {
					type: I64,
					size: 8,
					align: 3,
					kind: "i64",
					store: false
				},
				42: {
					type: F32,
					size: 4,
					align: 2,
					kind: "f32",
					store: false
				},
				43: {
					type: F64,
					size: 8,
					align: 3,
					kind: "f64",
					store: false
				},
				44: {
					type: I32,
					size: 1,
					align: 0,
					kind: "i32.load8_s",
					store: false
				},
				45: {
					type: I32,
					size: 1,
					align: 0,
					kind: "i32.load8_u",
					store: false
				},
				46: {
					type: I32,
					size: 2,
					align: 1,
					kind: "i32.load16_s",
					store: false
				},
				47: {
					type: I32,
					size: 2,
					align: 1,
					kind: "i32.load16_u",
					store: false
				},
				48: {
					type: I64,
					size: 1,
					align: 0,
					kind: "i64.load8_s",
					store: false
				},
				49: {
					type: I64,
					size: 1,
					align: 0,
					kind: "i64.load8_u",
					store: false
				},
				50: {
					type: I64,
					size: 2,
					align: 1,
					kind: "i64.load16_s",
					store: false
				},
				51: {
					type: I64,
					size: 2,
					align: 1,
					kind: "i64.load16_u",
					store: false
				},
				52: {
					type: I64,
					size: 4,
					align: 2,
					kind: "i64.load32_s",
					store: false
				},
				53: {
					type: I64,
					size: 4,
					align: 2,
					kind: "i64.load32_u",
					store: false
				},
				54: {
					type: I32,
					size: 4,
					align: 2,
					kind: "i32",
					store: true
				},
				55: {
					type: I64,
					size: 8,
					align: 3,
					kind: "i64",
					store: true
				},
				56: {
					type: F32,
					size: 4,
					align: 2,
					kind: "f32",
					store: true
				},
				57: {
					type: F64,
					size: 8,
					align: 3,
					kind: "f64",
					store: true
				},
				58: {
					type: I32,
					size: 1,
					align: 0,
					kind: "i32.store8",
					store: true
				},
				59: {
					type: I32,
					size: 2,
					align: 1,
					kind: "i32.store16",
					store: true
				},
				60: {
					type: I64,
					size: 1,
					align: 0,
					kind: "i64.store8",
					store: true
				},
				61: {
					type: I64,
					size: 2,
					align: 1,
					kind: "i64.store16",
					store: true
				},
				62: {
					type: I64,
					size: 4,
					align: 2,
					kind: "i64.store32",
					store: true
				}
			};
			return table[op];
		}
		function addressOf(record, addr, offset, size) {
			const start = (addr >>> 0) + (offset >>> 0);
			if (start > record.buffer.byteLength || size > record.buffer.byteLength - start) trap("out of bounds memory access");
			return start;
		}
		function rangeCheck(length, addr, size) {
			const start = addr >>> 0;
			const count = size >>> 0;
			if (start > length || count > length - start) trap("out of bounds memory access");
			return start;
		}
		function loadValue(record, ins, addr) {
			const view = record.view;
			const at = addressOf(record, addr, ins.offset, ins.size);
			const kind = ins.kind;
			if (kind === "i32") return view.getInt32(at, true);
			if (kind === "i64") {
				const lo = BigInt(view.getUint32(at, true));
				const hi = BigInt(view.getUint32(at + 4, true));
				return BigInt.asIntN(64, lo | hi << 32n);
			}
			if (kind === "f32") return view.getFloat32(at, true);
			if (kind === "f64") return view.getFloat64(at, true);
			if (kind === "i32.load8_s") return view.getInt8(at);
			if (kind === "i32.load8_u") return view.getUint8(at);
			if (kind === "i32.load16_s") return view.getInt16(at, true);
			if (kind === "i32.load16_u") return view.getUint16(at, true);
			if (kind === "i64.load8_s") return BigInt(view.getInt8(at));
			if (kind === "i64.load8_u") return BigInt(view.getUint8(at));
			if (kind === "i64.load16_s") return BigInt(view.getInt16(at, true));
			if (kind === "i64.load16_u") return BigInt(view.getUint16(at, true));
			if (kind === "i64.load32_s") return BigInt(view.getInt32(at, true));
			if (kind === "i64.load32_u") return BigInt(view.getUint32(at, true));
			trap("bad load");
		}
		function storeValue(record, ins, addr, value) {
			const view = record.view;
			const at = addressOf(record, addr, ins.offset, ins.size);
			const kind = ins.kind;
			if (kind === "i32") view.setInt32(at, value | 0, true);
			else if (kind === "i64") {
				const u = BigInt.asUintN(64, value);
				view.setUint32(at, Number(u & 4294967295n), true);
				view.setUint32(at + 4, Number(u >> 32n & 4294967295n), true);
			} else if (kind === "f32") view.setFloat32(at, Math.fround(value), true);
			else if (kind === "f64") view.setFloat64(at, value, true);
			else if (kind === "i32.store8" || kind === "i64.store8") view.setUint8(at, Number(kind === "i64.store8" ? value & 255n : value & 255));
			else if (kind === "i32.store16") view.setUint16(at, value & 65535, true);
			else if (kind === "i64.store16") view.setUint16(at, Number(value & 65535n), true);
			else if (kind === "i64.store32") view.setUint32(at, Number(BigInt.asUintN(32, value)), true);
			else trap("bad store");
		}
		function pagesOf(record) {
			return record.buffer.byteLength / PAGE;
		}
		function growRecord(record, delta) {
			if (typeof delta !== "number" || !Number.isInteger(delta) || delta < 0) return -1;
			const current = pagesOf(record);
			if (delta > 65536 || current > 65536 - delta) return -1;
			const next = current + delta;
			if (next > record.effectiveMax) return -1;
			if (delta === 0) return current;
			const grown = new ArrayBuffer(next * PAGE);
			new Uint8Array(grown).set(new Uint8Array(record.buffer));
			record.buffer = grown;
			record.view = new DataView(grown);
			return current;
		}
		function saturate(sub, value) {
			const signed = sub % 2 === 0;
			const bits = sub % 4 < 2 ? Math.fround(value) : value;
			if (sub < 4) {
				if (Number.isNaN(bits)) return 0;
				if (signed) {
					if (bits < -0x80000000) return -0x80000000;
					if (bits >= 0x80000000) return 0x7fffffff;
					return Math.trunc(bits) | 0;
				}
				if (bits <= -1) return 0;
				if (bits >= 4294967296) return -1;
				return Math.trunc(bits) >>> 0;
			}
			if (Number.isNaN(bits)) return 0n;
			if (signed) {
				if (bits < -0x8000000000000000) return -9223372036854775808n;
				if (bits >= 0x8000000000000000) return 9223372036854775807n;
				return BigInt(Math.trunc(bits));
			}
			if (bits <= -1) return 0n;
			if (bits >= 0x10000000000000000) return -1n;
			return BigInt.asIntN(64, BigInt(Math.trunc(bits)));
		}
		function take(stack, count) {
			if (stack.length < count) trap("stack underflow");
			return count ? stack.splice(stack.length - count, count) : [];
		}
		function fromJs(value, type) {
			if (type === I32) return Number(value) | 0;
			if (type === I64) {
				if (typeof value !== "bigint") throw new TypeError("WebAssembly i64 argument must be a BigInt");
				return BigInt.asIntN(64, value);
			}
			if (type === F32) return Math.fround(Number(value));
			return Number(value);
		}
		function toJs(value, type) {
			if (type === I32) return value | 0;
			if (type === I64) return BigInt.asIntN(64, value);
			if (type === F32) return Math.fround(value);
			return value;
		}
		function resultsToJs(values, types) {
			if (!types.length) return undefined;
			if (types.length === 1) return toJs(values[0], types[0]);
			const out = [];
			for (let i = 0; i < types.length; i++) out.push(toJs(values[i], types[i]));
			return out;
		}
		function callImport(func, args) {
			const jsArgs = [];
			for (let i = 0; i < func.type.params.length; i++) jsArgs.push(toJs(args[i], func.type.params[i]));
			const returned = func.fn.apply(undefined, jsArgs);
			if (!func.type.results.length) return [];
			if (func.type.results.length === 1) return [fromJs(returned, func.type.results[0])];
			if (!Array.isArray(returned) || returned.length < func.type.results.length) {
				throw new TypeError("imported function returned too few values");
			}
			const out = [];
			for (let i = 0; i < func.type.results.length; i++) out.push(fromJs(returned[i], func.type.results[i]));
			return out;
		}
		function interpret(instance, state, func, args) {
			const locals = args.slice();
			for (let i = args.length; i < func.localTypes.length; i++) locals.push(zero(func.localTypes[i]));
			const stack = [];
			const controls = [{
				kind: "func",
				height: 0,
				params: 0,
				results: func.resultCount,
				end: func.code.length
			}];
			let pc = 0;
			const code = func.code;
			while (pc < code.length) {
				if (++state.steps > MAX_STEPS) trap("software WebAssembly step limit exceeded");
				const ins = code[pc++];
				const op = ins.op;
				if (op === 0) trap("unreachable");
				else if (op === 1) continue;
				else if (op === 2 || op === 3) {
					controls.push({
						kind: op === 3 ? "loop" : "block",
						height: stack.length - ins.paramCount,
						params: ins.paramCount,
						results: ins.resultCount,
						start: pc,
						end: ins.end
					});
				} else if (op === 4) {
					const cond = stack.pop();
					controls.push({
						kind: "if",
						height: stack.length - ins.paramCount,
						params: ins.paramCount,
						results: ins.resultCount,
						end: ins.end
					});
					if (!cond) {
						if (ins.elsePc == null) {
							controls.pop();
							pc = ins.end + 1;
						} else pc = ins.elsePc;
					}
				} else if (op === 5) {
					const frame = controls.pop();
					const produced = take(stack, frame.results);
					stack.length = frame.height;
					for (let i = 0; i < produced.length; i++) stack.push(produced[i]);
					pc = ins.end + 1;
				} else if (op === 11) controls.pop();
				else if (op === 12) pc = branch(controls, stack, ins.label);
				else if (op === 13) {
					if (stack.pop()) pc = branch(controls, stack, ins.label);
				} else if (op === 14) {
					const index = stack.pop() >>> 0;
					const label = index < ins.labels.length ? ins.labels[index] : ins.defaultLabel;
					pc = branch(controls, stack, label);
				} else if (op === 15) pc = branch(controls, stack, controls.length - 1);
				else if (op === 16) pushAll(stack, invoke(instance, state, ins.func, take(stack, instance.funcs[ins.func].type.params.length)));
				else if (op === 17) {
					const index = stack.pop() >>> 0;
					const table = instance.table;
					if (!table || index >= table.elements.length || !table.elements[index]) trap("undefined element");
					const entry = table.elements[index];
					if (entry.typeIndex !== ins.type) trap("indirect call type mismatch");
					const callee = instance.types[ins.type];
					pushAll(stack, invoke(instance, state, entry.index, take(stack, callee.params.length)));
				} else if (op === 26) stack.pop();
				else if (op === 27) {
					const cond = stack.pop();
					const right = stack.pop();
					const left = stack.pop();
					stack.push(cond ? left : right);
				} else if (op === 32) stack.push(locals[ins.index]);
				else if (op === 33) locals[ins.index] = stack.pop();
				else if (op === 34) locals[ins.index] = stack[stack.length - 1];
				else if (op === 35) stack.push(instance.globals[ins.index].value);
				else if (op === 36) instance.globals[ins.index].value = stack.pop();
				else if (op >= 40 && op <= 53) stack.push(loadValue(instance.memory, ins, stack.pop()));
				else if (op >= 54 && op <= 62) {
					const value = stack.pop();
					storeValue(instance.memory, ins, stack.pop(), value);
				} else if (op === 63) stack.push(pagesOf(instance.memory));
				else if (op === 64) stack.push(growRecord(instance.memory, stack.pop() | 0) | 0);
				else if (op >= 65 && op <= 68) stack.push(ins.value);
				else if (op === 252 && ins.sub <= 7) stack.push(ins.sub >= 4 ? saturate(ins.sub, stack.pop()) : saturate(ins.sub, stack.pop()));
				else if (op === 252 && ins.sub === 10) {
					const count = stack.pop() >>> 0;
					const src = stack.pop() >>> 0;
					const dest = stack.pop() >>> 0;
					const length = instance.memory.buffer.byteLength;
					rangeCheck(length, src, count);
					rangeCheck(length, dest, count);
					const bytes = new Uint8Array(instance.memory.buffer);
					const copy = bytes.slice(src, src + count);
					bytes.set(copy, dest);
				} else if (op === 252 && ins.sub === 11) {
					const count = stack.pop() >>> 0;
					const value = stack.pop() & 255;
					const dest = rangeCheck(instance.memory.buffer.byteLength, stack.pop(), count);
					new Uint8Array(instance.memory.buffer).fill(value, dest, dest + count);
				} else {
					const run = exec[op];
					if (!run) trap("unimplemented opcode 0x" + op.toString(16));
					run(stack);
				}
			}
			return stack;
		}
		function pushAll(stack, values) {
			for (let i = 0; i < values.length; i++) stack.push(values[i]);
		}
		function branch(controls, stack, depth) {
			const index = controls.length - 1 - depth;
			const frame = controls[index];
			const arity = frame.kind === "loop" ? frame.params : frame.results;
			const values = take(stack, arity);
			stack.length = frame.height;
			pushAll(stack, values);
			if (frame.kind === "loop") {
				controls.length = index + 1;
				return frame.start;
			}
			controls.length = index;
			return frame.end + 1;
		}
		function invoke(instance, state, index, args) {
			if (state.depth >= MAX_DEPTH) trap("software WebAssembly call stack limit exceeded");
			state.depth++;
			try {
				const func = instance.funcs[index];
				if (func.import) return callImport(func, args);
				return interpret(instance, state, func, args);
			} finally {
				state.depth--;
			}
		}
		function evalConst(expr, globals) {
			if (expr.op === "const") return expr.value;
			return globals[expr.index].value;
		}
		function makeRecord(initial, declaredMax) {
			if (initial > MAX_PAGES) {
				const error = new RangeError("memory initial " + initial + " pages exceeds the 1024-page (64 MiB) software limit");
				throw error;
			}
			const effective = Math.min(declaredMax == null ? MAX_PAGES : declaredMax, MAX_PAGES);
			const record = {
				buffer: new ArrayBuffer(initial * PAGE),
				declaredMax,
				effectiveMax: effective
			};
			record.view = new DataView(record.buffer);
			return record;
		}
		function limitsMatch(actualMin, actualMax, required) {
			if (actualMin < required.min) return false;
			if (required.max != null && (actualMax == null || actualMax > required.max)) return false;
			return true;
		}
		const linkNumeric = globalThis.__container_link_numeric_wasm;
		delete globalThis.__container_link_numeric_wasm;
		const numericLoaders = new WeakMap();
		function createApi() {
			const ctx = {
				CompileError: makeError("CompileError"),
				LinkError: makeError("LinkError"),
				RuntimeError: makeError("RuntimeError")
			};
			ctx.fail = function(message) {
				throw new ctx.CompileError(message);
			};
			ctx.link = function(message) {
				throw new ctx.LinkError(message);
			};
			ctx.trap = function(message) {
				throw new ctx.RuntimeError(message);
			};
			function Memory(descriptor) {
				if (!(this instanceof Memory)) throw new TypeError("WebAssembly.Memory must be called with new");
				if (!descriptor || typeof descriptor !== "object") throw new TypeError("memory descriptor");
				if (descriptor.shared) throw new TypeError("shared memories are not supported");
				const initial = descriptor.initial;
				if (typeof initial !== "number" || !Number.isInteger(initial) || initial < 0) throw new RangeError("memory initial");
				let declared = null;
				if (descriptor.maximum != null) {
					if (typeof descriptor.maximum !== "number" || !Number.isInteger(descriptor.maximum) || descriptor.maximum < initial) throw new RangeError("memory maximum");
					declared = descriptor.maximum;
				}
				let record;
				try {
					record = makeRecord(initial, declared);
				} catch (error) {
					if (error instanceof RangeError) throw error;
					throw error;
				}
				Object.defineProperty(this, "__memory", { value: record });
				Object.defineProperty(this, "buffer", {
					get: function() {
						return record.buffer;
					},
					enumerable: true
				});
			}
			Memory.prototype.grow = function(delta) {
				const pages = typeof delta === "number" ? delta : Number(delta);
				return growRecord(this.__memory, pages);
			};
			function Table(descriptor) {
				if (!(this instanceof Table)) throw new TypeError("WebAssembly.Table must be called with new");
				if (!descriptor || descriptor.element !== "funcref" && descriptor.element !== "anyfunc") throw new TypeError("table element type");
				const initial = descriptor.initial;
				if (typeof initial !== "number" || !Number.isInteger(initial) || initial < 0 || initial > MAX_TABLE) throw new RangeError("table initial");
				let max = null;
				if (descriptor.maximum != null) {
					if (typeof descriptor.maximum !== "number" || !Number.isInteger(descriptor.maximum) || descriptor.maximum < initial || descriptor.maximum > 1e7) throw new RangeError("table maximum");
					max = descriptor.maximum;
				}
				const elements = new Array(initial).fill(null);
				Object.defineProperty(this, "__table", { value: {
					elements,
					declaredMax: max,
					element: descriptor.element
				} });
				Object.defineProperty(this, "length", {
					get: function() {
						return elements.length;
					},
					enumerable: true
				});
			}
			Table.prototype.get = function(index) {
				const elements = this.__table.elements;
				if (typeof index !== "number" || !Number.isInteger(index) || index < 0 || index >= elements.length) throw new RangeError("table.get");
				const entry = elements[index];
				return entry ? entry.wrapper : null;
			};
			Table.prototype.set = function(index, value) {
				const elements = this.__table.elements;
				if (typeof index !== "number" || !Number.isInteger(index) || index < 0 || index >= elements.length) throw new RangeError("table.set");
				if (value === null) {
					elements[index] = null;
					return;
				}
				if (typeof value !== "function") throw new TypeError("table.set expects a function");
				elements[index] = value.__wasmRef || {
					typeIndex: -1,
					index: -1,
					wrapper: value
				};
			};
			Table.prototype.grow = function(delta, value) {
				const table = this.__table;
				if (typeof delta !== "number" || !Number.isInteger(delta) || delta < 0) return -1;
				const next = table.elements.length + delta;
				const cap = table.declaredMax == null ? MAX_TABLE : Math.min(table.declaredMax, MAX_TABLE);
				if (next > cap) return -1;
				const fill = value == null ? null : typeof value === "function" ? value.__wasmRef || {
					typeIndex: -1,
					index: -1,
					wrapper: value
				} : null;
				if (value != null && typeof value !== "function") throw new TypeError("table.grow");
				const previous = table.elements.length;
				for (let i = 0; i < delta; i++) table.elements.push(fill);
				return previous;
			};
			function Global(descriptor, value) {
				if (!(this instanceof Global)) throw new TypeError("WebAssembly.Global must be called with new");
				if (!descriptor || !Object.prototype.hasOwnProperty.call(NAME_TYPE, descriptor.value)) throw new TypeError("global descriptor");
				const type = NAME_TYPE[descriptor.value];
				const mutable = !!descriptor.mutable;
				const cell = {
					type,
					mutable,
					value: value === undefined ? zero(type) : fromJs(value, type)
				};
				Object.defineProperty(this, "__global", { value: cell });
				Object.defineProperty(this, "value", {
					get: function() {
						return toJs(cell.value, type);
					},
					set: function(next) {
						if (!mutable) throw new TypeError("immutable global");
						cell.value = fromJs(next, type);
					},
					enumerable: true
				});
			}
			function Module(bytes) {
				if (!(this instanceof Module)) throw new TypeError("WebAssembly.Module must be called with new");
				let compiled;
				try {
					compiled = compileBytes(ctx, bytes);
				} catch (error) {
					if (error instanceof ctx.CompileError) throw error;
					if (error instanceof RangeError || error instanceof TypeError) throw error;
					ctx.fail(error && error.message ? error.message : "malformed module");
				}
				Object.defineProperty(this, "__module", { value: compiled });
			}
			function moduleOf(value) {
				if (!value || !value.__module) throw new TypeError("expected a WebAssembly.Module from this runtime");
				return value.__module;
			}
			Module.exports = function(moduleObject) {
				const compiled = moduleOf(moduleObject);
				return compiled.exports.map(function(item) {
					return {
						name: item.name,
						kind: item.kind
					};
				});
			};
			Module.imports = function(moduleObject) {
				const compiled = moduleOf(moduleObject);
				return compiled.imports.map(function(item) {
					return {
						module: item.module,
						name: item.name,
						kind: item.kind
					};
				});
			};
			Module.customSections = function(moduleObject, name) {
				const compiled = moduleOf(moduleObject);
				const out = [];
				for (let i = 0; i < compiled.custom.length; i++) {
					if (compiled.custom[i].name !== String(name)) continue;
					out.push(new Uint8Array(compiled.custom[i].bytes).slice().buffer);
				}
				return out;
			};
			function wrapperFor(instance, index) {
				if (instance.wrappers[index]) return instance.wrappers[index];
				const func = instance.funcs[index];
				const ref = {
					typeIndex: func.typeIndex,
					index,
					wrapper: null
				};
				function wrapper() {
					const args = [];
					for (let i = 0; i < func.type.params.length; i++) args.push(fromJs(arguments[i], func.type.params[i]));
					const values = withActive(ctx, function() {
						return invoke(instance, {
							steps: 0,
							depth: 0
						}, index, args);
					});
					return resultsToJs(values, func.type.results);
				}
				ref.wrapper = wrapper;
				Object.defineProperty(wrapper, "__wasmRef", { value: ref });
				instance.wrappers[index] = wrapper;
				return wrapper;
			}
			function link(compiled, importObject) {
				const imports = importObject || {};
				const funcs = [];
				const globals = [];
				const memories = [];
				const tables = [];
				const importFuncCount = compiled.imports.filter(function(item) {
					return item.kind === "function";
				}).length;
				for (let i = 0; i < compiled.imports.length; i++) {
					const wanted = compiled.imports[i];
					const namespace = imports[wanted.module];
					if (!namespace || typeof namespace !== "object") ctx.link("missing import " + wanted.module + "." + wanted.name);
					const value = namespace[wanted.name];
					if (wanted.kind === "function") {
						if (typeof value !== "function") ctx.link("function import " + wanted.name);
						funcs.push({
							import: true,
							fn: value,
							typeIndex: wanted.typeIndex,
							type: compiled.types[wanted.typeIndex],
							resultCount: compiled.types[wanted.typeIndex].results.length
						});
					} else if (wanted.kind === "memory") {
						if (!(value instanceof Memory)) ctx.link("memory import " + wanted.name);
						const record = value.__memory;
						if (!limitsMatch(pagesOf(record), record.declaredMax, wanted.limits)) ctx.link("memory import limits");
						if (pagesOf(record) > MAX_PAGES) ctx.link("imported memory exceeds the 64 MiB software limit");
						memories.push(record);
					} else if (wanted.kind === "table") {
						if (!(value instanceof Table)) ctx.link("table import " + wanted.name);
						const table = value.__table;
						if (!limitsMatch(table.elements.length, table.declaredMax, wanted.limits)) ctx.link("table import limits");
						tables.push(table);
					} else if (!(value instanceof Global) || value.__global.type !== wanted.type || value.__global.mutable !== wanted.mutable) {
						ctx.link("global import " + wanted.name);
					} else globals.push(value.__global);
				}
				for (let i = 0; i < compiled.memories.length; i++) {
					const limits = compiled.memories[i];
					if (limits.min > MAX_PAGES) ctx.link("memory initial " + limits.min + " pages exceeds the 1024-page (64 MiB) software limit");
					memories.push(makeRecord(limits.min, limits.max));
				}
				for (let i = 0; i < compiled.tables.length; i++) {
					const limits = compiled.tables[i];
					if (limits.min > MAX_TABLE) ctx.link("table exceeds the software limit");
					tables.push({
						elements: new Array(limits.min).fill(null),
						declaredMax: limits.max == null ? null : limits.max
					});
				}
				for (let i = 0; i < compiled.codes.length; i++) {
					const code = compiled.codes[i];
					const type = compiled.types[code.typeIndex];
					funcs.push({
						import: false,
						typeIndex: code.typeIndex,
						type,
						localTypes: code.localTypes,
						code: code.code,
						resultCount: type.results.length
					});
				}
				for (let i = 0; i < compiled.globals.length; i++) {
					const global = compiled.globals[i];
					globals.push({
						type: global.type,
						mutable: global.mutable,
						value: evalConst(global.init, globals)
					});
				}
				if (memories.length > 1 || tables.length > 1) ctx.link("multiple memories or tables are not supported");
				const instance = {
					types: compiled.types,
					funcs,
					globals,
					memory: memories[0] || null,
					table: tables[0] || null,
					wrappers: []
				};
				for (let i = 0; i < compiled.elements.length; i++) {
					const segment = compiled.elements[i];
					const offset = evalConst(segment.offset, globals) >>> 0;
					if (!instance.table || offset > instance.table.elements.length || segment.items.length > instance.table.elements.length - offset) ctx.link("element segment out of bounds");
					for (let n = 0; n < segment.items.length; n++) {
						const fn = segment.items[n];
						wrapperFor(instance, fn);
						instance.table.elements[offset + n] = instance.wrappers[fn].__wasmRef;
					}
				}
				for (let i = 0; i < compiled.datas.length; i++) {
					const segment = compiled.datas[i];
					const offset = evalConst(segment.offset, globals) >>> 0;
					if (!instance.memory || offset > instance.memory.buffer.byteLength || segment.bytes.length > instance.memory.buffer.byteLength - offset) ctx.link("data segment out of bounds");
					new Uint8Array(instance.memory.buffer).set(segment.bytes, offset);
				}
				if (compiled.start != null) {
					withActive(ctx, function() {
						invoke(instance, {
							steps: 0,
							depth: 0
						}, compiled.start, []);
					});
				}
				const exported = {};
				for (let i = 0; i < compiled.exports.length; i++) {
					const item = compiled.exports[i];
					let value;
					if (item.kind === "function") value = wrapperFor(instance, item.index);
					else if (item.kind === "global") {
						const cell = instance.globals[item.index];
						value = Object.create(Global.prototype);
						Object.defineProperty(value, "__global", { value: cell });
						Object.defineProperty(value, "value", {
							get: function() {
								return toJs(cell.value, cell.type);
							},
							set: function(next) {
								if (!cell.mutable) throw new TypeError("immutable global");
								cell.value = fromJs(next, cell.type);
							},
							enumerable: true
						});
					} else if (item.kind === "memory") {
						value = Object.create(Memory.prototype);
						Object.defineProperty(value, "__memory", { value: instance.memory });
						Object.defineProperty(value, "buffer", {
							get: function() {
								return instance.memory.buffer;
							},
							enumerable: true
						});
					} else {
						value = Object.create(Table.prototype);
						Object.defineProperty(value, "__table", { value: instance.table });
						Object.defineProperty(value, "length", {
							get: function() {
								return instance.table.elements.length;
							},
							enumerable: true
						});
					}
					exported[item.name] = value;
				}
				return {
					exports: exported,
					memoryObject: memories[0] ? null : null,
					importFuncCount
				};
			}
			const nativeModules = new WeakMap();
			function numericPackage(bytes, imports) {
				if (!(bytes instanceof ArrayBuffer) || bytes.byteLength > 4 * 1024 * 1024) return null;
				const info = compileBytes(ctx, bytes, true);
				if (!info.imports.length || info.imports.length > 128 || info.start != null || info.memories.length !== 1 || info.memories[0].min > MAX_PAGES || info.exports.length > 256 || !info.exports.some((item) => item.kind === "memory") || info.imports.some((item) => item.kind !== "function") || info.exports.some((item) => item.kind !== "function" && item.kind !== "memory")) return null;
				const module = Object.create(Module.prototype);
				const binary = bytes.slice(0);
				const invoke = linkNumeric(binary);
				if (!invoke) return null;
				Object.defineProperty(module, "__module", { value: info });
				nativeModules.set(module, binary);
				return {
					module,
					instance: numericInstance(info, imports, invoke)
				};
			}
			function numericInstance(info, imports, invoke) {
				const funcs = info.imports.map((item) => {
					const namespace = imports && imports[item.module];
					const fn = namespace && namespace[item.name];
					if (typeof fn !== "function") ctx.link("function import " + item.module + "." + item.name);
					return {
						fn,
						type: info.types[item.typeIndex]
					};
				});
				const limits = info.memories[0];
				const memory = new Memory({
					initial: limits.min,
					maximum: limits.max
				});
				const exports = Object.create(null);
				const wrappers = [];
				let active = false, needsDownload = false;
				function call(index, args) {
					if (active) ctx.trap("cannot re-enter the same native WebAssembly instance from an import");
					let failed = false, failure;
					function relay(i, values) {
						try {
							if (i === -1) {
								if (failed && needsDownload) return null;
								const delta = values - memory.buffer.byteLength / PAGE;
								if (delta > 0 && memory.grow(delta) < 0) throw new RangeError("native WebAssembly memory growth failed");
								return memory.buffer;
							}
							return callImport(funcs[i], values)[0];
						} catch (error) {
							if (i === -1) needsDownload = true;
							if (!failed) failure = error;
							failed = true;
							return null;
						}
					}
					active = true;
					try {
						if (needsDownload) {
							const restored = invoke(-1, [], relay);
							if (failed) throw failure;
							if (restored === null) ctx.trap("native WebAssembly memory synchronization failed");
							needsDownload = false;
						}
						const result = invoke(index, args, relay);
						if (failed) throw failure;
						if (result === null) ctx.trap("native WebAssembly trap or execution limit exceeded");
						return result;
					} finally {
						active = false;
					}
				}
				call(-1, []);
				for (let i = 0; i < info.exports.length; i++) {
					const item = info.exports[i];
					if (item.kind === "memory") {
						exports[item.name] = memory;
						continue;
					}
					const type = info.types[info.funcTypes[item.index]];
					if (!wrappers[item.index]) wrappers[item.index] = function() {
						const args = [];
						for (let n = 0; n < type.params.length; n++) args.push(fromJs(arguments[n], type.params[n]));
						return call(i, args);
					};
					exports[item.name] = wrappers[item.index];
				}
				const instance = Object.create(Instance.prototype);
				Object.defineProperty(instance, "exports", {
					value: exports,
					enumerable: true
				});
				Object.defineProperty(instance, "nativeBackend", { value: "wasmtime" });
				return instance;
			}
			function Instance(moduleObject, importObject) {
				if (!(this instanceof Instance)) throw new TypeError("WebAssembly.Instance must be called with new");
				let compiled = moduleOf(moduleObject);
				const binary = nativeModules.get(moduleObject);
				if (binary) {
					const invoke = linkNumeric(binary);
					if (invoke) return numericInstance(compiled, importObject, invoke);
					compiled = compileBytes(ctx, binary);
				}
				let linked;
				try {
					linked = link(compiled, importObject);
				} catch (error) {
					if (error instanceof ctx.LinkError || error instanceof ctx.RuntimeError || error instanceof TypeError || error instanceof RangeError) throw error;
					ctx.link(error && error.message ? error.message : "link failed");
				}
				Object.defineProperty(this, "exports", {
					value: linked.exports,
					enumerable: true
				});
			}
			function validate(bytes) {
				try {
					compileBytes(ctx, bytes);
					return true;
				} catch (error) {
					if (error instanceof ctx.CompileError) return false;
					throw error;
				}
			}
			function compile(bytes) {
				return Promise.resolve().then(function() {
					return new Module(bytes);
				});
			}
			function instantiate(source, importObject) {
				return Promise.resolve().then(function() {
					if (source instanceof Module) return new Instance(source, importObject);
					const module = new Module(source);
					return {
						module,
						instance: new Instance(module, importObject)
					};
				});
			}
			const api = {
				Module,
				Instance,
				Memory,
				Table,
				Global,
				CompileError: ctx.CompileError,
				LinkError: ctx.LinkError,
				RuntimeError: ctx.RuntimeError,
				validate,
				compile,
				instantiate
			};
			if (typeof linkNumeric === "function") numericLoaders.set(api, numericPackage);
			return api;
		}
		function readPackage(path, api) {
			if (typeof path !== "string" || !path) throw new TypeError("WXWebAssembly.instantiate path must be a string");
			if (/\.wasm\.br$/i.test(path)) throw new api.CompileError("brotli-compressed wasm (.wasm.br) is not supported");
			if (/^[a-z]+:\/\//i.test(path)) throw new api.LinkError("WXWebAssembly.instantiate only reads a mini-game package path");
			if (typeof __container_wasm_asset === "function") {
				const asset = __container_wasm_asset(path);
				if (asset) return asset;
			}
			const wx = globalThis.wx;
			if (!wx || !wx.getFileSystemManager) throw new api.LinkError("mini-game file system is unavailable");
			let data;
			try {
				data = wx.getFileSystemManager().readFileSync(path);
			} catch (error) {
				throw new api.LinkError("cannot read wasm " + path + ": " + (error && (error.errMsg || error.message) || error));
			}
			if (data instanceof ArrayBuffer || ArrayBuffer.isView(data)) return data;
			throw new api.LinkError("wasm path did not return binary");
		}
		function createWx(api) {
			return {
				Module: api.Module,
				Instance: api.Instance,
				Memory: api.Memory,
				Table: api.Table,
				Global: api.Global,
				CompileError: api.CompileError,
				LinkError: api.LinkError,
				RuntimeError: api.RuntimeError,
				validate: function(source) {
					return typeof source === "string" ? false : api.validate(source);
				},
				compile: function(source) {
					return Promise.resolve().then(function() {
						return api.compile(typeof source === "string" ? readPackage(source, api) : source);
					});
				},
				instantiate: function(source, importObject) {
					return Promise.resolve().then(function() {
						const bytes = typeof source === "string" ? readPackage(source, api) : source;
						const numeric = typeof source === "string" && numericLoaders.get(api);
						if (numeric) {
							const linked = numeric(bytes, importObject);
							if (linked) return linked;
						}
						if (typeof __container_try_native_wasm === "function") {
							const native = __container_try_native_wasm(api, bytes, importObject);
							if (native) return native;
						}
						if (bytes instanceof ArrayBuffer || ArrayBuffer.isView(bytes)) {
							let module;
							try {
								module = new api.Module(bytes);
							} catch (error) {
								if (!(error instanceof RangeError)) throw error;
								return api.instantiate(bytes, importObject);
							}
							return {
								module,
								instance: new api.Instance(module, importObject)
							};
						}
						return api.instantiate(bytes, importObject);
					});
				}
			};
		}
		return function(target, options) {
			const root = target || globalThis;
			const force = !!(options && options.force);
			const existing = root.WebAssembly;
			const keep = !force && existing && typeof existing.Module === "function" && typeof existing.Instance === "function";
			if (keep) {
				if (!root.WXWebAssembly) root.WXWebAssembly = createWx(existing);
				return existing;
			}
			const api = createApi();
			root.WebAssembly = api;
			root.WXWebAssembly = createWx(api);
			return api;
		};
	})();
	__container_install_webassembly();
