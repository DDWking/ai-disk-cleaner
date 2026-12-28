// 灵核（橙色拨片）旁边的对话气泡：七态状态 → 内容、跟随位置与动作按钮矩形。
// 纯函数、与渲染顺序无关：同一时刻 t 永远得到同一组矩形，光标剧本与绘制共用同一函数。

import { FOLDER_TOTAL, TL } from './data.js';

const clamp01 = (v) => (v < 0 ? 0 : v > 1 ? 1 : v);
const lerp = (a, b, u) => a + (b - a) * u;
function seg(t, a, b) {
  if (b <= a) return t >= b ? 1 : 0;
  return clamp01((t - a) / (b - a));
}
const E = {
  outCubic: (t) => 1 - Math.pow(1 - t, 3),
  inOutCubic: (t) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2),
};
function spring(t, t0, freq = 2.6, damp = 7) {
  const u = t - t0;
  if (u <= 0) return 0;
  return 1 - Math.exp(-damp * u) * Math.cos(2 * Math.PI * freq * u);
}
function bounce(t, t0, freq = 3.2, damp = 8) {
  const u = t - t0;
  return u <= 0 ? 0 : Math.exp(-damp * u) * Math.sin(2 * Math.PI * freq * u);
}
function win01(t, a, b, fin = 0.2, fout = 0.2) {
  return Math.min(seg(t, a, a + fin), 1 - seg(t, b - fout, b));
}
const D2R = Math.PI / 180;
const TAU = Math.PI * 2;

const VIEW = { x0: 24, y0: 38, x1: 1256, y1: 760 };
const RING_CX = 640;
const RING_CY = 408;

// #16 移动阶段固定气泡锚点：AI running 与重扫 running 的进度气泡钉在右上口袋全程不动，
// 只原地更新文字（拨片照旧绕环扫扇区）。选 (900,176)：与确认气泡同侧的空口袋，
// 避开环心数字（disc r116）、扇区标签（「其他」y≈294、「缓存与残留」y≈455）、
// 顶部导航/D: 卡（y<120）与底部固定「暂停/停止」条（y706）；拨片尖端轨迹（r≈252）
// 与气泡左缘最小间距约 45px。静止阶段气泡（paused/incomplete 等）仍贴拨片，不走此锚点。
const FIXED_ANCHOR = { x: 900, y: 176 };
function isFixedBubble(kind) {
  return kind === 'running' || kind === 'rescanRunning';
}

// 预计算的极坐标外轨道半径剖面（0.5° 步长，绕圆心外侧平滑绕过标签/圆环的闭合曲线）
const POLAR_R = [
  418,437,453,463,469,473,476,478,479,480,479,477,473,465,453,439,423,409,400,394,391,388,386,385,383,382,380,379,378,377,375,374,372,371,369,367,366,364,362,360,358,356,353,351,349,346,344,341,339,336,334,331,329,326,324,322,320,319,319,319,318,318,318,319,319,319,320,321,322,321,320,318,316,315,313,312,311,309,308,307,306,305,304,304,303,303,302,302,302,302,302,302,302,302,302,303,303,304,304,305,306,307,308,309,311,312,314,315,317,319,321,323,325,328,330,333,335,336,339,344,348,351,355,359,363,367,372,376,382,386,391,394,396,396,393,389,384,379,374,370,367,366,366,367,368,369,370,371,373,374,375,377,378,379,380,381,382,383,384,384,385,385,386,386,386,386,387,387,387,387,387,387,388,388,389,391,394,399,410,422,431,435,438,440,441,442,443,444,444,444,443,441,437,429,416,405,398,394,391,389,387,386,385,384,382,381,380,379,378,376,375,374,372,371,369,367,366,364,362,360,358,356,354,352,350,348,347,346,346,347,351,355,360,366,370,371,370,368,365,362,359,356,353,350,347,344,341,339,336,334,332,330,328,326,325,323,322,320,319,319,318,318,318,317,317,316,316,316,316,316,316,316,316,316,316,316,317,317,318,318,318,319,319,320,322,323,325,326,328,330,332,333,335,337,340,342,343,344,344,341,336,331,327,324,323,324,325,327,329,331,334,336,339,341,343,345,347,350,353,356,358,360,362,364,366,368,369,371,373,375,377,379,382,385,389,395,404,414,425,433,438,440,439,438,437,435,433,431,428,425,421,416,407,397,391,390,390,392,396,404
];

function polarRadius(deg) {
  const n = POLAR_R.length;
  const f = (((deg % 360) + 360) % 360) / 360 * n;
  const i1 = Math.floor(f) % n, u = f - Math.floor(f);
  const i0 = (i1 + n - 1) % n, i2 = (i1 + 1) % n, i3 = (i1 + 2) % n;
  const p0 = POLAR_R[i0], p1 = POLAR_R[i1], p2 = POLAR_R[i2], p3 = POLAR_R[i3];
  return 0.5 * (2 * p1 + (-p0 + p2) * u + (2 * p0 - 5 * p1 + 4 * p2 - p3) * u * u + (-p0 + 3 * p1 - 3 * p2 + p3) * u * u * u);
}

