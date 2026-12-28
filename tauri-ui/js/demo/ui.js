// All painters for the DashaoHuo ring-first film. Pure functions of (ctx, layout, state).
// 概览页：圆环是主角；文件浏览 / 回收记录：完整、有分量的真实界面。

import {
  AI_KEY_LEN,
  CANDIDATES,
  DEMO_CHECK,
  DEMO_DETAIL,
  DISK,
  DRILL_TOTAL,
  FILE_ROWS,
  FOLDER_AFTER,
  FOLDER_TOTAL,
  FREED,
  OTHER_DISK,
  RECYCLE_ROWS,
  RESCAN_TOTAL,
  SELECTED,
  TL,
  VERDICTS,
} from './data.js';
import { CX, CY, PAGE, PANEL_W, PIP, RECYCLE, RESCAN, RING, SEAM } from './layout.js';
import { OV_C, OV_D, SUB_OV, lumOf } from './state.js';
import {
  D2R,
  E,
  Icon,
  angDelta,
  chip,
  circle,
  clamp01,
  clearShadow,
  fillRR,
  fmtGB,
  lerp,
  mix,
  mixRgba,
  numText,
  numWidth,
  rgba,
  ring,
  seg,
  setShadow,
  spring,
  strokeRR,
  text,
  textW,
  win01,
  wrapLines,
} from './kit.js';
import { fillSector, makeProjector, paintBlock, paintBlade, paintRing, paintRim, paintTrack } from './ring.js';

const INK = '#181817';
const INK2 = '#5b574f';
const INK3 = '#8d887e';
const SURFACE = '#fffef9';
const TRACK = '#ebe6da';
const HAIR = 'rgba(24,24,23,0.16)';
const HAIR2 = 'rgba(24,24,23,0.09)';
const OK_GREEN = '#2f7d63';

// ------------------------------------------------------------------ backdrop

export function paintBackdrop(ctx, width, height, mode) {
  if (mode === 'dark') {
    const grad = ctx.createRadialGradient(
      width * 0.5,
      height * 0.46,
      40,
      width * 0.5,
      height * 0.5,
      Math.max(width, height) * 0.72,
    );
    grad.addColorStop(0, '#1f2228');
    grad.addColorStop(1, '#121418');
    ctx.fillStyle = grad;
    ctx.fillRect(0, 0, width, height);
    return;
  }
  if (mode === 'checker') {
    const cell = 20;
    ctx.fillStyle = '#f3f2ee';
    ctx.fillRect(0, 0, width, height);
    ctx.fillStyle = '#e5e3dc';
    for (let y = 0; y < height; y += cell) {
      for (let x = ((y / cell) % 2) * cell; x < width; x += cell * 2) {
        ctx.fillRect(x, y, cell, cell);
      }
    }
    return;
  }
  if (mode === 'desktop') {
    const bg = ctx.createLinearGradient(0, 0, width, height);
    bg.addColorStop(0, '#e9edf3');
    bg.addColorStop(0.55, '#eef1f5');
    bg.addColorStop(1, '#e3e8f0');
    ctx.fillStyle = bg;
    ctx.fillRect(0, 0, width, height);
    const glow = ctx.createRadialGradient(width * 0.5, height * 0.46, 20, width * 0.5, height * 0.46, 420);
    glow.addColorStop(0, 'rgba(255, 255, 255, 0.55)');
    glow.addColorStop(1, 'rgba(255, 255, 255, 0)');
    ctx.fillStyle = glow;
    ctx.fillRect(0, 0, width, height);
    return;
  }
  const bg = ctx.createRadialGradient(
    width * 0.5,
    height * 0.46,
    30,
    width * 0.5,
    height * 0.5,
    Math.max(width, height) * 0.72,
  );
  bg.addColorStop(0, '#fffefd');
  bg.addColorStop(0.6, '#fcfbf8');
  bg.addColorStop(1, '#f3f0e8');
  ctx.fillStyle = bg;
  ctx.fillRect(0, 0, width, height);
}

// ------------------------------------------------------------------ small parts

function withAlpha(ctx, a, fn) {
  if (a <= 0.003) return;
  ctx.save();
  ctx.globalAlpha *= Math.min(1, a);
  fn();
  ctx.restore();
}

// ---- 悬浮微交互辅助绘制（仅在 S.hoverFx 激活且进度 > 0.002 时调用，纯 demo 回放零开销零像素变化）

function paintEntryFill(ctx, r, radius, fx, fillColor) {
  if (!fx || fx.p <= 0.003) return;
  const cx = r.x + (fx.entryX ?? 0.5) * r.w;
  const cy = r.y + (fx.entryY ?? 0.5) * r.h;
  const maxR = Math.hypot(Math.max(cx - r.x, r.x + r.w - cx), Math.max(cy - r.y, r.y + r.h - cy)) + 4;
  const curR = maxR * E.outCubic(clamp01(fx.p));
  if (curR <= 0.5) return;
  ctx.save();
  ctx.beginPath();
  rrSubPath(ctx, r.x, r.y, r.w, r.h, radius);
  ctx.clip();
  ctx.beginPath();
  ctx.arc(cx, cy, curR, 0, Math.PI * 2);
  ctx.fillStyle = fillColor;
  ctx.fill();
  ctx.restore();
}

function paintSheenSweep(ctx, r, radius, fx, tint = '#ffffff', maxAlpha = 0.28) {
  if (!fx || !fx.sheen || fx.sheen <= 0.002 || fx.sheen >= 0.998) return;
  const u = E.outCubic(clamp01(fx.sheen));
  const env = Math.sin(Math.PI * u);
  if (env <= 0.01) return;
  const bandW = Math.max(26, r.w * 0.38);
  const cx = lerp(r.x - bandW, r.x + r.w + bandW, u);
  ctx.save();
  ctx.beginPath();
  rrSubPath(ctx, r.x, r.y, r.w, r.h, radius);
  ctx.clip();
  const g = ctx.createLinearGradient(cx - bandW * 0.5, r.y, cx + bandW * 0.5, r.y + r.h * 0.7);
  g.addColorStop(0, rgba(tint, 0));
  g.addColorStop(0.5, rgba(tint, maxAlpha * env));
  g.addColorStop(1, rgba(tint, 0));
  ctx.fillStyle = g;
  ctx.fillRect(r.x, r.y, r.w, r.h);
  ctx.restore();
}

function paintSpotlightGlow(ctx, r, radius, localX, localY, color, alpha, radScale = 0.85) {
  if (alpha <= 0.003) return;
  const cx = r.x + clamp01(localX) * r.w;
  const cy = r.y + clamp01(localY) * r.h;
  const rad = Math.max(r.w, r.h) * radScale;
  ctx.save();
  ctx.beginPath();
  rrSubPath(ctx, r.x, r.y, r.w, r.h, radius);
  ctx.clip();
  const g = ctx.createRadialGradient(cx, cy, 0, cx, cy, rad);
  g.addColorStop(0, rgba(color, alpha));
  g.addColorStop(1, rgba(color, 0));
  ctx.fillStyle = g;
  ctx.fillRect(r.x, r.y, r.w, r.h);
  ctx.restore();
}

function rrSubPath(ctx, x, y, w, h, r) {
  const rad = Math.max(0, Math.min(r, w / 2, h / 2));
  ctx.moveTo(x + rad, y);
  ctx.arcTo(x + w, y, x + w, y + h, rad);
  ctx.arcTo(x + w, y + h, x, y + h, rad);
  ctx.arcTo(x, y + h, x, y, rad);
  ctx.arcTo(x, y, x + w, y, rad);
  ctx.closePath();
}

function pipGeomOf(L) {
  if (L && L.pip) return L.pip;
  return {
    cx: PIP.cx,
    cy: PIP.cy,
    s: PIP.s,
    align: 'right',
    textX: PIP.cx - 25,
    card: { x: PIP.cx - 144, y: PIP.cy - 26, w: 172, h: 52 },
    pivotX: PIP.cx - 58,
    pivotY: PIP.cy,
  };
}

function pipHoverTransform(ctx, L, pipFx) {
  const pip = pipGeomOf(L);
  const ov = Math.max(0, pipFx.overshoot ?? pipFx.p);
  const cx = pip.pivotX;
  const cy = pip.pivotY;
  const dx = (pipFx.mx || 0) * 0.45;
  const dy = -2.8 * ov + (pipFx.my || 0) * 0.35;
  const sc = 1 + 0.022 * ov;
  ctx.translate(cx + dx, cy + dy);
  ctx.scale(sc, sc);
  ctx.translate(-cx, -cy);
}

function paintPipHoverCard(ctx, L, S, pipFx) {
  const p = pipFx.p;
  if (p <= 0.002 || (S.pipA || 0) <= 0.05) return;
  const pip = pipGeomOf(L);
  const card = pip.card;
  const r = 15;
  const a = p * clamp01(S.pipA);
  ctx.save();
  pipHoverTransform(ctx, L, pipFx);
  setShadow(ctx, `rgba(46,34,16,${(0.15 * a).toFixed(3)})`, 20 * a, 8 * a);
  fillRR(ctx, card.x, card.y, card.w, card.h, r, rgba(SURFACE, 0.94 * a));
  clearShadow(ctx);
  setShadow(ctx, rgba(S.accent, 0.14 * a), 16 * a, 2 * a);
  strokeRR(ctx, card.x + 0.5, card.y + 0.5, card.w - 1, card.h - 1, r, mixRgba('#181817', S.accent, 0.72, 0.28 * a), 1.1);
  clearShadow(ctx);
  const defLx = pip.align === 'left' ? 0.25 : 0.72;
  paintSpotlightGlow(ctx, card, r, pipFx.localX ?? defLx, pipFx.localY ?? 0.5, S.accent, 0.12 * a, 0.78);
  ctx.restore();
}

const ico = {
  plus: (ctx, x, y, s, col) => {
    ctx.beginPath();
    ctx.moveTo(x - s * 0.3, y);
    ctx.lineTo(x + s * 0.3, y);
    ctx.moveTo(x, y - s * 0.3);
    ctx.lineTo(x, y + s * 0.3);
    ctx.strokeStyle = col;
    ctx.lineWidth = 1.7;
    ctx.lineCap = 'round';
    ctx.stroke();
  },
  refresh: (ctx, x, y, s, col) => {
    ctx.beginPath();
    ctx.arc(x, y, s * 0.31, -Math.PI * 0.78, Math.PI * 0.72);
    ctx.strokeStyle = col;
    ctx.lineWidth = 1.7;
    ctx.lineCap = 'round';
    ctx.stroke();
    ctx.beginPath();
    ctx.moveTo(x + s * 0.28, y - s * 0.27);
    ctx.lineTo(x + s * 0.39, y - s * 0.05);
    ctx.lineTo(x + s * 0.16, y - s * 0.09);
    ctx.closePath();
    ctx.fillStyle = col;
    ctx.fill();
  },
  stop: (ctx, x, y, s, col) => {
    ctx.fillStyle = col;
    ctx.fillRect(x - s * 0.22, y - s * 0.22, s * 0.44, s * 0.44);
  },
  check: (ctx, x, y, s, col) => Icon.check(ctx, x, y, s, col, 1.9),
  undo: (ctx, x, y, s, col) => Icon.undo(ctx, x, y, s, col, 1.6),
  sparkle: (ctx, x, y, s, col) => Icon.sparkle(ctx, x, y, s, col, true),
  shield: (ctx, x, y, s, col) => Icon.shield(ctx, x, y, s, col, 1.6),
  lock: (ctx, x, y, s, col) => Icon.lock(ctx, x, y, s, col, 1.6),
  pause: (ctx, x, y, s, col) => {
    ctx.fillStyle = col;
    ctx.fillRect(x - s * 0.26, y - s * 0.3, s * 0.17, s * 0.6);
    ctx.fillRect(x + s * 0.09, y - s * 0.3, s * 0.17, s * 0.6);
  },
  play: (ctx, x, y, s, col) => {
    ctx.beginPath();
    ctx.moveTo(x - s * 0.2, y - s * 0.3);
    ctx.lineTo(x + s * 0.3, y);
    ctx.lineTo(x - s * 0.2, y + s * 0.3);
    ctx.closePath();
    ctx.fillStyle = col;
    ctx.fill();
  },
  bang: (ctx, x, y, s, col) => {
    ctx.fillStyle = col;
    ctx.fillRect(x - s * 0.07, y - s * 0.32, s * 0.14, s * 0.38);
    ctx.beginPath();
    ctx.arc(x, y + s * 0.26, s * 0.085, 0, Math.PI * 2);
    ctx.fill();
  },
  search: (ctx, x, y, s, col) => {
    ctx.beginPath();
    ctx.arc(x - s * 0.08, y - s * 0.08, s * 0.28, 0, Math.PI * 2);
    ctx.moveTo(x + s * 0.13, y + s * 0.13);
    ctx.lineTo(x + s * 0.32, y + s * 0.32);
    ctx.strokeStyle = col;
    ctx.lineWidth = 1.7;
    ctx.lineCap = 'round';
    ctx.stroke();
  },
  close: (ctx, x, y, s, col) => {
    ctx.beginPath();
    ctx.moveTo(x - s * 0.24, y - s * 0.24);
    ctx.lineTo(x + s * 0.24, y + s * 0.24);
    ctx.moveTo(x + s * 0.24, y - s * 0.24);
    ctx.lineTo(x - s * 0.24, y + s * 0.24);
    ctx.strokeStyle = col;
    ctx.lineWidth = 1.6;
    ctx.lineCap = 'round';
    ctx.stroke();
  },
  chevron: (ctx, x, y, s, col) => {
    ctx.beginPath();
    ctx.moveTo(x - s * 0.12, y - s * 0.26);
    ctx.lineTo(x + s * 0.14, y);
    ctx.lineTo(x - s * 0.12, y + s * 0.26);
    ctx.strokeStyle = col;
    ctx.lineWidth = 1.7;
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    ctx.stroke();
  },
};

/** fully rounded pill — the only "container" in this film */
function pill(ctx, label, r, o = {}) {
  const {
    bg = SURFACE,
    fg = INK,
    border = HAIR,
    alpha = 1,
    icon = null,
    weight = 600,
    size = 12.5,
    press = 0,
    shadow = null,
  } = o;
  if (alpha <= 0.004) return;
  ctx.save();
  ctx.globalAlpha *= Math.min(1, alpha);
  const s = 1 - 0.07 * press;
  ctx.translate(r.x + r.w / 2, r.y + r.h / 2);
  ctx.scale(s, s);
  ctx.translate(-(r.x + r.w / 2), -(r.y + r.h / 2));
  if (shadow) setShadow(ctx, shadow, 16, 6);
  fillRR(ctx, r.x, r.y, r.w, r.h, r.h / 2, bg);
  clearShadow(ctx);
  if (border) strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, r.h / 2, border, 1);
  const tw = textW(ctx, label, size, weight);
  const iw = icon ? size + 6 : 0;
  const x0 = r.x + (r.w - tw - iw) / 2;
  if (icon) icon(ctx, x0 + size / 2, r.y + r.h / 2, size, fg);
  text(ctx, label, x0 + iw, r.y + r.h / 2 + 0.5, { size, weight, color: fg, baseline: 'middle' });
  ctx.restore();
}

/** 圆角按钮（新页面用）：实心 / 描边两种 */
function button(ctx, label, r, o = {}) {
  const {
    bg = INK,
    fg = '#fffdf9',
    border = null,
    alpha = 1,
    icon = null,
    weight = 600,
    size = 13.5,
    press = 0,
    shadow = null,
    radius = 10,
    disabled = false,
  } = o;
  if (alpha <= 0.004) return;
  ctx.save();
  ctx.globalAlpha *= Math.min(1, alpha) * (disabled ? 0.42 : 1);
  const s = 1 - 0.05 * press;
  ctx.translate(r.x + r.w / 2, r.y + r.h / 2);
  ctx.scale(s, s);
  ctx.translate(-(r.x + r.w / 2), -(r.y + r.h / 2));
  if (shadow) setShadow(ctx, shadow, 14, 5);
  fillRR(ctx, r.x, r.y, r.w, r.h, radius, bg);
  clearShadow(ctx);
  if (border) strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, radius, border, 1);
  const tw = textW(ctx, label, size, weight);
  const iw = icon ? size + 7 : 0;
  const x0 = r.x + (r.w - tw - iw) / 2;
  if (icon) icon(ctx, x0 + size / 2, r.y + r.h / 2, size, fg);
  text(ctx, label, x0 + iw, r.y + r.h / 2 + 0.5, { size, weight, color: fg, baseline: 'middle' });
  ctx.restore();
}

function hoverOf(S, r) {
  const c = S.cursor;
  return c.alpha > 0.5 && c.x >= r.x - 3 && c.x <= r.x + r.w + 3 && c.y >= r.y - 3 && c.y <= r.y + r.h + 3;
}

function bez(p0, p1, p2, u) {
  const v = 1 - u;
  return [v * v * p0[0] + 2 * v * u * p1[0] + u * u * p2[0], v * v * p0[1] + 2 * v * u * p1[1] + u * u * p2[1]];
}

/** 页面分块入场 / 退场：从拨片飞来的方向滑入，退场时朝同一方向让开 */
function blockShift(enter, exit, i) {
  const p = E.outCubic(clamp01((enter - i * 0.1) / 0.5));
  const q = E.inOutCubic(clamp01(exit));
  return { a: Math.min(p, 1 - q), dx: 110 * (1 - p) - 110 * q, dy: -40 * (1 - p) + 40 * q };
}

function withBlock(ctx, sh, fn) {
  if (sh.a <= 0.004) return;
  ctx.save();
  ctx.globalAlpha *= sh.a;
  ctx.translate(sh.dx, sh.dy);
  fn();
  ctx.restore();
}

