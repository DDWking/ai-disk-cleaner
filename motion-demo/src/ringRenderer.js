// High-DPI Sculpted Ceramic Orbital Ring, Living AI Core & Foreground Neural FX Renderer
// XHigh Art Direction: Warm Ceramic Industrial Precision × Living Spatial Intelligence

import { C_ARCS, D_ARCS } from './data.js';
import { clamp01, lerp, easeOutCubic, easeInOutCubic, smoothstep, rangeT } from './timeline.js';

const DEG2RAD = Math.PI / 180;

function polar(cx, cy, r, deg) {
  const rad = deg * DEG2RAD;
  return [cx + r * Math.cos(rad), cy + r * Math.sin(rad)];
}

// Robust color parser supporting BOTH #hex AND rgb(r,g,b) strings (fixes v2 black-sector bug!)
function parseRgb(color) {
  if (!color) return [24, 24, 23];
  if (color.startsWith('#')) {
    const clean = color.slice(1);
    const n = parseInt(clean, 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  }
  const m = color.match(/(\d+(?:\.\d+)?)\s*,\s*(\d+(?:\.\d+)?)\s*,\s*(\d+(?:\.\d+)?)/);
  if (m) return [Number(m[1]), Number(m[2]), Number(m[3])];
  return [24, 24, 23];
}

function mixColor(colA, colB, t) {
  const [r1, g1, b1] = parseRgb(colA);
  const [r2, g2, b2] = parseRgb(colB);
  const u = clamp01(t);
  return `rgb(${Math.round(lerp(r1, r2, u))}, ${Math.round(lerp(g1, g2, u))}, ${Math.round(lerp(b1, b2, u))})`;
}

function rgbaOf(col, alpha) {
  const [r, g, b] = parseRgb(col);
  return `rgba(${r}, ${g}, ${b}, ${clamp01(alpha).toFixed(4)})`;
}

// Trace a crisp annular sector arc
function traceSector(ctx, cx, cy, rIn, rOut, startDeg, endDeg) {
  const s = startDeg * DEG2RAD;
  const e = endDeg * DEG2RAD;
  ctx.beginPath();
  ctx.arc(cx, cy, rOut, s, e, false);
  ctx.arc(cx, cy, rIn, e, s, true);
  ctx.closePath();
}

// Trace a subtle sculpted bevel highlight inside a sector (satin ceramic edge)
function paintSculptedSector(ctx, cx, cy, rIn, rOut, drawS, drawE, baseCol, highCol, opts = {}) {
  const {
    shadowColor = 'rgba(20, 18, 14, 0.14)',
    shadowBlur = 10,
    shadowOffsetY = 3,
    isDark = false,
    bevelAlpha = 0.22,
  } = opts;

  ctx.save();
  ctx.shadowColor = shadowColor;
  ctx.shadowBlur = shadowBlur;
  ctx.shadowOffsetY = shadowOffsetY;

  traceSector(ctx, cx, cy, rIn, rOut, drawS, drawE);
  const grad = ctx.createRadialGradient(cx - 22, cy - 28, rIn * 0.72, cx, cy, rOut * 1.04);
  grad.addColorStop(0, highCol);
  grad.addColorStop(0.55, baseCol);
  grad.addColorStop(1, mixColor(baseCol, isDark ? '#0e1014' : '#141311', 0.18));
  ctx.fillStyle = grad;
  ctx.fill();

  // Crisp subtle top/inner specular micro-rim (anodized ceramic sheen)
  ctx.shadowColor = 'transparent';
  ctx.beginPath();
  ctx.arc(cx, cy, rOut - 1.1, (drawS + 0.5) * DEG2RAD, (drawE - 0.5) * DEG2RAD, false);
  ctx.strokeStyle = `rgba(255, 255, 255, ${(isDark ? bevelAlpha * 0.65 : bevelAlpha).toFixed(3)})`;
  ctx.lineWidth = 1.25;
  ctx.stroke();

  ctx.beginPath();
  ctx.arc(cx, cy, rIn + 1.1, (drawS + 0.5) * DEG2RAD, (drawE - 0.5) * DEG2RAD, false);
  ctx.strokeStyle = `rgba(255, 255, 255, ${(bevelAlpha * 0.45).toFixed(3)})`;
  ctx.lineWidth = 1.0;
  ctx.stroke();
  ctx.restore();
}

// Paint crisp architectural callout with subtle micro-tag badge & hairline elbow
function paintCallout(ctx, cfg) {
  const {
    ax, ay, ex, ly, isRight, isDark, dotColor, lineColor,
    title, sub, subColor, badgeText, badgeBg, badgeColor,
  } = cfg;

  const stub = isRight ? 18 : -18;
  const textX = isRight ? ex + 26 : ex - 26;

  // Hairline leader line
  ctx.beginPath();
  ctx.moveTo(ax, ay);
  ctx.lineTo(ex, ly);
  ctx.lineTo(ex + stub, ly);
  ctx.strokeStyle = lineColor;
  ctx.lineWidth = 1.25;
  ctx.stroke();

  // Outer soft ring + solid precision anchor dot on ring edge
  ctx.beginPath();
  ctx.arc(ax, ay, 5.2, 0, Math.PI * 2);
  ctx.fillStyle = isDark ? 'rgba(24,26,32,0.85)' : 'rgba(255,253,249,0.92)';
  ctx.fill();
  ctx.beginPath();
  ctx.arc(ax, ay, 3.0, 0, Math.PI * 2);
  ctx.fillStyle = dotColor;
  ctx.fill();

  // Small terminal tick at text end
  ctx.beginPath();
  ctx.arc(ex + stub, ly, 1.8, 0, Math.PI * 2);
  ctx.fillStyle = lineColor;
  ctx.fill();

  ctx.textAlign = isRight ? 'left' : 'right';
  ctx.textBaseline = 'middle';

  // Primary Title
  ctx.font = '700 13.5px "Segoe UI", "Microsoft YaHei UI", system-ui, sans-serif';
  ctx.fillStyle = isDark ? '#f5f4f0' : '#181817';
  ctx.fillText(title, textX, ly - 8.5);

  // Optional inline status pill next to title or subline
  if (badgeText) {
    ctx.font = '700 12px "Segoe UI", "Microsoft YaHei UI", system-ui, sans-serif';
    const subW = ctx.measureText(sub).width;
    ctx.fillStyle = subColor;
    ctx.fillText(sub, textX, ly + 11.5);

    ctx.font = '700 10.5px "Segoe UI", "Microsoft YaHei UI", system-ui, sans-serif';
    const bw = ctx.measureText(badgeText).width + 14;
    const bh = 18;
    const bx = isRight ? textX + subW + 7 : textX - subW - 7 - bw;
    const by = ly + 11.5 - bh * 0.5;

    ctx.beginPath();
    ctx.roundRect(bx, by, bw, bh, 999);
    ctx.fillStyle = badgeBg;
    ctx.fill();

    ctx.textAlign = 'center';
    ctx.fillStyle = badgeColor;
    ctx.fillText(badgeText, bx + bw * 0.5, ly + 12);
  } else {
    ctx.font = '700 12.5px "Segoe UI", "Microsoft YaHei UI", system-ui, sans-serif';
    ctx.fillStyle = subColor;
    ctx.fillText(sub, textX, ly + 11.5);
  }
}

export function paintStudioBackdrop(ctx, width, height, mode, st, theme) {
  const isDark = mode === 'dark';

  if (isDark) {
    const bg = ctx.createRadialGradient(st.ringCx - 80, st.ringCy - 120, 40, width * 0.5, height * 0.5, 920);
    bg.addColorStop(0, '#262a34');
    bg.addColorStop(0.55, '#171920');
    bg.addColorStop(1, '#0e1015');
    ctx.fillStyle = bg;
    ctx.fillRect(0, 0, width, height);
  } else if (mode === 'desktop') {
    const bg = ctx.createLinearGradient(0, 0, width, height);
    bg.addColorStop(0, '#eef3f9');
    bg.addColorStop(0.5, '#e7eef6');
    bg.addColorStop(1, '#dce5f0');
    ctx.fillStyle = bg;
    ctx.fillRect(0, 0, width, height);
  } else {
    // Warm Ceramic Studio with subtle overhead left softbox modeling
    const bg = ctx.createRadialGradient(st.ringCx - 90, st.ringCy - 110, 30, width * 0.52, height * 0.52, 920);
    bg.addColorStop(0, '#fffefb');
    bg.addColorStop(0.48, '#fbf8f2');
    bg.addColorStop(0.82, '#f2ede3');
    bg.addColorStop(1, '#e9e2d5');
    ctx.fillStyle = bg;
    ctx.fillRect(0, 0, width, height);
  }

  // Subtle architectural precision dot matrix (softly fades toward outer edges)
  ctx.fillStyle = isDark ? 'rgba(255,255,255,0.032)' : 'rgba(24,24,23,0.038)';
  for (let y = 26; y < height; y += 34) {
    for (let x = 26; x < width; x += 34) {
      ctx.fillRect(x, y, 1.35, 1.35);
    }
  }

  // Living Atmospheric Aura tied to AI cognitive & emotional state!
  const auraR = 340 + st.breath * 32;
  let auraRgb = theme.rgb;
  let auraAlpha = 0.055 + st.breath * 0.025;
  if (st.driveDT > 0.5) {
    auraRgb = '13, 148, 136';
    auraAlpha = 0.085;
  } else if (st.aiThinkingActive) {
    auraRgb = theme.rgb;
    auraAlpha = 0.105 + st.thinkPulse * 0.06;
  } else if (st.exhaleT > 0.15) {
    auraRgb = '15, 157, 118';
    auraAlpha = 0.065 + st.exhaleT * 0.095;
  }

  const aura = ctx.createRadialGradient(st.ringCx, st.ringCy, 18, st.ringCx, st.ringCy, auraR);
  aura.addColorStop(0, `rgba(${auraRgb}, ${auraAlpha.toFixed(4)})`);
  aura.addColorStop(0.55, `rgba(${auraRgb}, ${(auraAlpha * 0.38).toFixed(4)})`);
  aura.addColorStop(1, `rgba(${auraRgb}, 0)`);
  ctx.fillStyle = aura;
  ctx.fillRect(0, 0, width, height);

  // Secondary warm right-stage glow during Act 4 Offer collaboration
  if (st.offerStageT > 0.05) {
    const rAura = ctx.createRadialGradient(900, 340, 20, 900, 340, 380);
    rAura.addColorStop(0, `rgba(${theme.rgb}, ${(0.042 * st.offerStageT).toFixed(4)})`);
    rAura.addColorStop(1, `rgba(${theme.rgb}, 0)`);
    ctx.fillStyle = rAura;
    ctx.fillRect(0, 0, width, height);
  }

  // Refined MFT Sonar Ripples + Compass Reticle during startup sweep (0.15s -> 2.3s)
  if (st.splashAlpha > 0.01 && st.scanProg > 0.02) {
    ctx.save();
    ctx.globalAlpha *= st.splashAlpha;

    // Ultra-fine static studio calibration circle behind logo
    ctx.beginPath();
    ctx.arc(640, 368, 142, 0, Math.PI * 2);
    ctx.strokeStyle = isDark ? 'rgba(255,255,255,0.06)' : 'rgba(24,24,23,0.055)';
    ctx.lineWidth = 1;
    ctx.setLineDash([2, 6]);
    ctx.stroke();
    ctx.setLineDash([]);

    // 4 subtle cardinal cross-ticks
    for (let deg = 0; deg < 360; deg += 90) {
      const [x0, y0] = polar(640, 368, 136, deg);
      const [x1, y1] = polar(640, 368, 148, deg);
      ctx.beginPath();
      ctx.moveTo(x0, y0);
      ctx.lineTo(x1, y1);
      ctx.strokeStyle = isDark ? 'rgba(255,255,255,0.12)' : 'rgba(24,24,23,0.10)';
      ctx.lineWidth = 1;
      ctx.stroke();
    }

    // Expanding MFT acoustic sonar rings
    for (let i = 0; i < 3; i++) {
      const phase = (st.scanProg * 2.1 + i * 0.333) % 1;
      const r = 112 + phase * 195;
      const op = Math.pow(1 - phase, 1.35) * 0.16;
      ctx.beginPath();
      ctx.arc(640, 368, r, 0, Math.PI * 2);
      ctx.strokeStyle =
        i === 0
          ? `rgba(${theme.rgb}, ${(op * 1.15).toFixed(4)})`
          : isDark
            ? `rgba(255,255,255,${op.toFixed(4)})`
            : `rgba(24,24,23,${op.toFixed(4)})`;
      ctx.lineWidth = i === 0 ? 1.4 : 1.05;
      ctx.stroke();
    }
    ctx.restore();
  }
}

export function paintLivingRing(ctx, st, theme, mode, logoScale) {
  if (st.livingRingAlpha <= 0.002) return;

  const isDark = mode === 'dark';
  const cx = st.ringCx;
  const cy = st.ringCy;
  const rOut = st.ringROut;
  const rIn = st.ringRIn;

  ctx.save();
  ctx.globalAlpha *= st.livingRingAlpha;

  // 1. Precision Horological Orbital Track & Micro-Ticks outside the ring
  if (st.bloomT > 0.2) {
    const trackAlpha = smoothstep(rangeT(st.bloomT, 0.2, 0.9));
    ctx.save();
    ctx.globalAlpha *= trackAlpha;

    const bezelR = rOut + 14;
    ctx.strokeStyle = isDark ? 'rgba(255,255,255,0.09)' : 'rgba(24,24,23,0.075)';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.arc(cx, cy, bezelR, 0, Math.PI * 2);
    ctx.stroke();

    // 36 ultra-delicate precision ticks (major ticks every 90°)
    for (let i = 0; i < 36; i++) {
      const deg = i * 10;
      const isMajor = i % 9 === 0;
      const tLen = isMajor ? 6 : 3;
      const [x0, y0] = polar(cx, cy, bezelR + 1, deg);
      const [x1, y1] = polar(cx, cy, bezelR + 1 + tLen, deg);
      ctx.beginPath();
      ctx.moveTo(x0, y0);
      ctx.lineTo(x1, y1);
      ctx.strokeStyle = isDark
        ? `rgba(255,255,255,${isMajor ? 0.18 : 0.07})`
        : `rgba(24,24,23,${isMajor ? 0.16 : 0.065})`;
      ctx.lineWidth = isMajor ? 1.2 : 0.85;
      ctx.stroke();
    }

    // Subtle expanding neural shockwave right when user clicks "让 AI 帮我看看" (7.05s)
    if (st.aiAwakenRippleT >= 0 && st.aiAwakenRippleT < 1) {
      const rr = lerp(rIn, rOut + 76, st.aiAwakenRippleT);
      const ra = (1 - st.aiAwakenRippleT) * 0.45;
      ctx.beginPath();
      ctx.arc(cx, cy, rr, 0, Math.PI * 2);
      ctx.strokeStyle = `rgba(${theme.rgb}, ${ra.toFixed(4)})`;
      ctx.lineWidth = 2.4 * (1 - st.aiAwakenRippleT * 0.5);
      ctx.stroke();
    }
    ctx.restore();
  }

  // 2. Precision-Milled Ceramic Ring Channel Bed (gives recessed 3D physical housing!)
  if (st.bloomT > 0.1) {
    ctx.save();
    ctx.globalAlpha *= smoothstep(rangeT(st.bloomT, 0.1, 0.8));

    traceSector(ctx, cx, cy, rIn + 0.5, rOut - 0.5, 0, 360);
    const bedGrad = ctx.createRadialGradient(cx, cy, rIn, cx, cy, rOut);
    if (isDark) {
      bedGrad.addColorStop(0, 'rgba(255,255,255,0.035)');
      bedGrad.addColorStop(0.5, 'rgba(255,255,255,0.065)');
      bedGrad.addColorStop(1, 'rgba(255,255,255,0.03)');
    } else {
      bedGrad.addColorStop(0, 'rgba(24,24,23,0.072)');
      bedGrad.addColorStop(0.5, 'rgba(24,24,23,0.044)');
      bedGrad.addColorStop(1, 'rgba(24,24,23,0.062)');
    }
    ctx.fillStyle = bedGrad;
    ctx.fill();

    // Recessed inner channel edge lines
    ctx.beginPath();
    ctx.arc(cx, cy, rOut - 0.5, 0, Math.PI * 2);
    ctx.strokeStyle = isDark ? 'rgba(255,255,255,0.08)' : 'rgba(255,255,255,0.75)';
    ctx.lineWidth = 1;
    ctx.stroke();

    ctx.beginPath();
    ctx.arc(cx, cy, rIn + 0.5, 0, Math.PI * 2);
    ctx.strokeStyle = isDark ? 'rgba(0,0,0,0.28)' : 'rgba(24,24,23,0.09)';
    ctx.lineWidth = 1;
    ctx.stroke();
    ctx.restore();
  }

  // 3. Living Emerald Breathing Horizon during Act 5 Big Exhale!
  if (st.exhaleT > 0.02) {
    const gapStart = -64;
    const gapEnd = lerp(-16, 71, st.exhaleT);
    ctx.save();

    // Soft radial emerald breathing glow
    traceSector(ctx, cx, cy, rIn + 2.5, rOut - 2.5, gapStart, gapEnd);
    const grad = ctx.createRadialGradient(cx, cy, rIn, cx, cy, rOut);
    grad.addColorStop(0, `rgba(15, 157, 118, ${(0.08 * st.exhaleT).toFixed(4)})`);
    grad.addColorStop(0.65, `rgba(16, 185, 129, ${(0.18 * st.exhaleT).toFixed(4)})`);
    grad.addColorStop(1, `rgba(15, 157, 118, ${(0.26 * st.exhaleT).toFixed(4)})`);
    ctx.fillStyle = grad;
    ctx.fill();

    // Crisp dashed emerald perimeter
    ctx.strokeStyle = `rgba(15, 157, 118, ${(0.62 * st.exhaleT).toFixed(4)})`;
    ctx.lineWidth = 1.6;
    ctx.setLineDash([5, 4]);
    ctx.stroke();
    ctx.setLineDash([]);

    // Two gentle concentric breathing wave arcs inside the newly freed emerald horizon!
    const midR = (rIn + rOut) * 0.5;
    for (let i = 0; i < 2; i++) {
      const waveOff = Math.sin(st.t * 2.2 - i * 1.4) * 7;
      ctx.beginPath();
      ctx.arc(cx, cy, midR + waveOff + (i - 0.5) * 14, (gapStart + 4) * DEG2RAD, (gapEnd - 4) * DEG2RAD, false);
      ctx.strokeStyle = `rgba(15, 157, 118, ${(0.22 * st.exhaleT * (1 - i * 0.35)).toFixed(4)})`;
      ctx.lineWidth = 1.1;
      ctx.stroke();
    }
    ctx.restore();
  }

  // 4. Draw C: Drive Sculpted Arcs (fade smoothly when viewing D:)
  const cAlpha = 1 - st.driveDT;
  if (cAlpha > 0.01) {
    ctx.save();
    ctx.globalAlpha *= cAlpha;

    const gapBoost = lerp(0, 1, st.splitT);
    const isOfferStage = st.offerStageT > 0.05;

    for (const arc of C_ARCS) {
      const phys = st.arcPhysics[arc.id];
      const isIncluded = st.itemStates[arc.id] === 'included';
      const isKept = st.itemStates[arc.id] === 'kept';

      // When released in Act 5b, included satellites peel smoothly into stardust vortex!
      let releaseFade = 1;
      let releaseRadiusAdd = 0;
      let releaseAngleShift = 0;
      if (isIncluded && st.t >= 17.40) {
        releaseFade = 1 - smoothstep(rangeT(st.releaseSweepT, 0.08, 0.68));
        releaseRadiusAdd = easeOutCubic(st.releaseSweepT) * 86;
        releaseAngleShift = easeInOutCubic(st.releaseSweepT) * 92;
      }

      // Compute sector angles (during Big Exhale, devcache glides cleanly down to join remaining block!)
      let sDeg = arc.startDeg;
      let eDeg = arc.endDeg;
      if (st.exhaleT > 0.01 && arc.id === 'devcache') {
        sDeg = lerp(arc.startDeg, 74, st.exhaleT);
        eDeg = lerp(arc.endDeg, 95, st.exhaleT);
      }

      const midDeg = (sDeg + eDeg) * 0.5;
      const halfSpan = (eDeg - sDeg) * 0.5 + (1 - gapBoost) * 1.35;
      const drawS = midDeg - halfSpan + releaseAngleShift;
      const drawE = midDeg + halfSpan + releaseAngleShift;

      // Dashed empty milled slot placeholder on main ring when detached in Act 4 or Act 5a
      if (phys.detach > 0.05 && st.exhaleT < 0.7) {
        const ghostOp = phys.detach * (1 - st.exhaleT) * 0.52;
        ctx.save();
        traceSector(ctx, cx, cy, rIn + 3.5, rOut - 3.5, drawS, drawE);
        ctx.fillStyle = `rgba(${theme.rgb}, ${(ghostOp * 0.10).toFixed(4)})`;
        ctx.fill();
        ctx.strokeStyle = `rgba(${theme.rgb}, ${ghostOp.toFixed(4)})`;
        ctx.lineWidth = 1.4;
        ctx.setLineDash([4, 4]);
        ctx.stroke();
        ctx.setLineDash([]);
        ctx.restore();
      }

      // Compute visible arc alpha, inner/outer radii & radial shift
      let sectorAlpha = releaseFade;
      let effRIn = rIn;
      let effROut = rOut;
      const pingLift = phys.scanPing * 5.5;
      const baseLift = phys.elevate * 15 + pingLift + releaseRadiusAdd;

      let isSatelliteFloating = false;
      if (phys.detach > 0.01) {
        if (isOfferStage) {
          // Detaches out of the ring into the Recycle Capsule
          const off = phys.detach * 24 + baseLift;
          effRIn = rIn + off;
          effROut = rOut + off;
          sectorAlpha *= 1 - phys.detach * 0.90;
        } else {
          // ACT 5A: TRUE DETACHED FLOATING SATELLITE orbiting cleanly OUTSIDE the ring with a real 22px air gap!
          isSatelliteFloating = true;
          const levitate = Math.sin(st.t * 2.8 + midDeg * 0.05) * 2.4 * st.confirmFloat;
          const satRIn = rOut + 22 + levitate + releaseRadiusAdd;
          const satROut = satRIn + 38;
          effRIn = lerp(rIn + 14, satRIn, st.confirmFloat);
          effROut = lerp(rOut + 14, satROut, st.confirmFloat);
          sectorAlpha *= lerp(0.18, 0.98, st.confirmFloat) * releaseFade;
        }
      } else {
        effRIn = rIn + baseLift;
        effROut = rOut + baseLift;
      }

      if (sectorAlpha <= 0.01) continue;

      // Sculpted semantic living color (FIXED hex+rgb mixing!)
      const restMain = mixColor('#181817', arc.restColor, st.splitT);
      const restHi = mixColor('#2d2c2a', arc.restHighlight || arc.restColor, st.splitT);
      let fillMain = mixColor(restMain, arc.aiColor, phys.aiReveal);
      let fillHi = mixColor(restHi, arc.aiHighlight || arc.aiColor, phys.aiReveal);

      if (isKept) {
        fillMain = isDark ? '#64748b' : '#8a847b';
        fillHi = isDark ? '#7d8ea5' : '#a8a298';
      }
      if (st.exhaleT > 0.1 && !isIncluded && arc.risk !== 'protect' && !isKept) {
        fillMain = mixColor(fillMain, isDark ? '#323743' : '#2d2b28', st.exhaleT * 0.45);
        fillHi = mixColor(fillHi, isDark ? '#454c5c' : '#43403c', st.exhaleT * 0.45);
      }

      // Draw crisp luminous open-air gravity tether from milled slot -> hovering satellite in Act 5a!
      if (isSatelliteFloating && st.confirmFloat > 0.25 && releaseFade > 0.08 && effRIn > rOut + 4) {
        const [x0, y0] = polar(cx, cy, rOut - 1, midDeg + releaseAngleShift);
        const [x1, y1] = polar(cx, cy, effRIn - 2, midDeg + releaseAngleShift);
        ctx.save();
        ctx.globalAlpha *= st.confirmFloat * releaseFade;
        ctx.beginPath();
        ctx.moveTo(x0, y0);
        ctx.lineTo(x1, y1);
        ctx.strokeStyle = `rgba(${theme.rgb}, 0.62)`;
        ctx.lineWidth = 1.6;
        ctx.setLineDash([3, 3]);
        ctx.stroke();
        ctx.setLineDash([]);

        // Tiny glowing tether anchor nodes on both sides of the open air gap
        ctx.beginPath();
        ctx.arc(x0, y0, 2.5, 0, Math.PI * 2);
        ctx.arc(x1, y1, 2.8, 0, Math.PI * 2);
        ctx.fillStyle = theme.main;
        ctx.fill();
        ctx.restore();
      }

      ctx.save();
      ctx.globalAlpha *= sectorAlpha;

      paintSculptedSector(ctx, cx, cy, effRIn, effROut, drawS, drawE, fillMain, fillHi, {
        shadowColor:
          phys.elevate > 0.1 || (isSatelliteFloating && st.confirmFloat > 0.3)
            ? `rgba(${theme.rgb}, 0.28)`
            : 'rgba(20, 18, 14, 0.16)',
        shadowBlur: phys.elevate > 0.1 || isSatelliteFloating ? 18 : 9,
        shadowOffsetY: phys.elevate > 0.1 || isSatelliteFloating ? 5 : 3,
        isDark,
        bevelAlpha: phys.elevate > 0.1 ? 0.34 : 0.20,
      });

      // Luminous rim outline on elevated active sector, scanning ping, or emerald undo return!
      if (phys.elevate > 0.08) {
        traceSector(ctx, cx, cy, effRIn, effROut, drawS, drawE);
        ctx.strokeStyle = theme.main;
        ctx.lineWidth = 2.4 * clamp01(phys.elevate);
        ctx.stroke();
      } else if (phys.returnGlow > 0.05) {
        traceSector(ctx, cx, cy, effRIn, effROut, drawS, drawE);
        ctx.strokeStyle = `rgba(15, 157, 118, ${phys.returnGlow.toFixed(3)})`;
        ctx.lineWidth = 3.2;
        ctx.stroke();
      } else if (phys.scanPing > 0.1) {
        traceSector(ctx, cx, cy, effRIn, effROut, drawS, drawE);
        ctx.strokeStyle = `rgba(${theme.rgb}, ${(phys.scanPing * 0.65).toFixed(3)})`;
        ctx.lineWidth = 2.0;
        ctx.stroke();
      } else if (isSatelliteFloating && st.confirmFloat > 0.3) {
        traceSector(ctx, cx, cy, effRIn, effROut, drawS, drawE);
        ctx.strokeStyle = `rgba(${theme.rgb}, ${(0.48 * st.confirmFloat).toFixed(3)})`;
        ctx.lineWidth = 1.6;
        ctx.stroke();
      }

      ctx.restore();

      // Protective Indigo Shield Halo wrapping WeChat!
      if (arc.id === 'wechat' && st.shieldT > 0.02) {
        ctx.save();
        ctx.globalAlpha *= st.shieldT;
        const shR = rOut + 12;
        const spanHalf = ((arc.endDeg - arc.startDeg) * 0.5 + 3) * st.shieldT;

        // Soft indigo ambient aura arc
        ctx.beginPath();
        ctx.arc(cx, cy, shR, (midDeg - spanHalf) * DEG2RAD, (midDeg + spanHalf) * DEG2RAD, false);
        ctx.strokeStyle = 'rgba(59, 82, 132, 0.24)';
        ctx.lineWidth = 9;
        ctx.lineCap = 'round';
        ctx.stroke();

        // Crisp indigo protective rail
        ctx.beginPath();
        ctx.arc(cx, cy, shR, (midDeg - spanHalf) * DEG2RAD, (midDeg + spanHalf) * DEG2RAD, false);
        ctx.strokeStyle = '#3b5284';
        ctx.lineWidth = 3.0;
        ctx.lineCap = 'round';
        ctx.stroke();

        // Precision Shield Crest medallion at WeChat top midpoint
        const [sx, sy] = polar(cx, cy, shR + 1, midDeg);
        ctx.beginPath();
        ctx.arc(sx, sy, 8.5, 0, Math.PI * 2);
        ctx.fillStyle = '#3b5284';
        ctx.shadowColor = 'rgba(59, 82, 132, 0.35)';
        ctx.shadowBlur = 10;
        ctx.fill();
        ctx.shadowColor = 'transparent';
        ctx.strokeStyle = isDark ? '#1e222b' : '#fffdf9';
        ctx.lineWidth = 1.8;
        ctx.stroke();

        // Mini crisp shield-check glyph inside medallion
        ctx.beginPath();
        ctx.moveTo(sx - 3.2, sy + 0.2);
        ctx.lineTo(sx - 0.8, sy + 2.6);
        ctx.lineTo(sx + 3.6, sy - 2.4);
        ctx.strokeStyle = '#ffffff';
        ctx.lineWidth = 1.8;
        ctx.lineCap = 'round';
        ctx.lineJoin = 'round';
        ctx.stroke();

        // Subtle inline "护住 52.8G" micro-pill right above shield during Act 4 Split Stage
        if (st.offerStageT > 0.2) {
          ctx.save();
          ctx.globalAlpha *= st.offerStageT;
          const label = '护住 · 52.8G';
          ctx.font = '700 10.5px "Segoe UI", "Microsoft YaHei UI", system-ui, sans-serif';
          const tw = ctx.measureText(label).width + 16;
          const bx = sx - tw * 0.5;
          const by = sy - 27;
          ctx.beginPath();
          ctx.roundRect(bx, by, tw, 19, 999);
          ctx.fillStyle = isDark ? 'rgba(46, 68, 110, 0.85)' : 'rgba(59, 82, 132, 0.13)';
          ctx.fill();
          ctx.strokeStyle = 'rgba(59, 82, 132, 0.32)';
          ctx.lineWidth = 1;
          ctx.stroke();
          ctx.fillStyle = isDark ? '#dbeafe' : '#2c4170';
          ctx.textAlign = 'center';
          ctx.textBaseline = 'middle';
          ctx.fillText(label, sx, by + 9.8);
          ctx.restore();
        }
        ctx.restore();
      }
    }

    ctx.restore();
  }

  // 5. Draw Sculpted D: Drive Arcs when switched to D:
  if (st.driveDT > 0.01) {
    ctx.save();
    ctx.globalAlpha *= st.driveDT;
    const rotOffset = (1 - st.driveDT) * 32;
    for (const arc of D_ARCS) {
      paintSculptedSector(
        ctx,
        cx,
        cy,
        rIn,
        rOut,
        arc.startDeg + rotOffset,
        arc.endDeg + rotOffset,
        arc.restColor,
        arc.restHighlight,
        {
          shadowColor: 'rgba(20, 18, 14, 0.14)',
          shadowBlur: 11,
          shadowOffsetY: 3,
          isDark,
          bevelAlpha: 0.24,
        },
      );
    }
    ctx.restore();
  }

  // 6. SMOOTH MULTI-BAND LUMINOUS RADAR WAKE during AI 360° Scan or Act 5 Vortex Release!
  const isScanningWake = st.aiThinkingActive && st.aiScanSweepT > 0.01 && st.aiScanSweepT < 0.99;
  const isReleaseWake = st.isReleasing && st.releaseSweepT > 0.01 && st.releaseSweepT < 0.99;
  if (isScanningWake || isReleaseWake) {
    ctx.save();
    const wakeRgb = isReleaseWake ? '15, 157, 118' : theme.rgb;
    const wakeSpan = isReleaseWake ? 58 : 48;
    const slices = 18;
    for (let i = 0; i < slices; i++) {
      const f0 = i / slices;
      const f1 = (i + 1) / slices;
      const a0 = st.bladeCenterDeg - wakeSpan * (1 - f0);
      const a1 = st.bladeCenterDeg - wakeSpan * (1 - f1);
      const op = Math.pow(f1, 2.3) * (isReleaseWake ? 0.24 : 0.22);
      traceSector(ctx, cx, cy, rIn + 1, rOut - 1, a0, a1);
      ctx.fillStyle = `rgba(${wakeRgb}, ${op.toFixed(4)})`;
      ctx.fill();
    }
    // Luminous leading perimeter filament ahead of wake
    ctx.beginPath();
    ctx.arc(cx, cy, rOut + 2, (st.bladeCenterDeg - wakeSpan * 0.7) * DEG2RAD, st.bladeCenterDeg * DEG2RAD, false);
    ctx.strokeStyle = `rgba(${wakeRgb}, 0.55)`;
    ctx.lineWidth = 2.2;
    ctx.lineCap = 'round';
    ctx.stroke();
    ctx.restore();
  }

  // 7. LIVING AI BRAIN CORE inside the Ring's Aperture!
  if (st.bloomT > 0.06) {
    const coreAlpha = smoothstep(rangeT(st.bloomT, 0.06, 0.72));
    ctx.save();
    ctx.globalAlpha *= coreAlpha;

    const coreR = st.coreDiscR;
    // Sculpted convex porcelain lens disc
    const coreGrad = ctx.createRadialGradient(cx - coreR * 0.22, cy - coreR * 0.28, 4, cx, cy, coreR);
    if (isDark) {
      coreGrad.addColorStop(0, '#2a2e38');
      coreGrad.addColorStop(0.7, '#1d2028');
      coreGrad.addColorStop(1, '#161820');
    } else {
      coreGrad.addColorStop(0, '#ffffff');
      coreGrad.addColorStop(0.72, '#faf6ee');
      coreGrad.addColorStop(1, '#f0e9dd');
    }
    ctx.beginPath();
    ctx.arc(cx, cy, coreR, 0, Math.PI * 2);
    ctx.fillStyle = coreGrad;
    ctx.shadowColor = isDark ? 'rgba(0, 0, 0, 0.35)' : 'rgba(24, 24, 23, 0.10)';
    ctx.shadowBlur = 18;
    ctx.shadowOffsetY = 4;
    ctx.fill();
    ctx.shadowColor = 'transparent';

    // Crisp rim catchlight on porcelain lens
    ctx.strokeStyle = isDark ? 'rgba(255,255,255,0.10)' : 'rgba(255,255,255,0.92)';
    ctx.lineWidth = 1.4;
    ctx.stroke();

    // Neural harmonic iris rings + rotating cognitive telemetry dial
    const brainEnergy = st.aiThinkingActive
      ? 1.0
      : st.qaOpenT > 0.1 && st.qaStreamT < 0.98
        ? 0.9
        : st.isReleasing
          ? 1.0
          : 0.36;
    const waveRgb =
      st.exhaleT > 0.3
        ? '15, 157, 118'
        : st.driveDT > 0.5
          ? '13, 148, 136'
          : theme.rgb;

    if (coreR > 48) {
      // Soft directional gaze wash inside the core leaning toward the Orange Blade!
      const [lpx, lpy] = polar(cx, cy, coreR * 0.55, st.bladeCenterDeg);
      const gazeWash = ctx.createRadialGradient(lpx, lpy, 2, lpx, lpy, coreR * 0.85);
      gazeWash.addColorStop(0, `rgba(${waveRgb}, ${(0.11 * brainEnergy + 0.03).toFixed(4)})`);
      gazeWash.addColorStop(1, `rgba(${waveRgb}, 0)`);
      ctx.beginPath();
      ctx.arc(cx, cy, coreR - 2, 0, Math.PI * 2);
      ctx.fillStyle = gazeWash;
      ctx.fill();

      // 2 delicate breathing harmonic circles
      for (let i = 0; i < 2; i++) {
        const waveR = coreR - 7 - i * 10 + Math.sin(st.t * 3.6 + i * 1.7) * 2.2 * brainEnergy;
        ctx.beginPath();
        ctx.arc(cx, cy, Math.max(14, waveR), 0, Math.PI * 2);
        ctx.strokeStyle = `rgba(${waveRgb}, ${(0.13 + 0.18 * brainEnergy * (1 - i * 0.4)).toFixed(4)})`;
        ctx.lineWidth = i === 0 ? 1.6 : 1.0;
        ctx.stroke();
      }

      // Faint rotating dashed cognitive ring during active AI thinking / Q&A!
      if (brainEnergy > 0.55) {
        ctx.save();
        ctx.translate(cx, cy);
        ctx.rotate(st.t * 0.85);
        ctx.beginPath();
        ctx.arc(0, 0, coreR - 12, 0, Math.PI * 2);
        ctx.strokeStyle = `rgba(${waveRgb}, ${(0.24 * brainEnergy).toFixed(4)})`;
        ctx.lineWidth = 1.2;
        ctx.setLineDash([4, 8]);
        ctx.stroke();
        ctx.setLineDash([]);
        ctx.restore();
      }

      // Living AI Gaze Pupil Dot on the inner iris perimeter!
      const gazeR = coreR - 7;
      const [gx, gy] = polar(cx, cy, gazeR, st.bladeCenterDeg);
      ctx.beginPath();
      ctx.arc(gx, gy, 7.5 + brainEnergy * 2.2, 0, Math.PI * 2);
      ctx.fillStyle = `rgba(${waveRgb}, ${(0.18 + 0.14 * brainEnergy).toFixed(3)})`;
      ctx.fill();
      ctx.beginPath();
      ctx.arc(gx, gy, 3.8 + brainEnergy * 1.1, 0, Math.PI * 2);
      ctx.fillStyle = `rgba(${waveRgb}, ${(0.62 + 0.36 * brainEnergy).toFixed(3)})`;
      ctx.fill();
      ctx.beginPath();
      ctx.arc(gx - 0.8, gy - 0.8, 1.3, 0, Math.PI * 2);
      ctx.fillStyle = '#ffffff';
      ctx.fill();
    }

    // During AI 360° Scan, draw glowing neural synapse filament from core gaze -> scanning blade!
    if (isScanningWake) {
      const [fx0, fy0] = polar(cx, cy, coreR - 7, st.bladeCenterDeg);
      const [fx1, fy1] = polar(cx, cy, rIn + 14, st.bladeCenterDeg);
      const filGrad = ctx.createLinearGradient(fx0, fy0, fx1, fy1);
      filGrad.addColorStop(0, `rgba(${theme.rgb}, 0.25)`);
      filGrad.addColorStop(1, `rgba(${theme.rgb}, 0.92)`);
      ctx.beginPath();
      ctx.moveTo(fx0, fy0);
      ctx.lineTo(fx1, fy1);
      ctx.strokeStyle = filGrad;
      ctx.lineWidth = 2.6;
      ctx.stroke();
    }

    ctx.restore();
  }

  // 8. THE LIVING ORANGE BLADE (Sculpted Vermilion-Lacquer Gaze Arm, Seamless from Splash Logo!)
  {
    const halfSpread = lerp(15.5, 6.8, st.bloomT); // 31° exact logo blade -> sleek 13.6° sculptural gaze wing
    const bladeStart = st.bladeCenterDeg - halfSpread;
    const bladeEnd = st.bladeCenterDeg + halfSpread;
    // Never stabs into center typography during bloom! Smoothly clears the core disc once blooming!
    const rawInnerR = lerp(11.0 * logoScale, rIn - 4, st.bloomT);
    const bladeInnerR = st.bloomT > 0.14 ? Math.max(rawInnerR, st.coreDiscR + 3) : rawInnerR;
    const bladeOuterR = lerp(101.3 * logoScale, rOut + 22, st.bloomT);

    const [mx, my] = polar(cx, cy, bladeInnerR, st.bladeCenterDeg);
    const [tipX, tipY] = polar(cx, cy, bladeOuterR, st.bladeCenterDeg);

    ctx.save();
    ctx.shadowColor = `rgba(${theme.rgb}, 0.34)`;
    ctx.shadowBlur = 16;
    ctx.shadowOffsetY = 4;

    ctx.beginPath();
    ctx.moveTo(mx, my);
    ctx.arc(cx, cy, bladeOuterR, bladeStart * DEG2RAD, bladeEnd * DEG2RAD, false);
    ctx.closePath();

    // Subtle satin lacquer gradient (keeps exact flat #f25408 at bloomT=0 for 1:1 logo handoff!)
    const bladeGrad = ctx.createLinearGradient(mx, my, tipX, tipY);
    bladeGrad.addColorStop(0, mixColor(theme.main, theme.light, 0.22 * st.bloomT));
    bladeGrad.addColorStop(0.55, theme.main);
    bladeGrad.addColorStop(1, mixColor(theme.main, theme.deep, 0.25 * st.bloomT));
    ctx.fillStyle = bladeGrad;
    ctx.fill();

    // Crisp specular spine along outer arc once bloomed
    if (st.bloomT > 0.2) {
      ctx.shadowColor = 'transparent';
      ctx.beginPath();
      ctx.arc(cx, cy, bladeOuterR - 1.4, (bladeStart + 0.8) * DEG2RAD, (bladeEnd - 0.8) * DEG2RAD, false);
      ctx.strokeStyle = `rgba(255, 255, 255, ${(0.34 * st.bloomT).toFixed(3)})`;
      ctx.lineWidth = 1.4;
      ctx.stroke();
    }
    ctx.restore();
  }

  // 9. ARCHITECTURAL RADIAL CALLOUT LABELS (Centered Ring in Explore & AI Scan!)
  const calloutsAlpha =
    smoothstep(rangeT(st.bloomT, 0.55, 1.0)) *
    (1 - smoothstep(rangeT(st.stageModeShift, 0.05, 0.45))) *
    (1 - smoothstep(rangeT(st.t, 16.25, 16.75)));

  if (calloutsAlpha > 0.01) {
    const activeList = st.driveDT > 0.5 ? D_ARCS : C_ARCS;
    const listAlpha =
      st.driveDT > 0.5
        ? smoothstep(rangeT(st.driveDT, 0.5, 0.95))
        : 1 - smoothstep(rangeT(st.driveDT, 0.05, 0.5));
    const finalAlpha = calloutsAlpha * listAlpha;

    if (finalAlpha > 0.01) {
      ctx.save();
      ctx.globalAlpha *= finalAlpha;

      for (const arc of activeList) {
        if (st.driveDT < 0.5 && arc.calloutSide === 'right' && st.drillT > 0.05) {
          if (st.drillT > 0.85) continue;
        }
        const labelAlpha = st.driveDT < 0.5 && arc.calloutSide === 'right' ? 1 - st.drillT : 1;
        if (labelAlpha <= 0.02) continue;

        ctx.save();
        ctx.globalAlpha *= labelAlpha;

        const midDeg = (arc.startDeg + arc.endDeg) * 0.5;
        const phys = st.arcPhysics[arc.id] || { elevate: 0, aiReveal: 0 };
        const [ax, ay] = polar(cx, cy, rOut + 7 + phys.elevate * 15, midDeg);
        const isRight = arc.calloutSide === 'right';
        const ex = isRight ? cx + rOut + 46 : cx - rOut - 46;

        let subColor = isDark ? '#a8a29e' : '#57534e';
        let badgeText = null;
        let badgeBg = null;
        let badgeColor = null;
        let lineColor = isDark ? 'rgba(255,255,255,0.20)' : 'rgba(24,24,23,0.16)';

        if (phys.aiReveal > 0.45 && arc.riskLabel && arc.risk !== 'neutral') {
          badgeText = arc.riskLabel;
          if (arc.risk === 'clean') {
            subColor = '#0d946f';
            badgeBg = isDark ? 'rgba(15,157,118,0.22)' : 'rgba(15,157,118,0.12)';
            badgeColor = isDark ? '#34d399' : '#0b6e52';
            lineColor = 'rgba(15, 157, 118, 0.35)';
          } else if (arc.risk === 'check') {
            subColor = '#c26905';
            badgeBg = isDark ? 'rgba(217,119,6,0.24)' : 'rgba(217,119,6,0.13)';
            badgeColor = isDark ? '#fbbf24' : '#b45309';
            lineColor = 'rgba(217, 119, 6, 0.38)';
          } else if (arc.risk === 'protect') {
            subColor = isDark ? '#93c5fd' : '#2f4674';
            badgeBg = isDark ? 'rgba(59,82,132,0.34)' : 'rgba(59,82,132,0.14)';
            badgeColor = isDark ? '#dbeafe' : '#2c4170';
            lineColor = 'rgba(59, 82, 132, 0.42)';
          }
        }

        paintCallout(ctx, {
          ax,
          ay,
          ex,
          ly: arc.calloutY,
          isRight,
          isDark,
          dotColor: phys.aiReveal > 0.45 && arc.aiColor ? arc.aiColor : arc.restColor,
          lineColor,
          title: arc.shortName,
          sub: `${arc.gb.toFixed(1)} GB`,
          subColor,
          badgeText,
          badgeBg,
          badgeColor,
        });

        ctx.restore();
      }
      ctx.restore();
    }
  }

  // 10. ACT 5A BALANCED SATELLITE & SAFETY CALLOUTS (Both Left & Right Symmetrically!)
  if (st.confirmBarT > 0.05) {
    ctx.save();
    ctx.globalAlpha *= st.confirmBarT;

    // Right side: 3 detached floating satellites ready for Recycle Bin
    const satItems = [
      { arcId: 'adobe', label: 'Adobe 媒体缓存', size: '41.2 GB', ly: 300 },
      { arcId: 'winold', label: 'Windows 更新残留', size: '36.4 GB', ly: 416 },
      { arcId: 'downloads', label: 'Downloads 旧安装包', size: '21.4 GB', ly: 528 },
    ];
    for (const sat of satItems) {
      const arc = C_ARCS.find((a) => a.id === sat.arcId);
      const midDeg = (arc.startDeg + arc.endDeg) * 0.5;
      const [ax, ay] = polar(cx, cy, rOut + 64, midDeg);
      const ex = cx + rOut + 94;
      paintCallout(ctx, {
        ax,
        ay,
        ex,
        ly: sat.ly,
        isRight: true,
        isDark,
        dotColor: arc.aiColor,
        lineColor: `rgba(${theme.rgb}, 0.48)`,
        title: sat.label,
        sub: sat.size,
        subColor: theme.main,
        badgeText: '待移入回收站',
        badgeBg: isDark ? `rgba(${theme.rgb}, 0.22)` : `rgba(${theme.rgb}, 0.11)`,
        badgeColor: theme.main,
      });
    }

    // Left side: Reassuring WeChat Shield (exits cleanly from left tip 261° so it never overlaps center shield crest!) + Kept Backbone balance!
    const [wx, wy] = polar(cx, cy, rOut + 12, 261);
    paintCallout(ctx, {
      ax: wx,
      ay: wy,
      ex: cx - rOut - 72,
      ly: 214,
      isRight: false,
      isDark,
      dotColor: '#3b5284',
      lineColor: 'rgba(59, 82, 132, 0.48)',
      title: '微信 / 企微个人文件',
      sub: '52.8 GB',
      subColor: isDark ? '#93c5fd' : '#3b5284',
      badgeText: '已隔离护住',
      badgeBg: isDark ? 'rgba(59,82,132,0.34)' : 'rgba(59,82,132,0.13)',
      badgeColor: isDark ? '#dbeafe' : '#2c4170',
    });

    const [dx, dy] = polar(cx, cy, rOut + 6, 158);
    paintCallout(ctx, {
      ax: dx,
      ay: dy,
      ex: cx - rOut - 72,
      ly: 468,
      isRight: false,
      isDark,
      dotColor: '#566273',
      lineColor: isDark ? 'rgba(255,255,255,0.22)' : 'rgba(24,24,23,0.18)',
      title: '系统与保留项（含开发包）',
      sub: '342.2 GB',
      subColor: isDark ? '#a8a29e' : '#57534e',
      badgeText: '零触碰保留',
      badgeBg: isDark ? 'rgba(255,255,255,0.10)' : 'rgba(24,24,23,0.07)',
      badgeColor: isDark ? '#d6d3d1' : '#57534e',
    });

    ctx.restore();
  }

  // 11. ACT 5B FINAL EMERALD RELIEF CALLOUTS (Balanced, Serene, Zero Clutter!)
  if (st.celebrationT > 0.05) {
    ctx.save();
    ctx.globalAlpha *= st.celebrationT;

    // Right emerald breathing horizon callout
    const [gx, gy] = polar(cx, cy, rOut + 6, 6);
    paintCallout(ctx, {
      ax: gx,
      ay: gy,
      ex: cx + rOut + 56,
      ly: 332,
      isRight: true,
      isDark,
      dotColor: '#0f9d76',
      lineColor: 'rgba(15, 157, 118, 0.55)',
      title: '+99.0 GB 新腾出呼吸空间',
      sub: 'C: 剩余可用 169.8 GB（占用降至 67%）',
      subColor: '#0e9670',
    });

    // Top-left WeChat intact shield callout (anchors cleanly at left tip 261° so center shield crest stays pristine!)
    const [wx, wy] = polar(cx, cy, rOut + 12, 261);
    paintCallout(ctx, {
      ax: wx,
      ay: wy,
      ex: cx - rOut - 54,
      ly: 196,
      isRight: false,
      isDark,
      dotColor: '#3b5284',
      lineColor: 'rgba(59, 82, 132, 0.52)',
      title: '微信 / 企微 52.8 GB 完好护住',
      sub: '个人数据隔离 · 零触碰',
      subColor: isDark ? '#93c5fd' : '#3b5284',
    });

    // Bottom-right devcache kept callout
    const [dx, dy] = polar(cx, cy, rOut + 6, 84);
    paintCallout(ctx, {
      ax: dx,
      ay: dy,
      ex: cx + rOut + 56,
      ly: 514,
      isRight: true,
      isDark,
      dotColor: '#8a847b',
      lineColor: isDark ? 'rgba(255,255,255,0.22)' : 'rgba(24,24,23,0.20)',
      title: '开发包离线缓存 · 24.6 GB',
      sub: '已按你的撤回决定稳妥保留在圆环上',
      subColor: isDark ? '#a8a29e' : '#6b655e',
    });

    ctx.restore();
  }

  ctx.restore();
}

/**
 * FOREGROUND FX CANVAS (z-index: 32 — sits cleanly ABOVE cards and BELOW cursor!)
 * Renders unclipped neural tethers, machined card port sockets, gravitational particle comets,
 * drilldown connection filament, and Act 5b release stardust!
 */
export function paintForegroundFx(ctx, st, theme, mode) {
  if (st.livingRingAlpha <= 0.002) return;

  const isDark = mode === 'dark';
  const cx = st.ringCx;
  const cy = st.ringCy;
  const rOut = st.ringROut;
  const rIn = st.ringRIn;

  ctx.save();
  ctx.globalAlpha *= st.livingRingAlpha;

  // 1. EXPLORE DRILLDOWN NEURAL FILAMENT (Elevated Adobe Arc -> Floating Drilldown Card!)
  if (st.drillT > 0.05) {
    const adobeArc = C_ARCS[0];
    const midDeg = (adobeArc.startDeg + adobeArc.endDeg) * 0.5;
    const [sx, sy] = polar(cx, cy, rOut + 17 * st.drillT, midDeg);
    const tx = 884;
    const ty = 356;

    ctx.save();
    ctx.globalAlpha *= st.drillT;

    const cp1x = lerp(sx, tx, 0.45);
    const cp1y = sy;
    const cp2x = lerp(sx, tx, 0.55);
    const cp2y = ty;

    ctx.beginPath();
    ctx.moveTo(sx, sy);
    ctx.bezierCurveTo(cp1x, cp1y, cp2x, cp2y, tx, ty);
    ctx.strokeStyle = `rgba(${theme.rgb}, 0.22)`;
    ctx.lineWidth = 6;
    ctx.stroke();

    ctx.beginPath();
    ctx.moveTo(sx, sy);
    ctx.bezierCurveTo(cp1x, cp1y, cp2x, cp2y, tx, ty);
    ctx.strokeStyle = theme.main;
    ctx.lineWidth = 2.0;
    ctx.stroke();

    // Unclipped machined socket dot on Drilldown Card left edge
    ctx.beginPath();
    ctx.arc(tx, ty, 5.2, 0, Math.PI * 2);
    ctx.fillStyle = isDark ? '#1e2026' : '#ffffff';
    ctx.fill();
    ctx.strokeStyle = theme.main;
    ctx.lineWidth = 2.4;
    ctx.stroke();
    ctx.restore();
  }

  // 2. ACT 4 CAUSAL NEURAL TETHER (Elevated Active Ring Sector -> Offer Card Left Port!)
  // Smoothly arcs outside the ring perimeter so it NEVER slices across neighboring sectors,
  // and lands cleanly into an unclipped glowing socket right on the Offer Card's left border!
  const tetherFade = st.t >= 14.80 ? 1 - smoothstep(rangeT(st.t, 14.80, 15.18)) : 1;
  if (st.offerStageT > 0.05 && tetherFade > 0.01) {
    const activeArc = C_ARCS.find((a) => a.id === st.activeOfferId);
    if (activeArc) {
      const midDeg = (activeArc.startDeg + activeArc.endDeg) * 0.5;
      const phys = st.arcPhysics[activeArc.id] || { elevate: 0 };
      const [sx, sy] = polar(cx, cy, rOut + 16 * clamp01(phys.elevate) + 3, midDeg);
      const tx = 564;
      const ty = 306;

      ctx.save();
      ctx.globalAlpha *= st.offerStageT * tetherFade;

      // Smart perimeter-hugging control points: when arc is near bottom (devcache/downloads),
      // curve gracefully outward through the open corridor x = 508..532 so it clears upper arcs!
      const isLower = midDeg > 42;
      const cp1x = isLower ? Math.max(sx + 92, 502) : lerp(sx, tx, 0.45);
      const cp1y = isLower ? sy + 6 : sy;
      const cp2x = isLower ? 514 : lerp(sx, tx, 0.56);
      const cp2y = isLower ? ty + 32 : ty;

      // Soft ambient outer halo
      ctx.beginPath();
      ctx.moveTo(sx, sy);
      ctx.bezierCurveTo(cp1x, cp1y, cp2x, cp2y, tx, ty);
      ctx.strokeStyle = `rgba(${theme.rgb}, 0.20)`;
      ctx.lineWidth = 7.5;
      ctx.lineCap = 'round';
      ctx.stroke();

      // Crisp inner neural filament
      ctx.beginPath();
      ctx.moveTo(sx, sy);
      ctx.bezierCurveTo(cp1x, cp1y, cp2x, cp2y, tx, ty);
      ctx.strokeStyle = theme.main;
      ctx.lineWidth = 2.1;
      ctx.stroke();

      // Two traveling bioluminescent pulse beads along the Bezier filament!
      for (let b = 0; b < 2; b++) {
        const u = (st.t * 0.95 + b * 0.5) % 1;
        const inv = 1 - u;
        const bx =
          inv * inv * inv * sx +
          3 * inv * inv * u * cp1x +
          3 * inv * u * u * cp2x +
          u * u * u * tx;
        const by =
          inv * inv * inv * sy +
          3 * inv * inv * u * cp1y +
          3 * inv * u * u * cp2y +
          u * u * u * ty;

        ctx.beginPath();
        ctx.arc(bx, by, 7.2, 0, Math.PI * 2);
        ctx.fillStyle = `rgba(${theme.rgb}, 0.24)`;
        ctx.fill();
        ctx.beginPath();
        ctx.arc(bx, by, 3.6, 0, Math.PI * 2);
        ctx.fillStyle = theme.main;
        ctx.fill();
        ctx.beginPath();
        ctx.arc(bx, by, 1.4, 0, Math.PI * 2);
        ctx.fillStyle = '#ffffff';
        ctx.fill();
      }

      // Source node on elevated sector outer rim
      ctx.beginPath();
      ctx.arc(sx, sy, 4.2, 0, Math.PI * 2);
      ctx.fillStyle = theme.main;
      ctx.fill();

      // Unclipped machined hardware socket on Offer Card left border!
      ctx.beginPath();
      ctx.arc(tx, ty, 8.5, 0, Math.PI * 2);
      ctx.fillStyle = `rgba(${theme.rgb}, 0.16)`;
      ctx.fill();
      ctx.beginPath();
      ctx.arc(tx, ty, 5.4, 0, Math.PI * 2);
      ctx.fillStyle = isDark ? '#1e2026' : '#ffffff';
      ctx.fill();
      ctx.strokeStyle = theme.main;
      ctx.lineWidth = 2.5;
      ctx.stroke();

      ctx.restore();
    }
  }

  // 3. GRAVITATIONAL PARTICLE COMET STREAM (Ring <-> Recycle Capsule on Include or Reverse Undo!)
  if (st.flyingStream) {
    const arc = C_ARCS.find((a) => a.id === st.flyingStream.id);
    if (arc) {
      const midDeg = (arc.startDeg + arc.endDeg) * 0.5;
      const [rx, ry] = polar(cx, cy, (rIn + rOut) * 0.5 + 10, midDeg);
      const toCap = st.flyingStream.dir === 'toCapsule';
      // When undoing devcache, launch right from Cell 3 (Row 2 Left, x=584, y=611)!
      const capX = toCap ? 574 : 604;
      const capY = toCap ? 584 : 611;

      const p0x = toCap ? rx : capX;
      const p0y = toCap ? ry : capY;
      const p2x = toCap ? capX : rx;
      const p2y = toCap ? capY : ry;
      const cpx = (p0x + p2x) * 0.5;
      const cpy = Math.min(p0y, p2y) - (toCap ? 38 : 48);

      const streamRgb = toCap ? theme.rgb : '15, 157, 118';

      ctx.save();
      // Subtle luminous trajectory trace behind comet
      ctx.beginPath();
      ctx.moveTo(p0x, p0y);
      ctx.quadraticCurveTo(cpx, cpy, p2x, p2y);
      ctx.strokeStyle = `rgba(${streamRgb}, ${(0.24 * Math.sin(st.flyingStream.progress * Math.PI)).toFixed(3)})`;
      ctx.lineWidth = 2;
      ctx.setLineDash([4, 5]);
      ctx.stroke();
      ctx.setLineDash([]);

      // Rich comet droplets with soft bioluminescent halo
      for (let i = 0; i < 8; i++) {
        const u = clamp01(st.flyingStream.progress - i * 0.045);
        const inv = 1 - u;
        const px = inv * inv * p0x + 2 * inv * u * cpx + u * u * p2x;
        const py = inv * inv * p0y + 2 * inv * u * cpy + u * u * p2y;
        const decay = 1 - i * 0.11;
        const r = decay * 6.8;

        ctx.beginPath();
        ctx.arc(px, py, r * 1.9, 0, Math.PI * 2);
        ctx.fillStyle = `rgba(${streamRgb}, ${(0.22 * decay).toFixed(3)})`;
        ctx.fill();

        ctx.beginPath();
        ctx.arc(px, py, r, 0, Math.PI * 2);
        ctx.fillStyle = `rgba(${streamRgb}, ${(0.94 * decay).toFixed(3)})`;
        ctx.fill();

        if (i === 0) {
          ctx.beginPath();
          ctx.arc(px, py, 2.4, 0, Math.PI * 2);
          ctx.fillStyle = '#ffffff';
          ctx.fill();
        }
      }
      ctx.restore();
    }
  }

  // 4. ACT 5B VORTEX RELEASE STARDUST SPARKS (as the 3 floating satellites dissolve!)
  if (st.isReleasing && st.releaseSweepT > 0.08 && st.releaseSweepT < 0.96) {
    ctx.save();
    const sparkleAlpha = Math.sin(st.releaseSweepT * Math.PI);
    const sparkSeeds = [-4, 12, 28, 42, 78, 88, 16, 36, 84];
    for (let i = 0; i < sparkSeeds.length; i++) {
      const ang = sparkSeeds[i] + st.releaseSweepT * (95 + i * 11);
      const rad = rOut + 42 + st.releaseSweepT * (88 + (i % 3) * 28);
      const [sx, sy] = polar(cx, cy, rad, ang);
      const r = (2.2 + (i % 3) * 1.3) * sparkleAlpha;
      ctx.beginPath();
      ctx.arc(sx, sy, r, 0, Math.PI * 2);
      ctx.fillStyle = i % 2 === 0
        ? `rgba(15, 157, 118, ${(0.85 * sparkleAlpha).toFixed(3)})`
        : `rgba(${theme.rgb}, ${(0.80 * sparkleAlpha).toFixed(3)})`;
      ctx.fill();
    }
    ctx.restore();
  }

  ctx.restore();
}
