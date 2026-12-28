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
  LOGO_COLORS, LOGO_GEOMETRY,
  computeSplashFrame, paintLogoSplash,
} from './demo/logoSplash.js';
import { D2R, E, clamp01, clearShadow, fillRR, lerp, mix, mixRgba, rgba, seg, setShadow, strokeRR, text } from './demo/kit.js';
import { buildLayout, PIP } from './demo/layout.js';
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
 * 启动下方真实扫描字幕：
 * - 透明启动期附着紧贴两行字的柔和半透胶囊（非整窗底色），确保在任意深浅桌面壁纸上清晰可读；
 * - 随展开阶段 backdropAlpha 渐显，胶囊底色柔和淡出融入暖白页面；
 * - 扫圈未满前绝不显示矛盾的「扫描完成」。
 */
function paintStartupCaption(ctx, S, W, H, cap, backdropAlpha = 1) {
  const a = cap.alpha;
  if (a <= 0.003) return;
  const y = H / 2 + 101.3 * S.logoScale + 44;
  const d = cap.doneMix;

  ctx.save();
  ctx.globalAlpha *= Math.min(1, a);

  const pillBacking = clamp01(1 - backdropAlpha);
  if (pillBacking > 0.01) {
    ctx.save();
    ctx.font = '600 13.5px "Segoe UI", "Microsoft YaHei UI", "Microsoft YaHei", system-ui, sans-serif';
    const w1 = ctx.measureText(cap.line1 || '').width;
    ctx.font = '400 12px "Segoe UI", "Microsoft YaHei UI", "Microsoft YaHei", system-ui, sans-serif';
    const w2 = ctx.measureText(cap.line2 || '').width;
    const pw = Math.min(340, Math.max(186, Math.ceil(Math.max(w1, w2)) + 34));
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
  let lastIsTauriHome = false;
  // 在固定表面只栅格化一次渐变，避免淡入首帧与全不透明首帧重新走不同的 GPU 路径。
  const ceramic = document.createElement('canvas');
  ceramic.width = 0;
  let ceramicKey = '';
  let lastBackdropAlpha = 1;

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
      lastIsTauriHome = false;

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

    const isTauriHome =
      typeof document !== 'undefined' &&
      document.body &&
      document.body.dataset.tauri === '1' &&
      document.body.dataset.startupStage === 'home';
    lastIsTauriHome = isTauriHome;

    // 顶部最高视觉元素：品牌 Logo 顶边 y≈38（左置顶栏）或原导航顶边 y≈37；Tauri 首页模式确保避让顶部 26px 无边框标题栏（>=27px）
    const topChromeLogicalY = topbarLeft ? 38 : 37;
    const rawScale = Math.min(vpW / LOGICAL_W, vpH / LOGICAL_H);
    headerTopY = 0;
    if (isTauriHome && topChromeLogicalY * rawScale < 27) {
      headerTopY = Math.ceil(27 - topChromeLogicalY * rawScale);
    }
    const availH = Math.max(1, vpH - headerTopY);
    viewScale = Math.min(vpW / LOGICAL_W, availH / LOGICAL_H);
    if (isTauriHome && headerTopY + topChromeLogicalY * viewScale < 27) {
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

  // 每帧绘制前零回流同步视口尺寸/DPR/首页态：在 Win32 连续拖拽拉伸时杜绝 rAF 抢先于 ResizeObserver 绘制旧尺寸拉伸帧。
  function syncViewportSizeIfNeeded() {
    if (!fullViewportMode || !viewport || forceScale != null) return false;
    const nextW = Math.max(1, Math.round(window.innerWidth || viewport.clientWidth || HOME_WINDOW_W));
    const nextH = Math.max(1, Math.round(window.innerHeight || viewport.clientHeight || HOME_WINDOW_H));
    const nextDpr = forceDpr != null ? forceDpr : Math.max(1, window.devicePixelRatio || 1);
    const nextTauriHome =
      typeof document !== 'undefined' &&
      document.body &&
      document.body.dataset.tauri === '1' &&
      document.body.dataset.startupStage === 'home';
    if (nextW === vpW && nextH === vpH && nextDpr === dpr && nextTauriHome === lastIsTauriHome) {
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
      paintLogoSplash(ctx, LOGICAL_W / 2, LOGICAL_H / 2, frame, logoScale, 1);
      if (frameValues.splashCaption !== false && startup.caption) {
        paintStartupCaption(ctx, S, LOGICAL_W, LOGICAL_H, startup.caption, backdropAlpha);
      }
      ctx.restore();
      return { L, S, frame, t0, backdropAlpha };
    }

    // ---- Tauri 启动 morph 交接阶段：固定画布内背景透明→暖白同步淡入，Logo 原位放大成环
    if (startup) {
      const backdropAlpha = E.inOutCubic(seg(startup.open ?? 0, 0.04, 0.62));
      clearAndPaintBackdrop(backdrop, backdropAlpha);
      const morphTime = Math.max(t0, startup.morphTime ?? time);
      const frame = computeSplashFrame(morphTime, { initialHold, sweepDuration, sweepGamma });
      const logoFrame = startup.exitFrame || frame;
      const S = computeState(morphTime, t0, L, frameValues);
      if (viewHook) viewHook(S, L);
      // The small secondary disk used to be outside the native window during the fade.
      // Keep it with the navigation until the background has settled.
      const chromeAlpha = E.outCubic(seg(startup.open ?? 0, 0.68, 0.96));
      S.pipA *= chromeAlpha;
      for (const arc of S.specD.arcs) arc.alpha = (arc.alpha ?? 1) * chromeAlpha;
      if (S.specD.blade) S.specD.blade.alpha *= chromeAlpha;
      if (S.specD.disc) S.specD.disc.alpha *= chromeAlpha;

      if (S.ovA > 0.003) {
        const sh = S.ovShift;
        if (S.ovA > 0.999 && sh.dx === 0 && sh.dy === 0 && sh.s === 1) {
          withOverviewPaintAdapters(ctx, S, suppressNativeConfigText, () => paintOverview(ctx, L, S), false);
        } else if (fullViewportMode) {
          lctx.setTransform(1, 0, 0, 1, 0, 0);
          lctx.clearRect(0, 0, layer.width, layer.height);
          lctx.setTransform(pixelRatio, 0, 0, pixelRatio, canvasStageX * dpr, canvasStageY * dpr);
          withOverviewPaintAdapters(lctx, S, suppressNativeConfigText, () => paintOverview(lctx, L, S), false);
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
          withOverviewPaintAdapters(lctx, S, suppressNativeConfigText, () => paintOverview(lctx, L, S), false);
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
        paintBrand(ctx, S);
        paintNav(ctx, L, S);
        paintSettingsButton(ctx, L, S);
        ctx.restore();
      }
      paintVoice(ctx, S);
      paintSpirit(ctx, S);
      paintBubbles(ctx, L, S);
      paintCursor(ctx, S);
      if (S.logoAlpha > 0.003) {
        paintLogoSplash(ctx, S.poseC.cx, S.poseC.cy, logoFrame, S.rOut / 84, S.logoAlpha);
      }
      if (frameValues.splashCaption !== false && startup.caption) {
        paintStartupCaption(ctx, S, LOGICAL_W, LOGICAL_H, startup.caption, backdropAlpha);
      }
      ctx.restore();
      return { L, S, frame: logoFrame, t0, backdropAlpha };
    }

    // ---- 普通浏览器降级 replay / hold / interactive 与 Tauri 首页稳态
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
        const sh = S.ovShift;
        if (S.ovA > 0.999 && sh.dx === 0 && sh.dy === 0 && sh.s === 1) {
          withOverviewPaintAdapters(ctx, S, suppressNativeConfigText, () => paintOverview(ctx, L, S), pinHeader);
        } else if (fullViewportMode) {
          lctx.setTransform(1, 0, 0, 1, 0, 0);
          lctx.clearRect(0, 0, layer.width, layer.height);
          lctx.setTransform(pixelRatio, 0, 0, pixelRatio, canvasStageX * dpr, canvasStageY * dpr);
          withOverviewPaintAdapters(lctx, S, suppressNativeConfigText, () => paintOverview(lctx, L, S), pinHeader);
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
          withOverviewPaintAdapters(lctx, S, suppressNativeConfigText, () => paintOverview(lctx, L, S), false);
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
      if (pinHeader) {
        ctx.save();
        ctx.translate(headerLeftDx, headerTopDy);
        paintBrand(ctx, S);
        if (topbarLeft) {
          paintNav(ctx, L, S);
          paintSettingsButton(ctx, L, S);
        }
        ctx.restore();
      } else {
        paintBrand(ctx, S);
        if (topbarLeft) {
          paintNav(ctx, L, S);
          paintSettingsButton(ctx, L, S);
        }
      }
      if (pinHeader && headerTopDy !== 0) {
        ctx.save();
        ctx.translate(0, headerTopDy);
        paintVoice(ctx, S);
        ctx.restore();
      } else {
        paintVoice(ctx, S);
      }
      if (!topbarLeft) {
        if (pinHeader) {
          ctx.save();
          ctx.translate(headerRightDx, headerTopDy);
          paintNav(ctx, L, S);
          ctx.restore();
        } else {
          paintNav(ctx, L, S);
        }
      }
      paintSpirit(ctx, S);
      paintBubbles(ctx, L, S);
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