// ------------------------------------------------------------------ 概览页

export function paintOverview(ctx, L, S) {
  const PC = makeProjector(S.poseC);
  const PD = makeProjector(S.poseD);
  const heroIsD = S.heroMix > 0.5;

  // the two disks trade places; the one flying away is drawn first (behind)
  const swapping = S.heroMix > 0.0005 && S.heroMix < 0.9995;
  const toD = swapping && (S.swapDirection ? S.swapDirection === 'toD' : S.t < S.t0 + (TL.clickD + TL.clickC) / 2);
  const order = swapping ? (toD ? ['C', 'D'] : ['D', 'C']) : heroIsD ? ['C', 'D'] : ['D', 'C'];
  const pipFx = !swapping && S.hoverFx && S.hoverFx.pip && S.hoverFx.pip.p > 0.002 ? S.hoverFx.pip : null;
  const pipPos = pipGeomOf(L);
  for (const k of order) {
    const isParkedPip = pipFx && ((k === 'D' && !heroIsD) || (k === 'C' && heroIsD));
    if (isParkedPip) {
      paintPipHoverCard(ctx, L, S, pipFx);
      ctx.save();
      pipHoverTransform(ctx, L, pipFx);
      if (k === 'C') paintDiskC(ctx, PC, S);
      else paintDiskD(ctx, PD, S);
      // 悬浮时小圆环外围柔光环平滑展开
      const p = pipFx.p * clamp01(S.pipA || 1);
      const ov = Math.max(0, pipFx.overshoot ?? p);
      setShadow(ctx, rgba(S.accent, 0.36 * p), 10 * p, 0);
      ring(ctx, pipPos.cx, pipPos.cy, 18.5 + 3.4 * ov, rgba(S.accent, 0.62 * p), 1.5);
      clearShadow(ctx);
      ctx.restore();
    } else if (k === 'C') {
      paintDiskC(ctx, PC, S);
    } else {
      paintDiskD(ctx, PD, S);
    }
  }

  // overview labels (category names on radial leaders)
  if (S.ovLabelC > 0.003) paintOverviewLabels(ctx, PC, S);
  if (S.ovLabelD > 0.003) paintOverviewLabels(ctx, PD, S, true);

  // AI 递出的候选：系带 + 标签
  for (let i = 0; i < CANDIDATES.length; i++) paintItemLabel(ctx, PC, L, S, i);
  paintProtectTag(ctx, L, S);

  paintLegend(ctx, S);
  paintFooter(ctx, S);
  paintPipLabel(ctx, L, S);

  // 圆心：只有数据文字
  if (S.detC > 0.003) paintCenter(ctx, PC, S, S.center, S.detC);
  if (S.detD > 0.003) {
    const segsD = Array.isArray(S.centerDSegs) ? S.centerDSegs : [{ ...S.centerD, alpha: 1, dy: 0 }];
    paintCenter(ctx, PD, S, segsD, S.detD);
  }

  paintConfirm(ctx, L, S);
  paintRecycle(ctx, S);
  paintFlyers(ctx, PC, S);
  paintRecycleLabel(ctx, S);
  paintPublishDots(ctx, PC, S);
  paintAiSetupBar(ctx, L, S);
  paintRescan(ctx, L, S);
  paintFixedAction(ctx, L, S);
}

function paintDiskC(ctx, P, S) {
  const bladeFx =
    S.hoverFx && S.hoverFx.blade && S.hoverFx.blade.p > 0.002 && S.specC && S.specC.blade && S.spiritDocked
      ? S.hoverFx.blade
      : null;
  if (bladeFx) {
    const bl = S.specC.blade;
    const p = bladeFx.p;
    const ov = Math.max(0, bladeFx.overshoot ?? p);
    const midR = (bl.rIn + bl.rOut) * 0.52;
    const c = P(midR * Math.cos(bl.ang * D2R), midR * Math.sin(bl.ang * D2R), bl.z || 0);
    const rad = (42 + 12 * ov) * P.scale;
    ctx.save();
    const g = ctx.createRadialGradient(c[0], c[1], 4 * P.scale, c[0], c[1], rad);
    g.addColorStop(0, rgba(S.accent, 0.34 * p));
    g.addColorStop(0.55, rgba(S.accent, 0.14 * p));
    g.addColorStop(1, rgba(S.accent, 0));
    ctx.fillStyle = g;
    ctx.beginPath();
    ctx.arc(c[0], c[1], rad, 0, Math.PI * 2);
    ctx.fill();
    ctx.restore();
  }
  paintRing(ctx, P, S.specC);
  if (bladeFx) {
    const bl = S.specC.blade;
    const p = bladeFx.p;
    const aMid = bl.ang + (bl.lean || 0);
    paintRim(ctx, P, aMid - bl.half * 0.92, aMid + bl.half * 0.92, bl.rOut + 4.5, mix(S.accent, '#ff9a52', 0.45), 0.72 * p, {
      lw: 2.2 * p,
      z: bl.z || 0,
      glow: 0.65 * p,
    });
  }
  paintScanBand(ctx, P, S);
  paintAiSectors(ctx, P, S);
  const det = S.detC;
  const pa = S.photoArc;
  const showPriorAdvice = S.t < S.t0 + TL.scanDone;
  if (showPriorAdvice && pa.alpha > 0.003) {
    paintBlock(ctx, P, pa.a0, pa.a1, pa.r0, pa.r1, pa.color, { h: 0, rc: 2, alpha: pa.alpha * det, shadow: det });
  }
  if (S.hoverFx && S.hoverFx.maxSector > 0.003) {
    for (const a of S.specC.arcs) {
      if (!a.hover || a.hover <= 0.004 || a.ghost) continue;
      const rimCol = mix(a.color, S.accent, 0.58);
      paintRim(ctx, P, a.a0 + 0.8, a.a1 - 0.8, a.r1 + 3.2, rimCol, 0.66 * a.hover * det, {
        lw: 2.3 * a.hover,
        glow: 0.55 * a.hover,
      });
    }
  }
  paintArcValues(ctx, P, S.specC, det, S.hoverFx);
  // the AI's verdict: a bracket hugging each arc until the user decides
  for (let i = 0; showPriorAdvice && i < 5; i++) {
    const it = S.items[i];
    const c = CANDIDATES[i];
    const arc = S.specC.arcs.find((x) => x.item === i);
    if (!arc) continue;
    const a = it.tagA * (1 - it.incP) * det;
    paintRim(ctx, P, arc.a0 + 1.4, arc.a1 - 1.4, arc.r1 + 6, VERDICTS[c.verdict].rim, a, {
      lw: 3,
      dash: c.verdict === 'verify' ? [5, 5] : null,
      glow: 0.35 + 0.65 * it.expand,
    });
    if (it.pulse > 0) {
      const e = E.outCubic(it.pulse);
      paintRim(ctx, P, arc.a0, arc.a1, arc.r1 + 6 + 26 * e, S.accent, (1 - it.pulse) * 0.6 * det, { lw: 2.5 });
    }
  }
  // 扫描时叶片身后拖着一道余光
  if (S.scanTrail > 0.003) {
    const n = 40;
    const span = 54;
    for (let k = 0; k < n; k++) {
      const b0 = S.bladeAng - (span * (k + 1)) / n;
      const b1 = S.bladeAng - (span * k) / n;
      fillSector(ctx, P, b0, b1 + 0.15, S.rIn, S.rOut + 4, 1, rgba(S.accent, 0.2 * S.scanTrail * (1 - k / n) ** 1.7));
    }
  }
  if (showPriorAdvice) {
    const p5 = S.items[5];
    paintRim(ctx, P, pa.a0, pa.a1, pa.r1 + 5.5, VERDICTS.protect.rim, p5.tagA * det, {
      lw: 3,
      glow: 0.35 + 0.65 * p5.expand,
    });
    if (p5.pulse > 0) {
      const e = E.outCubic(p5.pulse);
      paintRim(ctx, P, pa.a0, pa.a1, pa.r1 + 5.5 + 24 * e, VERDICTS.protect.rim, (1 - p5.pulse) * 0.6 * det, { lw: 2.5 });
    }
  }
}

function paintScanBand(ctx, P, S) {
  const scan = S.rescan;
  if (scan.bandA <= 0.003) return;
  // #9 修订：去掉旧 DESIGN-RESCAN 的整体变淡（0.45）与白罩光带，改成 AI 分析段同语言的扇区暖色高亮 + 拨片外沿跟随光弧。
  // 扇区底色与数值 100% 保持原色，高亮只是叠一层轻薄品牌橙。
  withAlpha(ctx, scan.bandA, () => {
    for (let q = 0; q < OV_C.arcs.length; q++) {
      const arc = OV_C.arcs[q];
      const p = scan.sectorP ? scan.sectorP[q] : 0;
      if (p <= 0.002) continue;
      fillSector(ctx, P, arc.a0, arc.a0 + (arc.a1 - arc.a0) * p, S.rIn, S.rOut, 0, rgba(S.accent, q === scan.batchIdx ? 0.16 : 0.08));
    }
    paintRim(ctx, P, S.bladeAng - 56, S.bladeAng, S.rOut + 6, S.accent, 0.65, { lw: 3, glow: 0.4 });
  });
}

function paintRescan(ctx, L, S) {
  const scan = S.rescan;
  if (!scan || scan.a <= 0.003) return;
  // 常态「重新扫描」胶囊已移除（入口只在拨片旁气泡）；这里只画扫描/停止/完成的状态卡与状态行，全部正常墨色对比度。
  const drawCard = (r, a, label, icon, iconColor, border) => {
    if (a <= 0.003) return;
    withAlpha(ctx, scan.a * a, () => {
      fillRR(ctx, r.x, r.y, r.w, r.h, r.h / 2, SURFACE);
      strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, r.h / 2, border || HAIR, 1);
      const iy = r.y + r.h / 2;
      if (icon === 'spin') {
        ctx.save();
        ctx.translate(r.x + 19.5, iy);
        ctx.rotate((scan.spin || 0) % (Math.PI * 2));
        ico.refresh(ctx, 0, 0, 15, S.accent);
        ctx.restore();
      } else {
        icon(ctx, r.x + 19.5, iy, icon === ico.stop ? 17 : 15, iconColor || INK);
      }
      text(ctx, label, r.x + 34, iy, { size: 12.5, weight: 600, color: INK, baseline: 'middle' });
    });
  };
  drawCard(L.rescanCardScan, scan.cardScanA, L.rescanScanText, 'spin', S.accent, rgba(S.accent, 0.34));
  drawCard(L.rescanCardStop, scan.cardStopA, L.rescanStopText, ico.stop, INK, HAIR);
  drawCard(L.rescanCardDone, scan.cardDoneA, `扫描完成 · ${RESCAN_TOTAL.toFixed(1)} GB`, ico.check, OK_GREEN, rgba(S.accent, 0.5));

  const W = (L && L.warn) || RESCAN;
  const l1 = scan.line1;
  const wd = S.warnDetail && S.warnDetail.available ? S.warnDetail : null;
  if (l1 && l1.alpha > 0.003) {
    const warnFx = l1.kind === 'warn' && S.hoverFx && S.hoverFx.warn && S.hoverFx.warn.p > 0.002 ? S.hoverFx.warn : null;
    const openP = wd ? clamp01(wd.p || 0) : 0;
    const activeP = Math.max(warnFx ? warnFx.p : 0, openP);
    withAlpha(ctx, scan.a * l1.alpha, () => {
      if (activeP > 0.002 && l1.kind === 'warn') {
        const p = activeP;
        const hovP = warnFx ? warnFx.p : 0;
        const ov = warnFx ? Math.max(0, warnFx.overshoot ?? hovP) : 0;
        const tw = textW(ctx, l1.s, 12.5, 600);
        const wr = { x: W.x - 8, y: W.line1Y - 14, w: tw + (wd ? 52 : 36), h: 28 };
        ctx.save();
        ctx.translate(0, -0.9 * ov);
        setShadow(ctx, `rgba(154,100,9,${(0.12 * p).toFixed(3)})`, 12 * p, 3 * p);
        fillRR(ctx, wr.x, wr.y, wr.w, wr.h, 14, `rgba(251,239,214,${(0.68 * p).toFixed(3)})`);
        clearShadow(ctx);
        strokeRR(ctx, wr.x + 0.5, wr.y + 0.5, wr.w - 1, wr.h - 1, 14, `rgba(217,149,43,${(0.46 * p).toFixed(3)})`, 1);
        if (warnFx) paintSheenSweep(ctx, wr, 14, warnFx, '#fff4d6', 0.55);
        circle(ctx, W.x + 6.5, W.line1Y, 8.5 * p, `rgba(217,149,43,${(0.16 * p).toFixed(3)})`);
        ctx.save();
        ctx.translate(W.x + 6.5, W.line1Y);
        const icS = 1 + 0.14 * ov;
        ctx.scale(icS, icS);
        ico.bang(ctx, 0, 0, 13, mix('#d9952b', '#c2690a', p));
        ctx.restore();
        text(ctx, l1.s, W.x + 20, W.line1Y, {
          size: 12.5,
          weight: 600,
          color: mix(l1.color, '#734603', 0.65 * p),
          baseline: 'middle',
        });
        if (wd) {
          const chX = W.x + 20 + tw + 12;
          ctx.save();
          ctx.translate(chX, W.line1Y);
          ctx.rotate(Math.PI * openP);
          ctx.beginPath();
          ctx.moveTo(-3.6, -1.6);
          ctx.lineTo(0, 2.2);
          ctx.lineTo(3.6, -1.6);
          ctx.strokeStyle = mix('#b47518', '#734603', 0.65 * p);
          ctx.lineWidth = 1.6;
          ctx.lineCap = 'round';
          ctx.lineJoin = 'round';
          ctx.stroke();
          ctx.restore();
        }
        ctx.restore();
      } else {
        if (l1.kind === 'warn') {
          ico.bang(ctx, W.x + 6.5, W.line1Y, 13, '#d9952b');
        } else {
          ico.check(ctx, W.x + 6.5, W.line1Y, 13, OK_GREEN);
        }
        text(ctx, l1.s, W.x + 20, W.line1Y, { size: 12.5, weight: 600, color: l1.color, baseline: 'middle' });
        if (wd && l1.kind === 'warn') {
          const tw = textW(ctx, l1.s, 12.5, 600);
          const chX = W.x + 20 + tw + 12;
          ctx.save();
          ctx.translate(chX, W.line1Y);
          ctx.beginPath();
          ctx.moveTo(-3.6, -1.6);
          ctx.lineTo(0, 2.2);
          ctx.lineTo(3.6, -1.6);
          ctx.strokeStyle = 'rgba(154,100,9,0.72)';
          ctx.lineWidth = 1.5;
          ctx.lineCap = 'round';
          ctx.lineJoin = 'round';
          ctx.stroke();
          ctx.restore();
        }
      }
    });
  }
  const l2 = scan.line2;
  if (l2 && l2.alpha > 0.003) {
    withAlpha(ctx, scan.a * l2.alpha, () => {
      ico.sparkle(ctx, W.x + 6.5, W.line2Y, 13, S.accent);
      text(ctx, l2.s, W.x + 20, W.line2Y, { size: 12.5, weight: 600, color: l2.color, baseline: 'middle' });
    });
  }
  if (wd && wd.p > 0.002) {
    paintWarnDetailCard(ctx, W, S, wd, scan.a);
  }
}

function fmtWarnCount(n) {
  return String(Math.max(0, Math.round(Number(n) || 0))).replace(/\B(?=(\d{3})+(?!\d))/g, ',');
}