function trackPoint(angDeg, rcy, extraR = 0) {
  const r = polarRadius(angDeg) + extraR;
  return [RING_CX + r * Math.cos(angDeg * D2R), rcy + r * Math.sin(angDeg * D2R)];
}

// ---------------------------------------------------------------- 内容（拨片第一人称）

function bubbleSpec(kind, ai, L, rescan = null) {
  const pct = Math.round(ai.progress * 100);
  const gb = (ai.progress * FOLDER_TOTAL).toFixed(1);
  const S = L.aiBub;
  if (kind === 'unconfigured') {
    const bw = S.btnW.go;
    const w = S.sizes.unconfigured.w, h = 64;
    return {
      w, h, icon: { type: 'sparkle', dx: 22, dy: 32, s: 17, colorRole: 'accent' },
      lines: [
        { s: '我还没配模型，点我配置', dx: 38, dy: 23, size: 13.5, weight: 600, colorRole: 'ink' },
        { s: '配好我就能帮你看整盘', dx: 38, dy: 44, size: 11.5, weight: 400, colorRole: 'ink3' },
      ],
      buttons: [{ key: 'go', label: '去配置', style: 'ink', icon: null, disabled: false, dw: bw, dh: 32, right: 14, dyC: 32 }],
      tone: 'accentSoft', pulse: ai.nudgePulse || 0,
    };
  }
  if (kind === 'ready') {
    const w = S.sizes.ready.w, h = 88;
    return {
      w, h, icon: { type: 'sparkle', dx: 22, dy: 23, s: 16, colorRole: 'accent' },
      lines: [{ s: '配好啦，点我就开始', dx: 36, dy: 23, size: 13.5, weight: 600, colorRole: 'ink' }],
      buttons: [{ key: 'start', label: '开始 AI 分析', style: 'primaryBtn', icon: 'sparkle', disabled: false, dx: 14, dy: 42, dw: w - 28, dh: 32, btnSize: 13, radius: 10 }],
      tone: 'accent', pulse: ai.readyPulse || 0,
    };
  }
  if (kind === 'confirming') {
    const w = S.sizes.confirming.w, h = 158;
    const okW = S.btnW.confirmOk, canW = 76, gap = 10, padR = 18;
    const canX = w - padR - canW - gap - okW;
    return {
      w, h, icon: { type: 'sparkle', dx: 28, dy: 24, s: 14, colorRole: 'accent', circle: true },
      lines: [
        { s: '我想分析整个磁盘，可以吗？', dx: 48, dy: 24, size: 14.5, weight: 700, colorRole: 'ink' },
        { s: '范围锁定：C: 当前文件夹 762 GB · 5 类', dx: 18, dy: 50, size: 12, weight: 600, colorRole: 'ink2' },
        { s: '只发脱敏线索 · 不自动勾选 · 结果只是建议', dx: 18, dy: 72, size: 12, weight: 400, colorRole: 'ink2' },
        { s: '确认前不建索引，也不发送任何请求', dx: 38, dy: 95, size: 11.5, weight: 600, colorRole: 'ok' },
      ],
      lockIcon: { dx: 24, dy: 95, s: 13, colorRole: 'ok' },
      buttons: [
        { key: 'cancelConfirm', label: '取消', style: 'outlineBtn', icon: null, disabled: false, dx: canX, dy: 110, dw: canW, dh: 32, btnSize: 13, radius: 10 },
        { key: 'confirmOk', label: '确认分析整个磁盘', style: 'primaryBtn', icon: null, disabled: false, dx: canX + canW + gap, dy: 110, dw: okW, dh: 32, btnSize: 13, radius: 10 },
      ],
      tone: 'accentSoft', pulse: 0,
    };
  }
  if (kind === 'running') {
    // #10：拨片移动中的「暂停」固定在底部，气泡只报进度/对话，不带按钮
    // #16：running 气泡位置固定在 FIXED_ANCHOR（computeAiBubble 直接返回锚点），不再跟随拨片绕环
    const w = S.sizes.running.w, h = 64;
    const n = Math.max(1, Math.min(5, (ai.batchIdx ?? 0) + 1));
    return {
      w, h, icon: { type: 'sparkle', dx: 20, dy: 32, s: 15, colorRole: 'accent' },
      lines: [
        { s: `第 ${n} / 5 批 · ${ai.batch.name}`, dx: 32, dy: 22, size: 13, weight: 600, colorRole: 'ink' },
        { s: `已识别 ${gb} / 762 GB · ${pct}%`, dx: 32, dy: 43, size: 11.5, weight: 500, colorRole: 'ink2' },
      ],
      buttons: [],
      tone: 'normal', pulse: 0,
    };
  }
  if (kind === 'paused') {
    const rw = S.btnW.resume, cw = S.btnW.cancel, w = S.sizes.paused.w, h = 98;
    const rx = 32;
    return {
      w, h, icon: { type: 'pause', dx: 20, dy: 23, s: 14, colorRole: 'ink2' },
      lines: [
        { s: `已暂停 · ${pct}% · 不会发布建议`, dx: 32, dy: 23, size: 13, weight: 600, colorRole: 'ink' },
        { s: '我先停在这，你说了算', dx: 32, dy: 43, size: 11.5, weight: 400, colorRole: 'ink3' },
      ],
      buttons: [
        { key: 'resume', label: '继续', style: 'ink', icon: 'play', disabled: false, dx: rx, dy: 56, dw: rw, dh: 28 },
        { key: 'cancel', label: '取消', style: 'line', icon: 'close', disabled: false, dx: rx + rw + 10, dy: 56, dw: cw, dh: 28 },
      ],
      tone: 'normal', pulse: 0,
    };
  }
  if (kind === 'incomplete') {
    const rW = S.btnW.retry, cW = S.btnW.continue, reW = S.btnW.reidentify;
    const w = S.sizes.incomplete.w, h = 98;
    const rowW = rW + 8 + cW + 8 + reW;
    const x0 = Math.round((w - rowW) / 2);
    return {
      w, h, icon: { type: 'bang', dx: 20, dy: 23, s: 15, colorRole: 'warn' },
      lines: [
        { s: '1 项失败 · 不完整我不发布', dx: 34, dy: 23, size: 13, weight: 600, colorRole: 'ink' },
        { s: '范围没认全，补齐再发布建议', dx: 34, dy: 43, size: 11.5, weight: 400, colorRole: 'ink3' },
      ],
      buttons: [
        { key: 'retry', label: '重试失败项', style: 'primaryPill', icon: 'undo', disabled: false, btnSize: 12, dx: x0, dy: 56, dw: rW, dh: 28 },
        { key: 'continue', label: '继续未开始项', style: 'disabled', icon: 'play', disabled: true, btnSize: 12, dx: x0 + rW + 8, dy: 56, dw: cW, dh: 28 },
        { key: 'reidentify', label: '重新识别', style: 'line', icon: 'sparkle', disabled: false, btnSize: 12, dx: x0 + rW + 8 + cW + 8, dy: 56, dw: reW, dh: 28 },
      ],
      tone: 'warn', pulse: 0,
    };
  }
  if (kind === 'retrying') {
    const w = S.sizes.retrying.w, h = 62;
    return {
      w, h, icon: { type: 'undo', dx: 20, dy: 32, s: 15, colorRole: 'accent' },
      lines: [
        { s: '我去补失败那一项…', dx: 34, dy: 22, size: 13, weight: 600, colorRole: 'ink' },
        { s: `补齐前不发布 · ${gb} / 762 GB`, dx: 34, dy: 43, size: 11.5, weight: 500, colorRole: 'ink2' },
      ],
      buttons: [],
      tone: 'accentSoft', pulse: 0,
    };
  }
  if (kind === 'done') {
    const w = S.sizes.done.w, h = 62;
    return {
      w, h, icon: { type: 'check', dx: 20, dy: 32, s: 15, colorRole: 'ok' },
      lines: [
        { s: '补齐啦，全部看完整了', dx: 34, dy: 22, size: 13, weight: 600, colorRole: 'ink' },
        { s: '正在把建议递给你…', dx: 34, dy: 43, size: 11.5, weight: 400, colorRole: 'ink3' },
      ],
      buttons: [],
      tone: 'accentSoft', pulse: 0,
    };
  }
  if (kind === 'rescanAsk') {
    // #9 停靠位询问：第一人称短句 + 明确的「重新扫描」四字主按钮（唯一重扫入口）
    const w = S.sizes.rescanAsk.w, h = S.sizes.rescanAsk.h;
    return {
      w, h, icon: { type: 'refresh', dx: 22, dy: 23, s: 15, colorRole: 'accent' },
      lines: [{ s: '要我再扫一遍吗？', dx: 38, dy: 23, size: 13.5, weight: 600, colorRole: 'ink' }],
      buttons: [{ key: 'rescan1', label: '重新扫描', style: 'primaryBtn', icon: 'refresh', disabled: false, dx: 14, dy: 42, dw: w - 28, dh: 32, btnSize: 13, radius: 10 }],
      tone: 'accent', pulse: rescan && rescan.askPulse !== undefined ? rescan.askPulse : 0.5,
    };
  }
  if (kind === 'rescanRunning') {
    // #10：重扫气泡只显示扇区与已访问计数；「停止」固定在底部
    // #16：与 AI running 共用同一固定锚点 FIXED_ANCHOR，原地更新计数，不跟随拨片
    const w = S.sizes.rescanRunning.w, h = S.sizes.rescanRunning.h;
    const cnt = String(rescan ? rescan.count : 0).replace(/\B(?=(\d{3})+(?!\d))/g, ',');
    const secName = (rescan && rescan.sectorName) || '缓存与残留';
    return {
      w, h, icon: { type: 'refresh', dx: 20, dy: 32, s: 15, colorRole: 'accent' },
      lines: [
        { s: `我在重扫 · ${secName}`, dx: 32, dy: 22, size: 13, weight: 600, colorRole: 'ink' },
        { s: `已访问 ${cnt} 项`, dx: 32, dy: 44, size: 12, weight: 600, colorRole: 'ink' },
      ],
      buttons: [],
      tone: 'normal', pulse: 0,
    };
  }
  if (kind === 'rescanStopped') {
    const w = S.sizes.rescanStopped.w, h = S.sizes.rescanStopped.h;
    return {
      w, h, icon: { type: 'stop', dx: 22, dy: 23, s: 13, colorRole: 'ink2' },
      lines: [{ s: `我先停啦，还是上次的 ${FOLDER_TOTAL} GB`, dx: 36, dy: 23, size: 13, weight: 600, colorRole: 'ink' }],
      buttons: [{ key: 'rescan2', label: '重新扫描', style: 'primaryBtn', icon: 'refresh', disabled: false, dx: 14, dy: 42, dw: w - 28, dh: 32, btnSize: 13, radius: 10 }],
      tone: 'accentSoft', pulse: 0.25,
    };
  }
  // published
  const w = S.sizes.published.w, h = 64;
  return {
    w, h, icon: { type: 'check', dx: 21, dy: 32, s: 16, colorRole: 'ok' },
    lines: [
      { s: '看完了：5项可清，1项要护住', dx: 38, dy: 22, size: 13.5, weight: 600, colorRole: 'ink' },
      { s: '默认 0 项勾选，点扇区听我细说', dx: 38, dy: 44, size: 11.5, weight: 400, colorRole: 'ink2' },
    ],
    buttons: [],
    tone: 'accent', pulse: 0,
  };
}

