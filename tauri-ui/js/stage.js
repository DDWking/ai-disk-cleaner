// 浏览器端舞台与帧渲染适配器：替代 MotionHarness 的 prepareFrame 宿主。
// 绘制调用顺序、离屏组透明度层（layer/lctx）、logo 交接叠加方式与 src/demo/scene.js 完全一致，
// 所有数值、坐标、时序都来自原 demo 模块（js/demo/* 逐字节复制，未修改）。
//
// 本轮增强：
// - 全视口绝对定位画布 + 暖白陶瓷底色统一（外缘 #f3f0e8 与窗口/html/body 严格同色，resize 无灰边）；
// - 固定主窗内绘制透明 Logo 与展开动画：Logo 中心与物理尺寸零跳变；
// - 原生 HTML 配置输入覆盖层几何/裁切/透明度同步计算（与 paintAiSetupBar morphScanSpan 同源）；
// - 纯浏览器 lockScale 逐像素 diff 模式 100% 保持原 demo 零差异。

import {
  ARC_BOTTOM_RIGHT,
  ARC_TOP_LEFT,
  LOGO_COLORS, LOGO_GEOMETRY,
  computeSplashFrame, paintLogoSplash, smoothstep,
} from './demo/logoSplash.js';
import { D2R, E, Icon, clamp01, clearShadow, fillRR, lerp, mix, mixRgba, rgba, seg, setPixelRatio, setShadow, strokeRR, text, textW } from './demo/kit.js';
import { fillSector, makeProjector } from './demo/ring.js';
import { buildLayout, PAGE, PIP } from './demo/layout.js';
import { computeState } from './demo/state.js';
import {
  paintBackdrop,
  paintBrand,
  paintBubbles,
  paintCursor,
  paintFilesPage,
  paintNav,
  paintOverview,
  paintRecyclePage,
  paintSpirit,
  paintSplashCaption,
  paintVoice,
} from './demo/ui.js';
import { DISK, FOLDER_TOTAL, OTHER_DISK, TL } from './demo/data.js';
import { formatCapacityPair } from './bridge.js';
import { STARTUP_CHROME_FADE, STARTUP_PARTIAL_MORPH } from './flow.js';
import { paintDrillOverlay, paintDrillTitle, paintPublishMarkers } from './aiDrillOverlay.js';

export const LOGICAL_W = 1280;
export const LOGICAL_H = 800;
export const HOME_WINDOW_W = 960;
export const HOME_WINDOW_H = 600;
export const HOME_MIN_W = 720;
export const HOME_MIN_H = 450;
export const BACKDROP_SOLID = '#f3f0e8';

const CAPTION_INK = '#181817';
const CAPTION_INK2 = '#5b574f';
const CAPTION_INK3 = '#8d887e';
const MORPH_N = 120;

// 启动字幕白底胶囊平滑过渡常量：60fps 下单帧最大宽度变化严格 ≤ 6.0px（目标阈值 ≤ 8.0px/frame）
export const STARTUP_CAPTION_PILL = Object.freeze({
  minWidth: 186,
  maxWidth: 340,
  padX: 34,
  smoothTauSec: 0.14,
  maxSpeedPxPerSec: 360,
  snapEpsPx: 0.25,
});

// 启动 morph 缝隙平滑闭合与 partM=0 抗 AA 缝常量（棒 4）：
// - partM === 0（t+0.00..0.26s）保持 Logo 135° 细缝与拨片两侧平行缝原样张开，杜绝 open=0 单帧堵黑，并用统一单环消除 5 扇区 AA 发丝缝；
// - partM 启动后（0 → 0.10，约 t+0.26..0.47s），缝宽随展开进度 smoothstep(cbrt(partM / 0.10)) 平滑收缩至 0，在末扇区扫过 663.5° 前完成闭合。
export const STARTUP_MORPH_SEAM = Object.freeze({
  closePartMEnd: 0.10,
  aaBackingPartMEnd: 0.06,
  bladeEdgeClearancePx: 1.5,
  unifiedPartMEps: 1e-4,
});

function addAlignedStripSubpath(targetCtx, cx, cy, angleDeg, tMin, tMax, n0, n1, ccw = false) {
  const rad = angleDeg * D2R;
  const ux = Math.cos(rad);
  const uy = Math.sin(rad);
  // Canvas Y 轴向下：顺时针 (+deg) 法向量为 (-uy, ux)，逆时针 (-deg) 为 (uy, -ux)
  const nx = ccw ? uy : -uy;
  const ny = ccw ? -ux : ux;
  targetCtx.moveTo(cx + tMin * ux + n0 * nx, cy + tMin * uy + n0 * ny);
  targetCtx.lineTo(cx + tMax * ux + n0 * nx, cy + tMax * uy + n0 * ny);
  targetCtx.lineTo(cx + tMax * ux + n1 * nx, cy + tMax * uy + n1 * ny);
  targetCtx.lineTo(cx + tMin * ux + n1 * nx, cy + tMin * uy + n1 * ny);
  targetCtx.closePath();
}

function installShadowScaleAdapter(targetCtx, getSubScale) {
  if (!targetCtx) return;
  const proto = Object.getPrototypeOf(targetCtx);
  for (const prop of ['shadowBlur', 'shadowOffsetX', 'shadowOffsetY']) {
    const desc = proto ? Object.getOwnPropertyDescriptor(proto, prop) : null;
    if (!desc || typeof desc.set !== 'function' || typeof desc.get !== 'function') continue;
    Object.defineProperty(targetCtx, prop, {
      configurable: true,
      enumerable: desc.enumerable,
      get() {
        return desc.get.call(this);
      },
      set(v) {
        const s = getSubScale();
        desc.set.call(this, s === 1 ? v : v * s);
      },
    });
  }
}

// ---- 与 demo ui.js 完全一致的 morph 几何采样，用于原生 HTML <input> 覆盖层的精确透明度与外壳裁切
function resamplePts(pts, n) {
  const cum = [0];
  for (let i = 1; i < pts.length; i++) {
    cum.push(cum[i - 1] + Math.hypot(pts[i][0] - pts[i - 1][0], pts[i][1] - pts[i - 1][1]));
  }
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

function leafSides(leaf, n = MORPH_N) {
  const O = [leaf.ax - leaf.rIn * Math.cos(leaf.ang * D2R), leaf.ay - leaf.rIn * Math.sin(leaf.ang * D2R)];
  const RR = leaf.rIn + leaf.len;
  const at = (deg) => [O[0] + RR * Math.cos(deg * D2R), O[1] + RR * Math.sin(deg * D2R)];
  const apex = [leaf.ax, leaf.ay];
  const side = (sign) => {
    const a0 = leaf.ang + sign * leaf.half;
    const pts = [apex, at(a0)];
    for (let i = 1; i <= 24; i++) pts.push(at(lerp(a0, leaf.ang, i / 24)));
    return resamplePts(pts, n);
  };
  return { A: side(-1), B: side(1) };
}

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
  return { A: resamplePts(bottom, n), B: resamplePts(top, n) };
}

function morphPolygonPoints(R, leaf, m) {
  const wedge = leafSides(leaf);
  const fill = rectSides(leaf.ax - R.w, leaf.ay - R.h / 2, R.w, R.h, R.r);
  const A = wedge.A;
  const B = wedge.B;
  const RA = fill.A;
  const RB = fill.B;
  const pts = [];
  for (let i = 0; i < A.length; i++) pts.push([lerp(A[i][0], RA[i][0], m), lerp(A[i][1], RA[i][1], m)]);
  for (let i = B.length - 2; i >= 0; i--) pts.push([lerp(B[i][0], RB[i][0], m), lerp(B[i][1], RB[i][1], m)]);
  return pts;
}

function scanSpanFromPolygon(pts, yy) {
  let lo = Infinity;
  let hi = -Infinity;
  for (let i = 0; i < pts.length; i++) {
    const p = pts[i];
    const q = pts[(i + 1) % pts.length];
    if ((p[1] <= yy && q[1] > yy) || (q[1] <= yy && p[1] > yy)) {
      const x = p[0] + ((yy - p[1]) / (q[1] - p[1])) * (q[0] - p[0]);
      if (x < lo) lo = x;
      if (x > hi) hi = x;
    }
  }
  return lo <= hi ? [lo, hi] : null;
}

/**
 * 计算配置栏原生 HTML `<input>` 覆盖层的精确透明度、外壳裁切多边形与逻辑坐标，
 * 与 demo ui.js `paintAiSetupBar` 的 `winA` / `morphScanSpan` / `groupA` 逐帧严格对齐。
 */