function paintWarnDetailCard(ctx, W, S, wd, parentAlpha) {
  const p = clamp01(wd.p || 0);
  if (p <= 0.002 || parentAlpha <= 0.002) return;
  const ov = Math.max(0, wd.overshoot ?? p);
  const x = W.x - 8;
  const y = W.line1Y + 22;
  const w = 278;
  const h = 180;
  const r = 14;
  const closeR = { x: x + w - 30, y: y + 10, w: 22, h: 22 };

  const alpha = clamp01(p * 1.18) * parentAlpha;
  const sx = lerp(0.96, 1, ov);
  const sy = lerp(0.88, 1, ov);
  const ty = (1 - ov) * -6;

  ctx.save();
  ctx.globalAlpha *= alpha;
  ctx.translate(x + 24, y + ty);
  ctx.scale(sx, sy);
  ctx.translate(-(x + 24), -y);

  // 卡片底板 + 暖色阴影 + 琥珀细描边
  setShadow(ctx, 'rgba(46,34,16,0.15)', 20 * p, 8 * p);
  fillRR(ctx, x, y, w, h, r, SURFACE);
  clearShadow(ctx);
  strokeRR(ctx, x + 0.5, y + 0.5, w - 1, h - 1, r, 'rgba(217,149,43,0.42)', 1.1);

  // 顶部标题栏
  const headY = y + 21;
  circle(ctx, x + 22, headY, 9.5, 'rgba(217,149,43,0.16)');
  ico.bang(ctx, x + 22, headY, 12.5, '#c2690a');
  text(ctx, '统计不完整详情', x + 37, headY + 0.5, { size: 13, weight: 700, color: INK, baseline: 'middle' });

  // 右上关闭钮（复用配置栏同款圆形底盘+90°微旋悬浮动效）
  const cFx = S.hoverFx && wd.closeFx && wd.closeFx.p > 0.002 ? wd.closeFx : null;
  const ccx = closeR.x + closeR.w / 2;
  const ccy = closeR.y + closeR.h / 2;
  ctx.save();
  if (cFx) {
    const cp = cFx.p;
    const cOv = Math.max(0, cFx.overshoot ?? cp);
    ctx.translate(ccx + (cFx.mx || 0) * 0.3, ccy + (cFx.my || 0) * 0.3);
    circle(ctx, 0, 0, 10.5 * Math.min(1.12, cOv), `rgba(24,24,23,${(0.085 * cp).toFixed(3)})`);
    ctx.rotate((Math.PI / 2) * E.outCubic(cp));
    ico.close(ctx, 0, 0, 15, mix(INK3, '#c2400a', cp));
  } else {
    ctx.translate(ccx, ccy);
    ico.close(ctx, 0, 0, 15, INK3);
  }
  ctx.restore();

  // 分隔线
  ctx.beginPath();
  ctx.moveTo(x + 14, y + 39.5);
  ctx.lineTo(x + w - 14, y + 39.5);
  ctx.strokeStyle = 'rgba(24,24,23,0.08)';
  ctx.lineWidth = 1;
  ctx.stroke();

  // 三项统计数字区（数据全部来自真实 scan-complete 事件载荷）
  const boxX = x + 12;
  const boxY = y + 46;
  const boxW = w - 24;
  const boxH = 68;
  fillRR(ctx, boxX, boxY, boxW, boxH, 10, '#f9f5eb');
  strokeRR(ctx, boxX + 0.5, boxY + 0.5, boxW - 1, boxH - 1, 10, 'rgba(217,149,43,0.22)', 1);

  const labelX = boxX + 10;
  const valX = boxX + boxW - 10;
  const rows = [
    ['读不到项数', `${fmtWarnCount(wd.skipped)} 项`, '#b45309', 700, boxY + 13],
    ['已访问项数', `${fmtWarnCount(wd.visited)} 项`, INK, 600, boxY + 34],
    ['总项数（已访问 + 读不到）', `${fmtWarnCount(wd.total)} 项`, INK, 700, boxY + 55],
  ];
  for (const [label, val, col, weight, ry] of rows) {
    text(ctx, label, labelX, ry, { size: 11.5, weight: label.startsWith('总项数') ? 600 : 500, color: INK2, baseline: 'middle' });
    text(ctx, val, valX, ry, { size: 12, weight, color: col, align: 'right', baseline: 'middle' });
  }

  // 可能原因说明
  text(ctx, '原因：部分目录无权限或属系统受保护', x + 14, y + 130, { size: 11, weight: 400, color: INK2, baseline: 'middle' });
  text(ctx, '位置读不到，统计数字可能偏小', x + 14, y + 146, { size: 11, weight: 400, color: INK2, baseline: 'middle' });

  // 关闭方式提示
  text(ctx, '点关闭钮、按 Esc 或再点警告行收起', x + 14, y + 166, { size: 10.5, weight: 500, color: INK3, baseline: 'middle' });

  ctx.restore();
}

function paintAiSectors(ctx, P, S) {
  const ai = S.ai;
  if (!ai || ai.progress <= 0.001) return;
  const tint = 1 - seg(S.t, S.t0 + TL.aiPublish, S.t0 + TL.aiPublish + 0.25);
  for (let q = 0; q < 5; q++) {
    const arc = OV_C.arcs[q];
    const p = ai.sectorP[q];
    if (p <= 0.001) continue;
    fillSector(ctx, P, arc.a0, arc.a0 + (arc.a1 - arc.a0) * p, S.rIn, S.rOut, 0, rgba(S.accent, (ai.batchIdx === q ? 0.16 : 0.08) * tint));
  }
  if (ai.failA > 0.003) {
    const arc = OV_C.arcs[3];
    const a = arc.a0 + (arc.a1 - arc.a0) * 0.94;
    const p = P(((S.rIn + S.rOut) / 2) * Math.cos(a * D2R), ((S.rIn + S.rOut) / 2) * Math.sin(a * D2R), 0);
    const pop = Math.min(1.15, spring(S.t, S.t0 + TL.aiFail, { freq: 2.2, damp: 7 }));
    circle(ctx, p[0], p[1], 8 * pop, VERDICTS.verify.bg);
    ring(ctx, p[0], p[1], 8 * pop, VERDICTS.verify.rim, 1.5);
    ico.bang(ctx, p[0], p[1], 14 * pop, VERDICTS.verify.color);
  }
}

function paintPublishDots(ctx, P, S) {
  const a = S.ai?.publishA || 0;
  if (a <= 0.003) return;
  for (let i = 0; i < 5; i++) {
    const mid = (SUB_OV[i][0] + SUB_OV[i][1]) / 2;
    const p = spring(S.t, S.t0 + TL.aiPublish + i * 0.06, { freq: 2.2, damp: 7 });
    const pt = P(142 * Math.cos(mid * D2R), 142 * Math.sin(mid * D2R), 0);
    circle(ctx, pt[0], pt[1], 6.2 * p, '#fffdf9');
    circle(ctx, pt[0], pt[1], 4.2 * p, VERDICTS[CANDIDATES[i].verdict].rim);
  }
}

// ------------------------------------------------------------------ 灵核变形（拨片 ⇄ 配置栏）

const MORPH_N = 120;

function resample(pts, n) {
  const cum = [0];
  for (let i = 1; i < pts.length; i++) cum.push(cum[i - 1] + Math.hypot(pts[i][0] - pts[i - 1][0], pts[i][1] - pts[i - 1][1]));
  const total = cum[cum.length - 1];
  const out = [];
  let j = 0;
  for (let k = 0; k <= n; k++) {
    const d = (k / n) * total;
    while (j < pts.length - 2 && cum[j + 1] < d) j++;
    const span = cum[j + 1] - cum[j];
    const u = span > 0 ? clamp01((d - cum[j]) / span) : 0;
    out.push([lerp(pts[j][0], pts[j + 1][0], u), lerp(pts[j][1], pts[j + 1][1], u)]);
  }
  return out;
}

/** 拨片的两条腰线：A 从尖端经弧的一端到弧中点，B 经另一端（与矩形同一套采样，两两对应）。 */
function leafSides(leaf, n = MORPH_N) {
  const O = [leaf.ax - leaf.rIn * Math.cos(leaf.ang * D2R), leaf.ay - leaf.rIn * Math.sin(leaf.ang * D2R)];
  const RR = leaf.rIn + leaf.len;
  const at = (deg) => [O[0] + RR * Math.cos(deg * D2R), O[1] + RR * Math.sin(deg * D2R)];
  const apex = [leaf.ax, leaf.ay];
  const side = (sign) => {
    const a0 = leaf.ang + sign * leaf.half;
    const pts = [apex, at(a0)];
    for (let i = 1; i <= 24; i++) pts.push(at(lerp(a0, leaf.ang, i / 24)));
    return resample(pts, n);
  };
  return { A: side(-1), B: side(1) };
}

/** 圆角矩形的两条腰线：右中点 → 下（或上）沿 → 左中点。 */
function rectSides(x, y, w, h, r, n = MORPH_N) {
  const ym = y + h / 2;
  const corner = (cx, cy, a0, a1) => {
    const out = [];
    for (let i = 0; i <= 12; i++) {
      const a = lerp(a0, a1, i / 12);
      out.push([cx + r * Math.cos(a), cy + r * Math.sin(a)]);
    }
    return out;
  };
  const bottom = [].concat(
    [[x + w, ym], [x + w, y + h - r]],
    corner(x + w - r, y + h - r, 0, Math.PI / 2),
    [[x + r, y + h]],
    corner(x + r, y + h - r, Math.PI / 2, Math.PI),
    [[x, y + h - r], [x, ym]],
  );
  const top = [].concat(
    [[x + w, ym], [x + w, y + r]],
    corner(x + w - r, y + r, 0, -Math.PI / 2),
    [[x + r, y]],
    corner(x + r, y + r, -Math.PI / 2, -Math.PI),
    [[x, y + r], [x, ym]],
  );
  return { A: resample(bottom, n), B: resample(top, n) };
}

function morphPath(ctx, wedge, rect, m) {
  const A = wedge.A;
  const B = wedge.B;
  const RA = rect.A;
  const RB = rect.B;
  ctx.beginPath();
  ctx.moveTo(lerp(A[0][0], RA[0][0], m), lerp(A[0][1], RA[0][1], m));
  for (let i = 1; i < A.length; i++) ctx.lineTo(lerp(A[i][0], RA[i][0], m), lerp(A[i][1], RA[i][1], m));
  for (let i = B.length - 2; i >= 0; i--) ctx.lineTo(lerp(B[i][0], RB[i][0], m), lerp(B[i][1], RB[i][1], m));
  ctx.closePath();
}

/** 灵核变形所需的全部几何：目标矩形的右端中点跟着拨片尖走，变形结束时正好落在配置栏上。 */
function morphGeom(R, leaf) {
  return {
    wedge: leafSides(leaf),
    fill: rectSides(leaf.ax - R.w, leaf.ay - R.h / 2, R.w, R.h, R.r),
    line: rectSides(leaf.ax - R.w + 0.5, leaf.ay - R.h / 2 + 0.5, R.w - 1, R.h - 1, R.r - 0.5),
  };
}

/** 灵核的外壳：m=0 是拨片，m=1 是模型设置条。 */
function paintMorphShell(ctx, S, g, m, glow = 0) {
  const col = mix(S.accent, SURFACE, E.inOutCubic(seg(m, 0.1, 0.8)));
  setShadow(ctx, mixRgba('#10141c', '#2e2210', m, lerp(0.32, 0.16, m)), lerp(13, 30, m), lerp(6, 10, m));
  morphPath(ctx, g.wedge, g.fill, m);
  ctx.fillStyle = col;
  ctx.fill();
  clearShadow(ctx);
  // 飞行中的灵核光晕（和拨片本体同一套画法）
  if (glow > 0.003) {
    setShadow(ctx, rgba(S.accent, 0.6 * glow), 20, 0);
    morphPath(ctx, g.wedge, g.fill, m);
    ctx.fillStyle = col;
    ctx.fill();
    clearShadow(ctx);
  }
  const la = seg(m, 0.5, 1);
  if (la > 0.003) {
    ctx.save();
    ctx.globalAlpha *= la;
    morphPath(ctx, g.wedge, g.line, m);
    ctx.strokeStyle = HAIR;
    ctx.lineWidth = 1;
    ctx.stroke();
    ctx.restore();
  }
}

// 配置栏专用输入框（与页面搜索框分离：密钥不画放大镜、不遮圆点；焦点框只框当前 r）
function configField(ctx, S, r, query, placeholder, focus, caret, keyDots = -1) {
  fillRR(ctx, r.x, r.y, r.w, r.h, 10, SURFACE);
  strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, 10, focus > 0.01 ? rgba(S.accent, 0.35 + 0.65 * focus) : HAIR, 1 + focus * 0.5);
  if (focus > 0.01) {
    ctx.save();
    ctx.globalAlpha *= 0.5 * focus;
    strokeRR(ctx, r.x - 2.5, r.y - 2.5, r.w + 5, r.h + 5, 12, rgba(S.accent, 0.38), 2);
    ctx.restore();
  }
  const mid = r.y + r.h / 2;
  if (keyDots >= 0) {
    if (keyDots > 0) {
      for (let i = 0; i < keyDots; i++) circle(ctx, r.x + 16 + i * 8.5, mid, 2.4, INK);
      if (caret && keyDots < AI_KEY_LEN) {
        ctx.fillStyle = INK;
        ctx.fillRect(r.x + 16 + keyDots * 8.5, mid - 9, 1.6, 18);
      }
    } else {
      text(ctx, placeholder, r.x + 13, mid, { size: 13, color: '#a9a296', baseline: 'middle' });
    }
  } else if (query) {
    const tw = text(ctx, query, r.x + 12, mid, { size: 13.5, weight: 500, color: INK, baseline: 'middle' });
    if (caret) {
      ctx.fillStyle = INK;
      ctx.fillRect(r.x + 12 + tw + 3, mid - 9, 1.6, 18);
    }
  } else {
    text(ctx, placeholder, r.x + 12, mid, { size: 13, color: '#a9a296', baseline: 'middle' });
  }
}

// morph 多边形在给定高度 yy 的水平截面区间（与 morphPath 完全同一组插值顶点）
function morphScanSpan(g, m, yy) {
  const A = g.wedge.A, B = g.wedge.B, RA = g.fill.A, RB = g.fill.B;
  const pts = [];
  for (let i = 0; i < A.length; i++) pts.push([lerp(A[i][0], RA[i][0], m), lerp(A[i][1], RA[i][1], m)]);
  for (let i = B.length - 2; i >= 0; i--) pts.push([lerp(B[i][0], RB[i][0], m), lerp(B[i][1], RB[i][1], m)]);
  let lo = Infinity, hi = -Infinity;
  for (let i = 0; i < pts.length; i++) {
    const p = pts[i], q = pts[(i + 1) % pts.length];
    if ((p[1] <= yy && q[1] > yy) || (q[1] <= yy && p[1] > yy)) {
      const x = p[0] + ((yy - p[1]) / (q[1] - p[1])) * (q[0] - p[0]);
      if (x < lo) lo = x;
      if (x > hi) hi = x;
    }
  }
  return lo <= hi ? [lo, hi] : null;
}

