// 离屏纹理按快照一次性回放；超出支持范围或预算时不提交部分图像。
function __container_offscreen_rasterize(width, height, commands, parseColor, tile) {
  if (!Number.isInteger(width) || !Number.isInteger(height) || width < 1 || height < 1 ||
      width > 2048 || height > 2048 || !Array.isArray(commands) || commands.length > 131072) return null;
  // Atlas readers request one newly clipped glyph at a time. Keep paths in
  // canvas coordinates, but neither allocate nor rasterize the rest of the page.
  const ox = tile ? tile.x : 0, oy = tile ? tile.y : 0;
  const stride = tile ? tile.width : width, rows = tile ? tile.height : height;
  const pixels = new Uint8Array(stride * rows * 4);
  const coverage = new Float32Array(width);
  const crossings = new Float64Array(4096), directions = new Int8Array(4096);
  const stack = [], black = [0, 0, 0, 255];
  let s = { a: 1, b: 0, c: 0, d: 1, e: 0, f: 0,
    left: Math.max(0,ox), top: Math.max(0,oy), right: Math.min(width,ox+stride), bottom: Math.min(height,oy+rows),
    fill: black, stroke: black, lineWidth: 1, alpha: 1, size: 10, align: 'start', baseline: 'alphabetic' };
  let pixelBudget = 32000000, edgeBudget = 48000000, pointBudget = 524288;
  let paths = [], current = null, clipRect = null;
  const tau = Math.PI * 2;
  function X(x, y) { return s.a * x + s.c * y + s.e; }
  function Y(x, y) { return s.b * x + s.d * y + s.f; }
  function point(x, y, move) {
    clipRect = null;
    if (move || !current) {
      current = [];
      paths.push(current);
    }
    current.push(x, y);
    pointBudget--;
  }
  function rectangle(x, y, w, h) {
    return [X(x,y), Y(x,y), X(x+w,y), Y(x+w,y), X(x+w,y+h), Y(x+w,y+h), X(x,y+h), Y(x,y+h), X(x,y), Y(x,y)];
  }
  function gradient(v, pairs) {
    if (!Array.isArray(v) || (v.length !== 4 && v.length !== 6) || !v.every(Number.isFinite) ||
        !Array.isArray(pairs) || pairs.length > 16) return null;
    if (!pairs.length) return [0,0,0,0];
    const stops = [];
    for (const pair of pairs) {
      if (!Array.isArray(pair) || !Number.isFinite(pair[0]) || pair[0] < 0 || pair[0] > 1) return null;
      const color = parseColor(pair[1]);
      if (!color) return null;
      stops.push({ offset: pair[0], color });
    }
    stops.sort((a, b) => a.offset - b.offset);
    const radial = v.length === 6, i = radial ? 3 : 2;
    const dx = v[i] - v[0], dy = v[i+1] - v[1], dr = radial ? v[5] - v[2] : 0;
    // 仅接受外圆包住内圆的径向渐变，此时每个点只有一个有效根。
    const k = radial ? dr * dr - dx * dx - dy * dy : dx * dx + dy * dy;
    if (!dx && !dy && !dr) return [0,0,0,0];
    if (!(k > 0) || (radial && (v[2] < 0 || dr <= 0))) return null;
    return { stops, radial, x: v[0], y: v[1], r: v[2], dx, dy, dr, k };
  }
  function draw(shapes, style, stroke, text) {
    const det = s.a * s.d - s.b * s.c;
    if (!det) return true;
    let left = text ? s.left : width, right = text ? s.right : 0;
    let top = text ? s.top : height, bottom = text ? s.bottom : 0, count = 0;
    for (const p of shapes) {
      count += p.length / 2;
      edgeBudget -= p.length / 2;
      if (count > crossings.length || edgeBudget < 0) return false;
      for (let i = 0; i < p.length; i += 2) {
        left = Math.min(left, p[i]); right = Math.max(right, p[i]);
        top = Math.min(top, p[i+1]); bottom = Math.max(bottom, p[i+1]);
      }
    }
    const radius = stroke ? s.lineWidth / 2 : 0;
    const padX = radius * Math.hypot(s.a, s.c), padY = radius * Math.hypot(s.b, s.d);
    left = Math.max(s.left, Math.floor(left - padX)); right = Math.min(s.right, Math.ceil(right + padX));
    top = Math.max(s.top, Math.floor(top - padY)); bottom = Math.min(s.bottom, Math.ceil(bottom + padY));
    if (right <= left || bottom <= top) return true;
    let mask = null;
    if (text) {
      const args = text.args;
      mask = __container_offscreen_text(args[0], s.size, text.face, {
        __proto__:null, left, top, width:right-left, height:bottom-top, pixelBudget,
        matrix:[s.a,s.b,s.c,s.d,s.e,s.f], x:args[1], y:args[2],
        align:s.align, baseline:s.baseline, stroke:text.op === 'strokeText' ? s.lineWidth : 0,
        maxWidth:args.length === 4 ? args[3] : undefined
      });
      // Native clips transformed ink before allocating. Its little-endian
      // header gives device x/y/width/height followed by tightly packed A8.
      if (!mask || mask.length < 8) return false;
      const mx = mask[0] | mask[1] << 8, my = mask[2] | mask[3] << 8;
      const mw = mask[4] | mask[5] << 8, mh = mask[6] | mask[7] << 8;
      if (mask.length !== 8 + mw * mh) return false;
      if (!mw || !mh) return true;
      if (mx < left || my < top || mx + mw > right || my + mh > bottom) return false;
      left = mx; top = my; right = mx + mw; bottom = my + mh;
    }
    const area = (right - left) * (bottom - top);
    pixelBudget -= area;
    edgeBudget -= count * (stroke ? area : 2 * (bottom - top));
    if (!(pixelBudget >= 0 && edgeBudget >= 0)) return false;
    const ia = s.d / det, ib = -s.b / det, ic = -s.c / det, id = s.a / det;
    const strokeScale = stroke ? Math.sqrt(Math.abs(det)) : 0;
    const g = style && style.stops ? style : null;
    // 路径在建点时变换；描边宽度和渐变则使用绘制时的坐标系。
    const lines = [];
    if (stroke) {
      for (const p of shapes) {
        const closed = p[0] === p[p.length-2] && p[1] === p[p.length-1];
        for (let i = 2; i < p.length; i += 2) {
          const x = p[i-2] - s.e, y = p[i-1] - s.f, dx = p[i] - p[i-2], dy = p[i+1] - p[i-1];
          const u = ia * dx + ic * dy, v = ib * dx + id * dy, length = u*u + v*v;
          if (length) lines.push({ x: ia*x + ic*y, y: ib*x + id*y, u, v, length,
            start: !closed && i === 2, end: !closed && i === p.length-2 });
        }
      }
    }
    for (let row = top; row < bottom; row++) {
      if (!stroke && !mask) {
        coverage.fill(0, left, right);
        // 两条子扫描线，横向按实际覆盖长度累加，非零环绕规则。
        for (let y = row + 0.25; y < row + 1; y += 0.5) {
          let n = 0;
          for (const p of shapes) {
            for (let i = 0, j = p.length - 2; i < p.length; j = i, i += 2) {
              const y0 = p[j+1], y1 = p[i+1];
              if ((y0 > y) === (y1 > y)) continue;
              const x = p[j] + (y - y0) * (p[i] - p[j]) / (y1 - y0);
              let k = n++;
              while (k && crossings[k-1] > x) {
                if (--edgeBudget < 0) return false;
                crossings[k] = crossings[k-1]; directions[k] = directions[k-1]; k--;
              }
              crossings[k] = x; directions[k] = y1 > y0 ? 1 : -1;
            }
          }
          let winding = 0, start = 0;
          for (let i = 0; i < n; i++) {
            if (!winding) start = Math.max(left, crossings[i]);
            winding += directions[i];
            if (winding) continue;
            const end = Math.min(right, crossings[i]);
            if (end <= start) continue;
            for (let x = Math.floor(start); x < end; x++) coverage[x] += (Math.min(x+1, end) - Math.max(x, start)) * 0.5;
          }
        }
      }
      for (let x = left, index = ((row - oy) * stride + left - ox) * 4; x < right; x++, index += 4) {
        let amount = mask ? mask[8 + (row-top)*(right-left) + x-left] / 255 : coverage[x], u = 0, v = 0;
        if (stroke || g) {
          u = ia * (x + 0.5 - s.e) + ic * (row + 0.5 - s.f);
          v = ib * (x + 0.5 - s.e) + id * (row + 0.5 - s.f);
        }
        if (stroke) {
          let distance = Infinity;
          for (let i = 0; i < lines.length; i++) {
            const l = lines[i], dx = u - l.x, dy = v - l.y;
            let t = (dx*l.u + dy*l.v) / l.length;
            if ((t < 0 && l.start) || (t > 1 && l.end)) continue;
            t = Math.max(0, Math.min(1, t));
            const ex = dx - t*l.u, ey = dy - t*l.v;
            distance = Math.min(distance, ex*ex + ey*ey);
          }
          amount = Math.min(1, 0.5 + (radius - Math.sqrt(distance)) * strokeScale);
        }
        if (!(amount > 0)) continue;
        if (!style) {
          pixels[index+3] = Math.round(pixels[index+3] * (1 - amount));
          if (!pixels[index+3]) pixels[index] = pixels[index+1] = pixels[index+2] = 0;
          continue;
        }
        let r = style[0], green = style[1], b = style[2], a = style[3];
        if (g) {
          u -= g.x; v -= g.y;
          const dot = u*g.dx + v*g.dy;
          let t = dot / g.k;
          if (g.radial) {
            const q = dot + g.r*g.dr;
            t = (Math.sqrt(Math.max(0, q*q + g.k*(u*u + v*v - g.r*g.r))) - q) / g.k;
          }
          const stops = g.stops;
          let i = 0;
          while (i < stops.length && t >= stops[i].offset) i++;
          const lo = stops[Math.max(0, i-1)], hi = stops[Math.min(i, stops.length-1)];
          const f = lo === hi ? 0 : (t - lo.offset) / (hi.offset - lo.offset);
          r = lo.color[0]*(1-f) + hi.color[0]*f; green = lo.color[1]*(1-f) + hi.color[1]*f;
          b = lo.color[2]*(1-f) + hi.color[2]*f; a = lo.color[3]*(1-f) + hi.color[3]*f;
        }
        a *= s.alpha * amount;
        if (!a) continue;
        const dst = pixels[index+3] * (1 - a/255), alpha = a + dst;
        pixels[index] = Math.round((r*a + pixels[index]*dst) / alpha);
        pixels[index+1] = Math.round((green*a + pixels[index+1]*dst) / alpha);
        pixels[index+2] = Math.round((b*a + pixels[index+2]*dst) / alpha);
        pixels[index+3] = Math.round(alpha);
      }
    }
    return true;
  }
  for (const cmd of commands) {
    const v = cmd.args, op = cmd.op;
    if (!Array.isArray(v) || v.length > 6) return null;
    const x = v[0], y = v[1];
    const text = op === 'fillText' || op === 'strokeText';
    if (op !== 'setFillStyle' && op !== 'setStrokeStyle' && op !== 'setLineJoin' && op !== 'setGlobalCompositeOperation' &&
        op !== 'setTextAlign' && op !== 'setTextBaseline') {
      for (let i = text ? 1 : 0; i < v.length; i++) {
        if (!Number.isFinite(v[i]) && !(op === 'arc' && i === 5 && typeof v[i] === 'boolean')) return null;
      }
    }
    switch (op) {
      case 'save':
        if (stack.length >= 256) return null;
        stack.push({ ...s }); break;
      case 'restore': if (stack.length) s = stack.pop(); break;
      case 'setFillStyle': case 'setStrokeStyle': {
        const style = v.length === 3 ? gradient(v[1],v[2]) : parseColor(x);
        if (!style) return null;
        s[op === 'setFillStyle' ? 'fill' : 'stroke'] = style; break;
      }
      case 'setGlobalCompositeOperation': if (x !== 'source-over') return null; break;
      case 'setGlobalAlpha': if (!(x >= 0 && x <= 1)) return null; s.alpha = x; break;
      case 'setFontSize': s.size = x; break;
      case 'setTextAlign': s.align = x; break;
      case 'setTextBaseline': s.baseline = x; break;
      case 'fillText': case 'strokeText':
        if (typeof x !== 'string' || v.length < 3 || v.length > 4) return null;
        if (x && (v.length < 4 || v[3] > 0) && !draw([], op === 'fillText' ? s.fill : s.stroke, false, cmd)) return null;
        break;
      case 'setLineJoin': if (x !== 'round') return null; break;
      case 'setLineWidth': if (!(x > 0)) return null; s.lineWidth = x; break;
      case 'translate': s.e = X(x,y); s.f = Y(x,y); break;
      case 'scale': s.a *= x; s.b *= x; s.c *= y; s.d *= y; break;
      case 'rotate': case 'transform': case 'setTransform': {
        const m = op === 'rotate' ? [Math.cos(x), Math.sin(x), -Math.sin(x), Math.cos(x), 0, 0] : v;
        if (m.length !== 6) return null;
        const { a, b, c, d } = s;
        if (op === 'setTransform') [s.a,s.b,s.c,s.d,s.e,s.f] = m;
        else {
          s.e = X(m[4],m[5]); s.f = Y(m[4],m[5]);
          s.a = a*m[0] + c*m[1]; s.b = b*m[0] + d*m[1];
          s.c = a*m[2] + c*m[3]; s.d = b*m[2] + d*m[3];
        }
        break;
      }
      case 'beginPath': paths = []; current = clipRect = null; break;
      case 'moveTo': case 'lineTo': point(X(x,y), Y(x,y), op === 'moveTo'); break;
      case 'closePath':
        if (current && current !== clipRect) point(current[0], current[1], false);
        break;
      case 'rect':
        current = rectangle(x,y,v[2],v[3]);
        clipRect = !paths.length && ((!s.b && !s.c) || (!s.a && !s.d)) ? current : null;
        paths.push(current); pointBudget -= 5; break;
      case 'clip':
        if (!clipRect || v.length) return null;
        s.left = Math.max(s.left, Math.round(Math.min(clipRect[0], clipRect[4])));
        s.right = Math.min(s.right, Math.round(Math.max(clipRect[0], clipRect[4])));
        s.top = Math.max(s.top, Math.round(Math.min(clipRect[1], clipRect[5])));
        s.bottom = Math.min(s.bottom, Math.round(Math.max(clipRect[1], clipRect[5])));
        break;
      case 'arc': {
        const r = v[2], start = v[3], sign = v[5] ? -1 : 1;
        let span = (v[4] - start) * sign;
        if (span < 0) span = (span % tau + tau) % tau;
        span = Math.min(span, tau);
        const size = r * Math.hypot(s.a,s.b,s.c,s.d);
        const steps = Math.max(1, Math.ceil(span * Math.sqrt(size * 1.5)));
        if (!(steps <= 2048)) return null;
        for (let i = 0; i <= steps; i++) {
          const angle = i === steps && span === tau ? start : start + sign * span * i / steps;
          const u = x + r * Math.cos(angle), w = y + r * Math.sin(angle);
          point(X(u,w), Y(u,w), false);
        }
        break;
      }
      case 'quadraticCurveTo': case 'bezierCurveTo': {
        const cubic = op === 'bezierCurveTo', n = cubic ? 4 : 2;
        const bx = X(x,y), by = Y(x,y), cx = X(v[2],v[3]), cy = Y(v[2],v[3]);
        if (!current) point(bx,by,true);
        const ax = current[current.length-2], ay = current[current.length-1];
        const dx = X(v[n],v[n+1]), dy = Y(v[n],v[n+1]);
        const bend = Math.max(Math.hypot(ax-2*bx+cx,ay-2*by+cy), cubic ? Math.hypot(bx-2*cx+dx,by-2*cy+dy) : 0);
        const steps = Math.max(1, Math.ceil(Math.sqrt(bend * (cubic ? 6 : 2))));
        if (!(steps <= 2048)) return null;
        for (let i = 1; i <= steps; i++) {
          const t = i/steps, u = 1-t, a = cubic ? u*u*u : u*u, b = cubic ? 3*u*u*t : 2*u*t;
          const c = cubic ? 3*u*t*t : 0, d = cubic ? t*t*t : t*t;
          point(a*ax+b*bx+c*cx+d*dx, a*ay+b*by+c*cy+d*dy, false);
        }
        break;
      }
      case 'fill': case 'stroke':
        if (v.length || !draw(paths, s[op], op === 'stroke')) return null;
        break;
      case 'fillRect': case 'strokeRect': case 'clearRect':
        if (!draw([rectangle(x,y,v[2],v[3])], op === 'clearRect' ? null : op === 'fillRect' ? s.fill : s.stroke, op === 'strokeRect')) return null;
        break;
      default: return null;
    }
    if (pointBudget < 0 || !Number.isFinite(s.a + s.b + s.c + s.d + s.e + s.f)) return null;
  }
  return pixels;
}
