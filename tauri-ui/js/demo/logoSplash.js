// 1:1 faithful port of DashaoHuo's native GPUI startup logo animation
// Source of truth: rust-ui/src/launch/splash.rs & rust-ui/examples/spatial_flow/review/startup.rs

export const LOGO_GEOMETRY = {
  windowSide: 260,
  ringOuter: 84.0,
  ringInner: 31.6,
  bladeOuter: 101.3,
  bladeInner: 11.0,
  bladeStartDeg: 303.5,
  bladeEndDeg: 334.5,
  wedgeGapPx: 7.4,
  slitAngleDeg: 135.0,
  slitHalfPx: 4.05,
  pillRadius: 25.5,
};

export const LOGO_COLORS = {
  ringBlack: '#181817',
  bladeOrange: '#f25408',
  pillFill: '#fffdf9',
  shadowRgb: '16, 20, 28',
};

const DEG2RAD = Math.PI / 180;
const RAD2DEG = 180 / Math.PI;

export function clamp01(t) {
  return Math.max(0, Math.min(1, t));
}

export function smoothstep(t) {
  const u = clamp01(t);
  return u * u * (3 - 2 * u);
}

function makeRingArc(startLineDeg, startOffset, endLineDeg, endOffset) {
  const { ringOuter, ringInner } = LOGO_GEOMETRY;
  return {
    startLineDeg,
    startOffset,
    endLineDeg,
    endOffset,
    startOutDeg: startLineDeg + Math.asin(startOffset / ringOuter) * RAD2DEG,
    startInDeg: startLineDeg + Math.asin(startOffset / ringInner) * RAD2DEG,
    endInDeg: endLineDeg - Math.asin(endOffset / ringInner) * RAD2DEG,
    endOutDeg: endLineDeg - Math.asin(endOffset / ringOuter) * RAD2DEG,
  };
}

export const ARC_BOTTOM_RIGHT = makeRingArc(
  LOGO_GEOMETRY.bladeEndDeg,
  LOGO_GEOMETRY.wedgeGapPx,
  LOGO_GEOMETRY.slitAngleDeg + 360,
  LOGO_GEOMETRY.slitHalfPx,
);

export const ARC_TOP_LEFT = makeRingArc(
  LOGO_GEOMETRY.slitAngleDeg + 360,
  LOGO_GEOMETRY.slitHalfPx,
  LOGO_GEOMETRY.bladeStartDeg + 360,
  LOGO_GEOMETRY.wedgeGapPx,
);

/**
 * Compute deterministic startup logo frame from absolute project time (seconds).
 * Guarantees monotonic sweep and that the black ring NEVER leads ahead of the orange blade.
 */
export function computeSplashFrame(
  timeSec,
  { initialHold = 0.16, sweepDuration = 2.0, sweepGamma = 0.74 } = {},
) {
  const revealStart = ARC_BOTTOM_RIGHT.startOutDeg;
  const revealEnd = ARC_TOP_LEFT.endOutDeg;

  const u = clamp01((timeSec - initialHold) / Math.max(0.05, sweepDuration));
  let turnFrac;
  if (u <= 0) {
    turnFrac = 0;
  } else if (u >= 1) {
    turnFrac = 1;
  } else {
    turnFrac = smoothstep(Math.pow(u, sweepGamma));
  }

  const turnDeg = turnFrac * 360;
  const startTurn = revealStart - LOGO_GEOMETRY.bladeStartDeg;
  let progress;
  if (turnDeg <= startTurn) {
    progress = 0;
  } else if (turnDeg >= 360) {
    progress = 1;
  } else {
    progress = clamp01((turnDeg - startTurn) / (360 - startTurn));
  }

  const revealFrontDeg = revealStart + progress * (revealEnd - revealStart);
  const percent = progress >= 1 ? 100 : Math.min(99, Math.floor(progress * 100));
  const badgeAlpha = progress <= 0 ? 0 : smoothstep(clamp01(progress / 0.08));

  return {
    turnFrac,
    turnDeg,
    progress,
    revealFrontDeg,
    percent,
    badgeAlpha,
    bladeAnglesDeg: [
      LOGO_GEOMETRY.bladeStartDeg + turnDeg,
      LOGO_GEOMETRY.bladeEndDeg + turnDeg,
    ],
  };
}

function polar(cx, cy, radius, deg) {
  const rad = deg * DEG2RAD;
  return [cx + radius * Math.cos(rad), cy + radius * Math.sin(rad)];
}