// 固定停靠态的舒适停靠位（拨片在右上停靠角时，气泡紧贴右侧上方口袋）
function pocketFor(kind, w, h) {
  void h;
  if (kind === 'unconfigured') return [Math.min(858, 1246 - w), 200];
  if (kind === 'ready') return [Math.min(866, 1246 - w), 186];
  if (kind === 'confirming') return [Math.min(860, 1246 - w), 124];
  if (kind === 'incomplete') return [Math.min(906, 1246 - w), 328];
  if (kind === 'done') return [Math.min(906, 1246 - w), 326];
  if (kind === 'published') return [Math.min(906, 1246 - w), 326];
  return null;
}

// ---------------------------------------------------------------- 避障几何

function rectOverlapArea(x, y, w, h, r) {
  const ox = Math.min(x + w, r.x + r.w) - Math.max(x, r.x);
  if (ox <= 0) return 0;
  const oy = Math.min(y + h, r.y + r.h) - Math.max(y, r.y);
  return oy > 0 ? ox * oy : 0;
}

function tailAttach(x, y, w, h, tx, ty) {
  // 点在矩形边界上的最近投影（凸多边形边界投影连续，尖角处两边共享角点）
  if (tx < x) return [x, Math.max(y, Math.min(y + h, ty))];
  if (tx > x + w) return [x + w, Math.max(y, Math.min(y + h, ty))];
  if (ty < y) return [Math.max(x, Math.min(x + w, tx)), y];
  if (ty > y + h) return [Math.max(x, Math.min(x + w, tx)), y + h];
  const dL = tx - x, dR = x + w - tx, dT = ty - y, dB = y + h - ty;
  const m = Math.min(dL, dR, dT, dB);
  if (m === dL) return [x, ty];
  if (m === dR) return [x + w, ty];
  if (m === dT) return [tx, y];
  return [tx, y + h];
}

