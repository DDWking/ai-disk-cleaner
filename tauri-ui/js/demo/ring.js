// The ring body: a projected, extruded annulus. Every painter here is a pure function of
// (ctx, projector, geometry), so the same code draws the hero ring, the parked disk pip,
// the recycled arcs and the flying pieces.

import { D2R, TAU, clearShadow, lerp, mix, rgba, setShadow } from './kit.js';

/**
 * pose: { cx, cy, s, tilt, yaw, f } — tilt tips the top edge away from the viewer,
 * yaw spins it around the vertical axis. Returns (x, y, z) → [sx, sy, depth].
 */
export function makeProjector(pose) {
  const { cx, cy, s = 1, tilt = 0, yaw = 0, f = 1500 } = pose;
  const ct = Math.cos(tilt * D2R);
  const st = Math.sin(tilt * D2R);
  const cw = Math.cos(yaw * D2R);
  const sw = Math.sin(yaw * D2R);
  const P = (x, y, z = 0) => {
    const y1 = y * ct - z * st;
    const z1 = y * st + z * ct;
    const x2 = x * cw + z1 * sw;
    const z2 = -x * sw + z1 * cw;
    const k = f / (f - z2);
    return [cx + s * x2 * k, cy + s * y1 * k, z2];
  };
  P.scale = s;
  P.pose = pose;
  return P;
}

export function mixPose(a, b, u, bulge = 0) {
  if (u <= 0) return a;
  if (u >= 1) return b;
  const dx = b.cx - a.cx;
  const dy = b.cy - a.cy;
  const len = Math.hypot(dx, dy) || 1;
  const off = bulge * Math.sin(Math.PI * u) * len * 0.16;
  return {
    cx: lerp(a.cx, b.cx, u) + (-dy / len) * off,
    cy: lerp(a.cy, b.cy, u) + (dx / len) * off,
    s: Math.exp(lerp(Math.log(a.s), Math.log(b.s), u)),
    tilt: lerp(a.tilt, b.tilt, u),
    yaw: lerp(a.yaw, b.yaw, u) + bulge * 34 * Math.sin(Math.PI * u),
    f: a.f || b.f || 1500,
  };
}

/** annular sector outline (deg, clockwise). `rc` insets the shape so a round stroke restores it. */
export function sectorPath(ctx, P, a0, a1, r0, r1, z = 0, rc = 0) {
  const rm = (r0 + r1) / 2;
  const rr0 = Math.min(r0 + rc, rm);
  const rr1 = Math.max(r1 - rc, rm);
  const g = rc > 0 ? rc / rm / D2R : 0;
  const b0 = a0 + g;
  const b1 = a1 - g;
  const span = b1 - b0;
  const n = Math.max(2, Math.ceil(Math.abs(span) / 1.6));
  ctx.beginPath();
  for (let i = 0; i <= n; i++) {
    const a = (b0 + (span * i) / n) * D2R;
    const p = P(rr1 * Math.cos(a), rr1 * Math.sin(a), z);
    if (i === 0) ctx.moveTo(p[0], p[1]);
    else ctx.lineTo(p[0], p[1]);
  }
  for (let i = n; i >= 0; i--) {
    const a = (b0 + (span * i) / n) * D2R;
    const p = P(rr0 * Math.cos(a), rr0 * Math.sin(a), z);
    ctx.lineTo(p[0], p[1]);
  }
  ctx.closePath();
}

export function fillSector(ctx, P, a0, a1, r0, r1, z, fill, rc = 0) {
  sectorPath(ctx, P, a0, a1, r0, r1, z, rc);
  ctx.fillStyle = fill;
  ctx.fill();
  if (rc > 0.05) {
    ctx.strokeStyle = fill;
    ctx.lineWidth = rc * 2 * P.scale;
    ctx.lineJoin = 'round';
    ctx.stroke();
  }
}

/** one extruded arc block: side wall slices + top face */
export function paintBlock(ctx, P, a0, a1, r0, r1, color, o = {}) {
  const { h = 0, rc = 3, shadow = 0, z = 0, alpha = 1, side = null, hover = 0 } = o;
  if (alpha <= 0.003 || a1 - a0 <= 0.04) return;
  ctx.save();
  ctx.globalAlpha *= Math.min(1, alpha);
  // 悬停的那一块影子更深、更远：读起来就是「它浮起来了」
  const shA = (0.3 + 0.26 * hover) * shadow;
  const shBlur = (28 + 16 * hover) * P.scale;
  const shDy = (13 + 7 * hover) * P.scale;
  if (h > 0.4) {
    const n = Math.max(2, Math.ceil(h / 2.6));
    const sideCol = side || mix(color, '#0c0c0b', 0.3);
    for (let k = 0; k < n; k++) {
      const zz = z - h + (h * k) / n;
      if (k === 0 && shadow > 0) setShadow(ctx, `rgba(46,34,16,${shA.toFixed(3)})`, shBlur, shDy);
      fillSector(ctx, P, a0, a1, r0, r1, zz, sideCol, rc);
      if (k === 0) clearShadow(ctx);
    }
  } else if (shadow > 0) {
    setShadow(ctx, `rgba(46,34,16,${shA.toFixed(3)})`, shBlur, shDy);
  }
  fillSector(ctx, P, a0, a1, r0, r1, z, color, rc);
  clearShadow(ctx);
  ctx.restore();
}