function paintAiSetupBar(ctx, L, S) {
  const ai = S.ai;
  if (!ai) return;
  const sp = S.spirit;
  const morph = sp && sp.morph != null ? sp.morph : 0;
  if (morph <= 0.003 && ai.setupA <= 0.003) return;
  const R = L.AI.setup;
  const C = L.aiSetup;
  let g = null;
  if (morph > 0.003 && sp) {
    g = morphGeom(R, sp);
    paintMorphShell(ctx, S, g, morph, sp.glow);
  }

  // #12 字段不再随窄外壳被裁成半截：按外壳在多行扫描线上的真实内宽逐组放行，外壳完全包住某组后才淡入该组；
  // 收回时在外壳仍完整宽大时先整体淡出字段，绝不出现展开/收回中途字段互压或半截标签。
  const o = (x) => S.t0 + x;
  const winA = seg(S.t, o(TL.aiSetupIn[0]), o(TL.aiSetupIn[0]) + 0.1) *
    (1 - seg(S.t, o(TL.aiSetupOut[0]), o(TL.aiSetupOut[0]) + 0.14));
  if (winA <= 0.003) return;

  let minL = -Infinity, maxR = Infinity;
  if (g) {
    for (const yy of [700, 708, 716, 724, 736, 748, 756, 762]) {
      const spn = morphScanSpan(g, morph, yy);
      if (!spn) { minL = Infinity; maxR = -Infinity; break; }
      minL = Math.max(minL, spn[0]);
      maxR = Math.min(maxR, spn[1]);
    }
  } else {
    minL = R.x; maxR = R.x + R.w;
  }
  const groupA = (x0, x1) => seg(Math.min(x0 - minL, maxR - x1), 2, 12) * winA;

  ctx.save();
  if (g) {
    morphPath(ctx, g.wedge, g.fill, morph);
    ctx.clip();
  }

  // 组 1：第一人称标题 + 服务商
  const cfgFx = S.hoverFx && S.hoverFx.cfg ? S.hoverFx.cfg : null;
  const provRight = C.provider.custom.x + C.provider.custom.w;
  const a1 = groupA(C.x + 16, provRight + 4);
  if (a1 > 0.003) {
    withAlpha(ctx, a1, () => {
      ico.sparkle(ctx, 178, 720, 18, S.accent);
      text(ctx, '给我配模型', 194, 725, { size: 14, weight: 700, color: INK });
      text(ctx, '配好我就回原位', 194, 746, { size: 11.5, color: INK3 });
      ctx.fillStyle = HAIR2; ctx.fillRect(C.dividerX, 702, 1, 58);
      text(ctx, '服务商', C.provider.deepseek.x, C.labelY, { size: 11.5, weight: 600, color: INK3 });
      const pr = C.provider;
      if (!cfgFx) {
        chip(ctx, 'DeepSeek', pr.deepseek.x, pr.deepseek.y, { size: 12.5, h: pr.deepseek.h, padX: 11, bg: ai.provider === 'deepseek' ? INK : SURFACE, fg: ai.provider === 'deepseek' ? '#fffdf9' : INK2, border: ai.provider === 'deepseek' ? null : HAIR });
        chip(ctx, 'Gemini', pr.gemini.x, pr.gemini.y, { size: 12.5, h: pr.gemini.h, padX: 11, bg: SURFACE, fg: INK2, border: HAIR });
        chip(ctx, '自定义', pr.custom.x, pr.custom.y, { size: 12.5, h: pr.custom.h, padX: 11, bg: SURFACE, fg: INK2, border: HAIR });
      } else {
        const provDefs = [
          ['deepseek', 'DeepSeek', pr.deepseek, 'provider_deepseek'],
          ['gemini', 'Gemini', pr.gemini, 'provider_gemini'],
          ['custom', '自定义', pr.custom, 'provider_custom'],
        ];
        for (const [pid, label, r, fk] of provDefs) {
          const sel = ai.provider === pid;
          const fx = cfgFx[fk] || null;
          const p = fx ? fx.p : 0;
          const ov = fx ? Math.max(0, fx.overshoot) : 0;
          ctx.save();
          if (p > 0.002) {
            const cx = r.x + r.w / 2;
            const cy = r.y + r.h / 2;
            const sc = 1 + (sel ? 0.025 : 0.03) * ov;
            ctx.translate(cx + fx.mx * 0.38, cy - 1.2 * ov + fx.my * 0.28);
            ctx.scale(sc, sc);
            ctx.translate(-cx, -cy);
          }
          if (sel) {
            if (p > 0.002) setShadow(ctx, rgba(S.accent, 0.24 * p), 10 * p, 3 * p);
            fillRR(ctx, r.x, r.y, r.w, r.h, r.h / 2, p > 0.002 ? mix(INK, '#2f2c27', 0.45 * p) : INK);
            clearShadow(ctx);
            if (p > 0.002) {
              paintSheenSweep(ctx, r, r.h / 2, fx, '#fff7ed', 0.28);
              strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, r.h / 2, rgba(S.accent, 0.45 * p), 1);
            }
            text(ctx, label, r.x + 11, r.y + r.h / 2 + 0.5, { size: 12.5, weight: 600, color: '#fffdf9', baseline: 'middle' });
          } else {
            if (p > 0.002) setShadow(ctx, `rgba(46,34,16,${(0.10 * p).toFixed(3)})`, 9 * p, 3 * p);
            fillRR(ctx, r.x, r.y, r.w, r.h, r.h / 2, SURFACE);
            clearShadow(ctx);
            if (p > 0.002) {
              paintEntryFill(ctx, r, r.h / 2, fx, rgba(S.accent, 0.08 * p));
              paintSpotlightGlow(ctx, r, r.h / 2, fx.localX, fx.localY, S.accent, 0.14 * p, 0.85);
            }
            const bCol = p > 0.002 ? mixRgba('#181817', S.accent, 0.82 * p, lerp(0.16, 0.62, p)) : HAIR;
            strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, r.h / 2, bCol, 1);
            text(ctx, label, r.x + 11, r.y + r.h / 2 + 0.5, { size: 12.5, weight: 600, color: p > 0.002 ? mix(INK2, INK, p) : INK2, baseline: 'middle' });
          }
          ctx.restore();
        }
      }
    });
  }

  // 组 2：模型（标签与输入框独立成列）
  const a2 = groupA(C.model.x - 3, C.model.x + C.model.w + 3);
  if (a2 > 0.003) {
    withAlpha(ctx, a2, () => {
      text(ctx, '模型', C.model.x, C.labelY, { size: 11.5, weight: 600, color: INK3 });
      const modelFocus = seg(S.t, o(TL.aiModelClick), o(TL.aiModelClick) + 0.14) *
        (1 - seg(S.t, o(TL.aiKeyClick) - 0.16, o(TL.aiKeyClick) - 0.02));
      configField(ctx, S, C.model, ai.model, '模型名称', modelFocus, modelFocus > 0.45, -1);
    });
  }

  // 组 3：密钥（标签与密钥框完整可见；圆点从框内左侧排开，无放大镜遮挡）
  const a3 = groupA(C.key.x - 3, C.key.x + C.key.w + 3);
  if (a3 > 0.003) {
    withAlpha(ctx, a3, () => {
      text(ctx, '密钥', C.key.x, C.labelY, { size: 11.5, weight: 600, color: INK3 });
      const keyFocus = seg(S.t, o(TL.aiKeyClick), o(TL.aiKeyClick) + 0.14) *
        (1 - seg(S.t, o(TL.aiTestClick) - 0.16, o(TL.aiTestClick) - 0.02));
      configField(ctx, S, C.key, '', 'API 密钥', keyFocus, keyFocus > 0.5 && ai.keyLen < AI_KEY_LEN, ai.keyLen);
    });
  }

  // 组 4：测试连接 + 保存（状态字只在自己列上方，关闭钮在右上角与保存按钮分离）
  const a4 = groupA(C.test.x - 3, C.close.x + C.close.w / 2 + 8);
  if (a4 > 0.003) {
    withAlpha(ctx, a4, () => {
      text(ctx, ai.test === '连接成功' ? '✓ 连接成功' : ai.test, C.test.x, C.labelY, { size: 11.5, weight: 600, color: ai.test === '连接成功' ? OK_GREEN : INK2 });
      const testFx = cfgFx && cfgFx.test && cfgFx.test.p > 0.002 ? cfgFx.test : null;
      const saveFx = cfgFx && cfgFx.save && cfgFx.save.p > 0.002 ? cfgFx.save : null;
      const closeFx = cfgFx && cfgFx.close && cfgFx.close.p > 0.002 ? cfgFx.close : null;

      if (testFx) {
        const r = C.test;
        const p = testFx.p;
        const ov = Math.max(0, testFx.overshoot);
        ctx.save();
        const cx = r.x + r.w / 2;
        const cy = r.y + r.h / 2;
        const sc = 1 + 0.024 * ov;
        ctx.translate(cx + testFx.mx * 0.42, cy - 1.3 * ov + testFx.my * 0.3);
        ctx.scale(sc, sc);
        ctx.translate(-cx, -cy);
        setShadow(ctx, `rgba(46,34,16,${(0.11 * p).toFixed(3)})`, 11 * p, 4 * p);
        fillRR(ctx, r.x, r.y, r.w, r.h, 10, SURFACE);
        clearShadow(ctx);
        paintEntryFill(ctx, r, 10, testFx, rgba(S.accent, 0.11 * p));
        strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, 10, mixRgba('#181817', S.accent, 0.85 * p, lerp(0.16, 0.66, p)), 1 + 0.25 * p);
        text(ctx, '测试连接', cx, cy + 0.5, { size: 13, weight: 600, color: mix(INK, S.accent, 0.24 * p), align: 'center', baseline: 'middle' });
        ctx.restore();
      } else {
        button(ctx, '测试连接', C.test, { bg: SURFACE, fg: INK, border: HAIR, radius: 10, size: 13 });
      }

      if (saveFx) {
        const r = C.save;
        const p = saveFx.p;
        const ov = Math.max(0, saveFx.overshoot);
        ctx.save();
        const cx = r.x + r.w / 2;
        const cy = r.y + r.h / 2;
        const sc = 1 + 0.03 * ov;
        ctx.translate(cx + saveFx.mx * 0.6, cy - 1.5 * ov + saveFx.my * 0.4);
        ctx.scale(sc, sc);
        ctx.translate(-cx, -cy);
        setShadow(ctx, rgba(S.accent, 0.3 + 0.18 * p), 14 + 10 * p, 5 + 3 * p);
        fillRR(ctx, r.x, r.y, r.w, r.h, 10, mix(S.accent, '#ff6a1f', 0.18 * p));
        clearShadow(ctx);
        paintSheenSweep(ctx, r, 10, saveFx, '#ffffff', 0.34);
        strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, 10, rgba('#ffffff', 0.24 * p), 1);
        text(ctx, '保存并启用', cx, cy + 0.5, { size: 13, weight: 600, color: '#fffdf9', align: 'center', baseline: 'middle' });
        ctx.restore();
      } else {
        button(ctx, '保存并启用', C.save, { bg: S.accent, fg: '#fffdf9', radius: 10, size: 13, shadow: rgba(S.accent, 0.3) });
      }

      const ccx = C.close.x + C.close.w / 2;
      const ccy = C.close.y + C.close.h / 2;
      if (closeFx) {
        const p = closeFx.p;
        const ov = Math.max(0, closeFx.overshoot);
        const rad = 12.5 * clamp01(E.outBack(p, 1.1));
        ctx.save();
        circle(ctx, ccx, ccy, rad, `rgba(24,24,23,${(0.075 * p).toFixed(3)})`);
        ring(ctx, ccx, ccy, rad, rgba(S.accent, 0.28 * p), 1);
        ctx.translate(ccx + closeFx.mx * 0.35, ccy + closeFx.my * 0.35);
        ctx.rotate((Math.PI / 2) * E.outCubic(p));
        const sc = 1 + 0.08 * ov;
        ctx.scale(sc, sc);
        ico.close(ctx, 0, 0, 15, mix(INK3, '#c2400a', p));
        ctx.restore();
      } else {
        ico.close(ctx, ccx, ccy, 15, INK3);
      }
    });
  }
  ctx.restore();
}

// #10 底部固定操作胶囊：小而稳，位置始终在 y706 一带，绝不跟拨片跑
function paintFixedAction(ctx, L, S) {
  const fa = S.fixedAction;
  if (!fa) return;
  void L;
  ctx.save();
  setShadow(ctx, 'rgba(46,34,16,0.16)', 22, 7);
  fillRR(ctx, fa.x, fa.y, fa.w, fa.h, fa.r, SURFACE);
  clearShadow(ctx);
  strokeRR(ctx, fa.x + 0.5, fa.y + 0.5, fa.w - 1, fa.h - 1, fa.r, rgba(S.accent, 0.3), 1);
  circle(ctx, fa.dotX, fa.y + fa.h / 2, 4, S.accent);
  text(ctx, fa.status, fa.x + fa.statusDx, fa.y + fa.h / 2 + 0.5, { size: 12.5, weight: 600, color: INK2, baseline: 'middle' });

  const b = fa.btn;
  const fFx = S.hoverFx && fa.hovFx && fa.hovFx.p > 0.002 ? fa.hovFx : null;
  const p = fFx ? fFx.p : 0;
  const ov = fFx ? Math.max(0, fFx.overshoot) : 0;
  const s = (1 - 0.05 * (fa.press || 0)) * (1 + 0.026 * ov);
  ctx.save();
  ctx.translate(b.x + b.w / 2 + (fFx ? fFx.mx * 0.45 : 0), b.y + b.h / 2 - 1.2 * ov + (fFx ? fFx.my * 0.3 : 0));
  ctx.scale(s, s);
  ctx.translate(-(b.x + b.w / 2), -(b.y + b.h / 2));
  button(ctx, fa.label, b, {
    bg: fFx ? mix(S.accent, '#ff6a1f', 0.16 * p) : fa.hov ? mix(S.accent, '#b83a00', 0.12) : S.accent,
    fg: '#fffdf9',
    radius: 17,
    size: 13,
    weight: 700,
    icon: ico[fa.icon],
    shadow: rgba(S.accent, 0.26 + 0.18 * p),
  });
  if (fFx) paintSheenSweep(ctx, b, 17, fFx, '#ffffff', 0.3);
  ctx.restore();
  ctx.restore();
}

// ------------------------------------------------------------------ 灵核的气泡

function paintBubble(ctx, b, S) {
  if (!b || b.alpha <= 0.004) return;
  const size = 13;
  const w = 30 + textW(ctx, b.text, size, 600) + 16;
  const h = b.h;
  const r = 13;
  const by = Math.max(b.y + 13, Math.min(b.y + h - 13, b.tip[1]));
  ctx.save();
  ctx.globalAlpha *= Math.min(1, b.alpha);
  ctx.translate(b.tip[0], b.tip[1]);
  ctx.scale(b.pop, b.pop);
  ctx.translate(-b.tip[0], -b.tip[1]);
  setShadow(ctx, 'rgba(46,34,16,0.2)', 24, 8);
  fillRR(ctx, b.x, b.y, w, h, r, SURFACE);
  clearShadow(ctx);
  strokeRR(ctx, b.x + 0.5, b.y + 0.5, w - 1, h - 1, r, HAIR, 1);
  // 尾巴：尖端指向灵核
  ctx.beginPath();
  ctx.moveTo(b.x + 1.5, by - 6);
  ctx.lineTo(b.tip[0], b.tip[1]);
  ctx.lineTo(b.x + 1.5, by + 6);
  ctx.closePath();
  ctx.fillStyle = SURFACE;
  ctx.fill();
  ctx.beginPath();
  ctx.moveTo(b.x + 0.5, by - 6.4);
  ctx.lineTo(b.tip[0], b.tip[1]);
  ctx.lineTo(b.x + 0.5, by + 6.4);
  ctx.strokeStyle = HAIR;
  ctx.lineWidth = 1;
  ctx.lineJoin = 'round';
  ctx.stroke();
  ico.sparkle(ctx, b.x + 18, b.y + h / 2, 15, S.accent);
  text(ctx, b.text, b.x + 30, b.y + h / 2 + 0.5, { size, weight: 600, color: INK, baseline: 'middle' });
  ctx.restore();
}

function aiRoleColor(role, S) {
  if (role === 'ink2') return INK2;
  if (role === 'ink3') return INK3;
  if (role === 'accent') return S.accent;
  if (role === 'ok') return OK_GREEN;
  if (role === 'warn') return VERDICTS.verify.color;
  return INK;
}

// 灵核（橙色拨片）旁边的对话气泡：尾巴指向拨片，内含第一人称文案与可点动作胶囊
function paintAiBubble(ctx, b, S) {
  drawSpeechBubble(ctx, b, S, S.ovA ?? 1);
}

function drawSpeechBubble(ctx, b, S, alphaMul) {
  if (!b || b.alpha <= 0.004 || alphaMul <= 0.004) return;
  ctx.save();
  ctx.globalAlpha *= Math.min(1, b.alpha) * alphaMul;

  const glowK = Math.min(1, b.pulse || 0);

  const tipX = b.tip[0], tipY = b.tip[1];
  ctx.translate(tipX, tipY);
  ctx.scale(b.pop, b.pop);
  ctx.translate(-tipX, -tipY);

  const borderCol = b.tone === 'warn'
    ? rgba(VERDICTS.verify.rim, 0.72)
    : b.tone === 'accent'
      ? rgba(S.accent, 0.52)
      : b.tone === 'accentSoft'
        ? rgba(S.accent, 0.32)
        : HAIR;

  // 1) 气泡体（填充 + 阴影 + 描边）
  setShadow(ctx, glowK > 0.02 ? rgba(S.accent, 0.16 + 0.2 * glowK) : 'rgba(46,34,16,0.16)', 24 + 10 * glowK, 8);
  fillRR(ctx, b.x, b.y, b.w, b.h, b.r, SURFACE);
  clearShadow(ctx);
  strokeRR(ctx, b.x + 0.5, b.y + 0.5, b.w - 1, b.h - 1, b.r, borderCol, 1.1);

  // 2) 尾巴：先铺底色盖住与气泡交界处的边线，再画两侧轮廓（无接缝）
  const p1 = b.tailBase[0], p2 = b.tailBase[1];
  ctx.beginPath();
  ctx.moveTo(p1[0], p1[1]);
  ctx.lineTo(tipX, tipY);
  ctx.lineTo(p2[0], p2[1]);
  ctx.closePath();
  ctx.fillStyle = SURFACE;
  ctx.fill();
  ctx.beginPath();
  ctx.moveTo(p1[0], p1[1]);
  ctx.lineTo(p2[0], p2[1]);
  ctx.strokeStyle = SURFACE;
  ctx.lineWidth = 2.8;
  ctx.lineCap = 'butt';
  ctx.stroke();
  ctx.beginPath();
  ctx.moveTo(p1[0], p1[1]);
  ctx.lineTo(tipX, tipY);
  ctx.lineTo(p2[0], p2[1]);
  ctx.strokeStyle = borderCol;
  ctx.lineWidth = 1.1;
  ctx.lineJoin = 'round';
  ctx.lineCap = 'round';
  ctx.stroke();

  // 3) 左侧小图标与锁形安全图标
  if (b.icon) {
    const col = aiRoleColor(b.icon.colorRole, S);
    if (b.icon.circle) circle(ctx, b.icon.x, b.icon.y, 13, rgba(S.accent, 0.13));
    if (b.icon.type === 'refresh' && b.kind === 'rescanRunning') {
      ctx.save();
      ctx.translate(b.icon.x, b.icon.y);
      ctx.rotate((S.t * 6.5) % (Math.PI * 2));
      ico.refresh(ctx, 0, 0, b.icon.s, col);
      ctx.restore();
    } else {
      ico[b.icon.type](ctx, b.icon.x, b.icon.y, b.icon.s, col);
    }
  }
  if (b.lockIcon) ico.lock(ctx, b.lockIcon.x, b.lockIcon.y, b.lockIcon.s, aiRoleColor(b.lockIcon.colorRole, S));

  // 4) 文案（拨片第一人称，自带互斥 textAlpha，绝不两套叠字）
  for (const l of b.lines) {
    if (l.alpha !== undefined && l.alpha <= 0.004) continue;
    text(ctx, l.s, l.x, l.y, { size: l.size, weight: l.weight, color: aiRoleColor(l.colorRole, S), baseline: 'middle', alpha: l.alpha === undefined ? 1 : l.alpha });
  }

  // 5) 动作胶囊 / 按钮
  for (const btn of b.buttons) {
    const ic = btn.icon ? ico[btn.icon] : null;
    const fx = S.hoverFx && btn.hovFx && btn.hovFx.p > 0.002 && !btn.disabled ? btn.hovFx : null;
    if (fx) {
      const p = fx.p;
      const ov = Math.max(0, fx.overshoot);
      const r = btn.r;
      const cx = r.x + r.w / 2;
      const cy = r.y + r.h / 2;
      const isPrimary = btn.style === 'primaryBtn' || btn.style === 'primaryPill';
      const isInk = btn.style === 'ink';
      const isPill = btn.style === 'primaryPill' || btn.style === 'ink' || (btn.style !== 'primaryBtn' && btn.style !== 'outlineBtn');
      const rad = isPill ? r.h / 2 : (btn.radius || 10);
      const sc = (1 - 0.05 * (btn.press || 0)) * (1 + (isPrimary ? 0.028 : 0.022) * ov);
      ctx.save();
      ctx.translate(cx + fx.mx * (isPrimary ? 0.58 : 0.42), cy - (isPrimary ? 1.4 : 1.1) * ov + fx.my * 0.35);
      ctx.scale(sc, sc);
      ctx.translate(-cx, -cy);
      if (isPrimary) {
        setShadow(ctx, rgba(S.accent, 0.28 + 0.18 * p), 14 + 10 * p, 5 + 3 * p);
        fillRR(ctx, r.x, r.y, r.w, r.h, rad, mix(S.accent, '#ff6a1f', 0.18 * p));
        clearShadow(ctx);
        paintSheenSweep(ctx, r, rad, fx, '#ffffff', 0.34);
        strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, rad, rgba('#ffffff', 0.24 * p), 1);
        const sz = btn.size || (btn.style === 'primaryBtn' ? 13 : 12.5);
        const tw = textW(ctx, btn.label, sz, 600);
        const iw = ic ? sz + (isPill ? 6 : 7) : 0;
        const x0 = r.x + (r.w - tw - iw) / 2;
        if (ic) ic(ctx, x0 + sz / 2, cy, sz, '#fffdf9');
        text(ctx, btn.label, x0 + iw, cy + 0.5, { size: sz, weight: 600, color: '#fffdf9', baseline: 'middle' });
      } else if (isInk) {
        setShadow(ctx, `rgba(24,24,23,${(0.18 * p).toFixed(3)})`, 12 * p, 4 * p);
        fillRR(ctx, r.x, r.y, r.w, r.h, rad, mix(INK, '#32302c', p));
        clearShadow(ctx);
        paintSheenSweep(ctx, r, rad, fx, '#fff7ed', 0.24);
        const sz = btn.size || 12.5;
        const tw = textW(ctx, btn.label, sz, 600);
        const iw = ic ? sz + 6 : 0;
        const x0 = r.x + (r.w - tw - iw) / 2;
        if (ic) ic(ctx, x0 + sz / 2, cy, sz, '#fffdf9');
        text(ctx, btn.label, x0 + iw, cy + 0.5, { size: sz, weight: 600, color: '#fffdf9', baseline: 'middle' });
      } else {
        setShadow(ctx, `rgba(46,34,16,${(0.11 * p).toFixed(3)})`, 11 * p, 3.5 * p);
        fillRR(ctx, r.x, r.y, r.w, r.h, rad, SURFACE);
        clearShadow(ctx);
        paintEntryFill(ctx, r, rad, fx, rgba(S.accent, 0.11 * p));
        strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, rad, mixRgba('#181817', S.accent, 0.85 * p, lerp(0.16, 0.66, p)), 1 + 0.25 * p);
        const sz = btn.size || (btn.style === 'outlineBtn' ? 13 : 12.5);
        const tw = textW(ctx, btn.label, sz, 600);
        const iw = ic ? sz + (isPill ? 6 : 7) : 0;
        const x0 = r.x + (r.w - tw - iw) / 2;
        const fg = mix(INK2, INK, p);
        if (ic) ic(ctx, x0 + sz / 2, cy, sz, fg);
        text(ctx, btn.label, x0 + iw, cy + 0.5, { size: sz, weight: 600, color: fg, baseline: 'middle' });
      }
      ctx.restore();
      continue;
    }
    if (btn.style === 'primaryBtn') {
      button(ctx, btn.label, btn.r, {
        bg: btn.hov ? mix(S.accent, '#ffffff', 0.08) : S.accent,
        fg: '#fffdf9',
        radius: btn.radius || 10,
        size: btn.size || 13,
        icon: ic,
        press: btn.press || 0,
        shadow: rgba(S.accent, 0.28),
      });
    } else if (btn.style === 'outlineBtn') {
      button(ctx, btn.label, btn.r, {
        bg: SURFACE,
        fg: btn.hov ? INK : INK2,
        border: btn.hov ? rgba(S.accent, 0.55) : HAIR,
        radius: btn.radius || 10,
        size: btn.size || 13,
        press: btn.press || 0,
      });
    } else if (btn.style === 'primaryPill') {
      pill(ctx, btn.label, btn.r, {
        bg: btn.hov ? mix(S.accent, '#b83a00', 0.14) : S.accent,
        fg: '#fffdf9',
        border: null,
        icon: ic,
        size: btn.size || 12.5,
        press: btn.press || 0,
        shadow: rgba(S.accent, 0.24),
      });
    } else if (btn.style === 'ink') {
      pill(ctx, btn.label, btn.r, {
        bg: btn.hov ? '#2f2e2b' : INK,
        fg: '#fffdf9',
        border: null,
        icon: ic,
        size: btn.size || 12.5,
        press: btn.press || 0,
      });
    } else {
      pill(ctx, btn.label, btn.r, {
        bg: btn.hov ? '#fffaf0' : SURFACE,
        fg: btn.hov ? INK : (btn.style === 'disabled' ? INK3 : INK2),
        border: btn.hov && btn.style !== 'disabled' ? rgba(S.accent, 0.6) : HAIR,
        icon: ic,
        size: btn.size || 12.5,
        alpha: btn.disabled ? 0.42 : 1,
        press: btn.disabled ? 0 : (btn.press || 0),
      });
    }
  }
  ctx.restore();
}