function tailBasePts(x, y, w, h, ax, ay) {
  const horizontalEdge = ax <= x + 0.01 || ax >= x + w - 0.01;
  if (horizontalEdge) {
    return [[ax, Math.max(y + 14, ay - 7)], [ax, Math.min(y + h - 14, ay + 7)]];
  }
  return [[Math.max(x + 14, ax - 7), ay], [Math.min(x + w - 14, ax + 7), ay]];
}

function segHitsRect(x1, y1, x2, y2, r) {
  for (let i = 1; i < 10; i++) {
    const u = i / 10;
    const px = x1 + (x2 - x1) * u, py = y1 + (y2 - y1) * u;
    if (px > r.x + 1.5 && px < r.x + r.w - 1.5 && py > r.y + 1.5 && py < r.y + r.h - 1.5) return true;
  }
  return false;
}

function basePen(x, y, w, h, circles, rects) {
  let m = 0;
  m += Math.max(0, VIEW.x0 - x) + Math.max(0, x + w - VIEW.x1) + Math.max(0, VIEW.y0 - y) + Math.max(0, y + h - VIEW.y1);
  for (const c of circles) {
    const px = Math.max(x, Math.min(c.cx, x + w)), py = Math.max(y, Math.min(c.cy, y + h));
    const d = Math.hypot(px - c.cx, py - c.cy);
    if (d < c.r) {
      const p = c.r - d;
      m += (p * 2 + p * p * 0.2 + 0.5) * 4;
    }
  }
  for (const r of rects) {
    const a = rectOverlapArea(x, y, w, h, r);
    if (a > 0) m += a + 20;
  }
  return m;
}