export function computeConfigOverlayLayout(L, S) {
  if (!L || !S || !S.ai) {
    return { visible: false, modelAlpha: 0, keyAlpha: 0, morph: 0, winA: 0, clipPath: 'none', modelRect: null, keyRect: null };
  }
  const sp = S.spirit;
  const morph = sp && sp.morph != null ? sp.morph : 0;
  if (morph <= 0.003 && (S.ai.setupA || 0) <= 0.003) {
    return { visible: false, modelAlpha: 0, keyAlpha: 0, morph, winA: 0, clipPath: 'none', modelRect: null, keyRect: null };
  }
  const o = (x) => S.t0 + x;
  const winA =
    seg(S.t, o(TL.aiSetupIn[0]), o(TL.aiSetupIn[0]) + 0.1) *
    (1 - seg(S.t, o(TL.aiSetupOut[0]), o(TL.aiSetupOut[0]) + 0.14));
  if (winA <= 0.003) {
    return { visible: false, modelAlpha: 0, keyAlpha: 0, morph, winA: 0, clipPath: 'none', modelRect: null, keyRect: null };
  }

  const R = L.AI.setup;
  const C = L.aiSetup;
  let minL = R.x;
  let maxR = R.x + R.w;
  let clipPath = 'none';

  if (morph > 0.003 && sp) {
    const pts = morphPolygonPoints(R, sp, morph);
    minL = -Infinity;
    maxR = Infinity;
    for (const yy of [700, 708, 716, 724, 736, 748, 756, 762]) {
      const spn = scanSpanFromPolygon(pts, yy);
      if (!spn) {
        minL = Infinity;
        maxR = -Infinity;
        break;
      }
      minL = Math.max(minL, spn[0]);
      maxR = Math.min(maxR, spn[1]);
    }
    if (morph < 0.999) {
      // 抽稀为 48 顶点 CSS polygon 百分比坐标，确保展开/收回中途输入框绝不溢出 morph 外壳
      const stride = Math.max(1, Math.floor(pts.length / 48));
      const poly = [];
      for (let i = 0; i < pts.length; i += stride) {
        const px = ((pts[i][0] / LOGICAL_W) * 100).toFixed(3);
        const py = ((pts[i][1] / LOGICAL_H) * 100).toFixed(3);
        poly.push(`${px}% ${py}%`);
      }
      clipPath = `polygon(${poly.join(', ')})`;
    }
  }

  const groupA = (x0, x1) => seg(Math.min(x0 - minL, maxR - x1), 2, 12) * winA;
  const modelAlpha = groupA(C.model.x - 3, C.model.x + C.model.w + 3);
  const keyAlpha = groupA(C.key.x - 3, C.key.x + C.key.w + 3);

  return {
    visible: modelAlpha > 0.003 || keyAlpha > 0.003,
    modelAlpha,
    keyAlpha,
    morph,
    winA,
    minL,
    maxR,
    clipPath,
    modelRect: C.model,
    keyRect: C.key,
  };
}

/**
 * 启动等待期（preparing 90→99% 缓爬 / 无分母高占比停滞）克制微呼吸光晕：
 * - 复用首页 preparing 暖橙拨片余光与扫圈外沿尾迹语言；
 * - 绘制于 paintLogoSplash 之下，不改变黑环弧长、拨片角度、圆心徽章与任何量测像素口径；
 * - ready / morph / 正常扫描期 breath.active 为 false，零额外绘制。
 */
function paintStartupWaitBreath(ctx, cx, cy, frame, scale, accent, breath) {
  if (!breath || !breath.active) return;
  const bladeA = clamp01(breath.alpha || 0);
  const arcA = clamp01(breath.arcAlpha || 0);
  if (bladeA <= 0.002 && arcA <= 0.002) return;

  const [b0, b1] = frame.bladeAnglesDeg;
  const bMid = (b0 + b1) * 0.5;
  const rBladeIn = LOGO_GEOMETRY.bladeInner * scale;
  const rBladeOut = LOGO_GEOMETRY.bladeOuter * scale;
  const rHalo = (LOGO_GEOMETRY.ringOuter + 1.5) * scale;

  ctx.save();

  // 1) 扫圈外沿柔和呼吸尾迹（仅覆于已显露弧段末端外沿，不改动黑环本体中径像素）
  if (arcA > 0.002 && frame.progress > 0.02) {
    const endDeg = frame.revealFrontDeg;
    const spanDeg = Math.max(8, Number(breath.arcTrailDeg) || 38);
    const startDeg = Math.max(ARC_BOTTOM_RIGHT.startOutDeg, endDeg - spanDeg);
    if (endDeg > startDeg + 1) {
      const steps = 10;
      ctx.lineCap = 'round';
      for (let i = 0; i < steps; i++) {
        const u0 = i / steps;
        const u1 = (i + 1) / steps;
        const a0 = lerp(startDeg, endDeg, u0) * D2R;
        const a1 = lerp(startDeg, endDeg, u1) * D2R;
        const segAlpha = arcA * u1 * u1;
        if (segAlpha <= 0.002) continue;
        ctx.beginPath();
        ctx.arc(cx, cy, rHalo, a0, a1, false);
        ctx.strokeStyle = rgba(accent, segAlpha);
        ctx.lineWidth = (1.6 + 2.2 * u1) * scale;
        ctx.shadowColor = rgba(accent, segAlpha * 0.85);
        ctx.shadowBlur = 10 * scale;
        ctx.shadowOffsetX = 0;
        ctx.shadowOffsetY = 0;
        ctx.stroke();
      }
    }
  }

  // 2) 橙色拨片外围克制暖橙呼吸光晕（与首页 preparing 的 bladeGlow 语言一致）
  if (bladeA > 0.002) {
    const mx = cx + rBladeIn * Math.cos(bMid * D2R);
    const my = cy + rBladeIn * Math.sin(bMid * D2R);
    ctx.beginPath();
    ctx.moveTo(mx, my);
    ctx.arc(cx, cy, rBladeOut, b0 * D2R, b1 * D2R, false);
    ctx.closePath();
    ctx.shadowColor = rgba(accent, bladeA);
    ctx.shadowBlur = 20 * scale;
    ctx.shadowOffsetX = 0;
    ctx.shadowOffsetY = 0;
    ctx.fillStyle = rgba(accent, bladeA * 0.72);
    ctx.fill();
  }

  ctx.restore();
}

function paintStartupFadeRingArc(ctx, cx, cy, arc, frontDeg, scale, fillStyle) {
  const sOut = arc.startOutDeg;
  if (frontDeg <= sOut + 0.08) return;
  const sIn = arc.startInDeg;
  const eIn = arc.endInDeg;
  const eOut = arc.endOutDeg;
  const rOut = LOGO_GEOMETRY.ringOuter * scale;
  const rIn = LOGO_GEOMETRY.ringInner * scale;
  const startOff = arc.startOffset * scale;
  const endOff = arc.endOffset * scale;

  ctx.beginPath();
  if (frontDeg < sIn) {
    ctx.arc(cx, cy, rOut, sOut * D2R, frontDeg * D2R, false);
    const denom = Math.max(1e-4, Math.sin((frontDeg - arc.startLineDeg) * D2R));
    const rHit = Math.max(rIn, Math.min(rOut, startOff / denom));
    ctx.lineTo(cx + rHit * Math.cos(frontDeg * D2R), cy + rHit * Math.sin(frontDeg * D2R));
  } else if (frontDeg <= eIn) {
    ctx.arc(cx, cy, rOut, sOut * D2R, frontDeg * D2R, false);
    ctx.arc(cx, cy, rIn, frontDeg * D2R, sIn * D2R, true);
  } else if (frontDeg < eOut) {
    ctx.arc(cx, cy, rOut, sOut * D2R, frontDeg * D2R, false);
    const denom = Math.max(1e-4, Math.sin((arc.endLineDeg - frontDeg) * D2R));
    const rHit = Math.max(rIn, Math.min(rOut, endOff / denom));
    ctx.lineTo(cx + rHit * Math.cos(frontDeg * D2R), cy + rHit * Math.sin(frontDeg * D2R));
    ctx.arc(cx, cy, rIn, eIn * D2R, sIn * D2R, true);
  } else {
    ctx.arc(cx, cy, rOut, sOut * D2R, eOut * D2R, false);
    ctx.arc(cx, cy, rIn, eIn * D2R, sIn * D2R, true);
  }
  ctx.closePath();
  ctx.fillStyle = fillStyle;
  ctx.fill();
}

/**
 * 自动补扫旧弧柔和淡出层（棒 5）：
 * - 仅绘制旧黑环弧与旧百分比徽章，按 alpha ∈ [0,1] 平滑淡出，不重复绘制旧拨片（避免双拨片）；
 * - 单只实况橙色拨片由紧随其后的 paintLogoSplash 沿连续展开角绘制。
 */