function paintRingArcScaled(ctx, cx, cy, arc, frontDeg, scale, fillStyle) {
  const sOut = arc.startOutDeg;
  if (frontDeg <= sOut + 0.08) {
    return;
  }
  const sIn = arc.startInDeg;
  const eIn = arc.endInDeg;
  const eOut = arc.endOutDeg;

  const rOut = LOGO_GEOMETRY.ringOuter * scale;
  const rIn = LOGO_GEOMETRY.ringInner * scale;
  const startOff = arc.startOffset * scale;
  const endOff = arc.endOffset * scale;

  ctx.beginPath();
  if (frontDeg < sIn) {
    ctx.arc(cx, cy, rOut, sOut * DEG2RAD, frontDeg * DEG2RAD, false);
    const denom = Math.max(1e-4, Math.sin((frontDeg - arc.startLineDeg) * DEG2RAD));
    const rHit = Math.max(rIn, Math.min(rOut, startOff / denom));
    const [hx, hy] = polar(cx, cy, rHit, frontDeg);
    ctx.lineTo(hx, hy);
  } else if (frontDeg <= eIn) {
    ctx.arc(cx, cy, rOut, sOut * DEG2RAD, frontDeg * DEG2RAD, false);
    ctx.arc(cx, cy, rIn, frontDeg * DEG2RAD, sIn * DEG2RAD, true);
  } else if (frontDeg < eOut) {
    ctx.arc(cx, cy, rOut, sOut * DEG2RAD, frontDeg * DEG2RAD, false);
    const denom = Math.max(1e-4, Math.sin((arc.endLineDeg - frontDeg) * DEG2RAD));
    const rHit = Math.max(rIn, Math.min(rOut, endOff / denom));
    const [hx, hy] = polar(cx, cy, rHit, frontDeg);
    ctx.lineTo(hx, hy);
    ctx.arc(cx, cy, rIn, eIn * DEG2RAD, sIn * DEG2RAD, true);
  } else {
    ctx.arc(cx, cy, rOut, sOut * DEG2RAD, eOut * DEG2RAD, false);
    ctx.arc(cx, cy, rIn, eIn * DEG2RAD, sIn * DEG2RAD, true);
  }
  ctx.closePath();
  ctx.fillStyle = fillStyle;
  ctx.fill();
}

function paintBladeScaled(ctx, cx, cy, anglesDeg, scale, fillStyle) {
  const mid = (anglesDeg[0] + anglesDeg[1]) * 0.5;
  const [mx, my] = polar(cx, cy, LOGO_GEOMETRY.bladeInner * scale, mid);

  ctx.beginPath();
  ctx.moveTo(mx, my);
  ctx.arc(
    cx,
    cy,
    LOGO_GEOMETRY.bladeOuter * scale,
    anglesDeg[0] * DEG2RAD,
    anglesDeg[1] * DEG2RAD,
    false,
  );
  ctx.closePath();
  ctx.fillStyle = fillStyle;
  ctx.fill();
}

/**
 * Paint the exact DashaoHuo circular brand logo splash centered at (cx, cy).
 */
export function paintLogoSplash(ctx, cx, cy, frame, scale = 1.0, alpha = 1.0) {
  if (alpha <= 0.001) return;

  ctx.save();
  ctx.globalAlpha *= alpha;

  const { bladeAnglesDeg, progress, revealFrontDeg, badgeAlpha, percent } = frame;
  const { shadowRgb, ringBlack, bladeOrange, pillFill } = LOGO_COLORS;

  // 1. Subtle dual-layer floating drop shadow behind visible ring arcs
  if (progress > 0) {
    for (const [dy, op] of [
      [4.5, 0.11],
      [2.0, 0.1],
    ]) {
      const col = `rgba(${shadowRgb}, ${op})`;
      paintRingArcScaled(ctx, cx, cy + dy * scale, ARC_BOTTOM_RIGHT, revealFrontDeg, scale, col);
      paintRingArcScaled(ctx, cx, cy + dy * scale, ARC_TOP_LEFT, revealFrontDeg, scale, col);
    }
  }

  // 2. Subtle dual-layer floating drop shadow behind the orange blade
  for (const [dy, op] of [
    [4.5, 0.12],
    [2.0, 0.1],
  ]) {
    paintBladeScaled(
      ctx,
      cx,
      cy + dy * scale,
      bladeAnglesDeg,
      scale,
      `rgba(${shadowRgb}, ${op})`,
    );
  }

  // 3. Black ring progress arcs (strictly revealed behind the orange blade)
  if (progress > 0) {
    paintRingArcScaled(ctx, cx, cy, ARC_BOTTOM_RIGHT, revealFrontDeg, scale, ringBlack);
    paintRingArcScaled(ctx, cx, cy, ARC_TOP_LEFT, revealFrontDeg, scale, ringBlack);
  }

  // 4. Orange blade always painted above the black ring
  paintBladeScaled(ctx, cx, cy, bladeAnglesDeg, scale, bladeOrange);

  // 5. Center percentage backing disc + bold percentage text
  if (badgeAlpha > 0.005) {
    const pillR = LOGO_GEOMETRY.pillRadius * scale;

    ctx.save();
    ctx.shadowColor = `rgba(${shadowRgb}, ${(0.18 * badgeAlpha).toFixed(4)})`;
    ctx.shadowBlur = 10 * scale;
    ctx.shadowOffsetX = 0;
    ctx.shadowOffsetY = 2 * scale;
    ctx.beginPath();
    ctx.arc(cx, cy, pillR, 0, Math.PI * 2);
    ctx.fillStyle = pillFill;
    ctx.globalAlpha *= badgeAlpha;
    ctx.fill();
    ctx.restore();

    ctx.save();
    ctx.globalAlpha *= badgeAlpha;
    ctx.fillStyle = ringBlack;
    ctx.font = `700 ${15.5 * scale}px "Segoe UI", "Microsoft YaHei UI", system-ui, sans-serif`;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillText(`${percent}%`, cx, cy + 0.6 * scale);
    ctx.restore();
  }

  ctx.restore();
}