function totalScore(x, y, w, h, circles, rects, textRects, tipx, tipy, x0, y0) {
  const vx = Math.max(VIEW.x0, Math.min(VIEW.x1 - w, x));
  const vy = Math.max(VIEW.y0, Math.min(VIEW.y1 - h, y));
  const bp = basePen(vx, vy, w, h, circles, rects);
  const [ax, ay] = tailAttach(vx, vy, w, h, tipx, tipy);
  const bp2 = tailBasePts(vx, vy, w, h, ax, ay);
  const bx0 = (bp2[0][0] + bp2[1][0]) / 2, by0 = (bp2[0][1] + bp2[1][1]) / 2;
  let cross = 0;
  for (const r of textRects) if (segHitsRect(bx0, by0, tipx, tipy, r)) { cross = 1; break; }
  // 尾巴落入盒内的额外惩罚（保证尖角在盒外）
  let inside = 0;
  if (tipx > vx + 1 && tipx < vx + w - 1 && tipy > vy + 1 && tipy < vy + h - 1) inside = 500;
  return { x: vx, y: vy, cost: bp * 1e6 + inside * 1e6 + cross * 2e6 + Math.hypot(vx - x0, vy - y0), bp };
}

function hasTailIssue(x, y, w, h, textRects, tipx, tipy) {
  if (tipx > x + 1 && tipx < x + w - 1 && tipy > y + 1 && tipy < y + h - 1) return true;
  const [ax, ay] = tailAttach(x, y, w, h, tipx, tipy);
  const bp2 = tailBasePts(x, y, w, h, ax, ay);
  const bx0 = (bp2[0][0] + bp2[1][0]) / 2, by0 = (bp2[0][1] + bp2[1][1]) / 2;
  for (const r of textRects) if (segHitsRect(bx0, by0, tipx, tipy, r)) return true;
  return false;
}

function solveFromTrack(x0, y0, w, h, circles, rects, textRects, tipx, tipy) {
  const clampV = (x, y) => [
    Math.max(VIEW.x0, Math.min(VIEW.x1 - w, x)),
    Math.max(VIEW.y0, Math.min(VIEW.y1 - h, y)),
  ];
  let [x, y] = clampV(x0, y0);
  let best = totalScore(x, y, w, h, circles, rects, textRects, tipx, tipy, x0, y0);
  for (let it = 0; it < 14; it++) {
    if (best.bp <= 0.001 && !hasTailIssue(x, y, w, h, textRects, tipx, tipy)) return [x, y];
    let candBest = [x, y], candCost = best.cost, candBp = best.bp;
    const consider = (cx, cy) => {
      const r = totalScore(cx, cy, w, h, circles, rects, textRects, tipx, tipy, x0, y0);
      if (r.cost < candCost - 1e-6) { candCost = r.cost; candBest = [r.x, r.y]; candBp = r.bp; }
    };
    for (const c of circles) {
      const px = Math.max(x, Math.min(c.cx, x + w)), py = Math.max(y, Math.min(c.cy, y + h));
      let dx = px - c.cx, dy = py - c.cy, d = Math.hypot(dx, dy);
      if (d < c.r) {
        if (d < 1e-3) { dx = x + w / 2 - c.cx; dy = y + h / 2 - c.cy; d = Math.hypot(dx, dy) || 1; }
        const push = c.r - d + 0.6;
        consider(x + (dx / d) * push, y + (dy / d) * push);
        consider(c.cx + c.r, y); consider(c.cx - c.r - w, y);
        consider(x, c.cy + c.r); consider(x, c.cy - c.r - h);
      }
    }
    // 非重叠但尾巴跨文字/尖端在盒内时，沿多方向微调脱离
    if (best.bp <= 0.001) {
      for (const step of [20, 44, 80]) {
        consider(x + step, y); consider(x - step, y); consider(x, y + step); consider(x, y - step);
        consider(x + step, y - step); consider(x - step, y - step); consider(x + step, y + step); consider(x - step, y + step);
      }
    }
    for (const r of rects) {
      if (rectOverlapArea(x, y, w, h, r) <= 0) continue;
      consider(r.x + r.w, y); consider(r.x - w, y);
      consider(x, r.y + r.h); consider(x, r.y - h);
    }
    if (candBest[0] === x && candBest[1] === y) break;
    [x, y] = candBest;
    best = { cost: candCost, bp: candBp };
  }
  return clampV(x, y);
}

// 有界局部推移：只在重叠时沿法线小步推出，位移封顶，绝不跳到远处口袋（保持轨迹连续）
function nudgeLocal(x0, y0, w, h, circles, rects, maxMove = 60) {
  let x = x0, y = y0;
  const clampV = (xx, yy) => [
    Math.max(VIEW.x0, Math.min(VIEW.x1 - w, xx)),
    Math.max(VIEW.y0, Math.min(VIEW.y1 - h, yy)),
  ];
  [x, y] = clampV(x, y);
  for (let it = 0; it < 18; it++) {
    if (basePen(x, y, w, h, circles, rects) <= 0.001) return [x, y];
    let fx = 0, fy = 0;
    for (const c of circles) {
      const px = Math.max(x, Math.min(c.cx, x + w)), py = Math.max(y, Math.min(c.cy, y + h));
      let dx = px - c.cx, dy = py - c.cy, d = Math.hypot(dx, dy);
      if (d < c.r) {
        if (d < 1e-3) { dx = x + w / 2 - c.cx; dy = y + h / 2 - c.cy; d = Math.hypot(dx, dy) || 1; }
        const p = Math.min(c.r - d, 12) * 1.4;
        fx += (dx / d) * p; fy += (dy / d) * p;
      }
    }
    for (const r of rects) {
      const ox = Math.min(x + w, r.x + r.w) - Math.max(x, r.x);
      if (ox <= 0) continue;
      const oy = Math.min(y + h, r.y + r.h) - Math.max(y, r.y);
      if (oy <= 0) continue;
      if (ox <= oy) {
        const dir = (x + w / 2) >= (r.x + r.w / 2) ? 1 : -1;
        fx += dir * Math.min(ox, 10) * 1.3;
      } else {
        const dir = (y + h / 2) >= (r.y + r.h / 2) ? 1 : -1;
        fy += dir * Math.min(oy, 10) * 1.3;
      }
    }
    const fl = Math.hypot(fx, fy);
    if (fl < 1e-4) break;
    const stepK = Math.min(1, 10 / fl);
    let nx = x + fx * 0.7 * stepK, ny = y + fy * 0.7 * stepK;
    // cap total displacement from origin
    const tdx = nx - x0, tdy = ny - y0, td = Math.hypot(tdx, tdy);
    if (td > maxMove) { nx = x0 + (tdx / td) * maxMove; ny = y0 + (tdy / td) * maxMove; }
    [nx, ny] = clampV(nx, ny);
    x = nx; y = ny;
  }
  return [x, y];
}