export function paintBubbles(ctx, L, S) {
  if (S.aiBubble) paintAiBubble(ctx, S.aiBubble, S);
  if (!S.bubbles || !S.bubbles.length) return;
  for (const b of S.bubbles) paintBubble(ctx, b, S);
}

function paintDiskD(ctx, P, S) {
  paintRing(ctx, P, S.specD);
  if (S.scanBandD && S.scanBandD.alpha > 0.003) {
    withAlpha(ctx, S.scanBandD.alpha, () => {
      const arcs = S.specD && S.specD.arcs ? S.specD.arcs : [];
      for (let q = 0; q < arcs.length; q++) {
        const a = arcs[q];
        if (a.a1 - a.a0 <= 0.2) continue;
        fillSector(ctx, P, a.a0, a.a1, a.r0, a.r1, 0, rgba(S.accent, q === arcs.length - 1 ? 0.16 : 0.08));
      }
      const ang = S.specD && S.specD.blade ? S.specD.blade.ang : 319;
      paintRim(ctx, P, ang - 56, ang, RING.out + 6, S.accent, 0.65, { lw: 3, glow: 0.4 });
    });
  }
  paintArcValues(ctx, P, S.specD, S.detD);
  if (S.scanTrailD > 0.003 && S.specD && S.specD.blade) {
    const ang = S.specD.blade.ang;
    const n = 40;
    const span = 54;
    for (let k = 0; k < n; k++) {
      const b0 = ang - (span * (k + 1)) / n;
      const b1 = ang - (span * k) / n;
      fillSector(ctx, P, b0, b1 + 0.15, RING.in, RING.out + 4, 1, rgba(S.accent, 0.2 * S.scanTrailD * (1 - k / n) ** 1.7));
    }
  }
}

function paintArcValues(ctx, P, spec, det, hoverFx = null) {
  const maxH = hoverFx ? hoverFx.maxSector || 0 : 0;
  for (const a of spec.arcs) {
    const va = (a.valA ?? 1) * det;
    if (!a.val || va <= 0.003) continue;
    const mid = (a.a0 + a.a1) / 2;
    const rm = (a.r0 + a.r1) / 2;
    const p = P(rm * Math.cos(mid * D2R), rm * Math.sin(mid * D2R), 0);
    const dark = lumOf(a.color) < 0.55;
    const h = hoverFx ? a.hover || 0 : 0;
    const peerMul = hoverFx && maxH > 0.003 ? lerp(1, 0.78, clamp01(maxH - h)) : 1;
    numText(ctx, a.val, p[0], p[1] + 0.5, {
      size: hoverFx ? lerp(12.5, 14.0, h) : 12.5,
      weight: hoverFx && h > 0.35 ? 700 : 600,
      color: dark
        ? `rgba(255,253,249,${lerp(0.95, 1, h).toFixed(3)})`
        : `rgba(24,24,23,${lerp(0.8, 0.98, h).toFixed(3)})`,
      align: 'center',
      baseline: 'middle',
      alpha: va * peerMul,
    });
  }
}

// ------------------------------------------------------------------ overview labels

function paintOverviewLabels(ctx, P, S, isD = false) {
  const alpha = isD ? S.ovLabelD : S.ovLabelC;
  const spec = isD ? S.specD : S.specC;
  const lockA = isD ? 0 : S.items[5].keepP;
  const rIn = isD ? RING.in : S.rIn;
  const rOut = isD ? RING.out : S.rOut;
  const names = {};
  for (const c of OV_C.arcs) names[c.id] = c.name;
  for (const c of OV_D.arcs) names[c.id] = c.name;
  const hasHoverFx = !isD && Boolean(S.hoverFx && (S.hoverFx.maxSector || 0) > 0.003);
  const maxH = hasHoverFx ? S.hoverFx.maxSector : 0;
  withAlpha(ctx, alpha, () => {
    for (const a of spec.arcs) {
      if (!a.cat || a.ghost) continue;
      const name = names[a.cat];
      let mid = (a.a0 + a.a1) / 2;
      if (a.labelAt !== undefined) {
        const rel = (((a.labelAt - a.a0) % 360) + 360) % 360;
        if (rel <= a.a1 - a.a0) mid = a.a0 + rel;
      }
      const h = hasHoverFx ? a.hover || 0 : 0;
      const hOv = hasHoverFx ? Math.max(0, a.hoverOvershoot ?? h) : 0;
      const peerAlpha = hasHoverFx ? lerp(1, 0.56, clamp01(maxH - h)) : 1;
      const cs = Math.cos(mid * D2R);
      const sn = Math.sin(mid * D2R);
      const p0 = P((a.r1 + 9) * cs, (a.r1 + 9) * sn, 0);
      const p1 = P((a.r1 + 30 + 6.5 * hOv) * cs, (a.r1 + 30 + 6.5 * hOv) * sn, 0);

      ctx.save();
      if (peerAlpha < 0.999) ctx.globalAlpha *= peerAlpha;

      ctx.beginPath();
      ctx.moveTo(p0[0], p0[1]);
      ctx.lineTo(p1[0], p1[1]);
      ctx.strokeStyle = h > 0.004 ? mixRgba('#181817', S.accent, 0.72, 0.28 + 0.58 * h) : 'rgba(24,24,23,0.28)';
      ctx.lineWidth = 1 + 0.9 * h;
      if (h > 0.004) ctx.lineCap = 'round';
      ctx.stroke();

      if (h > 0.004) {
        circle(ctx, p1[0], p1[1], 6.8 * hOv, rgba(S.accent, 0.2 * h));
      }
      circle(ctx, p1[0], p1[1], 2.2 + 1.3 * hOv, h > 0.004 ? mix('#181817', S.accent, 0.85 * h) : 'rgba(24,24,23,0.6)');

      const lblSize = hasHoverFx ? lerp(13, 14.3, h) : 13;
      const lblWeight = hasHoverFx && h > 0.32 ? 700 : 600;
      const lblColor = h > 0.004 ? mix(INK, S.accent, 0.76 * h) : INK;
      const nudge = 3.5 * hOv;
      let tx = p1[0];
      let ty = p1[1];
      let tAlign = 'left';
      if (cs > 0.34) {
        tx = p1[0] + 8 + nudge;
        ty = p1[1] + 4.5;
        tAlign = 'left';
      } else if (cs < -0.34) {
        tx = p1[0] - 8 - nudge;
        ty = p1[1] + 4.5;
        tAlign = 'right';
      } else if (sn > 0) {
        tx = p1[0];
        ty = p1[1] + 19 + nudge;
        tAlign = 'center';
      } else {
        tx = p1[0];
        ty = p1[1] - 9 - nudge;
        tAlign = 'center';
      }
      text(ctx, name, tx, ty, { size: lblSize, weight: lblWeight, color: lblColor, align: tAlign });

      // 悬停联动数值胶囊：展示精确容量与占比，平滑滑入（真扫/fixture/快照假数据均生效）
      const badgeA = hasHoverFx ? seg(h, 0.1, 0.82) : 0;
      if (badgeA > 0.004) {
        const valText = a.fmtVal || a.val || '';
        const unitText = a.unit || 'GB';
        const pctText = a.sharePct != null ? `${a.sharePct.toFixed(1)}%` : '';
        const meta = valText ? (pctText ? `${valText} ${unitText} · ${pctText}` : `${valText} ${unitText}`) : pctText;
        if (meta) {
          const slide = (1 - E.outCubic(badgeA)) * 4.5;
          const bw = Math.ceil(textW(ctx, meta, 11, 600) + 14);
          const bh = 19;
          let bx = tx;
          let by = ty + 8 + slide;
          if (tAlign === 'right') bx = tx - bw;
          else if (tAlign === 'center') bx = tx - bw / 2;
          if (cs <= 0.34 && cs >= -0.34 && sn <= 0) {
            // 顶部居中标签：胶囊放在分类名正上方留出清晰间距，绝不压字或压向圆环
            by = ty - 38 - slide;
          }
          // 柔和夹在画布可视范围内
          bx = Math.max(16, Math.min(1264 - bw, bx));
          by = Math.max(66, Math.min(770 - bh, by));
          ctx.save();
          ctx.globalAlpha *= badgeA;
          setShadow(ctx, 'rgba(46,34,16,0.10)', 8, 2.5);
          fillRR(ctx, bx, by, bw, bh, 9.5, SURFACE);
          clearShadow(ctx);
          strokeRR(ctx, bx + 0.5, by + 0.5, bw - 1, bh - 1, 9.5, rgba(S.accent, 0.38), 1);
          text(ctx, meta, bx + bw / 2, by + bh / 2 + 0.5, {
            size: 11,
            weight: 600,
            color: mix(INK2, S.accent, 0.45),
            align: 'center',
            baseline: 'middle',
          });
          ctx.restore();
        }
      }

      if (a.cat === 'data' && lockA > 0.01) {
        const w = textW(ctx, name, lblSize, lblWeight);
        let lx;
        let ly = p1[1];
        if (cs > 0.34) lx = tx + w + 12;
        else if (cs < -0.34) lx = tx - w - 12;
        else {
          lx = p1[0] + w / 2 + 12;
          ly = p1[1] + (sn > 0 ? 14.5 + nudge : -13.5 - nudge);
        }
        Icon.lock(ctx, lx, ly, 13, VERDICTS.protect.rim, 1.6);
      }
      ctx.restore();
    }
    // 清理后空出来的那一段槽位：写「已释放」
    const fa = isD ? 0 : S.channelA;
    if (fa > 0.003) {
      const mid = (S.channelA0 + SEAM + 360) / 2;
      const rm = (rIn + rOut) / 2;
      const p = P(rm * Math.cos(mid * D2R), rm * Math.sin(mid * D2R), 0);
      text(ctx, '已释放', p[0], p[1] - 3, { size: 11.5, weight: 600, color: INK3, align: 'center', alpha: fa });
      text(ctx, `${FREED.toFixed(1)} GB`, p[0], p[1] + 13, {
        size: 12.5,
        weight: 700,
        color: S.accent,
        align: 'center',
        alpha: fa,
      });
    }
  });
}

// ------------------------------------------------------------------ item labels (AI 递出)