/** the recessed free-space channel: only a floor, so the used blocks read as raised */
export function paintTrack(ctx, P, a0, a1, r0, r1, o = {}) {
  const { h = 0, alpha = 1, fill = '#ebe6da' } = o;
  if (alpha <= 0.003 || a1 - a0 <= 0.05) return;
  ctx.save();
  ctx.globalAlpha *= Math.min(1, alpha);
  fillSector(ctx, P, a0, a1, r0, r1, -h, fill, 0);
  // soft inner shade along the outer wall so the channel reads as empty
  const n = Math.max(2, Math.ceil((a1 - a0) / 2));
  ctx.beginPath();
  for (let i = 0; i <= n; i++) {
    const a = (a0 + ((a1 - a0) * i) / n) * D2R;
    const p = P(r1 * Math.cos(a), r1 * Math.sin(a), -h);
    if (i === 0) ctx.moveTo(p[0], p[1]);
    else ctx.lineTo(p[0], p[1]);
  }
  ctx.strokeStyle = 'rgba(24,24,23,0.10)';
  ctx.lineWidth = 1.2 * P.scale;
  ctx.stroke();
  ctx.restore();
}

/** a thin bracket hugging an arc's outer edge — the AI's verdict before the user decides */
export function paintRim(ctx, P, a0, a1, r, color, alpha, o = {}) {
  const { lw = 3, dash = null, z = 0, glow = 0 } = o;
  if (alpha <= 0.003 || a1 - a0 <= 0.3) return;
  ctx.save();
  ctx.globalAlpha *= Math.min(1, alpha);
  const n = Math.max(2, Math.ceil((a1 - a0) / 1.6));
  ctx.beginPath();
  for (let i = 0; i <= n; i++) {
    const a = (a0 + ((a1 - a0) * i) / n) * D2R;
    const p = P(r * Math.cos(a), r * Math.sin(a), z);
    if (i === 0) ctx.moveTo(p[0], p[1]);
    else ctx.lineTo(p[0], p[1]);
  }
  ctx.lineCap = 'round';
  ctx.strokeStyle = color;
  ctx.lineWidth = lw * P.scale;
  if (dash) ctx.setLineDash(dash.map((d) => d * P.scale));
  if (glow > 0) setShadow(ctx, rgba(color, 0.6 * glow), 12 * P.scale, 0);
  ctx.stroke();
  clearShadow(ctx);
  ctx.restore();
}

export function bladePath(ctx, P, ang, rIn, rOut, half, z = 0, lean = 0) {
  const n = Math.max(3, Math.ceil((half * 2) / 1.5));
  const pm = P(rIn * Math.cos(ang * D2R), rIn * Math.sin(ang * D2R), z);
  ctx.beginPath();
  ctx.moveTo(pm[0], pm[1]);
  for (let i = 0; i <= n; i++) {
    const a = (ang + lean - half + (half * 2 * i) / n) * D2R;
    const p = P(rOut * Math.cos(a), rOut * Math.sin(a), z);
    ctx.lineTo(p[0], p[1]);
  }
  ctx.closePath();
}

/** the orange blade — logo's sweep head, now the AI spirit. `lean` swings the wide end sideways. */
export function paintBlade(ctx, P, ang, rIn, rOut, half, color, o = {}) {
  const { z = 6, alpha = 1, glow = 0, thick = 5, shadow = 1, lean = 0 } = o;
  if (alpha <= 0.003) return;
  ctx.save();
  ctx.globalAlpha *= Math.min(1, alpha);
  if (thick > 0.4) {
    ctx.save();
    setShadow(ctx, `rgba(16,20,28,${(0.32 * shadow).toFixed(3)})`, 13 * P.scale, 6 * P.scale);
    bladePath(ctx, P, ang, rIn, rOut, half, z - thick, lean);
    ctx.fillStyle = mix(color, '#0c0c0b', 0.34);
    ctx.fill();
    clearShadow(ctx);
    ctx.restore();
    for (let k = 1; k <= 2; k++) {
      bladePath(ctx, P, ang, rIn, rOut, half, z - thick + (thick * k) / 2, lean);
      ctx.fillStyle = mix(color, '#0c0c0b', 0.24);
      ctx.fill();
    }
  } else if (shadow > 0) {
    setShadow(ctx, `rgba(16,20,28,${(0.32 * shadow).toFixed(3)})`, 13 * P.scale, 6 * P.scale);
    bladePath(ctx, P, ang, rIn, rOut, half, z, lean);
    ctx.fillStyle = color;
    ctx.fill();
    clearShadow(ctx);
  }
  bladePath(ctx, P, ang, rIn, rOut, half, z, lean);
  if (glow > 0) setShadow(ctx, rgba(color, 0.6 * glow), 20 * P.scale, 0);
  ctx.fillStyle = color;
  ctx.fill();
  clearShadow(ctx);
  ctx.restore();
}