// rescan 专用局部避障（不影响前段 AI 七态气泡）：标签/圆环/底部说明留出安全间距，且尾巴不穿文字
function solveRescanLocal(origX, origY, w, h, circles, rects, textRects, tipx, tipy) {
  const pen = (x, y) => {
    let m = 0;
    m += Math.max(0, VIEW.x0 - x) + Math.max(0, x + w - VIEW.x1) + Math.max(0, VIEW.y0 - y) + Math.max(0, y + h - (VIEW.y1 - 4));
    for (const c of circles) {
      const px = Math.max(x, Math.min(c.cx, x + w)), py = Math.max(y, Math.min(c.cy, y + h));
      const d = Math.hypot(px - c.cx, py - c.cy);
      if (d < c.r + 8) m += (c.r + 8 - d) * 4 + 10;
    }
    for (const r of rects) {
      const a = rectOverlapArea(x, y, w, h, { x: r.x - 8, y: r.y - 8, w: r.w + 16, h: r.h + 16 });
      if (a > 0) m += a + 60;
    }
    return m;
  };
  const tailBad = (x, y) => (hasTailIssue(x, y, w, h, textRects, tipx, tipy) ? 1 : 0);
  let best = null;
  const radii = [0, 12, 26, 42, 60, 80, 104];
  for (const rad of radii) {
    const n = rad === 0 ? 1 : 16;
    for (let k = 0; k < n; k++) {
      const a = (k / n) * Math.PI * 2;
      const vx = Math.max(VIEW.x0, Math.min(VIEW.x1 - w, origX + rad * Math.cos(a)));
      const vy = Math.max(VIEW.y0, Math.min(VIEW.y1 - h, origY + rad * Math.sin(a)));
      const p = pen(vx, vy), tb = tailBad(vx, vy);
      const cost = p * 1e5 + tb * 3e4 + Math.hypot(vx - origX, vy - origY);
      if (!best || cost < best.cost) best = { x: vx, y: vy, cost, p, tb };
    }
    if (best.p <= 0.001 && best.tb === 0 && best.cost < rad * 3) break;
  }
  return [best.x, best.y];
}

// ---------------------------------------------------------------- 时间窗口与主入口