function paintItemLabel(ctx, P, L, S, i) {
  const it = S.items[i];
  if (it.labelA <= 0.003) return;
  const c = CANDIDATES[i];
  const v = VERDICTS[c.verdict];
  const anchor = L.itemAnchor[i];
  const e = it.expand;
  const included = it.incP > 0.5;
  const kept = it.keepP > 0.5;
  const analyzed = it.tagA > 0.5;
  const word = included ? '已纳入' : kept ? '已保留' : analyzed ? v.label : '待定';
  const wordCol = included ? S.accent : kept || analyzed ? v.color : INK3;
  const dotCol = included ? S.accent : kept ? VERDICTS.protect.rim : analyzed ? v.rim : '#c9c4b8';
  const A = it.labelA;
  const ringRight = anchor.align === 'right';
  const PAD = 13;

  const nameSize = lerp(13, 15, e);
  const gbSize = lerp(12, 14.5, e);
  const nameW = textW(ctx, c.short, nameSize, 700);
  const gbStr = fmtGB(c.gb);
  const gbW = textW(ctx, gbStr, gbSize, 700);
  const compactW =
    PAD + textW(ctx, c.short, 13, 700) + 7 + textW(ctx, gbStr, 12, 700) + 7 + textW(ctx, v.label, 11, 600);
  const w = lerp(compactW, PANEL_W, e);
  let x0;
  let x1;
  if (ringRight) {
    x1 = anchor.x;
    x0 = x1 - w;
  } else if (anchor.align === 'center') {
    x0 = anchor.x - w / 2;
    x1 = x0 + w;
  } else {
    x0 = anchor.x;
    x1 = x0 + w;
  }
  const y = anchor.y;
  const cx0 = x0 + (ringRight ? 0 : PAD * (1 - e)); // 内容左缘（永远从左往右排）

  // ---- tether: the arc holds its label like a balloon
  const rEdge = (i < 5 ? S.rOut + it.pop : RING.ghostOut) + 7;
  const p0 = P(rEdge * Math.cos(it.mid * D2R), rEdge * Math.sin(it.mid * D2R), 0);
  const end = ringRight ? [x1 + 9, y + 13] : anchor.align === 'center' ? [anchor.x, y - 7] : [x0 - 9, y + 13];
  const dist = Math.hypot(end[0] - p0[0], end[1] - p0[1]);
  const d = Math.min(70, dist * 0.55);
  const p1 = [p0[0] + Math.cos(it.mid * D2R) * d, p0[1] + Math.sin(it.mid * D2R) * d];
  const focus = clamp01(e * 1.4);
  ctx.save();
  ctx.globalAlpha *= A;
  ctx.beginPath();
  ctx.moveTo(p0[0], p0[1]);
  ctx.quadraticCurveTo(p1[0], p1[1], end[0], end[1]);
  ctx.lineCap = 'round';
  ctx.strokeStyle = focus > 0.02 ? rgba(S.accent, 0.3 + 0.6 * focus) : 'rgba(24,24,23,0.26)';
  ctx.lineWidth = 1 + 1.1 * focus;
  ctx.stroke();
  circle(ctx, p0[0], p0[1], 2.4 + 0.8 * focus, focus > 0.02 ? S.accent : 'rgba(24,24,23,0.5)');
  circle(ctx, end[0], end[1], 2.2, focus > 0.02 ? S.accent : 'rgba(24,24,23,0.45)');
  // 能量流：决定沿着系带流进圆环 / 退回
  if (it.flow) {
    for (let j = 0; j < 3; j++) {
      let u = (it.flow.p * 1.6 + j / 3) % 1;
      if (it.flow.dir < 0) u = 1 - u;
      const q = bez(p0, p1, end, u);
      const fade = Math.sin(Math.PI * u);
      circle(ctx, q[0], q[1], 3.4, rgba(S.accent, 0.85 * fade * (1 - it.flow.p * 0.4)));
    }
  }
  ctx.restore();

  // ---- title row (inflates into the panel title)
  const base = y + lerp(17, 18.5, e);
  withAlpha(ctx, A * (1 - seg(e, 0, 0.5)), () => {
    circle(ctx, ringRight ? x1 - 4.5 : x0 + 4.5, y + 12.5, 3.4, dotCol);
  });
  text(ctx, c.short, cx0, base, { size: nameSize, weight: 700, color: INK, alpha: A });
  const gbX = lerp(cx0 + nameW + 7, x1 - gbW, e);
  text(ctx, gbStr, gbX, base, { size: gbSize, weight: 700, color: included ? S.accent : INK2, alpha: A });
  const wordX = cx0 + textW(ctx, c.short, 13, 700) + 7 + textW(ctx, gbStr, 12, 700) + 7;
  text(ctx, word, wordX, base - 0.5, { size: 11, weight: 600, color: wordCol, alpha: A * (1 - seg(e, 0, 0.4)) });

  // ---- expanded rows
  const ra = A * seg(e, 0.3, 1);
  if (ra <= 0.003) return;
  const dy = (1 - e) * 9;
  const chipLabel = included ? '已纳入清理' : kept ? '已保留 · 个人数据' : v.label;
  chip(ctx, chipLabel, x0, y + 27 + dy, {
    size: 11.5,
    h: 22,
    padX: 9,
    bg: included ? S.accent : v.bg,
    fg: included ? '#fffdf9' : v.color,
    alpha: ra,
    icon: included ? ico.check : kept ? ico.lock : null,
  });
  text(ctx, c.path, x0, y + 66 + dy, { size: 11, color: INK3, alpha: ra });
  if (it.answerP > 0.003) {
    const lines = c.answer;
    const head = 'AI 答复：';
    const headW = textW(ctx, head, 11.5, 700);
    lines.forEach((ln, k) => {
      const yy = y + 84 + k * 17 + dy;
      if (k === 0) {
        text(ctx, head, x0, yy, { size: 11.5, weight: 700, color: S.accent, alpha: ra * it.answerP });
        text(ctx, ln.slice(head.length), x0 + headW, yy, { size: 11.5, weight: 500, color: INK, alpha: ra * it.answerP });
      } else {
        text(ctx, ln, x0, yy, { size: 11.5, weight: 500, color: INK, alpha: ra * it.answerP });
      }
    });
  }
  if (it.answerP < 0.997) {
    text(ctx, c.evidence, x0, y + 84 + dy, { size: 11.5, color: INK2, alpha: ra * (1 - it.answerP) });
  }

  // ---- pills: every state change is a click the user makes
  const pr = L.pills[i];
  const sh = 17 * it.answerP + dy;
  const R = (r) => ({ x: r.x, y: r.y + sh, w: r.w, h: r.h });
  if (i === 5) {
    if (kept) {
      pill(ctx, '已保留', R(pr.kept), { bg: VERDICTS.protect.rim, fg: '#fffdf9', border: null, icon: ico.lock, alpha: ra });
    } else {
      const r = R(pr.keep);
      const hov = hoverOf(S, r);
      pill(ctx, '保留', r, {
        bg: hov ? VERDICTS.protect.rim : SURFACE,
        fg: hov ? '#fffdf9' : VERDICTS.protect.color,
        border: rgba(VERDICTS.protect.rim, 0.6),
        icon: ico.shield,
        alpha: ra,
        press: S.cursor.press,
      });
    }
  } else if (included) {
    pill(ctx, '已纳入', R(pr.done), { bg: S.accent, fg: '#fffdf9', border: null, icon: ico.check, alpha: ra });
    const ru = R(pr.undo);
    const hu = hoverOf(S, ru);
    pill(ctx, '撤回', ru, {
      bg: hu ? INK : SURFACE,
      fg: hu ? '#fffdf9' : INK2,
      border: hu ? null : HAIR,
      icon: ico.undo,
      alpha: ra,
      press: S.cursor.press,
    });
    const rk = R(pr.ask2);
    pill(ctx, '追问 AI', rk, { fg: INK2, icon: ico.sparkle, iconColor: S.accent, alpha: ra, press: S.cursor.press });
  } else {
    const ri = R(pr.inc);
    const hi = hoverOf(S, ri);
    pill(ctx, '纳入清理', ri, {
      bg: hi ? INK : SURFACE,
      fg: hi ? '#fffdf9' : INK,
      border: hi ? null : HAIR,
      icon: ico.plus,
      alpha: ra,
      press: S.cursor.press,
    });
    const rk = R(pr.ask);
    const hk = hoverOf(S, rk);
    pill(ctx, '追问 AI', rk, {
      bg: hk ? INK : SURFACE,
      fg: hk ? '#fffdf9' : INK2,
      border: hk ? null : HAIR,
      icon: ico.sparkle,
      iconColor: hk ? '#fffdf9' : S.accent,
      alpha: ra,
      press: S.cursor.press,
    });
  }
}

function paintProtectTag(ctx, L, S) {
  if (S.protectA <= 0.003) return;
  const y = L.itemAnchor[5].y - 34;
  chip(ctx, '已护住 · 个人数据 214 GB', L.itemAnchor[5].x, y, {
    size: 11.5,
    h: 24,
    padX: 10,
    bg: VERDICTS.protect.bg,
    fg: VERDICTS.protect.color,
    align: 'right',
    alpha: S.protectA,
    icon: ico.lock,
  });
}

// ------------------------------------------------------------------ corner texts

function paintLegend(ctx, S) {
  if (S.legendA <= 0.003) return;
  const x1 = 1270;
  const y0 = 632;
  const rows = OV_C.arcs.slice(1);
  const labelSize = 11.5;
  const valueSize = 11.5;
  const labelW = Math.max(...rows.map((c) => textW(ctx, c.name, labelSize)));
  const valueW = Math.max(...rows.map((c) => textW(ctx, fmtGB(c.gb), valueSize, 600)));
  const nameX = x1 - valueW - labelW - 18;
  const dotX = nameX - 12;
  withAlpha(ctx, S.legendA, () => {
    text(ctx, `当前文件夹 · 其余 ${Math.round(FOLDER_TOTAL - DRILL_TOTAL)} GB`, x1, y0, {
      size: 11.5,
      weight: 600,
      color: INK3,
      align: 'right',
    });
    rows.forEach((c, i) => {
      const y = y0 + 21 + i * 19;
      const locked = c.id === 'data' && S.items[5].keepP > 0.5;
      circle(ctx, dotX, y - 4, 4, locked ? VERDICTS.protect.rim : c.color);
      text(ctx, c.name, nameX, y, { size: labelSize, color: INK2 });
      text(ctx, fmtGB(c.gb), x1, y, { size: valueSize, weight: 600, color: INK2, align: 'right' });
    });
  });
}

function paintFooter(ctx, S) {
  if (S.footerA <= 0.003) return;
  const fFx = S.hoverFx && S.hoverFx.footer && S.hoverFx.footer.p > 0.002 ? S.hoverFx.footer : null;
  const p = fFx ? fFx.p : 0;
  withAlpha(ctx, S.footerA, () => {
    Icon.shield(ctx, 56, 762, 14, p > 0.002 ? mix(INK3, S.accent, 0.58 * p) : INK3, 1.5);
    text(ctx, '默认 0 项预选 · 绝不自动删除 · 回收站可还原', 70, 766.5, {
      size: 11.5,
      color: p > 0.002 ? mix(INK3, INK2, 0.72 * p) : INK3,
    });
  });
}

export function paintBrand(ctx, S) {
  if (S.brandA <= 0.003) return;
  const bFx = S.hoverFx && S.hoverFx.brand && S.hoverFx.brand.p > 0.002 ? S.hoverFx.brand : null;
  const p = bFx ? bFx.p : 0;
  const ov = bFx ? Math.max(0, bFx.overshoot) : 0;
  withAlpha(ctx, S.brandA, () => {
    const P = makeProjector({ cx: 60, cy: 58, s: 0.2 + 0.014 * ov, tilt: 0, yaw: 0 });
    paintRing(ctx, P, {
      arcs: [
        { a0: 339.5, a1: 492, r0: 31.6, r1: 84, color: INK, rc: 0 },
        { a0: 498, a1: 659.4, r0: 31.6, r1: 84, color: INK, rc: 0 },
      ],
      blade: {
        ang: 319 + 16 * E.outCubic(p),
        rIn: 11,
        rOut: 101.3,
        half: 15.5,
        color: S.accent,
        z: 0,
        thick: 0,
        alpha: 1,
        lean: 0,
        glow: 0.65 * p,
      },
      disc: { r: 25.5, alpha: 1 },
      h: 0,
      shadow: 0,
    });
    text(ctx, S.brand, 84 + 1.6 * ov, 64, {
      size: 16,
      weight: 700,
      color: p > 0.002 ? mix(INK, S.accent, 0.26 * p) : INK,
    });
    if (p > 0.004) {
      const barW = 24 * E.outCubic(p);
      fillRR(ctx, 84 + 1.6 * ov, 69, barW, 1.8, 0.9, rgba(S.accent, 0.78 * p));
    }
  });
}

export function paintVoice(ctx, S) {
  if (S.voiceA <= 0.003) return;
  for (const v of S.voices) {
    const a = v.alpha * S.voiceA;
    const y = 68 + v.dy;
    if (v.ai) {
      const str = `「${v.s}」`;
      const w = textW(ctx, str, 19, 600);
      const gx = CX - (w + 26) / 2;
      withAlpha(ctx, a, () => Icon.sparkle(ctx, gx + 8, y - 6.5, 19, S.accent));
      text(ctx, str, gx + 26, y, { size: 19, weight: 600, color: INK, alpha: a });
    } else {
      text(ctx, v.s, CX, y, { size: 16.5, weight: 600, color: INK2, align: 'center', alpha: a });
    }
  }
}

function paintPipLabel(ctx, L, S) {
  if (S.pipA <= 0.003) return;
  const pip = pipGeomOf(L);
  const m = clamp01((S.heroMix - 0.35) / 0.3);
  const x = pip.textX;
  const align = pip.align;
  const pipFx = S.hoverFx && S.hoverFx.pip && S.hoverFx.pip.p > 0.002 ? S.hoverFx.pip : null;
  const p = pipFx ? pipFx.p : 0;
  ctx.save();
  if (pipFx) pipHoverTransform(ctx, L, pipFx);
  const draw = (d, a, total) => {
    if (a <= 0.003) return;
    const col = pipFx ? mix(INK, S.accent, 0.88 * p) : S.pipHover ? S.accent : INK;
    const subCol = pipFx ? mix(INK3, INK2, 0.72 * p) : INK3;
    text(ctx, `${d.letter} ${d.name}`, x, pip.cy - 3, { size: 13, weight: 600, color: col, align, alpha: a });
    text(ctx, `当前文件夹 ${total} GB`, x, pip.cy + 14, { size: 11, color: subCol, align, alpha: a });
  };
  if (S.pipLabels) {
    const drawCustom = (item, a) => {
      if (!item || a <= 0.003) return;
      const col = pipFx ? mix(INK, S.accent, 0.88 * p) : S.pipHover ? S.accent : INK;
      const subCol = pipFx ? mix(INK3, INK2, 0.72 * p) : INK3;
      text(ctx, item.title, x, pip.cy - 3, { size: 13, weight: 600, color: col, align, alpha: a });
      text(ctx, item.sub, x, pip.cy + 14, { size: 11, color: subCol, align, alpha: a });
    };
    drawCustom(S.pipLabels.slot0, S.pipA * (1 - m));
    drawCustom(S.pipLabels.slot1, S.pipA * m);
  } else {
    draw(OTHER_DISK, S.pipA * (1 - m), 1124);
    draw(DISK, S.pipA * m, FOLDER_TOTAL);
  }
  if (!pipFx && S.pipHover) ring(ctx, pip.cx, pip.cy, 21.5, rgba(S.accent, 0.55), 1.5);
  ctx.restore();
}

// ------------------------------------------------------------------ centre: read-out only

function paintCenter(ctx, P, S, segs, det) {
  const c = P(0, 0, 12);
  ctx.save();
  ctx.translate(c[0], c[1]);
  ctx.scale(P.scale, P.scale); // 读数跟着圆环一起缩放（切盘飞行时不会溢出）
  const cx = 0;
  const cy = 0;
  for (const s of segs) {
    const a = s.alpha * det;
    if (a <= 0.003) continue;
    const dy = s.dy;
    text(ctx, s.A, cx, cy - 36 + dy, { size: 12, weight: 600, color: INK3, align: 'center', alpha: a });
    const wB = numWidth(ctx, s.B, 40, 700);
    const wU = textW(ctx, s.U, 15, 600);
    const left = cx - (wB + 5 + wU) / 2;
    numText(ctx, s.B, left, cy + 8 + dy, { size: 40, weight: 700, color: INK, align: 'left', alpha: a });
    text(ctx, s.U, left + wB + 5, cy + 8 + dy, { size: 15, weight: 600, color: INK2, alpha: a });
    text(ctx, s.C, cx, cy + 32 + dy, { size: 12, color: INK2, align: 'center', alpha: a });
    if (s.D) text(ctx, s.D, cx, cy + 54 + dy, { size: 12.5, weight: 700, color: S.accent, align: 'center', alpha: a });
  }
  ctx.restore();
}

// ------------------------------------------------------------------ confirm pendant

function paintConfirm(ctx, L, S) {
  const cf = S.confirm;
  if (cf.alpha <= 0.003) return;
  const r = L.confirmBtn;
  const b = L.backBtn;
  const s = cf.scale * (1 - 0.05 * cf.press);
  withAlpha(ctx, cf.alpha, () => {
    // the ring hands the button down
    const top = [CX, CY + S.rOut + 9];
    const bot = [r.x + r.w / 2, r.y - 2];
    const my = (top[1] + bot[1]) / 2;
    ctx.beginPath();
    ctx.moveTo(top[0], top[1]);
    ctx.bezierCurveTo(top[0], my, bot[0], my, bot[0], bot[1]);
    ctx.strokeStyle = rgba(S.accent, 0.6);
    ctx.lineWidth = 1.5;
    ctx.lineCap = 'round';
    ctx.stroke();
    circle(ctx, top[0], top[1], 2.6, S.accent);
    ctx.save();
    ctx.translate(r.x + r.w / 2, r.y + r.h / 2);
    ctx.scale(s, s);
    ctx.translate(-(r.x + r.w / 2), -(r.y + r.h / 2));
    const hov = hoverOf(S, r);
    pill(ctx, '确认移入回收站', r, {
      bg: S.accent,
      fg: '#fffdf9',
      border: null,
      icon: ico.check,
      size: 14.5,
      weight: 700,
      shadow: hov ? rgba(S.accent, 0.5) : rgba(S.accent, 0.28),
    });
    ctx.restore();
    pill(ctx, '再想想', b, { fg: INK2, size: 13.5, weight: 600 });
  });
}

// ------------------------------------------------------------------ release: recycle ring + flyers

function paintRecycle(ctx, S) {
  const rc = S.recycle;
  if (rc.alpha <= 0.003) return;
  const sc = rc.scale * (1 + rc.bump);
  const P = makeProjector({ cx: RECYCLE.cx, cy: RECYCLE.cy, s: sc, tilt: 0, yaw: 0 });
  withAlpha(ctx, rc.alpha, () => {
    paintTrack(ctx, P, 0, 360, RECYCLE.rIn, RECYCLE.rOut, { h: 0, fill: TRACK });
    if (rc.slotsA > 0.003) {
      for (const f of S.flyers) {
        if (f.u < 1) continue;
        paintBlock(ctx, P, f.slot[0], f.slot[1], RECYCLE.rIn, RECYCLE.rOut, S.accent, {
          h: 0,
          rc: 2.5,
          shadow: 0.7 * rc.slotsA,
          alpha: rc.slotsA,
        });
      }
    }
    if (rc.slotsA > 0.5) Icon.undo(ctx, RECYCLE.cx, RECYCLE.cy, 22, INK2, 1.8);
    else {
      circle(ctx, RECYCLE.cx, RECYCLE.cy, 15, OK_GREEN);
      Icon.check(ctx, RECYCLE.cx, RECYCLE.cy, 17, '#fffdf9', 2.1);
    }
  });
}

function paintRecycleLabel(ctx, S) {
  const rc = S.recycle;
  if (rc.alpha <= 0.003) return;
  withAlpha(ctx, rc.alpha, () => {
    const done = 1 - rc.slotsA;
    if (done > 0.5) {
      text(ctx, `回收站 · 已还原 ${SELECTED.length} 项`, RECYCLE.cx, RECYCLE.cy + 73, {
        size: 12.5,
        weight: 600,
        color: INK,
        align: 'center',
      });
      text(ctx, `${FREED.toFixed(1)} GB 回到原位置`, RECYCLE.cx, RECYCLE.cy + 92, {
        size: 11.5,
        color: INK3,
        align: 'center',
      });
    } else {
      text(ctx, `回收站 · ${SELECTED.length} 项 · ${FREED.toFixed(1)} GB`, RECYCLE.cx, RECYCLE.cy + 73, {
        size: 12.5,
        weight: 600,
        color: INK,
        align: 'center',
      });
      const rp = { x: RECYCLE.cx - 42, y: RECYCLE.cy + 84, w: 84, h: 28 };
      const hov = hoverOf(S, rp);
      pill(ctx, '还原', rp, {
        bg: hov ? INK : SURFACE,
        fg: hov ? '#fffdf9' : INK2,
        border: hov ? null : HAIR,
        icon: ico.undo,
        alpha: rc.restoreA,
      });
    }
  });
}