function paintStartupRebuildFade(ctx, cx, cy, fadeFrame, scale, alpha) {
  if (!fadeFrame || alpha <= 0.003 || !(fadeFrame.progress > 0)) return;
  const { revealFrontDeg, badgeAlpha, percent } = fadeFrame;
  const { shadowRgb, ringBlack, pillFill } = LOGO_COLORS;

  ctx.save();
  ctx.globalAlpha *= clamp01(alpha);

  for (const [dy, op] of [
    [4.5, 0.11],
    [2.0, 0.1],
  ]) {
    const col = `rgba(${shadowRgb}, ${op})`;
    paintStartupFadeRingArc(ctx, cx, cy + dy * scale, ARC_BOTTOM_RIGHT, revealFrontDeg, scale, col);
    paintStartupFadeRingArc(ctx, cx, cy + dy * scale, ARC_TOP_LEFT, revealFrontDeg, scale, col);
  }

  paintStartupFadeRingArc(ctx, cx, cy, ARC_BOTTOM_RIGHT, revealFrontDeg, scale, ringBlack);
  paintStartupFadeRingArc(ctx, cx, cy, ARC_TOP_LEFT, revealFrontDeg, scale, ringBlack);

  if (badgeAlpha > 0.005) {
    const pillR = LOGO_GEOMETRY.pillRadius * scale;
    ctx.save();
    ctx.shadowColor = `rgba(${shadowRgb}, ${(0.18 * badgeAlpha * alpha).toFixed(4)})`;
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

/**
 * 启动下方真实扫描字幕：
 * - 透明启动期附着紧贴两行字的柔和半透胶囊（非整窗底色），确保在任意深浅桌面壁纸上清晰可读；
 * - 随展开阶段 backdropAlpha 渐显，胶囊底色柔和淡出融入暖白页面；
 * - 扫圈未满前绝不显示矛盾的「扫描完成」。
 */
function paintStartupCaption(ctx, S, W, H, cap, backdropAlpha = 1, pillWidthOverride = null) {
  const a = cap.alpha;
  if (a <= 0.003) return;
  const y = H / 2 + 101.3 * S.logoScale + 44;
  const d = cap.doneMix;

  ctx.save();
  ctx.globalAlpha *= Math.min(1, a);

  const pillBacking = clamp01(1 - backdropAlpha);
  if (pillBacking > 0.01) {
    ctx.save();
    let pw = Number.isFinite(pillWidthOverride) ? pillWidthOverride : null;
    if (pw == null) {
      ctx.font = '600 13.5px "Segoe UI", "Microsoft YaHei UI", "Microsoft YaHei", system-ui, sans-serif';
      const w1 = ctx.measureText(cap.line1 || '').width;
      ctx.font = '400 12px "Segoe UI", "Microsoft YaHei UI", "Microsoft YaHei", system-ui, sans-serif';
      const w2 = ctx.measureText(cap.line2 || '').width;
      pw = Math.min(STARTUP_CAPTION_PILL.maxWidth, Math.max(STARTUP_CAPTION_PILL.minWidth, Math.ceil(Math.max(w1, w2)) + STARTUP_CAPTION_PILL.padX));
    }
    const ph = 48;
    const px = W / 2 - pw / 2;
    const py = y - 16;
    ctx.globalAlpha *= pillBacking;
    ctx.shadowColor = 'rgba(16, 20, 28, 0.14)';
    ctx.shadowBlur = 14;
    ctx.shadowOffsetX = 0;
    ctx.shadowOffsetY = 4;
    fillRR(ctx, px, py, pw, ph, 14, 'rgba(255, 253, 249, 0.90)');
    ctx.shadowColor = 'transparent';
    ctx.shadowBlur = 0;
    strokeRR(ctx, px + 0.5, py + 0.5, pw - 1, ph - 1, 14, 'rgba(24, 24, 23, 0.10)', 1);
    ctx.restore();
  }

  const d0 = seg(d, 0, 0.45);
  if (1 - d0 > 0.003) {
    ctx.save();
    ctx.globalAlpha *= 1 - d0;
    const oy = -8 * d0;
    text(ctx, cap.line1, W / 2, y + oy, { size: 13.5, weight: 600, color: CAPTION_INK2, align: 'center' });
    text(ctx, cap.line2, W / 2, y + 22 + oy, { size: 12, color: CAPTION_INK3, align: 'center' });
    ctx.restore();
  }

  const d1 = seg(d, 0.5, 1);
  if (d1 > 0.003) {
    ctx.save();
    ctx.globalAlpha *= d1;
    const oy = 8 * (1 - d1);
    text(ctx, cap.doneLine1, W / 2, y + oy, { size: 13.5, weight: 600, color: CAPTION_INK, align: 'center' });
    text(ctx, cap.doneLine2, W / 2, y + 22 + oy, { size: 12, color: CAPTION_INK3, align: 'center' });
    ctx.restore();
  }

  ctx.restore();
}

/**
 * 全视口陶瓷底色绘制：外缘严格落到 #f3f0e8（与 html/body/Tauri backgroundColor 逐字节同色），
 * 中心保留与 demo 一致的暖白高光（#fffefd → #fcfbf8 → #f3f0e8），任意拉伸宽高比下四边无灰边/接缝。
 */
function paintFullViewportBackdrop(ctx, vw, vh, stageX, stageY, stageW, stageH, mode, alpha = 1) {
  if (alpha <= 0.003) return;
  ctx.save();
  ctx.globalAlpha *= clamp01(alpha);
  if (mode !== 'ceramic') {
    paintBackdrop(ctx, vw, vh, mode);
    ctx.restore();
    return;
  }
  // The gradient extends to the edges. A second fill would apply fade alpha twice.
  const cx = stageX + stageW * 0.5;
  const cy = stageY + stageH * 0.46;
  const rOuter = Math.max(40, Math.min(vw, vh) * 0.5);
  const rInner = Math.min(30, rOuter * 0.15);
  const bg = ctx.createRadialGradient(cx, cy, rInner, vw * 0.5, vh * 0.5, rOuter);
  bg.addColorStop(0, '#fffefd');
  bg.addColorStop(0.6, '#fcfbf8');
  bg.addColorStop(1, BACKDROP_SOLID);
  ctx.fillStyle = bg;
  ctx.fillRect(0, 0, vw, vh);
  ctx.restore();
}

/**
 * 绘制左上第一行「设置」齿轮图标按钮（仅 topbarLeft=true 生效，纯 demo 像素对比模式完全不绘制）。
 * 与品牌徽标、导航页签同排水平居中（cy=58.5），带与 hover 体系一致的弹簧微浮/磁吸/齿轮旋转/橙晕反馈。
 */
function paintSettingsButton(ctx, L, S) {
  if (!L || !L.topbarLeft || !L.settingsBtn || !S) return;
  const brandA = S.brandA != null ? S.brandA : 1;
  if (brandA <= 0.003) return;
  const btn = L.settingsBtn;
  const fx = S.hoverFx && S.hoverFx.settingsBtn && S.hoverFx.settingsBtn.p > 0.002 ? S.hoverFx.settingsBtn : null;
  const p = fx ? fx.p : 0;
  const ov = fx ? Math.max(0, fx.overshoot) : 0;
  const active = Boolean(S.settingsOpen);
  const accent = S.accent || '#f25408';

  ctx.save();
  ctx.globalAlpha *= Math.min(1, brandA);

  if (L.settingsDivider) {
    ctx.beginPath();
    ctx.moveTo(L.settingsDivider.x + 0.5, L.settingsDivider.y0);
    ctx.lineTo(L.settingsDivider.x + 0.5, L.settingsDivider.y1);
    ctx.strokeStyle = 'rgba(24,24,23,0.14)';
    ctx.lineWidth = 1;
    ctx.lineCap = 'round';
    ctx.stroke();
  }

  const cx = btn.cx + (fx ? fx.mx * 0.36 : 0);
  const cy = btn.cy - 1.2 * ov + (fx ? fx.my * 0.24 : 0);
  const sc = 1 + 0.045 * ov;

  ctx.translate(cx, cy);
  ctx.scale(sc, sc);

  const radius = btn.r;
  if (active) {
    setShadow(ctx, 'rgba(24,24,23,0.18)', 10, 3);
    ctx.beginPath();
    ctx.arc(0, 0, radius, 0, Math.PI * 2);
    ctx.fillStyle = '#181817';
    ctx.fill();
    clearShadow(ctx);
  } else if (p > 0.002) {
    setShadow(ctx, `rgba(46,34,16,${(0.12 * p).toFixed(3)})`, 12 * p, 3.5 * p);
    ctx.beginPath();
    ctx.arc(0, 0, radius, 0, Math.PI * 2);
    ctx.fillStyle = '#fffef9';
    ctx.fill();
    clearShadow(ctx);
    ctx.beginPath();
    ctx.arc(0, 0, radius, 0, Math.PI * 2);
    ctx.fillStyle = rgba(accent, 0.075 * p);
    ctx.fill();
    ctx.beginPath();
    ctx.arc(0, 0, radius - 0.5, 0, Math.PI * 2);
    ctx.strokeStyle = mixRgba('#181817', accent, 0.78 * p, lerp(0.12, 0.44, p));
    ctx.lineWidth = 1;
    ctx.stroke();
  } else {
    ctx.beginPath();
    ctx.arc(0, 0, radius - 0.5, 0, Math.PI * 2);
    ctx.fillStyle = 'rgba(255,254,249,0.58)';
    ctx.fill();
    ctx.strokeStyle = 'rgba(24,24,23,0.12)';
    ctx.lineWidth = 1;
    ctx.stroke();
  }

  // 8 齿精细矢量齿轮（悬停时平滑旋转 45°，与品牌徽标橙色拨片悬停质感呼应）
  ctx.rotate((Math.PI / 4) * E.outCubic(p) + (active ? Math.PI / 8 : 0));
  const strokeCol = active ? '#fffdf9' : p > 0.002 ? mix('#5b574f', accent, 0.88 * p) : '#5b574f';
  ctx.strokeStyle = strokeCol;
  ctx.lineWidth = 1.45;
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';

  const teeth = 8;
  const rInner = 4.6;
  const rOuter = 7.0;
  for (let i = 0; i < teeth; i++) {
    const a = (i / teeth) * Math.PI * 2;
    const cs = Math.cos(a);
    const sn = Math.sin(a);
    ctx.beginPath();
    ctx.moveTo(cs * rInner, sn * rInner);
    ctx.lineTo(cs * rOuter, sn * rOuter);
    ctx.stroke();
  }
  ctx.beginPath();
  ctx.arc(0, 0, 4.7, 0, Math.PI * 2);
  ctx.fillStyle = active ? '#181817' : p > 0.002 ? '#fffef9' : '#f8f6ef';
  ctx.fill();
  ctx.stroke();
  ctx.beginPath();
  ctx.arc(0, 0, 1.9, 0, Math.PI * 2);
  ctx.stroke();

  ctx.restore();
}

/** 绘制顶部主导航页签的可见键盘焦点环（仅在 DOM tablist 聚焦且设置浮层未打开时绘制）。 */
function paintNavFocusRing(ctx, L, S) {
  if (!L || !L.nav || !S || !S.contentNav || S.settingsOpen) return;
  if (!S.contentNav.focusVisible) return;
  const idx = S.contentNav.focusedTabIndex;
  if (!Number.isInteger(idx) || idx < 0 || idx >= L.nav.length) return;
  const brandA = S.brandA != null ? S.brandA : 1;
  if (brandA <= 0.003) return;
  const n = L.nav[idx];
  const r = typeof L.navHitRect === 'function'
    ? L.navHitRect(n)
    : { x: n.x - 8, y: n.y - 15, w: n.w + 16, h: 28 };
  const accent = S.accent || '#f25408';

  ctx.save();
  ctx.globalAlpha *= Math.min(1, brandA);
  fillRR(ctx, r.x, r.y, r.w, r.h, 10, rgba(accent, 0.08));
  strokeRR(ctx, r.x - 1, r.y - 1, r.w + 2, r.h + 2, 11, accent, 2);
  ctx.restore();
}

export function createStage({ canvas, box, viewport = null, values, bridgeState }) {
  const ctx = canvas.getContext('2d');
  // 与 scene.js 相同：概览退场/回场用离屏层做组透明度，避免内部元素互相透出
  const layer = document.createElement('canvas');
  const lctx = layer.getContext('2d');

  let L = null;
  let layoutBrand = null;
  const topbarLeft = Boolean(viewport);
  let viewScale = 1;
  let dpr = 1;
  let pixelRatio = 1;
  // demo/kit.js 的 setPixelRatio 内部做 Math.max(1, pr)；当 pixelRatio < 1（如 960×600@1x 为 0.75）时，
  // 由上下文适配器补乘 sub-unit 比例，保证所有尺寸/DPR 下阴影相对环径比例一致且 pixelRatio === 1 时零影响。
  let shadowSubScale = 1;
  installShadowScaleAdapter(ctx, () => shadowSubScale);
  installShadowScaleAdapter(lctx, () => shadowSubScale);

  function syncShadowPixelRatio() {
    setPixelRatio(pixelRatio);
    shadowSubScale = pixelRatio < 1 ? pixelRatio : 1;
  }

  let forceScale = null;
  let forceDpr = null;
  let fullViewportMode = Boolean(viewport);
  let vpW = LOGICAL_W;
  let vpH = LOGICAL_H;
  let canvasW = LOGICAL_W;
  let canvasH = LOGICAL_H;
  let stageX = 0;
  let stageY = 0;
  let canvasStageX = 0;
  let canvasStageY = 0;
  let stageW = LOGICAL_W;
  let stageH = LOGICAL_H;
  let headerTopY = 0;
  let headerLeftDx = 0;
  let headerRightDx = 0;
  let headerTopDy = 0;
  let lastIsTauriDesktop = false;
  // 在固定表面只栅格化一次渐变，避免淡入首帧与全不透明首帧重新走不同的 GPU 路径。
  const ceramic = document.createElement('canvas');
  ceramic.width = 0;
  let ceramicKey = '';
  let lastBackdropAlpha = 1;
  let captionPillW = null;
  let captionPillTargetW = null;
  let captionPillLastAge = null;

  function resetCaptionPillState() {
    captionPillW = null;
    captionPillTargetW = null;
    captionPillLastAge = null;
  }

  function resolveStartupCaptionPillWidth(cap, startupAge) {
    ctx.save();
    ctx.font = '600 13.5px "Segoe UI", "Microsoft YaHei UI", "Microsoft YaHei", system-ui, sans-serif';
    const w1 = ctx.measureText(cap.line1 || '').width;
    ctx.font = '400 12px "Segoe UI", "Microsoft YaHei UI", "Microsoft YaHei", system-ui, sans-serif';
    const w2 = ctx.measureText(cap.line2 || '').width;
    ctx.restore();

    const P = STARTUP_CAPTION_PILL;
    const targetW = Math.min(P.maxWidth, Math.max(P.minWidth, Math.ceil(Math.max(w1, w2)) + P.padX));
    captionPillTargetW = targetW;

    const age = Number.isFinite(startupAge) ? startupAge : null;
    if (captionPillW == null) {
      captionPillW = targetW;
      captionPillLastAge = age;
      return captionPillW;
    }

    let dt = 0;
    if (age != null) {
      if (captionPillLastAge == null) {
        dt = 0;
      } else if (age < captionPillLastAge - 1e-6) {
        // 自动补扫新一轮重置了 age：保留上一帧胶囊宽并按新 age 连续平滑过渡，杜绝单帧跳宽
        dt = Math.min(0.05, Math.max(0, age));
      } else {
        dt = Math.min(0.1, Math.max(0, age - captionPillLastAge));
      }
      captionPillLastAge = age;
    }

    if (dt > 1e-6) {
      const diff = targetW - captionPillW;
      if (Math.abs(diff) <= P.snapEpsPx) {
        captionPillW = targetW;
      } else {
        const expStep = diff * (1 - Math.exp(-dt / P.smoothTauSec));
        const maxStep = P.maxSpeedPxPerSec * dt;
        const step = Math.abs(expStep) > maxStep ? Math.sign(expStep) * maxStep : expStep;
        captionPillW += step;
        if (Math.abs(targetW - captionPillW) <= P.snapEpsPx) {
          captionPillW = targetW;
        }
      }
    }

    return captionPillW;
  }

  function resize({
    lockScale = false,
    lockDpr = false,
  } = {}) {
    if (lockScale) forceScale = 1;
    if (lockDpr) forceDpr = 1;
    dpr = forceDpr != null ? forceDpr : Math.max(1, window.devicePixelRatio || 1);

    // 独立/锁定缩放模式（如 verify-browser 1280×800 逐像素 diff）：保持 1:1 逻辑尺寸零差异
    if (!viewport || forceScale != null) {
      fullViewportMode = false;
      const vw = Math.max(1, window.innerWidth || LOGICAL_W);
      const vh = Math.max(1, window.innerHeight || LOGICAL_H);
      viewScale = forceScale != null ? forceScale : Math.min(vw / LOGICAL_W, vh / LOGICAL_H);
      pixelRatio = viewScale * dpr;
      syncShadowPixelRatio();
      vpW = LOGICAL_W * viewScale;
      vpH = LOGICAL_H * viewScale;
      canvasW = vpW;
      canvasH = vpH;
      stageX = 0;
      stageY = 0;
      canvasStageX = 0;
      canvasStageY = 0;
      stageW = vpW;
      stageH = vpH;
      headerTopY = 0;
      headerLeftDx = 0;
      headerRightDx = 0;
      headerTopDy = 0;
      lastIsTauriDesktop = false;

      const bw = Math.max(1, Math.round(LOGICAL_W * pixelRatio));
      const bh = Math.max(1, Math.round(LOGICAL_H * pixelRatio));
      if (canvas.width !== bw || canvas.height !== bh) {
        canvas.width = bw;
        canvas.height = bh;
      }
      if (layer.width !== bw || layer.height !== bh) {
        layer.width = bw;
        layer.height = bh;
      }
      canvas.style.width = `${vpW}px`;
      canvas.style.height = `${vpH}px`;
      if (box) {
        box.style.left = '0px';
        box.style.top = '0px';
        box.style.width = `${vpW}px`;
        box.style.height = `${vpH}px`;
        box.style.setProperty('--stage-scale', String(viewScale));
      }
      return;
    }

    // 全视口铺满模式：canvas 绝对定位覆盖整个 #viewport，避免任何留边色差与灰边
    fullViewportMode = true;

    // 首页自适应构图：
    // 1) 主舞台（圆环+标签+气泡+配置栏）按 16:10 等比 fit 并居中于视口视觉中心；
    // 2) 顶栏（品牌/导航/右上另一盘）按 headerTopY 与视口左右边缘贴边，避免竖长窗口顶部出现大块死空白或宽扁窗口顶栏缩在中间；
    // 3) 960×600 默认尺寸下 stageX=0、stageY=headerTopY=0、三项偏移均为 0，与原构图逐像素一致。
    const rect = viewport.getBoundingClientRect();
    vpW = Math.max(1, Math.round(rect.width || window.innerWidth || HOME_WINDOW_W));
    vpH = Math.max(1, Math.round(rect.height || window.innerHeight || HOME_WINDOW_H));

    // Tauri 桌面端在 splash / morph / home 全阶段统一计算标题栏避让高度 headerTopY，
    // 确保 720×450 等小窗退出 morph 进入 home 时 stageY 与 viewScale 严格连续（ΔstageY=0, ΔviewScale=0）。
    const isTauriDesktop =
      typeof document !== 'undefined' &&
      document.body &&
      document.body.dataset.tauri === '1';
    lastIsTauriDesktop = isTauriDesktop;

    // 顶部最高视觉元素：品牌 Logo 顶边 y≈38（左置顶栏）或原导航顶边 y≈37；Tauri 桌面模式确保避让顶部 26px 无边框标题栏（>=27px）
    const topChromeLogicalY = topbarLeft ? 38 : 37;
    const rawScale = Math.min(vpW / LOGICAL_W, vpH / LOGICAL_H);
    headerTopY = 0;
    if (isTauriDesktop && topChromeLogicalY * rawScale < 27) {
      headerTopY = Math.ceil(27 - topChromeLogicalY * rawScale);
    }
    const availH = Math.max(1, vpH - headerTopY);
    viewScale = Math.min(vpW / LOGICAL_W, availH / LOGICAL_H);
    if (isTauriDesktop && headerTopY + topChromeLogicalY * viewScale < 27) {
      headerTopY = Math.ceil(27 - topChromeLogicalY * viewScale);
      viewScale = Math.min(vpW / LOGICAL_W, Math.max(1, vpH - headerTopY) / LOGICAL_H);
    }
    stageW = LOGICAL_W * viewScale;
    stageH = LOGICAL_H * viewScale;
    stageX = (vpW - stageW) / 2;
    stageY = Math.max(headerTopY, (vpH - stageH) / 2);
    headerLeftDx = -stageX / viewScale;
    headerRightDx = (vpW - stageX - stageW) / viewScale;
    headerTopDy = (headerTopY - stageY) / viewScale;
    canvasW = vpW;
    canvasH = vpH;
    canvasStageX = stageX;
    canvasStageY = stageY;

    pixelRatio = viewScale * dpr;
    syncShadowPixelRatio();
    const bw = Math.max(1, Math.round(canvasW * dpr));
    const bh = Math.max(1, Math.round(canvasH * dpr));
    if (canvas.width !== bw || canvas.height !== bh) {
      canvas.width = bw;
      canvas.height = bh;
    }
    // 离屏组透明度层与全视口画布同尺寸，确保贴边顶栏元素（PIP）在 overview 淡入/淡出时不被 1280×800 盒裁切
    if (layer.width !== bw || layer.height !== bh) {
      layer.width = bw;
      layer.height = bh;
    }

    if (canvas.style.left && canvas.style.left !== '0px') canvas.style.left = '0px';
    if (canvas.style.top && canvas.style.top !== '0px') canvas.style.top = '0px';
    if (canvas.style.transform) canvas.style.transform = '';
    const cssW = `${vpW}px`;
    const cssH = `${vpH}px`;
    if (canvas.style.width !== cssW) canvas.style.width = cssW;
    if (canvas.style.height !== cssH) canvas.style.height = cssH;
    if (box) {
      box.style.left = `${stageX}px`;
      box.style.top = `${stageY}px`;
      box.style.width = `${stageW}px`;
      box.style.height = `${stageH}px`;
      box.style.setProperty('--stage-scale', String(viewScale));
    }
  }

  // 每帧绘制前零回流同步视口尺寸/DPR/桌面态：在 Win32 连续拖拽拉伸时杜绝 rAF 抢先于 ResizeObserver 绘制旧尺寸拉伸帧。
  function syncViewportSizeIfNeeded() {
    if (!fullViewportMode || !viewport || forceScale != null) return false;
    const nextW = Math.max(1, Math.round(window.innerWidth || viewport.clientWidth || HOME_WINDOW_W));
    const nextH = Math.max(1, Math.round(window.innerHeight || viewport.clientHeight || HOME_WINDOW_H));
    const nextDpr = forceDpr != null ? forceDpr : Math.max(1, window.devicePixelRatio || 1);
    const nextTauriDesktop =
      typeof document !== 'undefined' &&
      document.body &&
      document.body.dataset.tauri === '1';
    if (nextW === vpW && nextH === vpH && nextDpr === dpr && nextTauriDesktop === lastIsTauriDesktop) {
      return false;
    }
    resize();
    return true;
  }

  // 在真实盘列表就绪时替换盘芯片第二行「当前文件夹 xxx GB」为真实盘总/剩余容量口径（共 X GB · 余 Y GB）；
  // 在原生 HTML 配置输入激活时屏蔽画布自绘的模型/密钥文字与占位符，防止双层叠字；
  // 在左置顶栏模式或全视口非 16:10 首页态，同步定位另一盘（PIP）与警告行（L.warn）并在 finally 中严格还原。
  function withOverviewPaintAdapters(targetCtx, S, suppressNativeConfigText, fn, pinHeader = false) {
    const real = bridgeState && bridgeState.real && bridgeState.mapping && bridgeState.mapping.applied;
    const suppressInputs = Boolean(suppressNativeConfigText && S && S.ai && L && L.aiSetup);
    const shiftHeader = Boolean(
      pinHeader && (topbarLeft ? headerLeftDx !== 0 || headerTopDy !== 0 : headerRightDx !== 0 || headerTopDy !== 0),
    );
    const relocatePip = Boolean((topbarLeft || shiftHeader) && L && L.pip);
    if (!real && !suppressInputs && !relocatePip) {
      fn();
      return;
    }

    const hDx = shiftHeader ? (topbarLeft ? headerLeftDx : headerRightDx) : 0;
    const hDy = shiftHeader ? headerTopDy : 0;

    const origPip = relocatePip
      ? {
          cx: L.pip.cx,
          cy: L.pip.cy,
          textX: L.pip.textX,
          pivotX: L.pip.pivotX,
          pivotY: L.pip.pivotY,
          cardX: L.pip.card.x,
          cardY: L.pip.card.y,
        }
      : null;
    const origWarn =
      topbarLeft && shiftHeader && L && L.warn
        ? { x: L.warn.x, line1Y: L.warn.line1Y, line2Y: L.warn.line2Y }
        : null;
    const origPoseDCx = S && S.poseD ? S.poseD.cx : null;
    const origPoseDCy = S && S.poseD ? S.poseD.cy : null;
    const origPoseCCx = S && S.poseC ? S.poseC.cx : null;
    const origPoseCCy = S && S.poseC ? S.poseC.cy : null;

    if (relocatePip) {
      L.pip.cx = origPip.cx + hDx;
      L.pip.cy = origPip.cy + hDy;
      L.pip.textX = origPip.textX + hDx;
      L.pip.pivotX = origPip.pivotX + hDx;
      L.pip.pivotY = origPip.pivotY + hDy;
      L.pip.card.x = origPip.cardX + hDx;
      L.pip.card.y = origPip.cardY + hDy;

      const poseDx = L.pip.cx - PIP.cx;
      const poseDy = L.pip.cy - PIP.cy;
      const heroMix = clamp01((S && S.heroMix) || 0);
      const pipWeightD = 1 - heroMix;
      const pipWeightC = heroMix;
      if (!S || !S._posesInStageSpace) {
        if (S && S.poseD && pipWeightD > 0) {
          S.poseD.cx = origPoseDCx + poseDx * pipWeightD;
          S.poseD.cy = origPoseDCy + poseDy * pipWeightD;
        }
        if (S && S.poseC && pipWeightC > 0) {
          S.poseC.cx = origPoseCCx + poseDx * pipWeightC;
          S.poseC.cy = origPoseCCy + poseDy * pipWeightC;
        }
      }
    }
    if (origWarn) {
      L.warn.x = origWarn.x + hDx;
      L.warn.line1Y = origWarn.line1Y + hDy;
      L.warn.line2Y = origWarn.line2Y + hDy;
    }

    const activePipTextX = L && L.pip ? L.pip.textX : PIP.cx - 25;
    const activePipTitleY = (L && L.pip ? L.pip.cy : PIP.cy) - 3;
    const activePipSubY = (L && L.pip ? L.pip.cy : PIP.cy) + 14;

    const pipOverride = S && S._pipLabelOverride ? S._pipLabelOverride : null;
    const primary = pipOverride && pipOverride.incomingDrive ? pipOverride.incomingDrive : real ? bridgeState.mapping.primary : null;
    const other = pipOverride && pipOverride.outgoingDrive ? pipOverride.outgoingDrive : real ? bridgeState.mapping.other : null;
    const otherIsReal = Boolean(pipOverride && pipOverride.outgoingDrive) || (real ? bridgeState.mapping.otherIsReal : false);
    const keyPlaceholderX = suppressInputs ? L.aiSetup.key.x + 13 : -9999;
    const keyPlaceholderY = suppressInputs ? L.aiSetup.key.y + L.aiSetup.key.h / 2 : -9999;

    const savedModel = suppressInputs ? S.ai.model : null;
    const savedKeyLen = suppressInputs ? S.ai.keyLen : null;
    if (suppressInputs) {
      // 传入单空格与 keyLen=0：画布仍完整绘制外壳/标签/输入框背景，但不再自绘文本/圆点/假光标
      S.ai.model = ' ';
      S.ai.keyLen = 0;
    }

    const orig = targetCtx.fillText;
    if (real || suppressInputs || pipOverride) {
      const diskTitle = `${DISK.letter} ${DISK.name}`;
      const otherTitle = `${OTHER_DISK.letter} ${OTHER_DISK.name}`;
      const driveTitle = (d) => `${d.letter} ${d.label || d.kind || '本地磁盘'}`;
      targetCtx.fillText = function fillTextBridge(str, x, y, ...rest) {
        if (
          suppressInputs &&
          str === 'API 密钥' &&
          Math.abs(x - keyPlaceholderX) < 1 &&
          Math.abs(y - keyPlaceholderY) < 1
        ) {
          return;
        }
        if (
          pipOverride &&
          Math.abs(x - activePipTextX) < 0.01 &&
          Math.abs(y - activePipTitleY) < 0.01 &&
          typeof str === 'string'
        ) {
          if (str === diskTitle && primary) {
            orig.call(targetCtx, driveTitle(primary), x, y, ...rest);
            return;
          }
          if (str === otherTitle && other) {
            orig.call(targetCtx, driveTitle(other), x, y, ...rest);
            return;
          }
        }
        if (
          (real || pipOverride) &&
          Math.abs(x - activePipTextX) < 0.01 &&
          Math.abs(y - activePipSubY) < 0.01 &&
          typeof str === 'string'
        ) {
          if (str === `当前文件夹 ${FOLDER_TOTAL} GB` && primary) {
            orig.call(targetCtx, formatCapacityPair(primary), x, y, ...rest);
            return;
          }
          if (str === '当前文件夹 1124 GB' && other && otherIsReal) {
            orig.call(targetCtx, formatCapacityPair(other), x, y, ...rest);
            return;
          }
        }
        orig.call(targetCtx, str, x, y, ...rest);
      };
    }
    try {
      fn();
    } finally {
      if (real || suppressInputs || pipOverride) {
        targetCtx.fillText = orig;
      }
      if (suppressInputs) {
        S.ai.model = savedModel;
        S.ai.keyLen = savedKeyLen;
      }
      if (origWarn) {
        L.warn.x = origWarn.x;
        L.warn.line1Y = origWarn.line1Y;
        L.warn.line2Y = origWarn.line2Y;
      }
      if (origPip) {
        L.pip.cx = origPip.cx;
        L.pip.cy = origPip.cy;
        L.pip.textX = origPip.textX;
        L.pip.pivotX = origPip.pivotX;
        L.pip.pivotY = origPip.pivotY;
        L.pip.card.x = origPip.cardX;
        L.pip.card.y = origPip.cardY;
        if (S && S.poseD) {
          S.poseD.cx = origPoseDCx;
          S.poseD.cy = origPoseDCy;
        }
        if (S && S.poseC) {
          S.poseC.cx = origPoseCCx;
          S.poseC.cy = origPoseCCy;
        }
      }
    }
  }

  function applyStageTransform() {
    if (fullViewportMode) {
      ctx.setTransform(pixelRatio, 0, 0, pixelRatio, canvasStageX * dpr, canvasStageY * dpr);
    } else {
      ctx.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
    }
  }

  function clearAndPaintBackdrop(backdrop, backdropAlpha) {
    lastBackdropAlpha = clamp01(backdropAlpha);
    if (fullViewportMode) {
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, canvasW, canvasH);
      if (lastBackdropAlpha > 0.003) {
        if (backdrop === 'ceramic') {
          const nextKey = `${canvas.width},${canvas.height},${dpr},${canvasStageX},${canvasStageY},${stageW},${stageH}`;
          if (ceramic.width !== canvas.width || ceramic.height !== canvas.height || ceramicKey !== nextKey) {
            ceramic.width = canvas.width;
            ceramic.height = canvas.height;
            ceramicKey = nextKey;
            const bg = ceramic.getContext('2d');
            bg.setTransform(dpr, 0, 0, dpr, 0, 0);
            paintFullViewportBackdrop(bg, canvasW, canvasH, canvasStageX, canvasStageY, stageW, stageH, backdrop);
          }
          ctx.globalAlpha = lastBackdropAlpha;
          ctx.drawImage(ceramic, 0, 0, canvasW, canvasH);
          ctx.globalAlpha = 1;
        } else {
          paintFullViewportBackdrop(ctx, canvasW, canvasH, canvasStageX, canvasStageY, stageW, stageH, backdrop, lastBackdropAlpha);
        }
      }
      applyStageTransform();
    } else {
      ctx.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
      ctx.clearRect(0, 0, LOGICAL_W, LOGICAL_H);
      if (lastBackdropAlpha >= 0.999) {
        paintBackdrop(ctx, LOGICAL_W, LOGICAL_H, backdrop);
      } else if (lastBackdropAlpha > 0.003) {
        ctx.save();
        ctx.globalAlpha *= lastBackdropAlpha;
        paintBackdrop(ctx, LOGICAL_W, LOGICAL_H, backdrop);
        ctx.restore();
      }
    }
  }

  /**
   * 与 scene.js 的 prepareFrame(time, values) 一一对应；
   * viewHook(S, L) 用于交互模式与 Tauri 真实扫描数据注入（普通浏览器 replay/hold 传 null 即为纯原 demo 输出）；
   * overlayPainter(ctx, info) 可选用于设置/关于页全屏陶瓷叠层绘制（关闭时无开销、零像素改动）。
   */
  function prepareFrame(time, frameValues = values, viewHook = null, overlayPainter = null) {
    const initialHold = frameValues.initialHold ?? 0.16;
    const sweepDuration = frameValues.sweepDuration ?? 2.0;
    const sweepGamma = frameValues.sweepGamma ?? 0.74;
    const logoScale = frameValues.logoScale ?? 1.25;
    const backdrop = frameValues.backdrop ?? 'ceramic';
    const accent = frameValues.accent ?? '#f25408';
    const brandName = frameValues.brandName ?? '大扫货';
    const suppressNativeConfigText = Boolean(frameValues.nativeConfigInputs);

    if (!L || layoutBrand !== brandName || L.topbarLeft !== topbarLeft) {
      L = buildLayout(ctx, LOGICAL_W, LOGICAL_H, brandName, { topbarLeft });
      layoutBrand = brandName;
    }

    const t0 = initialHold + sweepDuration;
    const startup = frameValues.startup;
    syncShadowPixelRatio();

    ctx.save();
    LOGO_COLORS.bladeOrange = accent;

    // ---- Tauri 启动扫圈阶段：纯透明无底色，仅绘制悬浮 Logo 与下方真实扫描状态字幕
    if (startup && startup.phase !== 'morph') {
      const backdropAlpha = 0;
      clearAndPaintBackdrop(backdrop, backdropAlpha);
      const clockTime = Math.min(startup.clockTime ?? time, t0);
      const base = computeSplashFrame(clockTime, { initialHold, sweepDuration, sweepGamma });
      const frame = startup.frame ? { ...base, ...startup.frame } : base;
      const S = {
        t: clockTime,
        t0,
        accent,
        brand: frameValues.brandName || '大扫货',
        logoScale,
        poseC: { cx: LOGICAL_W / 2, cy: LOGICAL_H / 2, s: 1 },
        rOut: LOGO_GEOMETRY.ringOuter * logoScale,
        logoAlpha: 1,
        ovA: 0,
        captionAlpha: startup.caption ? startup.caption.alpha : 0,
        captionDone: startup.caption ? startup.caption.doneMix : 0,
      };
      paintStartupWaitBreath(ctx, LOGICAL_W / 2, LOGICAL_H / 2, frame, logoScale, accent, startup.waitBreath);
      if (startup.rebuildFade && startup.rebuildFade.alpha > 0.003 && startup.rebuildFade.frame) {
        paintStartupRebuildFade(
          ctx,
          LOGICAL_W / 2,
          LOGICAL_H / 2,
          startup.rebuildFade.frame,
          logoScale,
          startup.rebuildFade.alpha,
        );
      }
      paintLogoSplash(ctx, LOGICAL_W / 2, LOGICAL_H / 2, frame, logoScale, 1);
      const pillW =
        frameValues.splashCaption !== false && startup.caption
          ? resolveStartupCaptionPillWidth(startup.caption, startup.age)
          : null;
      if (frameValues.splashCaption !== false && startup.caption) {
        paintStartupCaption(ctx, S, LOGICAL_W, LOGICAL_H, startup.caption, backdropAlpha, pillW);
      }
      ctx.restore();
      return {
        L,
        S,
        frame,
        t0,
        backdropAlpha,
        captionPillWidth: captionPillW,
        captionPillTargetWidth: captionPillTargetW,
      };
    }

    // ---- Tauri 启动 morph 交接阶段：固定画布内背景透明→暖白同步淡入，Logo 原位放大成环
    if (startup) {
      const backdropAlpha = E.inOutCubic(seg(startup.open ?? 0, 0.04, 0.62));
      clearAndPaintBackdrop(backdrop, backdropAlpha);
      const morphTime = Math.max(t0, startup.morphTime ?? time);
      const frame = computeSplashFrame(morphTime, { initialHold, sweepDuration, sweepGamma });
      let logoFrame = startup.exitFrame || frame;
      const S = computeState(morphTime, t0, L, frameValues);
      if (viewHook) viewHook(S, L);
      if (startup.exitIsPartial && startup.exitFrame) {
        // Partial morph 顶层 exitFrame 与底环拨片严格逐帧同角，杜绝双拨片分裂；
        // 有真实完成环时同步经约 0.25s 平滑补齐未满弧段（保留原 percent，不伪造 100%）。
        const liveBladeMid =
          S.specC?.blade && Number.isFinite(S.specC.blade.ang)
            ? S.specC.blade.ang
            : Number.isFinite(S.bladeAng)
              ? S.bladeAng
              : (startup.exitFrame.bladeAnglesDeg[0] + startup.exitFrame.bladeAnglesDeg[1]) * 0.5;
        const bladeHalf = (LOGO_GEOMETRY.bladeEndDeg - LOGO_GEOMETRY.bladeStartDeg) * 0.5;
        const morphElapsed = Math.max(0, morphTime - t0);
        const fillU = smoothstep(seg(morphElapsed, 0, STARTUP_PARTIAL_MORPH.arcFillDurSec));
        const hasCompletedRing = Boolean(S.specC && Array.isArray(S.specC.arcs) && S.specC.arcs.length > 0);
        const syncedFront = hasCompletedRing
          ? lerp(startup.exitFrame.revealFrontDeg, ARC_TOP_LEFT.endOutDeg, fillU)
          : startup.exitFrame.revealFrontDeg;
        const syncedProgress = hasCompletedRing
          ? lerp(startup.exitFrame.progress, 1, fillU)
          : startup.exitFrame.progress;
        logoFrame = {
          ...startup.exitFrame,
          progress: syncedProgress,
          revealFrontDeg: syncedFront,
          bladeAnglesDeg: [liveBladeMid - bladeHalf, liveBladeMid + bladeHalf],
        };
      }
      // The small secondary disk used to be outside the native window during the fade.
      // Keep it with the navigation until the background has settled, converging at 0.98s with grow/holeM/partM.
      const chromeAlpha = E.outCubic(
        seg(startup.open ?? 0, STARTUP_CHROME_FADE.startOpen, STARTUP_CHROME_FADE.endOpen),
      );
      S.pipA *= chromeAlpha;
      for (const arc of S.specD.arcs) arc.alpha = (arc.alpha ?? 1) * chromeAlpha;
      if (S.specD.blade) S.specD.blade.alpha *= chromeAlpha;
      if (S.specD.disc) S.specD.disc.alpha *= chromeAlpha;

      const pinHeader = fullViewportMode && (headerLeftDx !== 0 || headerRightDx !== 0 || headerTopDy !== 0);
      const paintMorphOverview = (targetCtx) => {
        const partM = clamp01(S.partM || 0);
        const origArcs = S.specC && Array.isArray(S.specC.arcs) ? S.specC.arcs : [];
        const hasRealRing = origArcs.length > 0;
        const baseLogoScale = S.logoScale || logoScale || 1.25;
        const curLogoScale = S.rOut / LOGO_GEOMETRY.ringOuter;
        const seamClose = smoothstep(clamp01(Math.cbrt(partM / STARTUP_MORPH_SEAM.closePartMEnd)));
        const allowSeamCutout = hasRealRing && !startup.exitIsPartial && seamClose < 0.999;
        const slitHalf = allowSeamCutout ? LOGO_GEOMETRY.slitHalfPx * baseLogoScale * (1 - seamClose) : 0;
        const wedgeOffset = allowSeamCutout ? LOGO_GEOMETRY.wedgeGapPx * curLogoScale * (1 - seamClose) : 0;
        const needClip = slitHalf > 0.05 || wedgeOffset > STARTUP_MORPH_SEAM.bladeEdgeClearancePx + 0.05;

        const useUnifiedRing = origArcs.length > 1 && partM <= STARTUP_MORPH_SEAM.unifiedPartMEps;
        const useAaBacking =
          !useUnifiedRing && origArcs.length > 1 && partM < STARTUP_MORPH_SEAM.aaBackingPartMEnd;

        let minA0 = Infinity;
        let maxA1 = -Infinity;
        if (useUnifiedRing || useAaBacking) {
          for (const a of origArcs) {
            if (a.a0 < minA0) minA0 = a.a0;
            if (a.a1 > maxA1) maxA1 = a.a1;
          }
        }

        targetCtx.save();
        if (needClip && S.poseC) {
          const cx = S.poseC.cx;
          const cy = S.poseC.cy;
          const rMaxCut = S.rOut + 1.0;
          targetCtx.beginPath();
          targetCtx.rect(-LOGICAL_W, -LOGICAL_H, LOGICAL_W * 3, LOGICAL_H * 3);
          if (slitHalf > 0.05) {
            const rMinSlit = Math.max(
              S.discR + 1.5,
              Math.sqrt(Math.max(0, S.rIn * S.rIn - slitHalf * slitHalf)) - 2.0,
            );
            addAlignedStripSubpath(targetCtx, cx, cy, LOGO_GEOMETRY.slitAngleDeg, rMinSlit, rMaxCut, -slitHalf, slitHalf, false);
          }
          const clearance = STARTUP_MORPH_SEAM.bladeEdgeClearancePx;
          if (wedgeOffset > clearance + 0.05) {
            const rMinWedge = Math.max(
              S.discR + 1.5,
              Math.sqrt(Math.max(0, S.rIn * S.rIn - wedgeOffset * wedgeOffset)) - 2.0,
            );
            addAlignedStripSubpath(targetCtx, cx, cy, LOGO_GEOMETRY.bladeEndDeg, rMinWedge, rMaxCut, clearance, wedgeOffset, false);
            addAlignedStripSubpath(targetCtx, cx, cy, LOGO_GEOMETRY.bladeStartDeg, rMinWedge, rMaxCut, clearance, wedgeOffset, true);
          }
          targetCtx.clip('evenodd');
        }

        if (useUnifiedRing) {
          if (minA0 + 0.1 < maxA1) {
            const unifiedArc = {
              ...origArcs[0],
              a0: minA0,
              a1: maxA1,
              r0: S.rIn,
              r1: S.rOut,
              color: LOGO_COLORS.ringBlack,
              rc: 0,
              alpha: 1,
              hover: 0,
              val: '',
              valA: 0,
            };
            S.specC.arcs = [unifiedArc];
          } else {
            S.specC.arcs = [];
          }
          try {
            paintOverview(targetCtx, L, S);
          } finally {
            S.specC.arcs = origArcs;
          }
        } else {
          if (useAaBacking && minA0 + 0.4 < maxA1) {
            const backingAlpha = 1 - smoothstep(partM / STARTUP_MORPH_SEAM.aaBackingPartMEnd);
            if (backingAlpha > 0.003 && S.rOut - S.rIn > 1.2) {
              const P = makeProjector(S.poseC);
              targetCtx.save();
              targetCtx.globalAlpha *= backingAlpha;
              fillSector(targetCtx, P, minA0 + 0.2, maxA1 - 0.2, S.rIn + 0.5, S.rOut - 0.5, 0, LOGO_COLORS.ringBlack, 0);
              targetCtx.restore();
            }
          }
          paintOverview(targetCtx, L, S);
        }
        targetCtx.restore();
      };

      if (S.ovA > 0.003) {
        const sh = S.ovShift;
        if (S.ovA > 0.999 && sh.dx === 0 && sh.dy === 0 && sh.s === 1) {
          withOverviewPaintAdapters(ctx, S, suppressNativeConfigText, () => paintMorphOverview(ctx), pinHeader);
        } else if (fullViewportMode) {
          lctx.setTransform(1, 0, 0, 1, 0, 0);
          lctx.clearRect(0, 0, layer.width, layer.height);
          lctx.setTransform(pixelRatio, 0, 0, pixelRatio, canvasStageX * dpr, canvasStageY * dpr);
          withOverviewPaintAdapters(lctx, S, suppressNativeConfigText, () => paintMorphOverview(lctx), pinHeader);
          ctx.save();
          ctx.globalAlpha = S.ovA;
          ctx.translate(LOGICAL_W / 2 + sh.dx, LOGICAL_H / 2 + sh.dy);
          ctx.scale(sh.s, sh.s);
          ctx.translate(-LOGICAL_W / 2, -LOGICAL_H / 2);
          ctx.drawImage(layer, -canvasStageX / viewScale, -canvasStageY / viewScale, canvasW / viewScale, canvasH / viewScale);
          ctx.restore();
        } else {
          lctx.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
          lctx.clearRect(0, 0, LOGICAL_W, LOGICAL_H);
          withOverviewPaintAdapters(lctx, S, suppressNativeConfigText, () => paintMorphOverview(lctx), false);
          ctx.save();
          ctx.globalAlpha = S.ovA;
          ctx.translate(LOGICAL_W / 2 + sh.dx, LOGICAL_H / 2 + sh.dy);
          ctx.scale(sh.s, sh.s);
          ctx.translate(-LOGICAL_W / 2, -LOGICAL_H / 2);
          ctx.drawImage(layer, 0, 0, LOGICAL_W, LOGICAL_H);
          ctx.restore();
        }
      }
      if (S.filesA > 0.003) paintFilesPage(ctx, L, S);
      if (S.recA > 0.003) paintRecyclePage(ctx, L, S);

      if (chromeAlpha > 0.003) {
        ctx.save();
        ctx.globalAlpha *= chromeAlpha;
        if (pinHeader) {
          ctx.save();
          ctx.translate(headerLeftDx, headerTopDy);
          paintBrand(ctx, S);
          if (topbarLeft) {
            paintNav(ctx, L, S);
            paintSettingsButton(ctx, L, S);
          }
          ctx.restore();
          if (!topbarLeft) {
            ctx.save();
            ctx.translate(headerRightDx, headerTopDy);
            paintNav(ctx, L, S);
            ctx.restore();
          }
        } else {
          paintBrand(ctx, S);
          paintNav(ctx, L, S);
          paintSettingsButton(ctx, L, S);
        }
        ctx.restore();
      }
      if (pinHeader && headerTopDy !== 0) {
        ctx.save();
        ctx.translate(0, headerTopDy);
        paintVoice(ctx, S);
        if (S.drillOverlay) paintDrillTitle(ctx, S);
        ctx.restore();
      } else {
        paintVoice(ctx, S);
        if (S.drillOverlay) paintDrillTitle(ctx, S);
      }
      paintSpirit(ctx, S);
      paintBubbles(ctx, L, S);
      paintCursor(ctx, S);
      if (S.logoAlpha > 0.003) {
        paintLogoSplash(ctx, S.poseC.cx, S.poseC.cy, logoFrame, S.rOut / 84, S.logoAlpha);
      }
      const pillW =
        frameValues.splashCaption !== false && startup.caption
          ? resolveStartupCaptionPillWidth(startup.caption, startup.age)
          : null;
      if (frameValues.splashCaption !== false && startup.caption) {
        paintStartupCaption(ctx, S, LOGICAL_W, LOGICAL_H, startup.caption, backdropAlpha, pillW);
      }
      ctx.restore();
      return {
        L,
        S,
        frame: logoFrame,
        t0,
        backdropAlpha,
        captionPillWidth: captionPillW,
        captionPillTargetWidth: captionPillTargetW,
      };
    }

    // ---- 普通浏览器降级 replay / hold / interactive 与 Tauri 首页稳态
    resetCaptionPillState();
    clearAndPaintBackdrop(backdrop, 1);
    const frame = computeSplashFrame(time, { initialHold, sweepDuration, sweepGamma });
    const S = computeState(time, t0, L, frameValues);
    if (viewHook) viewHook(S, L);
    // 切盘锁定期间同步淡化泊位小圆环（与启动 morph chromeAlpha 同一最小扩展，纯 demo 模式 pipLocked 为假零改动）
    if (S.pipLocked && (S.heroMix || 0) < 0.5 && S.specD) {
      const pipDim = clamp01(S.pipA ?? 0.58);
      for (const arc of S.specD.arcs || []) arc.alpha = (arc.alpha ?? 1) * pipDim;
      if (S.specD.blade) S.specD.blade.alpha = (S.specD.blade.alpha ?? 1) * pipDim;
      if (S.specD.disc) S.specD.disc.alpha = (S.specD.disc.alpha ?? 1) * pipDim;
    }
    const pinHeader = fullViewportMode && (headerLeftDx !== 0 || headerRightDx !== 0 || headerTopDy !== 0);
    if (time >= t0) {
      if (S.ovA > 0.003) {
        const paintSteadyOverview = (targetCtx) => {
          paintOverview(targetCtx, L, S);
          if (S.publishMarkers) paintPublishMarkers(targetCtx, S);
          if (S.drillOverlay) paintDrillOverlay(targetCtx, L, S);
        };
        const sh = S.ovShift;
        if (S.ovA > 0.999 && sh.dx === 0 && sh.dy === 0 && sh.s === 1) {
          withOverviewPaintAdapters(ctx, S, suppressNativeConfigText, () => paintSteadyOverview(ctx), pinHeader);
        } else if (fullViewportMode) {
          lctx.setTransform(1, 0, 0, 1, 0, 0);
          lctx.clearRect(0, 0, layer.width, layer.height);
          lctx.setTransform(pixelRatio, 0, 0, pixelRatio, canvasStageX * dpr, canvasStageY * dpr);
          withOverviewPaintAdapters(lctx, S, suppressNativeConfigText, () => paintSteadyOverview(lctx), pinHeader);
          ctx.save();
          ctx.globalAlpha = S.ovA;
          ctx.translate(LOGICAL_W / 2 + sh.dx, LOGICAL_H / 2 + sh.dy);
          ctx.scale(sh.s, sh.s);
          ctx.translate(-LOGICAL_W / 2, -LOGICAL_H / 2);
          ctx.drawImage(layer, -canvasStageX / viewScale, -canvasStageY / viewScale, canvasW / viewScale, canvasH / viewScale);
          ctx.restore();
        } else {
          lctx.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
          lctx.clearRect(0, 0, LOGICAL_W, LOGICAL_H);
          withOverviewPaintAdapters(lctx, S, suppressNativeConfigText, () => paintSteadyOverview(lctx), false);
          ctx.save();
          ctx.globalAlpha = S.ovA;
          ctx.translate(LOGICAL_W / 2 + sh.dx, LOGICAL_H / 2 + sh.dy);
          ctx.scale(sh.s, sh.s);
          ctx.translate(-LOGICAL_W / 2, -LOGICAL_H / 2);
          ctx.drawImage(layer, 0, 0, LOGICAL_W, LOGICAL_H);
          ctx.restore();
        }
      }
      if (S.contentNav) {
        // F3 文件浏览页（#files-page）与 R2 回收记录页（#recycle-page）均由原生 DOM 覆盖层承载，F1 画布空态壳已退场
      } else {
        if (S.filesA > 0.003) paintFilesPage(ctx, L, S);
        if (S.recA > 0.003) paintRecyclePage(ctx, L, S);
      }
      if (pinHeader) {
        ctx.save();
        ctx.translate(headerLeftDx, headerTopDy);
        paintBrand(ctx, S);
        if (topbarLeft) {
          paintNav(ctx, L, S);
          paintNavFocusRing(ctx, L, S);
          paintSettingsButton(ctx, L, S);
        }
        ctx.restore();
      } else {
        paintBrand(ctx, S);
        if (topbarLeft) {
          paintNav(ctx, L, S);
          paintNavFocusRing(ctx, L, S);
          paintSettingsButton(ctx, L, S);
        }
      }
      if (!S.contentNav || S.ovA > 0.003) {
        const fadeOvExtras = Boolean(S.contentNav && S.ovA < 0.999);
        if (fadeOvExtras) {
          ctx.save();
          ctx.globalAlpha *= S.ovA;
        }
        if (pinHeader && headerTopDy !== 0) {
          ctx.save();
          ctx.translate(0, headerTopDy);
          paintVoice(ctx, S);
          if (S.drillOverlay) paintDrillTitle(ctx, S);
          ctx.restore();
        } else {
          paintVoice(ctx, S);
          if (S.drillOverlay) paintDrillTitle(ctx, S);
        }
        if (fadeOvExtras) ctx.restore();
      }
      if (!topbarLeft) {
        if (pinHeader) {
          ctx.save();
          ctx.translate(headerRightDx, headerTopDy);
          paintNav(ctx, L, S);
          paintNavFocusRing(ctx, L, S);
          ctx.restore();
        } else {
          paintNav(ctx, L, S);
          paintNavFocusRing(ctx, L, S);
        }
      }
      if (!S.contentNav || S.ovA > 0.003) {
        const fadeOvExtras = Boolean(S.contentNav && S.ovA < 0.999);
        if (fadeOvExtras) {
          ctx.save();
          ctx.globalAlpha *= S.ovA;
        }
        paintSpirit(ctx, S);
        paintBubbles(ctx, L, S);
        if (fadeOvExtras) ctx.restore();
      }
      paintCursor(ctx, S);
      if (S.logoAlpha > 0.003) {
        paintLogoSplash(ctx, S.poseC.cx, S.poseC.cy, frame, S.rOut / 84, S.logoAlpha);
      }
    } else {
      paintLogoSplash(ctx, LOGICAL_W / 2, LOGICAL_H / 2, frame, logoScale, 1);
    }
    if (frameValues.splashCaption !== false) paintSplashCaption(ctx, S, frame, LOGICAL_W, LOGICAL_H);
    if (typeof overlayPainter === 'function') {
      overlayPainter(ctx, {
        L,
        S,
        metrics: getMetrics(),
        applyStageTransform,
      });
    }
    ctx.restore();

    return { L, S, frame, t0, backdropAlpha: 1 };
  }

  function toLogical(clientX, clientY) {
    const rect = (fullViewportMode && viewport ? viewport : canvas).getBoundingClientRect();
    if (!rect.width || !rect.height || viewScale <= 0) return { x: 0, y: 0 };
    if (fullViewportMode) {
      return {
        x: (clientX - rect.left - stageX) / viewScale,
        y: (clientY - rect.top - stageY) / viewScale,
      };
    }
    return {
      x: ((clientX - rect.left) * LOGICAL_W) / rect.width,
      y: ((clientY - rect.top) * LOGICAL_H) / rect.height,
    };
  }

  function getMetrics() {
    return {
      fullViewportMode,
      topbarLeft,
      vpW,
      vpH,
      canvasW,
      canvasH,
      stageX,
      stageY,
      stageW,
      stageH,
      headerTopY,
      headerLeftDx,
      headerRightDx,
      headerTopDy,
      viewScale,
      dpr,
      pixelRatio,
      backdropAlpha: lastBackdropAlpha,
    };
  }

  function getLayout() {
    return L;
  }

  function invalidateLayout() {
    L = null;
    layoutBrand = null;
  }

  // 在首帧提交前使用真实的画布和布局完成首次光栅化。之后在同一任务内清空并画 Logo。
  function warmOverviewPipeline(frameValues = values, viewHook = null) {
    const t0 = (frameValues.initialHold ?? 0.16) + (frameValues.sweepDuration ?? 2);
    if (!L || L.topbarLeft !== topbarLeft) {
      layoutBrand = frameValues.brandName || '大扫货';
      L = buildLayout(ctx, LOGICAL_W, LOGICAL_H, layoutBrand, { topbarLeft });
    }
    ctx.save();
    clearAndPaintBackdrop(frameValues.backdrop ?? 'ceramic', 0.5);
    // Sample both a partial and the settled ring (sectors, drop shadows and labels).
    const partial = computeState(t0 + 0.14, t0, L, frameValues);
    if (viewHook) viewHook(partial, L);
    paintOverview(ctx, L, partial);
    const S = computeState(t0 + 1.1, t0, L, frameValues);
    if (viewHook) viewHook(S, L);
    paintOverview(ctx, L, S);
    paintBrand(ctx, S);
    paintNav(ctx, L, S);
    paintSettingsButton(ctx, L, S);
    paintBubbles(ctx, L, S);
    // 强制提交，否则紧接的首帧 clearRect 会让 WebView2 丢弃这次预绘。
    ctx.getImageData(0, 0, 1, 1);
    ctx.restore();
  }

  return {
    prepareFrame,
    resize,
    syncViewportSizeIfNeeded,
    warmOverviewPipeline,
    toLogical,
    getMetrics,
    getLayout,
    invalidateLayout,
  };
}
