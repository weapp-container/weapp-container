// CommonJS in WeChat, QuickJS and V8. The typed probe reuses the first two
// function bodies verbatim; only their signatures differ.
function scalar(count, tick) {
    let sum = 0;
    for (let i = 0; i < count; i++) {
        const x = (i * 73 + tick * 17) % 375;
        const y = (i * 47 + tick * 13) % 667;
        sum += (x & 255) * (4 * i % 7 + 1);
        sum += (x >> 8) * ((4 * i + 1) % 7 + 1);
        sum += (y & 255) * ((4 * i + 2) % 7 + 1);
        sum += (y >> 8) * ((4 * i + 3) % 7 + 1);
    }
    return sum;
}

function project(count, tick) {
    const xy = new Uint8Array(count * 4);
    for (let i = 0; i < count; i++) {
        const x = (i * 73 + tick * 17) % 375;
        const y = (i * 47 + tick * 13) % 667;
        xy[4*i] = x & 255;
        xy[4*i+1] = x >> 8;
        xy[4*i+2] = y & 255;
        xy[4*i+3] = y >> 8;
    }
    let sum = 0;
    for (let i = 0; i < xy.length; i++) sum += xy[i] * (i % 7 + 1);
    return sum;
}

// Each iteration multiplies two different 4x4 matrices. Integer-valued
// elements keep the weighted checksum exact under IEEE 754 arithmetic.
function matrix(count, tick) {
    const left = new Float64Array(16);
    const right = new Float64Array(16);
    let sum = 0;
    for (let n = 0; n < count; n++) {
        for (let i = 0; i < 16; i++) {
            left[i] = (i * 17 + n + tick) % 31 - 15;
            right[i] = (i * 13 + 3 * n + tick) % 29 - 14;
        }
        for (let row = 0; row < 4; row++) {
            for (let col = 0; col < 4; col++) {
                let dot = 0;
                for (let k = 0; k < 4; k++) dot += left[row * 4 + k] * right[k * 4 + col];
                sum += dot * (row * 4 + col + 1);
            }
        }
    }
    return sum;
}

function run(name, count, calls, seed) {
    const fn = name === 'matrix' ? matrix : name === 'project' ? project : name === 'scalar' ? scalar : null;
    if (!fn) throw new Error('unknown workload: ' + name);
    let sum = 0;
    for (let i = 0; i < calls; i++) sum += fn(count, seed + i);
    return sum;
}

// Date.now has the same units on all three surfaces. Scale the number of
// complete eight-seed blocks for timer resolution, never the work per call.
function suite() {
    const report = {};
    for (const name of ['scalar', 'project', 'matrix']) {
        const count = name === 'matrix' ? 256 : 4096;
        const block = () => run(name, count, 8, 7);
        const checksum = block();
        let blocks = 1;
        function sample() {
            let result = 0;
            const start = Date.now();
            for (let j = 0; j < blocks; j++) result += block();
            const ms = Date.now() - start;
            if (result !== checksum * blocks) throw new Error(name + ': checksum changed');
            return ms;
        }
        // A GC pause can falsely finish calibration; tier-up can make a
        // formerly long batch too short. Require two warmups and seven full
        // samples at the same resolution, restarting after any short batch.
        const samples = [];
        while (samples.length < 9) {
            const elapsed = sample();
            if (elapsed < 20) {
                if (blocks === 4096) throw new Error(name + ': insufficient timer resolution');
                blocks *= 2;
                samples.length = 0;
            } else {
                samples.push(elapsed);
            }
        }
        report[name] = { count, checksum, calls: blocks * 8, samplesMs: samples.slice(2) };
    }
    if (report.scalar.checksum !== report.project.checksum) throw new Error('coordinate mismatch');
    return report;
}

exports.scalar = scalar;
exports.project = project;
exports.matrix = matrix;
exports.run = run;
exports.suite = suite;