export function discPath(ctx, P, r, z = 0) {
  const n = 90;
  ctx.beginPath();
  for (let i = 0; i < n; i++) {
    const a = (i / n) * TAU;
    const p = P(r * Math.cos(a), r * Math.sin(a), z);
    if (i === 0) ctx.moveTo(p[0], p[1]);
    else ctx.lineTo(p[0], p[1]);
  }
  ctx.closePath();
}

/** the white "brain" disc in the hole */
export function paintDisc(ctx, P, r, o = {}) {
  const { alpha = 1, fill = '#fffdf9', shadow = 1, warm = 0, warmColor = '#f25408' } = o;
  if (alpha <= 0.003 || r <= 0.5) return;
  ctx.save();
  ctx.globalAlpha *= Math.min(1, alpha);
  setShadow(ctx, `rgba(46,34,16,${(0.22 * shadow).toFixed(3)})`, 24 * P.scale, 9 * P.scale);
  discPath(ctx, P, r, 0);
  ctx.fillStyle = fill;
  ctx.fill();
  clearShadow(ctx);
  if (warm > 0.003) {
    // the AI's body temperature: a warm bloom under the eye while it thinks
    const c = P(0, -r * 0.5, 0);
    const g = ctx.createRadialGradient(c[0], c[1], 0, c[0], c[1], r * 0.9 * P.scale);
    g.addColorStop(0, rgba(warmColor, 0.2 * warm));
    g.addColorStop(1, rgba(warmColor, 0));
    ctx.save();
    discPath(ctx, P, r, 0);
    ctx.clip();
    ctx.fillStyle = g;
    ctx.fillRect(c[0] - r * 2, c[1] - r * 2, r * 4, r * 4);
    ctx.restore();
  }
  discPath(ctx, P, r, 0);
  ctx.strokeStyle = 'rgba(24,24,23,0.09)';
  ctx.lineWidth = 1 * P.scale;
  ctx.stroke();
  ctx.restore();
}

/**
 * Whole ring assembly for one disk.
 * spec: { arcs, track, blade, disc, h, shadow, detail }
 */
export function paintRing(ctx, P, spec) {
  const { arcs = [], track = null, blade = null, disc = null, h = 0, shadow = 1 } = spec;
  if (track) paintTrack(ctx, P, track.a0, track.a1, track.r0, track.r1, { h, alpha: track.alpha });
  for (const a of arcs) {
    if (a.under) continue;
    paintBlock(ctx, P, a.a0, a.a1, a.r0, a.r1, a.color, {
      h: a.h ?? h,
      rc: a.rc ?? 3,
      shadow,
      alpha: a.alpha ?? 1,
      z: a.z ?? 0,
      hover: a.hover ?? 0,
    });
  }
  for (const a of arcs) {
    if (!a.under) continue;
    paintBlock(ctx, P, a.a0, a.a1, a.r0, a.r1, a.color, { h: 0, rc: a.rc ?? 2, shadow: 0, alpha: a.alpha ?? 1, z: a.z ?? 0 });
  }
  if (blade) {
    paintBlade(ctx, P, blade.ang, blade.rIn, blade.rOut, blade.half, blade.color, {
      z: blade.z,
      alpha: blade.alpha,
      glow: blade.glow,
      thick: blade.thick,
      shadow,
      lean: blade.lean ?? 0,
    });
  }
  // the disc sits on top, exactly like the logo's centre pill covers the blade's tip
  if (disc) paintDisc(ctx, P, disc.r, { alpha: disc.alpha, warm: disc.warm, warmColor: disc.warmColor, shadow });
}

/** faint turntable under the ring: sells the spatial perspective, doubles as orbit guides */
export function paintFloor(ctx, P, r0, z, alpha) {
  if (alpha <= 0.003) return;
  ctx.save();
  ctx.globalAlpha *= Math.min(1, alpha);
  ctx.lineWidth = 1;
  ctx.strokeStyle = 'rgba(24,24,23,0.075)';
  for (const dr of [58, 128]) {
    const r = r0 + dr;
    const n = 120;
    ctx.beginPath();
    for (let i = 0; i <= n; i++) {
      const a = (i / n) * TAU;
      const p = P(r * Math.cos(a), r * Math.sin(a), z);
      if (i === 0) ctx.moveTo(p[0], p[1]);
      else ctx.lineTo(p[0], p[1]);
    }
    ctx.stroke();
  }
  ctx.strokeStyle = 'rgba(24,24,23,0.11)';
  for (let i = 0; i < 48; i++) {
    const a = (i / 48) * TAU;
    const long = i % 4 === 0;
    const ra = r0 + 44;
    const rb = r0 + (long ? 54 : 49);
    const p0 = P(ra * Math.cos(a), ra * Math.sin(a), z);
    const p1 = P(rb * Math.cos(a), rb * Math.sin(a), z);
    ctx.beginPath();
    ctx.moveTo(p0[0], p0[1]);
    ctx.lineTo(p1[0], p1[1]);
    ctx.stroke();
  }
  ctx.restore();
}