function paintFlyers(ctx, PC, S) {
  for (const f of S.flyers) {
    if (f.u >= 1) continue;
    const u = E.inOutCubic(f.u);
    const slot = f.slot;
    const sm = (slot[0] + slot[1]) / 2;
    const rm0 = (f.r0 + f.r1) / 2;
    const cs = Math.cos(f.mid * D2R);
    const sn = Math.sin(f.mid * D2R);
    const p0 = PC(rm0 * cs, rm0 * sn, 0);
    const p1 = [p0[0] - sn * 170 + cs * 120, p0[1] + cs * 170 + sn * 120];
    const rm1 = (RECYCLE.rIn + RECYCLE.rOut) / 2;
    const p2 = [RECYCLE.cx + rm1 * Math.cos(sm * D2R), RECYCLE.cy + rm1 * Math.sin(sm * D2R)];
    const b = bez(p0, p1, p2, u);
    const rm = lerp(rm0, rm1, u);
    const th = lerp(f.r1 - f.r0, RECYCLE.rOut - RECYCLE.rIn, u);
    const th0 = f.mid + angDelta(f.mid, sm) * u;
    const span = lerp(f.a1 - f.a0, slot[1] - slot[0], u);
    const P = makeProjector({
      cx: b[0] - rm * Math.cos(th0 * D2R),
      cy: b[1] - rm * Math.sin(th0 * D2R),
      s: 1 + 0.05 * Math.sin(Math.PI * u),
      tilt: 0,
      yaw: 0,
    });
    const lift = Math.sin(Math.PI * u);
    ctx.save();
    setShadow(ctx, `rgba(46,34,16,${(0.24 + 0.2 * lift).toFixed(3)})`, 10 + 24 * lift, 4 + 16 * lift);
    fillSector(ctx, P, th0 - span / 2, th0 + span / 2, rm - th / 2, rm + th / 2, 0, S.accent, 3);
    clearShadow(ctx);
    ctx.restore();
  }
}

// ------------------------------------------------------------------ 顶部三个入口（左置顶栏模式下紧随品牌右侧）

export function paintNav(ctx, L, S) {
  const w = S.navW;
  const sum = w[0] + w[1] + w[2] || 1;
  const hx = S.hoverFx;
  if (L.navDivider) {
    ctx.save();
    ctx.beginPath();
    ctx.moveTo(L.navDivider.x + 0.5, L.navDivider.y0);
    ctx.lineTo(L.navDivider.x + 0.5, L.navDivider.y1);
    ctx.strokeStyle = 'rgba(24,24,23,0.14)';
    ctx.lineWidth = 1;
    ctx.lineCap = 'round';
    ctx.stroke();
    ctx.restore();
  }
  if (!hx) {
    for (const n of L.nav) {
      const a = w[n.i];
      const hov = S.navHoverIdx === n.i;
      text(ctx, n.label, n.x, n.y, {
        size: 13,
        weight: a > 0.5 ? 700 : 600,
        color: a > 0.5 ? INK : hov ? INK2 : INK3,
      });
    }
    const ux = (w[0] * L.nav[0].x + w[1] * L.nav[1].x + w[2] * L.nav[2].x) / sum;
    const uw = (w[0] * L.nav[0].w + w[1] * L.nav[1].w + w[2] * L.nav[2].w) / sum;
    fillRR(ctx, ux, L.navY + 7, uw, 2.2, 1.1, S.accent);
    return;
  }

  // 滑移暖瓷微光底托（参照 uv-nav-hover-pill-bar）
  if (hx.navPill && hx.navPill.a > 0.004 && hx.navPill.w > 4) {
    const pa = hx.navPill.a;
    fillRR(ctx, hx.navPill.x, L.navY - 15, hx.navPill.w, 26, 9, `rgba(24,24,23,${(0.048 * pa).toFixed(4)})`);
    strokeRR(ctx, hx.navPill.x + 0.5, L.navY - 14.5, hx.navPill.w - 1, 25, 9, rgba(S.accent, 0.16 * pa), 1);
  }

  let activeHovP = 0;
  for (const n of L.nav) {
    const a = w[n.i];
    const isAct = a > 0.5;
    const nf = hx.nav && hx.nav[n.i] ? hx.nav[n.i] : null;
    const p = nf ? nf.p : 0;
    const ov = nf ? Math.max(0, nf.overshoot) : 0;
    const dx = nf ? nf.mx : 0;
    const dy = -1.2 * ov + (nf ? nf.my * 0.4 : 0);
    if (isAct) activeHovP = Math.max(activeHovP, p);

    const col = isAct
      ? (p > 0.002 ? mix(INK, S.accent, 0.24 * p) : INK)
      : (p > 0.002 ? mix(INK3, INK, p) : INK3);
    text(ctx, n.label, n.x + dx, n.y + dy, {
      size: 13,
      weight: isAct || p > 0.48 ? 700 : 600,
      color: col,
    });

    // 非当前激活页签悬停：钢笔墨迹下划线从中心平滑生长（参照 uv-nav-ink-tabs）
    if (!isAct && p > 0.004) {
      const growW = n.w * E.outCubic(p);
      const gx = n.x + (n.w - growW) / 2 + dx * 0.6;
      fillRR(ctx, gx, L.navY + 7, growW, 2.0, 1.0, mixRgba(INK2, S.accent, 0.68, 0.88 * p));
    }
  }

  const ux = (w[0] * L.nav[0].x + w[1] * L.nav[1].x + w[2] * L.nav[2].x) / sum;
  const uw = (w[0] * L.nav[0].w + w[1] * L.nav[1].w + w[2] * L.nav[2].w) / sum;
  if (activeHovP > 0.004) {
    const extraW = 4.5 * activeHovP;
    const hLine = 2.2 + 0.45 * activeHovP;
    ctx.save();
    setShadow(ctx, rgba(S.accent, 0.46 * activeHovP), 8 * activeHovP, 0);
    fillRR(ctx, ux - extraW / 2, L.navY + 7 - (hLine - 2.2) / 2, uw + extraW, hLine, hLine / 2, S.accent);
    clearShadow(ctx);
    ctx.restore();
  } else {
    fillRR(ctx, ux, L.navY + 7, uw, 2.2, 1.1, S.accent);
  }
}

// ------------------------------------------------------------------ 文件浏览页

function pageTitle(ctx, title, sub) {
  text(ctx, title, PAGE.x0, PAGE.titleY, { size: 30, weight: 700, color: INK });
  text(ctx, sub, PAGE.x0, PAGE.subY, { size: 13.5, color: INK3 });
}

function searchBox(ctx, S, x, y, w, h, query, placeholder, focus, caret, showClear, clearPress) {
  fillRR(ctx, x, y, w, h, 12, SURFACE);
  strokeRR(ctx, x + 0.5, y + 0.5, w - 1, h - 1, 12, focus > 0.02 ? rgba(S.accent, 0.35 + 0.65 * focus) : HAIR, 1 + focus);
  if (focus > 0.02) {
    ctx.save();
    ctx.globalAlpha *= 0.5 * focus;
    strokeRR(ctx, x - 2.5, y - 2.5, w + 5, h + 5, 14, rgba(S.accent, 0.35), 2);
    ctx.restore();
  }
  ico.search(ctx, x + 20, y + h / 2, 17, INK3);
  const tx = x + 38;
  const ty = y + h / 2 + 5;
  if (query) {
    const tw = text(ctx, query, tx, ty, { size: 14.5, weight: 500, color: INK });
    if (caret) {
      ctx.fillStyle = INK;
      ctx.fillRect(tx + tw + 2, y + h / 2 - 9, 1.6, 18);
    }
  } else {
    text(ctx, placeholder, tx, ty, { size: 14, color: '#b3ada1' });
    if (caret) {
      ctx.fillStyle = INK;
      ctx.fillRect(tx - 1, y + h / 2 - 9, 1.6, 18);
    }
  }
  if (showClear) {
    const r = { x: x + w - 34, y: y + 9, w: 24, h: 24 };
    ctx.save();
    ctx.globalAlpha *= 1 - 0.25 * clearPress;
    circle(ctx, r.x + r.w / 2, r.y + r.h / 2, 11, 'rgba(24,24,23,0.07)');
    ico.close(ctx, r.x + r.w / 2, r.y + r.h / 2, 15, INK2);
    ctx.restore();
  }
}

function checkbox(ctx, S, x, y, checked, disabled) {
  const s = 18;
  ctx.save();
  if (disabled) ctx.globalAlpha *= 0.32;
  if (checked > 0.02) {
    fillRR(ctx, x - s / 2, y - s / 2, s, s, 5.5, mix('#fffdf9', S.accent, checked));
    strokeRR(ctx, x - s / 2 + 0.5, y - s / 2 + 0.5, s - 1, s - 1, 5.5, rgba(S.accent, checked), 1.2);
    if (checked > 0.4) Icon.check(ctx, x, y, 13, '#fffdf9', 2);
  } else {
    fillRR(ctx, x - s / 2, y - s / 2, s, s, 5.5, '#fffdf9');
    strokeRR(ctx, x - s / 2 + 0.5, y - s / 2 + 0.5, s - 1, s - 1, 5.5, 'rgba(24,24,23,0.34)', 1.3);
  }
  ctx.restore();
}

function listHead(ctx, cols) {
  const y = PAGE.listY + 21;
  for (const c of cols) {
    text(ctx, c.label, c.x, y, { size: 11.5, weight: 600, color: INK3, align: c.align || 'left' });
  }
  ctx.fillStyle = HAIR2;
  ctx.fillRect(PAGE.x0, PAGE.listY + PAGE.headH - 1, PAGE.x1 - PAGE.x0, 1);
}

function fileRow(ctx, S, row, hov, last) {
  const P = PAGE;
  const y = row.y;
  const h = P.rowH;
  const mid = y + h / 2;
  const c = CANDIDATES[row.cand];
  const v = VERDICTS[c.verdict];
  const checked = row.cand === DEMO_CHECK ? clamp01(S.files.checkP) : 0;
  const inFolder = row.state === 'folder';
  ctx.save();
  ctx.globalAlpha *= row.alpha;
  if (hov) fillRR(ctx, P.x0, y + 3, P.x1 - P.x0, h - 6, 12, 'rgba(24,24,23,0.04)');
  if (checked > 0.01) fillRR(ctx, P.x0, y + 3, P.x1 - P.x0, h - 6, 12, rgba(S.accent, 0.07 * checked));
  checkbox(ctx, S, P.col.check, mid, checked, !inFolder);
  Icon[c.icon](ctx, P.col.icon, mid, 22, inFolder ? INK2 : INK3, 1.6);
  text(ctx, c.name, P.col.name, mid - 4, { size: 15, weight: inFolder ? 700 : 600, color: INK });
  text(ctx, c.path, P.col.name, mid + 16, { size: 11.5, color: INK3 });
  numText(ctx, c.gb.toFixed(1), P.col.size - 26, mid + 5, { size: 15, weight: 700, color: inFolder ? INK : INK2, align: 'right' });
  text(ctx, 'GB', P.col.size, mid + 5, { size: 11.5, weight: 600, color: INK3, align: 'right' });
  chip(ctx, v.label, P.col.tag, mid - 12, {
    size: 11.5,
    h: 24,
    padX: 10,
    bg: v.bg,
    fg: v.color,
    alpha: inFolder ? 1 : 0.85,
  });
  if (inFolder) {
    text(ctx, checked > 0.5 ? '已勾选 · 待清理' : '在文件夹里', P.col.state, mid + 4, {
      size: 12.5,
      weight: 600,
      color: checked > 0.5 ? S.accent : INK2,
    });
    ico.chevron(ctx, P.col.act - 4, mid, 16, hov ? INK : INK3);
  } else {
    text(ctx, '已移入回收站', P.col.state, mid + 4, { size: 12.5, weight: 600, color: INK2 });
    text(ctx, '还原', P.col.act, mid + 4, { size: 12.5, weight: 600, color: INK2, align: 'right' });
  }
  if (!last && !hov && checked < 0.5) {
    ctx.fillStyle = HAIR2;
    ctx.fillRect(P.x0, y + h - 0.5, P.x1 - P.x0, 1);
  }
  ctx.restore();
}

function paintDrawer(ctx, S) {
  const d = S.files.drawer * S.filesA;
  if (d <= 0.003) return;
  const R = PAGE.drawer;
  const c = CANDIDATES[DEMO_DETAIL];
  const v = VERDICTS[c.verdict];
  const x = R.x + (1 - d) * 70;
  ctx.save();
  ctx.globalAlpha *= d;
  setShadow(ctx, 'rgba(46,34,16,0.24)', 44, 16);
  fillRR(ctx, x, R.y, R.w, R.h, 18, SURFACE);
  clearShadow(ctx);
  strokeRR(ctx, x + 0.5, R.y + 0.5, R.w - 1, R.h - 1, 18, HAIR, 1);
  const px = x + 28;
  text(ctx, '详情', px, R.y + 40, { size: 12, weight: 600, color: INK3 });
  ico.close(ctx, x + R.w - 30, R.y + 35, 16, INK3);
  Icon[c.icon](ctx, px + 16, R.y + 88, 30, INK, 1.7);
  text(ctx, c.name, px + 46, R.y + 96, { size: 20, weight: 700, color: INK });
  text(ctx, c.path, px, R.y + 128, { size: 12, color: INK3 });
  ctx.fillStyle = HAIR2;
  ctx.fillRect(px, R.y + 150, R.w - 56, 1);

  const kv = (label, value, yy, o = {}) => {
    text(ctx, label, px, yy, { size: 12.5, color: INK3 });
    if (typeof value === 'string') text(ctx, value, px + 92, yy, { size: 13.5, weight: 600, color: INK, ...o });
  };
  kv('大小', `${c.gb.toFixed(1)} GB`, R.y + 186);
  text(ctx, '用途标签', px, R.y + 222, { size: 12.5, color: INK3 });
  chip(ctx, v.label, px + 92, R.y + 204, { size: 11.5, h: 24, padX: 10, bg: v.bg, fg: v.color });
  kv('状态', S.files.selN > 0 ? '已勾选 · 待清理' : '在文件夹里', R.y + 258, {
    color: S.files.selN > 0 ? S.accent : INK,
  });
  kv('所属类别', '缓存与残留 · 145 GB', R.y + 294);
  text(ctx, 'AI 依据', px, R.y + 330, { size: 12.5, color: INK3 });
  const lines = wrapLines(ctx, c.evidence.replace('依据：', ''), R.w - 56 - 92, 13, 500);
  lines.forEach((ln, k) => {
    text(ctx, ln, px + 92, R.y + 330 + k * 21, { size: 13, weight: 500, color: INK2 });
  });
  // 占用占比：这一项在当前文件夹里占多少
  const barY = R.y + 392;
  text(ctx, '占用占比', px, barY, { size: 12.5, color: INK3 });
  const bw = R.w - 56 - 92;
  const share = c.gb / FOLDER_AFTER;
  fillRR(ctx, px + 92, barY - 9, bw, 10, 5, 'rgba(24,24,23,0.08)');
  fillRR(ctx, px + 92, barY - 9, Math.max(10, bw * share), 10, 5, S.accent);
  text(ctx, `占当前文件夹 ${(share * 100).toFixed(1)}%`, px + 92, barY + 22, { size: 12.5, weight: 600, color: INK2 });
  kv('清理后', `当前文件夹 ${(FOLDER_AFTER - c.gb).toFixed(1)} GB`, R.y + 456);

  // 底部动作
  const by = R.y + R.h - 24 - 42;
  Icon.shield(ctx, px + 7, by - 22, 13, INK3, 1.5);
  text(ctx, '清理后进入回收站，随时可还原', px + 22, by - 17.5, { size: 11.5, color: INK3 });
  button(ctx, '加入清理', { x: px, y: by, w: 148, h: 42 }, { bg: S.accent, fg: '#fffdf9', shadow: rgba(S.accent, 0.3), size: 14 });
  button(
    ctx,
    '追问 AI',
    { x: px + 160, y: by, w: 132, h: 42 },
    { bg: SURFACE, fg: INK, border: HAIR, icon: ico.sparkle, iconColor: S.accent, size: 14 },
  );
  ctx.restore();
}