function bubbleWindow(t, t0) {
  const o = (x) => t0 + x;
  const tC1 = o(TL.aiClick1);
  const tReady0 = o(TL.aiMorphOut[1]);
  const tC2 = o(TL.aiClick2);
  const tConfOk = o(TL.aiConfirmClick);
  const tPause = o(TL.aiPauseClick);
  const tResume = o(TL.aiResumeClick);
  const tStall = o(TL.aiStall);
  const tRetry = o(TL.aiRetryClick);
  const tDone = o(TL.aiDone);
  const tPub = o(TL.aiPublish);
  const tDrill = o(TL.clickDrill);

  if (t >= o(1.0) && t < tC1 + 0.2) {
    const aD = 1 - win01(t, o(4.4), o(6.9), 0.22, 0.24);
    const aOut = 1 - seg(t, tC1 + 0.05, tC1 + 0.2);
    return { kind: 'unconfigured', alpha: seg(t, o(1.0), o(1.2)) * aD * aOut, startT: o(1.0), prev: null };
  }
  if (t >= tReady0 && t < tC2 + 0.05) {
    return { kind: 'ready', alpha: seg(t, tReady0, tReady0 + 0.2), startT: tReady0, prev: null };
  }
  if (t >= tC2 + 0.05 && t < tConfOk + 0.06) {
    return { kind: 'confirming', alpha: 1, startT: tC2 + 0.05, prev: 'ready' };
  }
  // #10 窗口与底部固定「暂停」严格互斥：running 一结束立即切到带「继续/取消」的 paused 气泡
  if (t >= tConfOk + 0.06 && t < tPause) {
    return { kind: 'running', alpha: 1, startT: tConfOk + 0.06, prev: 'confirming' };
  }
  if (t >= tPause && t < tResume) {
    return { kind: 'paused', alpha: 1, startT: tPause, prev: 'running' };
  }
  if (t >= tResume && t < tStall) {
    return { kind: 'running', alpha: 1, startT: tResume, prev: 'paused' };
  }
  if (t >= tStall && t < tRetry + 0.05) {
    return { kind: 'incomplete', alpha: seg(t, tStall, tStall + 0.2), startT: tStall, prev: null };
  }
  if (t >= tRetry + 0.05 && t < tDone) {
    return { kind: 'retrying', alpha: 1, startT: tRetry + 0.05, prev: 'incomplete' };
  }
  if (t >= tDone && t < tPub) {
    return { kind: 'done', alpha: 1, startT: tDone, prev: 'retrying' };
  }
  if (t >= tPub && t < tDrill + 0.25) {
    return { kind: 'published', alpha: seg(t, tPub, tPub + 0.2) * (1 - seg(t, tDrill, tDrill + 0.24)), startT: tPub, prev: 'done' };
  }

  // #9 重新扫描段（回到概览落定后）：停靠气泡询问 → 点「重新扫描」→ 跟随拨片的计数/停止气泡
  // → 停止后回原位的再扫气泡 → 第二次完整重扫（收尾随 scanDone 柔和淡出）。全程只有这一套气泡，不叠旧询问。
  const tAsk = o(TL.rescanAskBubble);
  const tRC1 = o(TL.rescanClick1);
  const tScan1 = o(TL.scan1[0]);
  const tStop = o(TL.scanStopClick);
  const tRetryB = tStop + 0.52;
  const tRC2 = o(TL.rescanClick2);
  const tScan2 = o(TL.scan2[0]);
  const tScanDone = o(TL.scanDone);
  if (t >= tAsk && t < tScan1) {
    return { kind: 'rescanAsk', alpha: seg(t, tAsk, tAsk + 0.12) * (1 - seg(t, tRC1, tScan1)), startT: tAsk, prev: null };
  }
  if (t >= tScan1 && t < tStop) {
    return { kind: 'rescanRunning', alpha: seg(t, tScan1, tScan1 + 0.14), startT: tScan1, prev: 'rescanAsk' };
  }
  if (t >= tRetryB && t < tScan2) {
    return { kind: 'rescanStopped', alpha: seg(t, tRetryB, tRetryB + 0.18) * (1 - seg(t, tRC2, tScan2)), startT: tRetryB, prev: null };
  }
  if (t >= tScan2 && t < tScanDone) {
    return { kind: 'rescanRunning', alpha: seg(t, tScan2, tScan2 + 0.14) * (1 - seg(t, tScanDone - 0.24, tScanDone)), startT: tScan2, prev: 'rescanStopped' };
  }
  return { kind: null, alpha: 0, startT: 0, prev: null };
}

function baseBubblePos(kind, spec, geom) {
  if (isFixedBubble(kind)) return [FIXED_ANCHOR.x, FIXED_ANCHOR.y];
  const pocket = pocketFor(kind, spec.w, spec.h);
  if (pocket) return [pocket[0], pocket[1]];
  // rescan 系列气泡统一走略外扩的极坐标跟随轨道：始终贴着拨片外圈、避开标签/环体/字幕，跨扇区不跨环心切直线
  const extraR = kind && kind.indexOf('rescan') === 0 ? 26 : 0;
  const [px, py] = trackPoint(geom.angS, geom.rcy, extraR);
  return [px - spec.w / 2, py - spec.h / 2];
}

// 瞬时（未做跨状态位置混合）目标位置，供当前帧与跨状态混合端点共用
function instantPos(kind, spec, t, t0, L, geom, circles, rects, textRects, aiState, rescan = null) {
  const [x, y] = baseBubblePos(kind, spec, geom);
  return solveFromTrack(x, y, spec.w, spec.h, circles, rects, textRects, geom.tipx, geom.tipy);
}

// 任意时刻 tau 的瞬时已避障位置（供滑动平均各采样点独立求值，互不依赖帧序）
function posAtInstant(tau, t0, L, ai, geom, rescan = null) {
  const wn = bubbleWindow(tau, t0);
  if (!wn.kind || wn.alpha <= 0.004) return null;
  const circles = geom.circles, rects = geom.rects, textRects = geom.textRects;
  const spec = bubbleSpec(wn.kind, ai, L, rescan);
  let [x, y] = baseBubblePos(wn.kind, spec, geom);
  // #16：固定气泡不做跨状态位置混合、也不做避障推移——锚点本身已避开全部障碍物，逐帧矩形一致
  if (isFixedBubble(wn.kind)) return [FIXED_ANCHOR.x, FIXED_ANCHOR.y];
  if (wn.prev && tau - wn.startT >= 0 && tau - wn.startT < 0.24) {
    const prevSpec = bubbleSpec(wn.prev, ai, L, rescan);
    const [px, py] = baseBubblePos(wn.prev, prevSpec, geom);
    const u = E.outCubic(seg(tau, wn.startT, wn.startT + 0.24));
    x = px + (x - px) * u;
    if (spec.h > prevSpec.h) {
      const prevBottom = py + prevSpec.h, curBottom = y + spec.h;
      y = (prevBottom + (curBottom - prevBottom) * u) - spec.h;
    } else {
      y = py + (y - py) * u;
    }
  }
  if (wn.kind.indexOf('rescan') === 0) {
    return solveRescanLocal(x, y, spec.w, spec.h, circles, rects, textRects, geom.tipx, geom.tipy);
  }
  return nudgeLocal(x, y, spec.w, spec.h, circles, rects, 70);
}

