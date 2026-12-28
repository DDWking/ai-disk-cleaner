// Shared drawing kit for the DashaoHuo product-flow scene.
// Everything here is a pure function of its arguments so frames stay deterministic.

import { clamp01, smoothstep } from './logoSplash.js';

export { clamp01, smoothstep };

export const FONT =
  '"Segoe UI", "Microsoft YaHei UI", "Microsoft YaHei", "PingFang SC", "Noto Sans CJK SC", system-ui, sans-serif';

let PR = 1;
export function setPixelRatio(pr) {
  PR = Math.max(1, pr || 1);
}

// ---------------------------------------------------------------- math / easing

export const lerp = (a, b, t) => a + (b - a) * t;

export function seg(t, a, b) {
  if (b <= a) return t >= b ? 1 : 0;
  return clamp01((t - a) / (b - a));
}

export const E = {
  linear: (t) => t,
  outCubic: (t) => 1 - Math.pow(1 - t, 3),
  outQuart: (t) => 1 - Math.pow(1 - t, 4),
  outQuint: (t) => 1 - Math.pow(1 - t, 5),
  inCubic: (t) => t * t * t,
  inOutCubic: (t) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2),
  inOutQuad: (t) => (t < 0.5 ? 2 * t * t : 1 - Math.pow(-2 * t + 2, 2) / 2),
  inOutSine: (t) => -(Math.cos(Math.PI * t) - 1) / 2,
  outBack: (t, s = 1.6) => 1 + (s + 1) * Math.pow(t - 1, 3) + s * Math.pow(t - 1, 2),
};

/** eased 0→1 progress of `t` between a and b */
export function tw(t, a, b, ease = E.outCubic) {
  return ease(seg(t, a, b));
}

/** 0→1→0 visibility window with soft edges */
export function win01(t, a, b, fin = 0.2, fout = 0.2) {
  return Math.min(seg(t, a, a + fin), 1 - seg(t, b - fout, b));
}