export function paintFilesPage(ctx, L, S) {
  const F = S.files;
  const P = PAGE;
  const inFolder = FILE_ROWS.filter((r) => r.state === 'folder').length;
  const recycled = FILE_ROWS.length - inFolder;
  const shown = F.rows.filter((r) => r.alpha > 0.5);

  withBlock(ctx, blockShift(S.filesIn, S.filesOut, 0), () => {
    pageTitle(ctx, '文件浏览', `${DISK.letter} ${DISK.name} › 当前文件夹 · ${FOLDER_AFTER.toFixed(1)} GB`);
    text(ctx, `${inFolder} 项在文件夹里 · ${recycled} 项已移入回收站`, P.x0, P.subY + 24, { size: 12.5, color: INK3 });
  });

  withBlock(ctx, blockShift(S.filesIn, S.filesOut, 1), () => {
    const card = P.card;
    setShadow(ctx, 'rgba(46,34,16,0.12)', 26, 10);
    fillRR(ctx, card.x, card.y, card.w, card.h, 16, SURFACE);
    clearShadow(ctx);
    strokeRR(ctx, card.x + 0.5, card.y + 0.5, card.w - 1, card.h - 1, 16, HAIR2, 1);
    text(ctx, '已选', card.x + 24, card.y + 32, { size: 12.5, weight: 600, color: INK3 });
    const val = F.selN > 0 ? `${F.selN} 项 · ${F.selGB.toFixed(1)} GB` : '0 项 · 默认不预选';
    text(ctx, val, card.x + card.w - 24, card.y + 33, {
      size: 15,
      weight: 700,
      color: F.selN > 0 ? S.accent : INK,
      align: 'right',
    });
    button(ctx, '取消选择', L.btn.fileSecondary, {
      bg: SURFACE,
      fg: INK2,
      border: HAIR,
      size: 13,
      disabled: F.selN === 0,
    });
    button(ctx, '加入清理', L.btn.fileAction, {
      bg: F.selN > 0 ? INK : '#d8d3c8',
      fg: '#fffdf9',
      size: 13,
      press: 0,
      disabled: F.selN === 0,
      shadow: F.selN > 0 ? 'rgba(24,24,23,0.22)' : null,
    });
  });

  withBlock(ctx, blockShift(S.filesIn, S.filesOut, 2), () => {
    searchBox(ctx, S, P.search.x, P.search.y, P.search.w, P.search.h, F.query, '搜索文件名 / 用途标签', F.focus, F.caret, !!F.query, F.clearPress);
    let cx = P.chipsX;
    const chips = [['全部', true], [VERDICTS.clean.label, false], [VERDICTS.verify.label, false], [VERDICTS.protect.label, false]];
    for (const [label, on] of chips) {
      const w = chip(ctx, label, cx, P.search.y + 9, {
        size: 12.5,
        h: 24,
        padX: 12,
        bg: on ? INK : SURFACE,
        fg: on ? '#fffdf9' : INK2,
        border: on ? null : HAIR,
      });
      cx += w + 8;
    }
    const gb = shown.reduce((s, r) => s + r.gb, 0);
    text(ctx, `${shown.length} 项 · ${gb.toFixed(1)} GB`, P.x1, P.search.y + 27, {
      size: 12.5,
      weight: 600,
      color: INK3,
      align: 'right',
    });
  });

  withBlock(ctx, blockShift(S.filesIn, S.filesOut, 3), () => {
    listHead(ctx, [
      { label: '名称', x: P.col.name },
      { label: '大小', x: P.col.size, align: 'right' },
      { label: '用途标签', x: P.col.tag },
      { label: '状态', x: P.col.state },
      { label: '操作', x: P.col.act, align: 'right' },
    ]);
    if (F.groupA > 0.003) {
      text(ctx, `已移入回收站 · ${recycled} 项 · ${FREED.toFixed(1)} GB`, P.col.name, F.groupY + 24, {
        size: 11.5,
        weight: 600,
        color: INK3,
        alpha: F.groupA,
      });
    }
    const shown = F.rows.filter((r) => r.alpha > 0.5);
    for (const row of F.rows) {
      if (row.alpha <= 0.004) continue;
      fileRow(ctx, S, row, F.rowHover === row.q, shown.length > 0 && row.q === shown[shown.length - 1].q);
    }
    // 搜索结果的收尾提示：把「只有这几项」说清楚，而不是留一片白
    if (F.filterP > 0.02) {
      const top = PAGE.listY + PAGE.headH + shown.length * PAGE.rowH + 30;
      const bot = 736;
      if (bot - top > 150) {
        const cy = (top + bot) / 2;
        ctx.save();
        ctx.globalAlpha *= F.filterP;
        circle(ctx, CX, cy - 26, 34, 'rgba(24,24,23,0.045)');
        ico.search(ctx, CX, cy - 26, 38, '#b9b3a7');
        text(ctx, `已显示全部 ${shown.length} 项匹配「${F.query}」`, CX, cy + 36, {
          size: 14.5,
          weight: 600,
          color: INK2,
          align: 'center',
        });
        text(ctx, `清除搜索可查看全部 ${FILE_ROWS.length} 项`, CX, cy + 59, {
          size: 12.5,
          color: INK3,
          align: 'center',
        });
        ctx.restore();
      }
    }
  });

  withBlock(ctx, blockShift(S.filesIn, S.filesOut, 4), () => {
    Icon.shield(ctx, P.x0 + 8, 762, 14, INK3, 1.5);
    text(ctx, '默认 0 项预选 · 勾选由你亲手点 · 回收站可还原', P.x0 + 22, 766.5, { size: 11.5, color: INK3 });
  });

  paintDrawer(ctx, S);
}

// ------------------------------------------------------------------ 回收记录页

function recycleRow(ctx, S, row, hov) {
  const P = PAGE;
  const h = P.rowHBig;
  const y = P.listY + P.headH + row.q * h;
  const mid = y + h / 2;
  const c = CANDIDATES[row.cand];
  const v = VERDICTS[c.verdict];
  const done = S.rec.restored;
  ctx.save();
  if (hov && done < 0.5) fillRR(ctx, P.x0, y + 4, P.x1 - P.x0, h - 8, 12, 'rgba(24,24,23,0.04)');
  if (done > 0.01) fillRR(ctx, P.x0, y + 4, P.x1 - P.x0, h - 8, 12, rgba(OK_GREEN, 0.06 * done));
  Icon[c.icon](ctx, P.col.icon, mid, 24, done > 0.5 ? INK3 : INK2, 1.6);
  text(ctx, c.name, P.col.name, mid - 5, { size: 15.5, weight: 700, color: INK });
  text(ctx, `原位置  ${c.path}`, P.col.name, mid + 17, { size: 11.5, color: INK3 });
  numText(ctx, c.gb.toFixed(1), P.col.size - 26, mid + 5, { size: 15.5, weight: 700, color: INK, align: 'right' });
  text(ctx, 'GB', P.col.size, mid + 5, { size: 11.5, weight: 600, color: INK3, align: 'right' });
  chip(ctx, v.label, P.col.tag, mid - 12, { size: 11.5, h: 24, padX: 10, bg: v.bg, fg: v.color, alpha: 0.75 });
  if (done > 0.5) {
    circle(ctx, P.col.state + 9, mid, 9, OK_GREEN);
    Icon.check(ctx, P.col.state + 9, mid, 11, '#fffdf9', 1.9);
    text(ctx, '已还原', P.col.state + 26, mid + 4.5, { size: 12.5, weight: 700, color: OK_GREEN });
  } else {
    text(ctx, '可还原', P.col.state, mid + 4.5, { size: 12.5, weight: 600, color: INK2 });
    text(ctx, '还原', P.col.act, mid + 4.5, { size: 12.5, weight: 600, color: INK2, align: 'right' });
  }
  ctx.restore();
}

function paintDialog(ctx, L, S) {
  const d = S.rec.dialog;
  if (d <= 0.003) return;
  const R = PAGE.dialog;
  ctx.save();
  ctx.globalAlpha *= 0.4 * d;
  ctx.fillStyle = '#181817';
  ctx.fillRect(0, 84, 1280, 716);
  ctx.restore();

  ctx.save();
  ctx.globalAlpha *= d;
  const s = 0.94 + 0.06 * d;
  ctx.translate(R.x + R.w / 2, R.y + R.h / 2);
  ctx.scale(s, s);
  ctx.translate(-(R.x + R.w / 2), -(R.y + R.h / 2));
  setShadow(ctx, 'rgba(46,34,16,0.3)', 60, 22);
  fillRR(ctx, R.x, R.y, R.w, R.h, 20, SURFACE);
  clearShadow(ctx);
  strokeRR(ctx, R.x + 0.5, R.y + 0.5, R.w - 1, R.h - 1, 20, HAIR, 1);
  circle(ctx, R.x + 46, R.y + 50, 19, rgba(S.accent, 0.14));
  Icon.undo(ctx, R.x + 46, R.y + 50, 22, S.accent, 1.8);
  text(ctx, '还原到原位置？', R.x + 78, R.y + 58, { size: 20, weight: 700, color: INK });
  text(ctx, `${SELECTED.length} 项 · ${FREED.toFixed(1)} GB 将回到原来的文件夹`, R.x + 28, R.y + 104, {
    size: 14,
    color: INK2,
  });
  text(ctx, `当前文件夹将回到 ${FOLDER_TOTAL} GB`, R.x + 28, R.y + 128, { size: 14, color: INK2 });
  ctx.fillStyle = HAIR2;
  ctx.fillRect(R.x + 28, R.y + 152, R.w - 56, 1);
  button(ctx, '取消', L.btn.dialogCancel, { bg: SURFACE, fg: INK2, border: HAIR, size: 14 });
  button(ctx, '确认还原', L.btn.dialogOk, {
    bg: S.accent,
    fg: '#fffdf9',
    size: 14,
    press: S.rec.okPress,
    shadow: rgba(S.accent, 0.3),
  });
  ctx.restore();
}

export function paintRecyclePage(ctx, L, S) {
  const P = PAGE;
  const done = S.rec.restored;

  withBlock(ctx, blockShift(S.recIn, S.recOut, 0), () => {
    pageTitle(ctx, '回收记录', `${DISK.letter} ${DISK.name} › 回收站 · ${SELECTED.length} 项 · ${FREED.toFixed(1)} GB`);
    text(ctx, '回收站里的文件不会立即删除，随时可以还原', P.x0, P.subY + 24, { size: 12.5, color: INK3 });
  });

  withBlock(ctx, blockShift(S.recIn, S.recOut, 1), () => {
    const card = P.card;
    setShadow(ctx, 'rgba(46,34,16,0.12)', 26, 10);
    fillRR(ctx, card.x, card.y, card.w, card.h, 16, SURFACE);
    clearShadow(ctx);
    strokeRR(ctx, card.x + 0.5, card.y + 0.5, card.w - 1, card.h - 1, 16, HAIR2, 1);
    if (done > 0.5) {
      circle(ctx, card.x + 34, card.y + 32, 11, OK_GREEN);
      Icon.check(ctx, card.x + 34, card.y + 32, 13, '#fffdf9', 2);
      text(ctx, `已还原 ${SELECTED.length} 项`, card.x + 54, card.y + 37, { size: 15, weight: 700, color: INK });
      text(ctx, `${FREED.toFixed(1)} GB`, card.x + card.w - 24, card.y + 37, {
        size: 15,
        weight: 700,
        color: OK_GREEN,
        align: 'right',
      });
    } else {
      text(ctx, '可还原', card.x + 24, card.y + 33, { size: 12.5, weight: 600, color: INK3 });
      text(ctx, `${SELECTED.length} 项 · ${FREED.toFixed(1)} GB`, card.x + card.w - 24, card.y + 33, {
        size: 15,
        weight: 700,
        color: INK,
        align: 'right',
      });
    }
    button(
      ctx,
      done > 0.5 ? '已全部还原' : '还原到原位置',
      L.btn.restore,
      {
        bg: done > 0.5 ? '#e7e2d8' : S.accent,
        fg: done > 0.5 ? INK3 : '#fffdf9',
        size: 14,
        press: S.rec.restorePress,
        shadow: done > 0.5 ? null : rgba(S.accent, 0.32),
        disabled: done > 0.5,
      },
    );
  });

  withBlock(ctx, blockShift(S.recIn, S.recOut, 2), () => {
    searchBox(ctx, S, P.search.x, P.search.y, P.search.w, P.search.h, '', '搜索回收记录', 0, false, false, 0);
    let cx = P.chipsX;
    for (const [label, on] of [
      ['全部', true],
      ['可还原', false],
      ['已还原', false],
    ]) {
      const w = chip(ctx, label, cx, P.search.y + 9, {
        size: 12.5,
        h: 24,
        padX: 12,
        bg: on ? INK : SURFACE,
        fg: on ? '#fffdf9' : INK2,
        border: on ? null : HAIR,
      });
      cx += w + 8;
    }
    text(ctx, `${SELECTED.length} 项 · ${FREED.toFixed(1)} GB`, P.x1, P.search.y + 27, {
      size: 12.5,
      weight: 600,
      color: INK3,
      align: 'right',
    });
  });

  withBlock(ctx, blockShift(S.recIn, S.recOut, 3), () => {
    listHead(ctx, [
      { label: '名称 / 原位置', x: P.col.name },
      { label: '大小', x: P.col.size, align: 'right' },
      { label: '用途标签', x: P.col.tag },
      { label: '状态', x: P.col.state },
      { label: '操作', x: P.col.act, align: 'right' },
    ]);
    for (const row of S.rec.rows) recycleRow(ctx, S, row, S.rec.rowHover === row.q);
  });

  withBlock(ctx, blockShift(S.recIn, S.recOut, 4), () => {
    const N = P.note;
    setShadow(ctx, 'rgba(46,34,16,0.08)', 20, 8);
    fillRR(ctx, N.x, N.y, N.w, N.h, 16, SURFACE);
    clearShadow(ctx);
    strokeRR(ctx, N.x + 0.5, N.y + 0.5, N.w - 1, N.h - 1, 16, HAIR2, 1);
    if (done > 0.5) {
      circle(ctx, N.x + 40, N.y + N.h / 2, 17, OK_GREEN);
      Icon.check(ctx, N.x + 40, N.y + N.h / 2, 20, '#fffdf9', 2.2);
      text(ctx, `已还原 · ${SELECTED.length} 项回到原位置`, N.x + 74, N.y + 38, { size: 16, weight: 700, color: INK });
      text(ctx, `当前文件夹回到 ${FOLDER_TOTAL} GB，回收站已清空`, N.x + 74, N.y + 60, { size: 12.5, color: INK3 });
    } else {
      circle(ctx, N.x + 40, N.y + N.h / 2, 17, 'rgba(24,24,23,0.06)');
      Icon.undo(ctx, N.x + 40, N.y + N.h / 2, 20, INK2, 1.7);
      text(ctx, '还原后文件回到原位置', N.x + 74, N.y + 38, { size: 16, weight: 700, color: INK });
      text(ctx, `当前文件夹从 ${FOLDER_AFTER.toFixed(1)} GB 回到 ${FOLDER_TOTAL} GB · 回收站可随时还原`, N.x + 74, N.y + 60, {
        size: 12.5,
        color: INK3,
      });
    }
  });

  paintDialog(ctx, L, S);
}

// ------------------------------------------------------------------ 灵体（自由飞行时画在最上层）

function paintLeaf(ctx, leaf, color, alpha, glow) {
  const O = [leaf.ax - leaf.rIn * Math.cos(leaf.ang * D2R), leaf.ay - leaf.rIn * Math.sin(leaf.ang * D2R)];
  const P = makeProjector({ cx: O[0], cy: O[1], s: 1, tilt: 0, yaw: 0 });
  paintBlade(ctx, P, leaf.ang, leaf.rIn, leaf.rIn + leaf.len, leaf.half, color, {
    z: 0,
    alpha,
    glow,
    thick: 0,
    shadow: 1,
    lean: 0,
  });
}

export function paintSpirit(ctx, S) {
  const sp = S.spirit;
  if (!sp) return;
  for (const tr of sp.trail) paintLeaf(ctx, tr, S.accent, tr.alpha, 0);
  // 变形中的形体由配置栏外壳负责（要压在字段下面）
  if (sp.morph > 0.003) return;
  paintLeaf(ctx, sp, S.accent, sp.alpha, sp.glow);
}

// ------------------------------------------------------------------ startup caption + cursor

export function paintSplashCaption(ctx, S, frame, W, H) {
  const a = S.captionAlpha;
  if (a <= 0.003) return;
  const y = H / 2 + 101.3 * S.logoScale + 44;
  const d = S.captionDone;
  withAlpha(ctx, a, () => {
    withAlpha(ctx, 1 - seg(d, 0, 0.45), () => {
      const oy = -8 * seg(d, 0, 0.45);
      text(ctx, `正在扫描 ${DISK.letter} · MFT 索引`, W / 2, y + oy, { size: 13.5, weight: 600, color: INK2, align: 'center' });
      const n = Math.round(frame.progress * 2841206);
      text(ctx, `已读取 ${String(n).replace(/\B(?=(\d{3})+(?!\d))/g, ',')} 个文件`, W / 2, y + 22 + oy, {
        size: 12,
        color: INK3,
        align: 'center',
      });
    });
    withAlpha(ctx, seg(d, 0.5, 1), () => {
      const oy = 8 * (1 - seg(d, 0.5, 1));
      text(ctx, '扫描完成', W / 2, y + oy, { size: 13.5, weight: 600, color: INK, align: 'center' });
      text(ctx, `当前文件夹 ${FOLDER_TOTAL} GB · 5 类已归类`, W / 2, y + 22 + oy, {
        size: 12,
        color: INK3,
        align: 'center',
      });
    });
  });
}

export function paintCursor(ctx, S) {
  for (const rp of S.ripples) {
    const e = E.outCubic(rp.p);
    circle(ctx, rp.x, rp.y, 5 + e * 9, rgba(S.accent, 0.2 * (1 - rp.p)));
    ring(ctx, rp.x, rp.y, 7 + e * 24, rgba(S.accent, 0.6 * (1 - rp.p)), 2.4 - 1.4 * rp.p);
  }
  const c = S.cursor;
  if (!c || c.alpha <= 0) return;
  ctx.save();
  ctx.globalAlpha *= c.alpha;
  const s = 1.2 * (1 - 0.12 * c.press);
  ctx.translate(c.x, c.y);
  ctx.scale(s, s);
  setShadow(ctx, 'rgba(16,20,28,0.34)', 7, 2.5);
  ctx.beginPath();
  ctx.moveTo(0, 0);
  ctx.lineTo(0, 16.6);
  ctx.lineTo(4.3, 12.8);
  ctx.lineTo(7.2, 19.6);
  ctx.lineTo(9.9, 18.4);
  ctx.lineTo(7.0, 11.7);
  ctx.lineTo(12.6, 11.7);
  ctx.closePath();
  ctx.fillStyle = '#ffffff';
  ctx.fill();
  clearShadow(ctx);
  ctx.strokeStyle = '#181817';
  ctx.lineWidth = 1.25;
  ctx.lineJoin = 'round';
  ctx.stroke();
  ctx.restore();
}