export function computeAiBubble(t, t0, L, S) {
  const ai = S.ai;
  const wn = bubbleWindow(t, t0);
  if (!wn.kind || wn.alpha <= 0.004 || S.ovA <= 0.01 || S.t < t0) return null;

  const geom = S.bladeBubbleGeom;
  const circles = geom.circles;
  const rects = geom.rects;
  const textRects = geom.textRects;
  const spec = bubbleSpec(wn.kind, ai, L, S.rescan);

  // #16：移动阶段（running / rescanRunning）气泡钉在固定锚点——跳过滑动平均与避障推移，
  // 矩形逐帧一致，只更新 lines 文字。静止阶段仍走原跟随/停靠逻辑（含 paused 回拨片旁）。
  let x, y;
  if (isFixedBubble(wn.kind)) {
    x = FIXED_ANCHOR.x;
    y = FIXED_ANCHOR.y;
  } else {
    // 对已避障位置序列做短时滑动加权平均（纯时间函数，与帧调用顺序无关），消除局部口袋切换跳动
    const taps = [[0, 0.3], [-0.03, 0.25], [-0.06, 0.2], [-0.09, 0.15], [-0.12, 0.1]];
    let sx = 0, sy = 0, wSum = 0;
    for (const [dt, w] of taps) {
      const tau = Math.max(t0, t + dt);
      const ctxT = dt === 0 ? { ai, geom } : S.bubbleContextAt(tau);
      const p = posAtInstant(tau, t0, L, ctxT.ai, ctxT.geom, S.rescan);
      if (!p) continue;
      sx += p[0] * w; sy += p[1] * w; wSum += w;
    }
    x = sx / (wSum || 1); y = sy / (wSum || 1);
    [x, y] = nudgeLocal(x, y, spec.w, spec.h, circles, rects, 45);
  }

  const buttons = spec.buttons.map((b) => {
    const bx = b.right !== undefined ? x + spec.w - b.right - b.dw : x + b.dx;
    const by = b.dyC !== undefined ? y + b.dyC - b.dh / 2 : y + b.dy;
    return { key: b.key, label: b.label, style: b.style, icon: b.icon, disabled: b.disabled, size: b.btnSize || 12.5, radius: b.radius, r: { x: bx, y: by, w: b.dw, h: b.dh } };
  });
  const lines = spec.lines.map((l) => ({ ...l, x: x + l.dx, y: y + l.dy }));
  const icon = spec.icon ? { ...spec.icon, x: x + spec.icon.dx, y: y + spec.icon.dy } : null;
  const lockIcon = spec.lockIcon ? { ...spec.lockIcon, x: x + spec.lockIcon.dx, y: y + spec.lockIcon.dy } : null;

  let tip = [geom.tipx, geom.tipy];
  let [ax, ay] = tailAttach(x, y, spec.w, spec.h, tip[0], tip[1]);
  let [p1, p2] = tailBasePts(x, y, spec.w, spec.h, ax, ay);
  if (isFixedBubble(wn.kind)) {
    // #16：气泡不动，尾巴改指环心方向的短刺（约 18px），不再拉长线穿环追拨片尖端
    const cbx = x + spec.w / 2, cby = y + spec.h / 2;
    let dx = RING_CX - cbx, dy = RING_CY - cby;
    const dl = Math.hypot(dx, dy) || 1;
    dx /= dl; dy /= dl;
    const tEdge = Math.min((spec.w / 2) / Math.abs(dx), (spec.h / 2) / Math.abs(dy));
    ax = cbx + dx * tEdge;
    ay = cby + dy * tEdge;
    [p1, p2] = tailBasePts(x, y, spec.w, spec.h, ax, ay);
    tip = [ax + dx * 18, ay + dy * 18];
  }

  const popIn = 0.88 + 0.12 * spring(t, wn.startT, 2.6, 7.5);
  const pop = popIn;

  const keyPress = (key) => {
    const map = {
      go: TL.aiClick1, start: TL.aiClick2, confirmOk: TL.aiConfirmClick,
      pause: TL.aiPauseClick, resume: TL.aiResumeClick, retry: TL.aiRetryClick,
      rescan1: TL.rescanClick1, rescan2: TL.rescanClick2, stop: TL.scanStopClick,
    };
    const tk = map[key];
    if (tk === undefined) return 0;
    const ta = t0 + tk;
    return win01(t, ta - 0.04, ta + 0.12, 0.04, 0.08);
  };
  for (const b of buttons) b.press = b.disabled ? 0 : keyPress(b.key);

  return {
    kind: wn.kind,
    x, y, w: spec.w, h: spec.h, r: wn.kind === 'confirming' ? 20 : 16,
    alpha: wn.alpha,
    pop,
    tone: spec.tone,
    pulse: spec.pulse || 0,
    lines, icon, lockIcon, buttons,
    tip, tailBase: [p1, p2],
    hoverKey: null,
  };
}