/** deterministic PRNG (mulberry32) */
export function rng(seed) {
  let a = seed >>> 0;
  return function () {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

// ---------------------------------------------------------------- colour

const HEX = /^#?([a-f\d]{2})([a-f\d]{2})([a-f\d]{2})$/i;

export function rgb(hex) {
  const m = HEX.exec(hex);
  if (!m) return [24, 24, 23];
  return [parseInt(m[1], 16), parseInt(m[2], 16), parseInt(m[3], 16)];
}

export function rgba(hex, a) {
  const [r, g, b] = rgb(hex);
  return `rgba(${r},${g},${b},${Math.max(0, Math.min(1, a)).toFixed(4)})`;
}

export function mix(a, b, t) {
  const A = rgb(a);
  const B = rgb(b);
  const u = clamp01(t);
  return `rgb(${Math.round(lerp(A[0], B[0], u))},${Math.round(lerp(A[1], B[1], u))},${Math.round(
    lerp(A[2], B[2], u),
  )})`;
}

export function mixRgba(a, b, t, alpha) {
  const A = rgb(a);
  const B = rgb(b);
  const u = clamp01(t);
  return `rgba(${Math.round(lerp(A[0], B[0], u))},${Math.round(lerp(A[1], B[1], u))},${Math.round(
    lerp(A[2], B[2], u),
  )},${Math.max(0, Math.min(1, alpha)).toFixed(4)})`;
}

// ---------------------------------------------------------------- shapes

export function rrSub(ctx, x, y, w, h, r) {
  const rad = Math.max(0, Math.min(r, w / 2, h / 2));
  ctx.moveTo(x + rad, y);
  ctx.arcTo(x + w, y, x + w, y + h, rad);
  ctx.arcTo(x + w, y + h, x, y + h, rad);
  ctx.arcTo(x, y + h, x, y, rad);
  ctx.arcTo(x, y, x + w, y, rad);
  ctx.closePath();
}

export function fillRR(ctx, x, y, w, h, r, fill) {
  if (w <= 0 || h <= 0) return;
  ctx.beginPath();
  rrSub(ctx, x, y, w, h, r);
  ctx.fillStyle = fill;
  ctx.fill();
}

export function strokeRR(ctx, x, y, w, h, r, stroke, lw = 1) {
  if (w <= 0 || h <= 0) return;
  ctx.beginPath();
  rrSub(ctx, x, y, w, h, r);
  ctx.strokeStyle = stroke;
  ctx.lineWidth = lw;
  ctx.stroke();
}

export function circle(ctx, cx, cy, r, fill) {
  if (r <= 0) return;
  ctx.beginPath();
  ctx.arc(cx, cy, r, 0, Math.PI * 2);
  ctx.fillStyle = fill;
  ctx.fill();
}

export function ring(ctx, cx, cy, r, stroke, lw) {
  if (r <= 0 || lw <= 0) return;
  ctx.beginPath();
  ctx.arc(cx, cy, r, 0, Math.PI * 2);
  ctx.strokeStyle = stroke;
  ctx.lineWidth = lw;
  ctx.stroke();
}

export function line(ctx, x1, y1, x2, y2, stroke, lw = 1) {
  ctx.beginPath();
  ctx.moveTo(x1, y1);
  ctx.lineTo(x2, y2);
  ctx.strokeStyle = stroke;
  ctx.lineWidth = lw;
  ctx.lineCap = 'round';
  ctx.stroke();
}

export function setShadow(ctx, color, blur, dy = 0) {
  ctx.shadowColor = color;
  ctx.shadowBlur = blur * PR;
  ctx.shadowOffsetX = 0;
  ctx.shadowOffsetY = dy * PR;
}

export function clearShadow(ctx) {
  ctx.shadowColor = 'rgba(0,0,0,0)';
  ctx.shadowBlur = 0;
  ctx.shadowOffsetX = 0;
  ctx.shadowOffsetY = 0;
}

// ---------------------------------------------------------------- text

export function setFont(ctx, size, weight = 400, family = FONT) {
  ctx.font = `${weight} ${size}px ${family}`;
}

/** measure a string without disturbing the caller's state */
export function textW(ctx, str, size, weight = 400, family = FONT) {
  ctx.save();
  setFont(ctx, size, weight, family);
  const w = ctx.measureText(str).width;
  ctx.restore();
  return w;
}

/**
 * Draw text. Returns the advance width.
 * o: { size, weight, color, align, baseline, alpha, family, ls }
 */
export function text(ctx, str, x, y, o = {}) {
  const {
    size = 14,
    weight = 400,
    color = '#181817',
    align = 'left',
    baseline = 'alphabetic',
    alpha = 1,
    family = FONT,
    ls = 0,
  } = o;
  if (alpha <= 0.004 || !str) return 0;
  ctx.save();
  ctx.globalAlpha *= Math.min(1, alpha);
  setFont(ctx, size, weight, family);
  ctx.fillStyle = color;
  ctx.textAlign = align;
  ctx.textBaseline = baseline;
  if (ls && 'letterSpacing' in ctx) ctx.letterSpacing = `${ls}px`;
  ctx.fillText(str, x, y);
  const w = ctx.measureText(str).width;
  ctx.restore();
  return w;
}

/** Right/left/center aligned text with tabular digits (no jitter while counting). */
export function numText(ctx, str, x, y, o = {}) {
  const {
    size = 14,
    weight = 600,
    color = '#181817',
    align = 'right',
    alpha = 1,
    family = FONT,
    baseline = 'alphabetic',
  } = o;
  if (alpha <= 0.004 || !str) return 0;
  ctx.save();
  ctx.globalAlpha *= Math.min(1, alpha);
  setFont(ctx, size, weight, family);
  ctx.fillStyle = color;
  ctx.textBaseline = baseline;
  const dw = ctx.measureText('0').width;
  const ws = [];
  let total = 0;
  for (const ch of str) {
    const w = /[0-9]/.test(ch) ? dw : ctx.measureText(ch).width;
    ws.push(w);
    total += w;
  }
  let cx = align === 'right' ? x - total : align === 'center' ? x - total / 2 : x;
  ctx.textAlign = 'left';
  for (let i = 0; i < str.length; i++) {
    ctx.fillText(str[i], cx, y);
    cx += ws[i];
  }
  ctx.restore();
  return total;
}

/** advance width of a string laid out with tabular digits (matches numText) */
export function numWidth(ctx, str, size, weight = 600, family = FONT) {
  ctx.save();
  setFont(ctx, size, weight, family);
  const dw = ctx.measureText('0').width;
  let total = 0;
  for (const ch of str) total += /[0-9]/.test(ch) ? dw : ctx.measureText(ch).width;
  ctx.restore();
  return total;
}

/** largest font size (<= size) at which `str` fits `maxW`, or 0 when nothing fits */
export function fitSize(ctx, str, maxW, size, weight = 600, minSize = 9) {
  for (let s = size; s >= minSize; s -= 0.5) {
    if (textW(ctx, str, s, weight) <= maxW) return s;
  }
  return 0;
}

export const TAU = Math.PI * 2;
export const D2R = Math.PI / 180;

/** damped spring 0→1 (overshoots, then settles). Pure function of (t - t0). */
export function spring(t, t0, { freq = 2.0, damp = 7 } = {}) {
  const u = t - t0;
  if (u <= 0) return 0;
  return 1 - Math.exp(-damp * u) * Math.cos(TAU * freq * u);
}

/** inverse of E.inOutSine */
export function invInOutSine(y) {
  return Math.acos(1 - 2 * clamp01(y)) / Math.PI;
}

export function polar(cx, cy, r, deg) {
  const a = deg * D2R;
  return [cx + r * Math.cos(a), cy + r * Math.sin(a)];
}

/** shortest signed angular delta (deg) from a to b */
export function angDelta(a, b) {
  let d = (b - a) % 360;
  if (d > 180) d -= 360;
  if (d < -180) d += 360;
  return d;
}

const NO_LINE_START = '，。、；：）」』！？…·';

/** greedy CJK-friendly wrap. Returns an array of lines. */
export function wrapLines(ctx, str, maxW, size, weight = 400) {
  const lines = [];
  let cur = '';
  for (const ch of str) {
    const test = cur + ch;
    if (cur && textW(ctx, test, size, weight) > maxW && !NO_LINE_START.includes(ch)) {
      lines.push(cur);
      cur = ch;
    } else {
      cur = test;
    }
  }
  if (cur) lines.push(cur);
  return lines;
}

export function fmtGB(v, digits = 1) {
  return `${v.toFixed(digits)} GB`;
}

// ---------------------------------------------------------------- icons
// All icons draw inside a box of side `s` centred on (cx, cy) with a stroke style.

function iconStroke(ctx, color, lw) {
  ctx.strokeStyle = color;
  ctx.lineWidth = lw;
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  ctx.stroke();
}

export const Icon = {
  bubble(ctx, cx, cy, s, color, lw = 1.7) {
    const w = s * 0.92;
    const h = s * 0.66;
    const x = cx - w / 2;
    const y = cy - h / 2 - s * 0.1;
    const r = s * 0.2;
    ctx.beginPath();
    ctx.moveTo(x + r, y);
    ctx.lineTo(x + w - r, y);
    ctx.arcTo(x + w, y, x + w, y + r, r);
    ctx.lineTo(x + w, y + h - r);
    ctx.arcTo(x + w, y + h, x + w - r, y + h, r);
    ctx.lineTo(cx + s * 0.06, y + h);
    ctx.lineTo(cx - s * 0.2, y + h + s * 0.2);
    ctx.lineTo(cx - s * 0.16, y + h);
    ctx.lineTo(x + r, y + h);
    ctx.arcTo(x, y + h, x, y + h - r, r);
    ctx.lineTo(x, y + r);
    ctx.arcTo(x, y, x + r, y, r);
    ctx.closePath();
    iconStroke(ctx, color, lw);
  },
  clock(ctx, cx, cy, s, color, lw = 1.7) {
    ctx.beginPath();
    ctx.arc(cx, cy, s * 0.42, 0, Math.PI * 2);
    ctx.moveTo(cx, cy - s * 0.24);
    ctx.lineTo(cx, cy);
    ctx.lineTo(cx + s * 0.18, cy + s * 0.1);
    iconStroke(ctx, color, lw);
  },
  bin(ctx, cx, cy, s, color, lw = 1.7) {
    const w = s * 0.62;
    ctx.beginPath();
    ctx.moveTo(cx - w / 2 - s * 0.1, cy - s * 0.24);
    ctx.lineTo(cx + w / 2 + s * 0.1, cy - s * 0.24);
    ctx.moveTo(cx - s * 0.14, cy - s * 0.24);
    ctx.lineTo(cx - s * 0.1, cy - s * 0.4);
    ctx.lineTo(cx + s * 0.1, cy - s * 0.4);
    ctx.lineTo(cx + s * 0.14, cy - s * 0.24);
    ctx.moveTo(cx - w / 2, cy - s * 0.24);
    ctx.lineTo(cx - w / 2 + s * 0.06, cy + s * 0.42);
    ctx.lineTo(cx + w / 2 - s * 0.06, cy + s * 0.42);
    ctx.lineTo(cx + w / 2, cy - s * 0.24);
    ctx.moveTo(cx - s * 0.1, cy - s * 0.06);
    ctx.lineTo(cx - s * 0.08, cy + s * 0.24);
    ctx.moveTo(cx + s * 0.1, cy - s * 0.06);
    ctx.lineTo(cx + s * 0.08, cy + s * 0.24);
    iconStroke(ctx, color, lw);
  },
  box(ctx, cx, cy, s, color, lw = 1.7) {
    const R = s * 0.46;
    const pts = [];
    for (let i = 0; i < 6; i++) {
      const a = (-90 + i * 60) * (Math.PI / 180);
      pts.push([cx + R * Math.cos(a), cy + R * Math.sin(a)]);
    }
    ctx.beginPath();
    ctx.moveTo(pts[0][0], pts[0][1]);
    for (let i = 1; i < 6; i++) ctx.lineTo(pts[i][0], pts[i][1]);
    ctx.closePath();
    ctx.moveTo(pts[0][0], pts[0][1]);
    ctx.lineTo(cx, cy);
    ctx.lineTo(pts[2][0], pts[2][1]);
    ctx.moveTo(cx, cy);
    ctx.lineTo(pts[4][0], pts[4][1]);
    iconStroke(ctx, color, lw);
  },
  layers(ctx, cx, cy, s, color, lw = 1.7) {
    const w = s * 0.46;
    const d = s * 0.2;
    ctx.beginPath();
    for (let i = 0; i < 3; i++) {
      const oy = cy - s * 0.26 + i * s * 0.26;
      ctx.moveTo(cx - w, oy);
      ctx.lineTo(cx, oy - d);
      ctx.lineTo(cx + w, oy);
      ctx.lineTo(cx, oy + d);
      ctx.closePath();
    }
    iconStroke(ctx, color, lw);
  },
  image(ctx, cx, cy, s, color, lw = 1.7) {
    const w = s * 0.86;
    const h = s * 0.68;
    const x = cx - w / 2;
    const y = cy - h / 2;
    ctx.beginPath();
    rrSub(ctx, x, y, w, h, s * 0.14);
    ctx.moveTo(x + w * 0.14, y + h * 0.74);
    ctx.lineTo(x + w * 0.4, y + h * 0.42);
    ctx.lineTo(x + w * 0.56, y + h * 0.6);
    ctx.lineTo(x + w * 0.68, y + h * 0.48);
    ctx.lineTo(x + w * 0.88, y + h * 0.74);
    iconStroke(ctx, color, lw);
    ctx.beginPath();
    ctx.arc(x + w * 0.72, y + h * 0.28, s * 0.06, 0, Math.PI * 2);
    iconStroke(ctx, color, lw);
  },
  sparkle(ctx, cx, cy, s, color, fill = true) {
    const star = (x, y, r) => {
      ctx.moveTo(x, y - r);
      ctx.quadraticCurveTo(x + r * 0.18, y - r * 0.18, x + r, y);
      ctx.quadraticCurveTo(x + r * 0.18, y + r * 0.18, x, y + r);
      ctx.quadraticCurveTo(x - r * 0.18, y + r * 0.18, x - r, y);
      ctx.quadraticCurveTo(x - r * 0.18, y - r * 0.18, x, y - r);
      ctx.closePath();
    };
    ctx.beginPath();
    star(cx - s * 0.06, cy + s * 0.04, s * 0.38);
    star(cx + s * 0.3, cy - s * 0.28, s * 0.18);
    if (fill) {
      ctx.fillStyle = color;
      ctx.fill();
    } else {
      iconStroke(ctx, color, 1.5);
    }
  },
  check(ctx, cx, cy, s, color, lw = 2) {
    ctx.beginPath();
    ctx.moveTo(cx - s * 0.3, cy + s * 0.02);
    ctx.lineTo(cx - s * 0.08, cy + s * 0.24);
    ctx.lineTo(cx + s * 0.32, cy - s * 0.22);
    iconStroke(ctx, color, lw);
  },
  lock(ctx, cx, cy, s, color, lw = 1.7) {
    const w = s * 0.62;
    const h = s * 0.46;
    ctx.beginPath();
    rrSub(ctx, cx - w / 2, cy - h / 2 + s * 0.12, w, h, s * 0.12);
    ctx.moveTo(cx - s * 0.19, cy - h / 2 + s * 0.12);
    ctx.lineTo(cx - s * 0.19, cy - s * 0.12);
    ctx.arc(cx, cy - s * 0.12, s * 0.19, Math.PI, 0);
    ctx.lineTo(cx + s * 0.19, cy - h / 2 + s * 0.12);
    iconStroke(ctx, color, lw);
  },
  undo(ctx, cx, cy, s, color, lw = 1.7) {
    ctx.beginPath();
    ctx.arc(cx + s * 0.02, cy + s * 0.04, s * 0.3, -Math.PI * 0.95, Math.PI * 0.55);
    ctx.moveTo(cx - s * 0.34, cy - s * 0.22);
    ctx.lineTo(cx - s * 0.3, cy + s * 0.02);
    ctx.lineTo(cx - s * 0.06, cy - s * 0.04);
    iconStroke(ctx, color, lw);
  },
  shield(ctx, cx, cy, s, color, lw = 1.7) {
    ctx.beginPath();
    ctx.moveTo(cx, cy - s * 0.42);
    ctx.lineTo(cx + s * 0.34, cy - s * 0.28);
    ctx.lineTo(cx + s * 0.34, cy + s * 0.02);
    ctx.quadraticCurveTo(cx + s * 0.3, cy + s * 0.3, cx, cy + s * 0.44);
    ctx.quadraticCurveTo(cx - s * 0.3, cy + s * 0.3, cx - s * 0.34, cy + s * 0.02);
    ctx.lineTo(cx - s * 0.34, cy - s * 0.28);
    ctx.closePath();
    ctx.moveTo(cx - s * 0.14, cy + s * 0.02);
    ctx.lineTo(cx - s * 0.02, cy + s * 0.14);
    ctx.lineTo(cx + s * 0.16, cy - s * 0.1);
    iconStroke(ctx, color, lw);
  },
  arrowRight(ctx, cx, cy, s, color, lw = 1.8) {
    ctx.beginPath();
    ctx.moveTo(cx - s * 0.3, cy);
    ctx.lineTo(cx + s * 0.3, cy);
    ctx.moveTo(cx + s * 0.08, cy - s * 0.22);
    ctx.lineTo(cx + s * 0.3, cy);
    ctx.lineTo(cx + s * 0.08, cy + s * 0.22);
    iconStroke(ctx, color, lw);
  },
  disk(ctx, cx, cy, s, color, lw = 1.7) {
    ctx.beginPath();
    ctx.arc(cx, cy, s * 0.42, 0, Math.PI * 2);
    ctx.moveTo(cx + s * 0.14, cy);
    ctx.arc(cx, cy, s * 0.14, 0, Math.PI * 2);
    iconStroke(ctx, color, lw);
  },
};

// ---------------------------------------------------------------- composite widgets

/**
 * Pill label. Returns its width.
 * o: { size, h, padX, bg, fg, border, align ('left'|'right'|'center' => x is the anchor), alpha, icon, weight }
 */
export function chip(ctx, str, x, y, o = {}) {
  const {
    size = 11.5,
    h = 22,
    padX = 9,
    bg = '#f1eee6',
    fg = '#181817',
    border = null,
    align = 'left',
    alpha = 1,
    weight = 600,
    icon = null,
    iconColor = null,
  } = o;
  if (alpha <= 0.004) return 0;
  const tw_ = textW(ctx, str, size, weight);
  const iconW = icon ? size + 5 : 0;
  const w = tw_ + padX * 2 + iconW;
  const x0 = align === 'right' ? x - w : align === 'center' ? x - w / 2 : x;
  ctx.save();
  ctx.globalAlpha *= Math.min(1, alpha);
  fillRR(ctx, x0, y, w, h, h / 2, bg);
  if (border) strokeRR(ctx, x0 + 0.5, y + 0.5, w - 1, h - 1, h / 2, border, 1);
  if (icon) icon(ctx, x0 + padX + size / 2, y + h / 2, size, iconColor || fg);
  text(ctx, str, x0 + padX + iconW, y + h / 2 + 0.5, {
    size,
    weight,
    color: fg,
    baseline: 'middle',
  });
  ctx.restore();
  return w;
}

/**
 * Button. Returns its rect.
 * o: { size, h, padX, bg, fg, border, alpha, icon, iconColor, weight, radius, shadow, scale }
 */
export function button(ctx, label, x, y, o = {}) {
  const {
    size = 12.5,
    h = 28,
    padX = 11,
    bg = '#181817',
    fg = '#fffdf9',
    border = null,
    alpha = 1,
    weight = 600,
    icon = null,
    iconColor = null,
    radius = 8,
    shadow = null,
    scale = 1,
    w: fixedW = 0,
    center = false,
  } = o;
  const tw_ = textW(ctx, label, size, weight);
  const iconW = icon ? size + 6 : 0;
  const w = fixedW || tw_ + padX * 2 + iconW;
  if (alpha <= 0.004) return { x, y, w, h };
  ctx.save();
  ctx.globalAlpha *= Math.min(1, alpha);
  if (scale !== 1) {
    ctx.translate(x + w / 2, y + h / 2);
    ctx.scale(scale, scale);
    ctx.translate(-(x + w / 2), -(y + h / 2));
  }
  if (shadow) setShadow(ctx, shadow, 14, 5);
  fillRR(ctx, x, y, w, h, radius, bg);
  clearShadow(ctx);
  if (border) strokeRR(ctx, x + 0.5, y + 0.5, w - 1, h - 1, radius, border, 1);
  const contentW = tw_ + iconW;
  const cx0 = center ? x + (w - contentW) / 2 : x + padX;
  if (icon) icon(ctx, cx0 + size / 2, y + h / 2, size, iconColor || fg);
  text(ctx, label, cx0 + iconW, y + h / 2 + 0.5, { size, weight, color: fg, baseline: 'middle' });
  ctx.restore();
  return { x, y, w, h };
}
