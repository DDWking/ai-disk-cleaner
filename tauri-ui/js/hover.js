// 帧驱动悬浮动效物理状态机（主界面 Canvas 2D 微交互）：
// - 参考 AIMRAN Library (https://library.aimran.es/) 微交互模式按本工程 Canvas 2D 体系重构：
//   * 顶部导航：墨迹下划线生长 + 弹簧滑移微光底托 + 轻磁吸（uv-nav-ink-tabs / uv-nav-hover-pill-bar / uv-nav-magnet-links）
//   * 右上盘芯片：弹簧上浮 + 投影加深 + 指针聚光柔晕（uv-btn-magnet-halo / glow-card）
//   * 气泡与配置栏按钮：指针进入点径向填充 + 主按钮斜向陶瓷光泽扫过 + 微磁吸（uv-btn-entry-fill / magnetic-button / uv-btn-ai-shimmer / uv-f-spotlight-chips / press-pill）
//   * 圆环扇区与标签联动：弹性外浮 + 牵引线/标签/数值联动强调 + 邻项柔化对比（uv-card-storage-segments）
//   * 品牌徽标与警告状态行：克制微动效与琥珀状态光泽（uv-tx-shimmer-status）
// - 所有状态严格由 rAF dt 推进，子步进保证 60Hz/144Hz/165Hz 及手动单步一致性；
// - 离开、切阶段、窗口失焦、展开/morph 打断时自动平滑归零，绝不残留卡死中间态。

import { D2R, E, clamp01, lerp } from './demo/kit.js';
import { CX, CY, RESCAN, TOPBAR_LEFT_PIP } from './demo/layout.js';

const MAX_SUBSTEP = 0.008; // 8ms 物理子步上限，确保任意刷新率下弹簧轨迹一致且无数值发散
const EPS_X = 0.002;
const EPS_V = 0.025;

export function makeSpring(value = 0) {
  return { x: value, v: 0 };
}

export function stepSpring(s, target, dt, stiffness = 280, damping = 22, returnZeta = 0.92) {
  if (dt <= 0) return s.x;
  const effStiff = target === 0 ? stiffness * 1.28 : stiffness;
  const effDamp = target === 0 ? Math.max(damping, 2 * returnZeta * Math.sqrt(effStiff)) : damping;
  let rem = Math.min(dt, 0.05);
  while (rem > 1e-6) {
    const h = rem > MAX_SUBSTEP ? MAX_SUBSTEP : rem;
    rem -= h;
    const acc = (target - s.x) * effStiff - s.v * effDamp;
    s.v += acc * h;
    s.x += s.v * h;
  }
  if (Math.abs(target - s.x) < EPS_X && Math.abs(s.v) < EPS_V) {
    s.x = target;
    s.v = 0;
  }
  return s.x;
}

function stepExp(cur, target, dt, rate = 16) {
  if (dt <= 0) return cur;
  const k = 1 - Math.exp(-rate * Math.min(dt, 0.05));
  const next = cur + (target - cur) * k;
  return Math.abs(target - next) < 0.002 ? target : next;
}

function inRect(x, y, r, pad = 0) {
  return !!r && x >= r.x - pad && x <= r.x + r.w + pad && y >= r.y - pad && y <= r.y + r.h + pad;
}

function normLocal(x, y, r) {
  if (!r || r.w <= 0 || r.h <= 0) return { lx: 0.5, ly: 0.5 };
  return {
    lx: clamp01((x - r.x) / r.w),
    ly: clamp01((y - r.y) / r.h),
  };
}

function makeButtonTrack() {
  return {
    p: makeSpring(0),
    mx: makeSpring(0),
    my: makeSpring(0),
    entryX: 0.5,
    entryY: 0.5,
    localX: 0.5,
    localY: 0.5,
    sheen: 0,
    wasHover: false,
  };
}

function stepButtonTrack(tr, active, dt, mx, my, rect, { stiffness = 320, damping = 22, magPx = 2.0, sheenDur = 0.52 } = {}) {
  if (active && rect) {
    const loc = normLocal(mx, my, rect);
    if (!tr.wasHover) {
      tr.entryX = loc.lx;
      tr.entryY = loc.ly;
      tr.sheen = 0.001;
    }
    tr.localX = stepExp(tr.localX, loc.lx, dt, 22);
    tr.localY = stepExp(tr.localY, loc.ly, dt, 22);
    const tx = (loc.lx - 0.5) * 2 * magPx;
    const ty = (loc.ly - 0.5) * 2 * (magPx * 0.72);
    stepSpring(tr.mx, tx, dt, 220, 18);
    stepSpring(tr.my, ty, dt, 220, 18);
    if (tr.sheen > 0 && tr.sheen < 1) {
      tr.sheen = Math.min(1, tr.sheen + dt / sheenDur);
    }
  } else {
    if (tr.wasHover && rect) {
      const loc = normLocal(mx, my, rect);
      tr.entryX = loc.lx;
      tr.entryY = loc.ly;
    }
    stepSpring(tr.mx, 0, dt, 240, 20);
    stepSpring(tr.my, 0, dt, 240, 20);
    if (tr.p.x < 0.02) tr.sheen = 0;
  }
  tr.wasHover = Boolean(active);
  stepSpring(tr.p, active ? 1 : 0, dt, stiffness, damping);
  return {
    p: clamp01(tr.p.x),
    overshoot: tr.p.x,
    mx: tr.mx.x,
    my: tr.my.x,
    entryX: tr.entryX,
    entryY: tr.entryY,
    localX: tr.localX,
    localY: tr.localY,
    sheen: tr.sheen,
  };
}

/** 计算概览扇区外部标签的大致命中框，用于「扇区本体 + 分类标签」双向悬停联动。 */
function overviewLabelHitRect(arc, pose) {
  if (!arc || !arc.cat || arc.ghost) return null;
  let mid = (arc.a0 + arc.a1) / 2;
  if (arc.labelAt !== undefined) {
    const rel = (((arc.labelAt - arc.a0) % 360) + 360) % 360;
    if (rel <= arc.a1 - arc.a0) mid = arc.a0 + rel;
  }
  const cs = Math.cos(mid * D2R);
  const sn = Math.sin(mid * D2R);
  const cx = pose ? pose.cx : CX;
  const cy = pose ? pose.cy : CY;
  const s = pose ? pose.s || 1 : 1;
  const p1x = cx + (arc.r1 + 30) * s * cs;
  const p1y = cy + (arc.r1 + 30) * s * sn;
  const estW = 78;
  if (cs > 0.34) return { x: p1x - 4, y: p1y - 12, w: estW + 16, h: 26 };
  if (cs < -0.34) return { x: p1x - estW - 12, y: p1y - 12, w: estW + 16, h: 26 };
  if (sn > 0) return { x: p1x - estW / 2 - 6, y: p1y, w: estW + 12, h: 28 };
  return { x: p1x - estW / 2 - 6, y: p1y - 26, w: estW + 12, h: 26 };
}

/** 盘芯片命中区域（与 layout.js TOPBAR_LEFT_PIP.card / flow.js PIP_HIT_RECT 对齐） */
export const HOVER_PIP_RECT = Object.freeze({
  x: TOPBAR_LEFT_PIP.card.x,
  y: TOPBAR_LEFT_PIP.card.y,
  w: TOPBAR_LEFT_PIP.card.w,
  h: TOPBAR_LEFT_PIP.card.h,
});

/** 左上角品牌 Logo + 文字区域（逻辑坐标） */
export const HOVER_BRAND_RECT = Object.freeze({
  x: 34,
  y: 34,
  w: 106,
  h: 46,
});

/** 底部安全提示文字行区域（逻辑坐标） */
export const HOVER_FOOTER_RECT = Object.freeze({
  x: 42,
  y: 748,
  w: 318,
  h: 28,
});

/** 判定停靠在圆环上的橙色三角拨片当前是否允许悬浮/点击（启动、扫描中、配置态、回飞/展开 morph 途均禁用）。 */
export function isBladeInteractive(S, { stage = 'home', advancing = false, startup = false, scanStatus = null } = {}) {
  if (startup || advancing || stage === 'config' || scanStatus === 'scanning') return false;
  if (!S || S.analysisPanel || S.driveSwitching || (S.ovA || 0) <= 0.5 || (S.heroMix || 0) >= 0.5) return false;
  if (!S.spiritDocked) return false;
  if (S.spirit && (S.spirit.flying || (S.spirit.morph || 0) > 0.003)) return false;
  if (!S.specC || !S.specC.blade || (S.specC.blade.alpha ?? 1) <= 0.5) return false;
  return true;
}

/** 读取停靠橙色拨片的基准几何（未叠加悬停外弹前的稳定参考框，防止边缘抖动）。 */
export function getDockedBladeGeometry(S) {
  if (!S || !S.specC || !S.specC.blade) return null;
  const bl = S.specC.blade;
  const pose = S.poseC || { cx: CX, cy: CY, s: 1 };
  const sc = pose.s || 1;
  const ang = bl.baseAng != null ? bl.baseAng : bl.ang;
  const rIn = bl.baseRIn != null ? bl.baseRIn : bl.rIn;
  const rOut = bl.baseROut != null ? bl.baseROut : bl.rOut;
  const half = bl.baseHalf != null ? bl.baseHalf : bl.half;
  const midR = (rIn + rOut) * 0.52;
  return {
    cx: pose.cx,
    cy: pose.cy,
    sc,
    ang,
    rIn,
    rOut,
    half,
    centerLogical: {
      x: pose.cx + midR * sc * Math.cos(ang * D2R),
      y: pose.cy + midR * sc * Math.sin(ang * D2R),
    },
    tipLogical: {
      x: pose.cx + rOut * sc * Math.cos(ang * D2R),
      y: pose.cy + rOut * sc * Math.sin(ang * D2R),
    },
  };
}

/** 命中停靠在圆环上的橙色三角拨片（基于未叠加悬停偏移的基准楔形，返回归一化侧偏量用于微旋跟随）。 */
export function hitTestDockedBlade(mx, my, S) {
  const g = getDockedBladeGeometry(S);
  if (!g) return null;
  const dx = (mx - g.cx) / g.sc;
  const dy = (my - g.cy) / g.sc;
  const r = Math.hypot(dx, dy);
  if (r < g.rIn - 8 || r > g.rOut + 10) return null;
  const dAng = ((((Math.atan2(dy, dx) / D2R - g.ang) % 360) + 540) % 360) - 180;
  const frac = clamp01((r - g.rIn) / Math.max(1, g.rOut - g.rIn));
  const maxHalf = g.half * (0.35 + 0.65 * frac) + 5.0;
  if (Math.abs(dAng) > maxHalf) return null;
  return {
    hit: true,
    normAng: Math.max(-1, Math.min(1, dAng / Math.max(1, maxHalf))),
    radialT: frac,
  };
}

/** 计算左上「统计不完整」警告行的逻辑命中框（未叠加贴边偏移；与 ui.js / flow.js / app.js 同源）。 */
export function computeWarnRowRect(L, S) {
  if (!L || !S || !S.rescan || S.rescan.a <= 0.45 || !S.rescan.line1 || S.rescan.line1.alpha <= 0.45) return null;
  if (S.rescan.line1.kind !== 'warn') return null;
  const W = L.warn || RESCAN;
  const mText = L.measureText || ((s, sz) => s.length * sz * 0.72);
  const tw = Math.ceil(mText(S.rescan.line1.s, 12.5, 600));
  const clickable = Boolean(S.warnDetail && S.warnDetail.available);
  return {
    x: W.x - 8,
    y: W.line1Y - 14,
    w: tw + (clickable ? 52 : 36),
    h: 28,
    textW: tw,
    clickable,
  };
}

/** 计算警告详情展开面板的逻辑矩形（紧贴警告行下方，与左上品牌/盘芯片/警告行左齐平，宽 278 绝不遮挡圆环标签）。 */
export function computeWarnDetailRect(L) {
  const W = (L && L.warn) || RESCAN;
  const x = W.x - 8;
  const y = W.line1Y + 22;
  const w = 278;
  const h = 180;
  return {
    x,
    y,
    w,
    h,
    r: 14,
    close: { x: x + w - 30, y: y + 10, w: 22, h: 22 },
  };
}

export function createHoverController() {
  const nav = [makeSpring(0), makeSpring(0), makeSpring(0)];
  const navMagX = [makeSpring(0), makeSpring(0), makeSpring(0)];
  const navMagY = [makeSpring(0), makeSpring(0), makeSpring(0)];
  const navPill = { x: makeSpring(0), w: makeSpring(0), a: 0, initialized: false };

  const pip = {
    p: makeSpring(0),
    mx: makeSpring(0),
    my: makeSpring(0),
    localX: 0.25,
    localY: 0.5,
    wasHover: false,
  };

  const brand = makeSpring(0);
  const settingsBtn = makeButtonTrack();
  const warn = { p: makeSpring(0), sheen: 0, wasHover: false };
  const warnDetail = makeSpring(0);
  const warnDetailClose = makeButtonTrack();
  const blade = { p: makeSpring(0), rot: makeSpring(0), wasHover: false };
  const footer = makeSpring(0);

  // 动态字典：圆环扇区、气泡按钮、配置栏控件
  const sectorMap = new Map(); // id -> { p: Spring }
  const bubbleBtnMap = new Map(); // key -> ButtonTrack
  const cfgKeys = ['provider_deepseek', 'provider_gemini', 'provider_custom', 'test', 'save', 'close'];
  const cfgMap = new Map(cfgKeys.map((k) => [k, makeButtonTrack()]));
  const fixedBtn = makeButtonTrack();

  // 当前帧目标（由 evaluateTargets 写入，由 update(dt) 驱动物理步进）
  let targets = {
    navIdx: -1,
    navRects: null,
    navLeft: true,
    pip: false,
    pipCardRect: HOVER_PIP_RECT,
    brand: false,
    settingsBtn: false,
    settingsBtnRect: null,
    warn: false,
    warnRect: null,
    warnDetailOpen: false,
    warnDetailClose: false,
    warnDetailCloseRect: null,
    warnDetailLeft: true,
    blade: false,
    bladeNormAng: 0,
    footer: false,
    sectorId: null,
    drillSegKey: null,
    drillUiAction: null,
    drillHitFromLabel: false,
    bubbleBtnKey: null,
    bubbleBtnRects: new Map(),
    cfgKey: null,
    cfgRects: new Map(),
    fixedBtn: false,
    fixedBtnRect: null,
    mouseX: 0,
    mouseY: 0,
    mouseLeftX: 0,
    mouseLeftY: 0,
    mouseRightX: 0,
    mouseRightY: 0,
    inside: false,
    activeLabel: null,
  };

  let lastFrameSnapshot = null;
  let lastStageTag = '';
  let lastEvalClock = 0;

  function getSectorSpring(id) {
    let s = sectorMap.get(id);
    if (!s) {
      s = makeSpring(0);
      sectorMap.set(id, s);
    }
    return s;
  }

  function getBubbleTrack(key) {
    let tr = bubbleBtnMap.get(key);
    if (!tr) {
      tr = makeButtonTrack();
      bubbleBtnMap.set(key, tr);
    }
    return tr;
  }

  /** 立即清空所有目标（指针离场、窗口失焦、进入启动/过场动画） */
  function clearTargets(hardResetTransient = false) {
    targets.navIdx = -1;
    targets.pip = false;
    targets.brand = false;
    targets.settingsBtn = false;
    targets.warn = false;
    targets.warnDetailClose = false;
    targets.blade = false;
    targets.bladeNormAng = 0;
    targets.footer = false;
    targets.sectorId = null;
    targets.drillSegKey = null;
    targets.drillUiAction = null;
    targets.drillHitFromLabel = false;
    targets.bubbleBtnKey = null;
    targets.cfgKey = null;
    targets.fixedBtn = false;
    targets.inside = false;
    targets.activeLabel = null;
    if (hardResetTransient) {
      targets.warnDetailOpen = false;
      warnDetail.x = 0; warnDetail.v = 0;
      warnDetailClose.p.x = 0; warnDetailClose.p.v = 0; warnDetailClose.mx.x = 0; warnDetailClose.mx.v = 0; warnDetailClose.my.x = 0; warnDetailClose.my.v = 0; warnDetailClose.sheen = 0; warnDetailClose.wasHover = false;
      blade.p.x = 0; blade.p.v = 0; blade.rot.x = 0; blade.rot.v = 0; blade.wasHover = false;
      settingsBtn.p.x = 0; settingsBtn.p.v = 0; settingsBtn.mx.x = 0; settingsBtn.mx.v = 0; settingsBtn.my.x = 0; settingsBtn.my.v = 0; settingsBtn.sheen = 0; settingsBtn.wasHover = false;
      for (const tr of cfgMap.values()) {
        tr.p.x = 0; tr.p.v = 0; tr.mx.x = 0; tr.mx.v = 0; tr.my.x = 0; tr.my.v = 0; tr.sheen = 0; tr.wasHover = false;
      }
      for (const tr of bubbleBtnMap.values()) {
        tr.p.x = 0; tr.p.v = 0; tr.mx.x = 0; tr.mx.v = 0; tr.my.x = 0; tr.my.v = 0; tr.sheen = 0; tr.wasHover = false;
      }
      fixedBtn.p.x = 0; fixedBtn.p.v = 0; fixedBtn.mx.x = 0; fixedBtn.mx.v = 0; fixedBtn.my.x = 0; fixedBtn.my.v = 0; fixedBtn.sheen = 0; fixedBtn.wasHover = false;
    }
  }

  /** 根据当前帧状态 S、布局 L、真实鼠标位置与贴边偏移，判定本帧唯一或联动的悬停目标。 */
  function evaluateTargets(S, L, { mouse, chromeOffset = null, interactive = false, activePage = 'overview', stage = 'home', advancing = false, startup = false, scanStatus = null, pipAvailable = true, warnDetailOpen = false, settingsOpen = false } = {}) {
    const onOverview = activePage === 'overview';
    const stageTag = `${activePage}:${stage}:${advancing ? 1 : 0}:${startup ? 1 : 0}:${scanStatus || ''}:${settingsOpen ? 1 : 0}`;
    if (stageTag !== lastStageTag) {
      // 离开概览页/配置栏或开始 morph 收回/展开动画时，立即清零配置栏/气泡/拨片瞬态，杜绝动画中途残影
      if (advancing || startup || settingsOpen || !onOverview || (lastStageTag.includes(':config:') && !stageTag.includes(':config:'))) {
        clearTargets(true);
      }
      lastStageTag = stageTag;
    }

    if (settingsOpen) {
      clearTargets(false);
      targets.warnDetailOpen = false;
      return;
    }

    const canWarnDetail = Boolean(
      onOverview &&
      interactive &&
      !startup &&
      !advancing &&
      stage !== 'config' &&
      scanStatus !== 'scanning' &&
      S &&
      S.warnDetail &&
      S.warnDetail.available,
    );
    targets.warnDetailOpen = Boolean(canWarnDetail && warnDetailOpen);
    if (!canWarnDetail && warnDetail.x > 0 && (!onOverview || startup || advancing || stage === 'config' || scanStatus === 'scanning')) {
      warnDetail.x = 0;
      warnDetail.v = 0;
    }

    // 拨片在非概览页或收回/展开 morph 或自由飞行途中强制清空，禁止残留悬停偏转
    const bladeAllowed = onOverview && interactive && isBladeInteractive(S, { stage, advancing, startup, scanStatus });
    if (!bladeAllowed && (!onOverview || advancing || startup || stage === 'config' || (S && S.spirit && (S.spirit.flying || (S.spirit.morph || 0) > 0.003)))) {
      blade.p.x = 0;
      blade.p.v = 0;
      blade.rot.x = 0;
      blade.rot.v = 0;
      blade.wasHover = false;
    }

    if (!interactive || startup || advancing || !S || !L || !mouse || !mouse.inside) {
      clearTargets(false);
      // 鼠标离场时保持 warnDetailOpen（点击展开的面板不因鼠标移出窗口而瞬间关闭）
      targets.warnDetailOpen = Boolean(canWarnDetail && warnDetailOpen);
      return;
    }

    const mx = mouse.x;
    const my = mouse.y;
    const leftDx = chromeOffset ? chromeOffset.leftDx || 0 : 0;
    const rightDx = chromeOffset ? chromeOffset.rightDx || 0 : 0;
    const topDy = chromeOffset ? chromeOffset.topDy || 0 : 0;
    const mLx = mx - leftDx;
    const mLy = my - topDy;
    const mRx = mx - rightDx;
    const mRy = my - topDy;

    const isTopbarLeft = Boolean(L.topbarLeft);
    const mNavX = isTopbarLeft ? mLx : mRx;
    const mNavY = isTopbarLeft ? mLy : mRy;
    const mWarnX = isTopbarLeft ? mLx : mx;
    const mWarnY = isTopbarLeft ? mLy : my;
    const pipCardRect = (L.pip && L.pip.card) || HOVER_PIP_RECT;
    const brandRect = (L.brand && L.brand.hitRect) || HOVER_BRAND_RECT;

    targets.mouseX = mx;
    targets.mouseY = my;
    targets.mouseLeftX = mLx;
    targets.mouseLeftY = mLy;
    targets.mouseRightX = mRx;
    targets.mouseRightY = mRy;
    targets.inside = true;
    targets.navRects = L.nav || null;
    targets.navLeft = isTopbarLeft;
    targets.warnDetailLeft = isTopbarLeft;
    targets.pipCardRect = pipCardRect;

    // 默认全部不命中，按视觉层级（顶层浮层 → 按钮 → 顶栏 → 拨片 → 扇区 → 辅助文字）优先判定
    let navIdx = -1;
    let settingsBtnHit = false;
    let pipHit = false;
    let brandHit = false;
    let warnHit = false;
    let warnDetailCloseHit = false;
    let warnDetailCovered = false;
    let bladeHit = false;
    let bladeNormAng = 0;
    let footerHit = false;
    let sectorId = null;
    let drillSegKey = null;
    let drillUiAction = null;
    let drillHitFromLabel = false;
    let bubbleBtnKey = null;
    let cfgKey = null;
    let fixedBtnHit = false;
    let activeLabel = null;

    targets.bubbleBtnRects.clear();
    targets.cfgRects.clear();
    targets.fixedBtnRect = null;
    targets.warnRect = null;
    targets.warnDetailCloseRect = null;
    targets.settingsBtnRect = L.settingsBtn || null;

    const isScanning = scanStatus === 'scanning';

    // 0) 警告详情展开卡（顶层浮层：关闭钮可悬浮，卡体拦截底层穿透；非概览页严格禁用）
    if (onOverview && canWarnDetail && (targets.warnDetailOpen || warnDetail.x > 0.2)) {
      const dr = computeWarnDetailRect(L);
      targets.warnDetailCloseRect = dr.close;
      if (inRect(mWarnX, mWarnY, dr.close, 4)) {
        warnDetailCloseHit = true;
        warnDetailCovered = true;
        activeLabel = 'warnDetail:close';
      } else if (inRect(mWarnX, mWarnY, dr, 0)) {
        warnDetailCovered = true;
        activeLabel = 'warnDetail:body';
      }
    }

    // 1) 配置栏打开态：优先判定服务商胶囊 / 测试连接 / 保存并启用 / 关闭 X
    if (onOverview && !warnDetailCovered && stage === 'config' && !isScanning && L.aiSetup && S.ai) {
      const C = L.aiSetup;
      const entries = [
        ['provider_deepseek', C.provider.deepseek, 2],
        ['provider_gemini', C.provider.gemini, 2],
        ['provider_custom', C.provider.custom, 2],
        ['test', C.test, 2],
        ['save', C.save, 2],
        ['close', C.close, 4],
      ];
      for (const [k, r, pad] of entries) {
        targets.cfgRects.set(k, r);
        if (!cfgKey && inRect(mx, my, r, pad)) {
          cfgKey = k;
          activeLabel = `cfg:${k}`;
        }
      }
    }

    // 2) 对话气泡内按钮（完成态 重新扫描/去配置 AI、未配置 去配置、就绪 开始 AI 分析、停止/出错 重新扫描 等）
    if (onOverview && !warnDetailCovered && !cfgKey && !isScanning && S.aiBubble && S.aiBubble.alpha > 0.7 && Array.isArray(S.aiBubble.buttons)) {
      for (const b of S.aiBubble.buttons) {
        if (!b || !b.r) continue;
        targets.bubbleBtnRects.set(b.key, b.r);
        if (!bubbleBtnKey && !b.disabled && inRect(mx, my, b.r, 3)) {
          bubbleBtnKey = b.key;
          activeLabel = `bubble:${b.key}`;
        }
      }
    }

    // 3) 底部固定操作胶囊按钮（AI 分析运行中 暂停按钮）
    if (onOverview && !warnDetailCovered && !cfgKey && !bubbleBtnKey && S.fixedAction && S.fixedAction.btn) {
      targets.fixedBtnRect = S.fixedAction.btn;
      if (inRect(mx, my, S.fixedAction.btn, 3)) {
        fixedBtnHit = true;
        activeLabel = `fixed:${S.fixedAction.kind}`;
      }
    }

    // 4) 顶部导航页签（空间概览 / 文件浏览 / 回收记录；三页通用，左置顶栏模式跟随左侧贴边偏移）
    if (!warnDetailCovered && !cfgKey && !bubbleBtnKey && !fixedBtnHit && L.nav) {
      for (const n of L.nav) {
        const nr = typeof L.navHitRect === 'function' ? L.navHitRect(n) : { x: n.x, y: n.y - 14, w: n.w, h: n.h + 24 };
        const pad = typeof L.navHitRect === 'function' ? 0 : 4;
        if (inRect(mNavX, mNavY, nr, pad)) {
          navIdx = n.i;
          activeLabel = `nav:${n.label}`;
          break;
        }
      }
    }

    // 4.5) 第一行左上设置齿轮按钮（与品牌/页签同排，三页通用，跟随左侧贴边偏移）
    if (!warnDetailCovered && !cfgKey && !bubbleBtnKey && !fixedBtnHit && navIdx < 0 && L.settingsBtn) {
      if (inRect(mNavX, mNavY, L.settingsBtn, 2)) {
        settingsBtnHit = true;
        activeLabel = 'settingsBtn';
      }
    }

    // 5) 盘芯片（D: 新加卷 / 容量 / 小圆环；仅概览页有效）
    if (onOverview && !warnDetailCovered && !cfgKey && !bubbleBtnKey && !fixedBtnHit && navIdx < 0 && !settingsBtnHit && pipAvailable && (S.pipA || 0) > 0.45 && S.heroMix < 0.5) {
      if (inRect(mNavX, mNavY, pipCardRect, 0)) {
        pipHit = true;
        activeLabel = 'pip';
      }
    }

    // 6) 左上品牌 Logo / 品牌字（三页通用）
    if (!warnDetailCovered && !cfgKey && !bubbleBtnKey && !fixedBtnHit && navIdx < 0 && !settingsBtnHit && !pipHit && (S.brandA || 0) > 0.45) {
      if (inRect(mLx, mLy, brandRect, 2)) {
        brandHit = true;
        activeLabel = 'brand';
      }
    }

    // 7) 左上「统计不完整」警告行（仅概览页有效）
    const wr = onOverview ? computeWarnRowRect(L, S) : null;
    if (onOverview && !warnDetailCovered && !cfgKey && !bubbleBtnKey && !fixedBtnHit && navIdx < 0 && !settingsBtnHit && !pipHit && !brandHit && wr) {
      targets.warnRect = wr;
      if (inRect(mWarnX, mWarnY, wr, 2)) {
        warnHit = true;
        activeLabel = 'warnLine';
      }
    } else if (wr) {
      targets.warnRect = wr;
    }

    const bubbleCovered =
      onOverview && S.aiBubble && S.aiBubble.alpha > 0.7 && inRect(mx, my, { x: S.aiBubble.x, y: S.aiBubble.y, w: S.aiBubble.w, h: S.aiBubble.h }, 0);
    const configCovered =
      onOverview && stage === 'config' && L.AI && L.AI.setup && inRect(mx, my, L.AI.setup, 0);

    // 7.5) 圆环停靠的橙色三角拨片（仅概览页有效）
    if (
      onOverview &&
      !warnDetailCovered &&
      !cfgKey &&
      !bubbleBtnKey &&
      !fixedBtnHit &&
      !bubbleCovered &&
      !configCovered &&
      navIdx < 0 &&
      !settingsBtnHit &&
      !pipHit &&
      !brandHit &&
      !warnHit &&
      bladeAllowed
    ) {
      const bh = hitTestDockedBlade(mx, my, S);
      if (bh) {
        bladeHit = true;
        bladeNormAng = bh.normAng;
        activeLabel = 'blade';
      }
    }

    // 8) 圆环扇区与原位展开项目命中严格互斥（仅概览页有效）：
    // - 展开态（S.analysisDrillMode）：屏蔽概览桶命中与外标签命中；仅在 active 态做精确弧段内命中（缝隙/环心/ghost/空白零激活）；
    // - 非展开态：保持既有概览桶本体 + 外标签双向命中。
    if (!onOverview) {
      // 非概览页严禁命中圆环/展开/图例/外标签
    } else if (S.analysisDrillMode) {
      if (S.analysisDrillPhase !== 'active') {
        for (const [key, sp] of sectorMap.entries()) {
          if (key.startsWith('drill:')) {
            sp.x = 0;
            sp.v = 0;
          }
        }
      } else if (
        !warnDetailCovered &&
        !cfgKey &&
        !bubbleBtnKey &&
        !fixedBtnHit &&
        !bubbleCovered &&
        !configCovered &&
        navIdx < 0 &&
        !settingsBtnHit &&
        !pipHit &&
        !brandHit &&
        !warnHit &&
        !bladeHit &&
        !isScanning &&
        !S.driveSwitching &&
        (S.ovA || 0) > 0.5 &&
        S.specC &&
        Array.isArray(S.specC.arcs) &&
        S.specC.arcs.length > 0
      ) {
        // 8a) 展开态信息层控件与外圈标签命中（与画布绘制共用同一布局几何，按 drillKey/objectId/groupId 匹配，引线不作热区）
        const drOv = S.drillOverlay;
        if (drOv) {
          if (drOv.expandedCloseRect && inRect(mx, my, drOv.expandedCloseRect, 2)) {
            drillUiAction = 'closeExpanded';
            activeLabel = 'drill:closeExpanded';
          } else if (drOv.expandedCard?.rect && inRect(mx, my, drOv.expandedCard.rect, 0)) {
            drillUiAction = 'expandedCardBody';
            activeLabel = 'drill:expandedCard';
          } else if (drOv.legend && drOv.legend.alpha > 0.25 && drOv.legend.toggleRect && inRect(mx, my, drOv.legend.toggleRect, 2)) {
            drillUiAction = 'toggleLegend';
            activeLabel = 'drill:toggleLegend';
          } else if (
            drOv.legend &&
            drOv.legend.alpha > 0.25 &&
            !drOv.legend.collapsed &&
            drOv.legend.overflowActionRect &&
            inRect(mx, my, drOv.legend.overflowActionRect, 2)
          ) {
            drillUiAction = 'openDrillList';
            activeLabel = 'drill:openDrillList';
          } else if (drOv.legend && drOv.legend.alpha > 0.25 && drOv.legend.rect && inRect(mx, my, drOv.legend.rect, 0)) {
            drillUiAction = 'legendBody';
            activeLabel = 'drill:legend';
          } else if (Array.isArray(drOv.labels)) {
            for (const lb of drOv.labels) {
              if (!lb.interactive || lb.alpha <= 0.25 || lb.suppressedByExpanded) continue;
              if (drOv.expandedCard && drOv.expandedCard.drillKey === lb.drillKey) continue;
              if (inRect(mx, my, lb.hitRect, 0)) {
                drillSegKey = lb.drillKey;
                drillHitFromLabel = true;
                activeLabel = lb.drillKey;
                break;
              }
            }
          }
        }
        // 8b) 展开态圆环弧段精确命中（与外圈标签返回同一 drillKey）
        if (!drillUiAction && !drillSegKey) {
          const pose = S.poseC || { cx: CX, cy: CY, s: 1 };
          const sc = pose.s || 1;
          const dx = (mx - pose.cx) / sc;
          const dy = (my - pose.cy) / sc;
          const r = Math.hypot(dx, dy);
          const ang = (((Math.atan2(dy, dx) / D2R) % 360) + 360) % 360;
          for (const arc of S.specC.arcs) {
            if (!arc.drillSegment || !arc.interactive || arc.ghost || !arc.drillKey) continue;
            const baseR0 = arc.baseR0 != null ? arc.baseR0 : arc.r0;
            const baseR1 = arc.baseR1 != null ? arc.baseR1 : arc.r1;
            if (r < baseR0 || r > baseR1) continue;
            const a0Norm = ((arc.a0 % 360) + 360) % 360;
            const span = arc.a1 - arc.a0;
            const rel = (((ang - a0Norm) % 360) + 360) % 360;
            if (rel <= span) {
              drillSegKey = arc.drillKey;
              activeLabel = drillSegKey;
              break;
            }
          }
        }
      }
    } else if (
      !warnDetailCovered &&
      !cfgKey &&
      !bubbleBtnKey &&
      !fixedBtnHit &&
      !bubbleCovered &&
      !configCovered &&
      navIdx < 0 &&
      !settingsBtnHit &&
      !pipHit &&
      !brandHit &&
      !warnHit &&
      !bladeHit &&
      !isScanning &&
      !S.driveSwitching &&
      (S.ovA || 0) > 0.5 &&
      S.specC &&
      Array.isArray(S.specC.arcs) &&
      S.specC.arcs.length > 0
    ) {
      const pose = S.poseC || { cx: CX, cy: CY, s: 1 };
      const sc = pose.s || 1;
      const dx = (mx - pose.cx) / sc;
      const dy = (my - pose.cy) / sc;
      const r = Math.hypot(dx, dy);
      const ang = (((Math.atan2(dy, dx) / D2R) % 360) + 360) % 360;
      let bestId = null;
      let bestScore = 0;

      for (const arc of S.specC.arcs) {
        if (arc.ghost) continue;
        const id = arc.bucketId || arc.cat;
        if (!id) continue;
        const a0Norm = ((arc.a0 % 360) + 360) % 360;
        const span = arc.a1 - arc.a0;
        const rel = (((ang - a0Norm) % 360) + 360) % 360;
        const dAng = rel <= span ? 0 : Math.min(rel - span, 360 - rel);
        const baseR0 = arc.baseR0 != null ? arc.baseR0 : arc.r0;
        const baseR1 = arc.baseR1 != null ? arc.baseR1 : arc.r1;
        const dRad = r < baseR0 ? baseR0 - r : r > baseR1 + 5 ? r - (baseR1 + 5) : 0;
        const w = clamp01(1 - Math.max(dAng / 3.0, dRad / 9));
        if (w > bestScore) {
          bestScore = w;
          bestId = id;
        }
      }

      // 若未直接命中环体，继续检查外部类别标签命中（实现标签→扇区双向联动）
      if (!bestId && (S.ovLabelC || 0) > 0.5) {
        for (const arc of S.specC.arcs) {
          const id = arc.bucketId || arc.cat;
          if (!id || !arc.cat) continue;
          const lr = overviewLabelHitRect(arc, pose);
          if (lr && inRect(mx, my, lr, 2)) {
            bestId = id;
            break;
          }
        }
      }

      if (bestId) {
        sectorId = bestId;
        activeLabel = `sector:${bestId}`;
      }
    }

    // 9) 底部安全提示行（仅概览页有效）
    if (onOverview && !activeLabel && !configCovered && (S.footerA || 0) > 0.45 && inRect(mx, my, HOVER_FOOTER_RECT, 0)) {
      footerHit = true;
      activeLabel = 'footer';
    }

    targets.navIdx = navIdx;
    targets.settingsBtn = settingsBtnHit;
    targets.pip = pipHit;
    targets.brand = brandHit;
    targets.warn = warnHit;
    targets.warnDetailClose = warnDetailCloseHit;
    targets.blade = bladeHit;
    targets.bladeNormAng = bladeNormAng;
    targets.footer = footerHit;
    targets.sectorId = sectorId;
    targets.drillSegKey = drillSegKey;
    targets.drillUiAction = drillUiAction;
    targets.drillHitFromLabel = drillHitFromLabel;
    targets.bubbleBtnKey = bubbleBtnKey;
    targets.cfgKey = cfgKey;
    targets.fixedBtn = fixedBtnHit;
    targets.activeLabel = activeLabel;
  }

  /** 按 dt 步进全部悬浮物理弹簧并生成只读渲染态快照 */
  function update(dtReal) {
    const dt = Math.min(Math.max(Number(dtReal) || 0, 0), 0.05);
    lastEvalClock += dt;

    // 1) 顶部导航页签 + 滑移微光底托
    const nmx = targets.navLeft ? targets.mouseLeftX : targets.mouseRightX;
    const nmy = targets.navLeft ? targets.mouseLeftY : targets.mouseRightY;
    const navOut = [];
    for (let i = 0; i < 3; i++) {
      const active = targets.navIdx === i;
      stepSpring(nav[i], active ? 1 : 0, dt, 320, 24);
      let tx = 0;
      let ty = 0;
      if (active && targets.navRects && targets.navRects[i]) {
        const nr = targets.navRects[i];
        const cx = nr.x + nr.w / 2;
        const cy = nr.y - 3;
        tx = clamp01((nmx - (cx - nr.w / 2)) / Math.max(1, nr.w)) * 2 - 1;
        ty = clamp01((nmy - (cy - 12)) / 24) * 2 - 1;
        tx *= 2.0;
        ty *= 1.1;
      }
      stepSpring(navMagX[i], tx, dt, 260, 21);
      stepSpring(navMagY[i], ty, dt, 260, 21);
      navOut.push({
        p: clamp01(nav[i].x),
        overshoot: nav[i].x,
        mx: navMagX[i].x,
        my: navMagY[i].x,
      });
    }

    if (targets.navIdx >= 0 && targets.navRects && targets.navRects[targets.navIdx]) {
      const nr = targets.navRects[targets.navIdx];
      const padX = 8;
      const targetX = nr.x - padX;
      const targetW = Math.min(nr.w + padX * 2, 1277 - targetX);
      if (!navPill.initialized || navPill.a < 0.02) {
        navPill.x.x = targetX;
        navPill.x.v = 0;
        navPill.w.x = targetW;
        navPill.w.v = 0;
        navPill.initialized = true;
      } else {
        stepSpring(navPill.x, targetX, dt, 310, 25);
        stepSpring(navPill.w, targetW, dt, 310, 25);
      }
      navPill.a = stepExp(navPill.a, 1, dt, 18);
    } else {
      navPill.a = stepExp(navPill.a, 0, dt, 16);
      if (navPill.a < 0.005) navPill.initialized = false;
    }

    // 2) 盘芯片（微弹上浮 + 聚光跟随 + 轻弹性回落）
    stepSpring(pip.p, targets.pip ? 1 : 0, dt, 240, 17, 0.82);
    if (targets.pip) {
      const loc = normLocal(nmx, nmy, targets.pipCardRect || HOVER_PIP_RECT);
      if (!pip.wasHover) {
        pip.localX = loc.lx;
        pip.localY = loc.ly;
      } else {
        pip.localX = stepExp(pip.localX, loc.lx, dt, 16);
        pip.localY = stepExp(pip.localY, loc.ly, dt, 16);
      }
      stepSpring(pip.mx, (loc.lx - 0.5) * 3.0, dt, 200, 17);
      stepSpring(pip.my, (loc.ly - 0.5) * 1.6, dt, 200, 17);
    } else {
      stepSpring(pip.mx, 0, dt, 220, 18);
      stepSpring(pip.my, 0, dt, 220, 18);
    }
    pip.wasHover = targets.pip;

    // 3) 品牌 Logo / 设置齿轮钮 / 警告行 / 警告详情展开卡 / 橙色拨片 / 底部安全提示
    stepSpring(brand, targets.brand ? 1 : 0, dt, 260, 20);
    const settingsBtnOut = stepButtonTrack(
      settingsBtn,
      targets.settingsBtn,
      dt,
      nmx,
      nmy,
      targets.settingsBtnRect,
      { stiffness: 320, damping: 20, magPx: 1.5, sheenDur: 0.46 },
    );
    stepSpring(warn.p, targets.warn ? 1 : 0, dt, 280, 22);
    if (targets.warn) {
      if (!warn.wasHover) warn.sheen = 0.001;
      if (warn.sheen > 0 && warn.sheen < 1) warn.sheen = Math.min(1, warn.sheen + dt / 0.62);
    } else if (warn.p.x < 0.02) {
      warn.sheen = 0;
    }
    warn.wasHover = targets.warn;

    // 警告详情展开/收起弹簧（沿用同一套物理积分器，不瞬移）
    stepSpring(warnDetail, targets.warnDetailOpen ? 1 : 0, dt, 300, 22, 0.94);
    const wmx = targets.warnDetailLeft ? targets.mouseLeftX : targets.mouseX;
    const wmy = targets.warnDetailLeft ? targets.mouseLeftY : targets.mouseY;
    const warnDetailCloseOut = stepButtonTrack(
      warnDetailClose,
      targets.warnDetailClose,
      dt,
      wmx,
      wmy,
      targets.warnDetailCloseRect,
      { stiffness: 340, damping: 20, magPx: 1.0, sheenDur: 0.44 },
    );

    // 停靠橙色拨片弹簧外弹 / 微旋跟随
    stepSpring(blade.p, targets.blade ? 1 : 0, dt, 290, 19, 0.88);
    stepSpring(blade.rot, targets.blade ? targets.bladeNormAng : 0, dt, 240, 19, 0.90);
    blade.wasHover = targets.blade;

    stepSpring(footer, targets.footer ? 1 : 0, dt, 240, 22);

    // 4) 圆环扇区 / 展开项目段（与桶键隔离，互不串扰）
    const activeArcKey = targets.drillSegKey || targets.sectorId;
    if (activeArcKey) getSectorSpring(activeArcKey);
    const sectorsOut = {};
    let maxSector = 0;
    let activeSectorId = null;
    for (const [id, sp] of sectorMap.entries()) {
      const val = stepSpring(sp, activeArcKey === id ? 1 : 0, dt, 290, 20);
      const clamped = clamp01(val);
      if (clamped > 0.001 || Math.abs(sp.v) > 0.005) {
        sectorsOut[id] = { p: clamped, overshoot: val };
        if (clamped > maxSector) {
          maxSector = clamped;
          activeSectorId = id;
        }
      }
    }

    // 5) 气泡按钮
    if (targets.bubbleBtnKey) getBubbleTrack(targets.bubbleBtnKey);
    const bubbleBtnsOut = {};
    for (const [key, tr] of bubbleBtnMap.entries()) {
      const isAct = targets.bubbleBtnKey === key;
      const r = targets.bubbleBtnRects.get(key) || null;
      const st = stepButtonTrack(tr, isAct, dt, targets.mouseX, targets.mouseY, r, {
        stiffness: 320,
        damping: 22,
        magPx: 2.0,
        sheenDur: 0.48,
      });
      if (st.p > 0.001 || Math.abs(tr.p.v) > 0.005) {
        bubbleBtnsOut[key] = st;
      }
    }

    // 6) 配置栏控件
    const cfgOut = {};
    for (const [key, tr] of cfgMap.entries()) {
      const isAct = targets.cfgKey === key;
      const r = targets.cfgRects.get(key) || null;
      const isClose = key === 'close';
      const st = stepButtonTrack(tr, isAct, dt, targets.mouseX, targets.mouseY, r, {
        stiffness: isClose ? 340 : 310,
        damping: isClose ? 20 : 22,
        magPx: isClose ? 1.2 : key === 'save' ? 2.2 : 1.6,
        sheenDur: 0.48,
      });
      if (st.p > 0.001 || Math.abs(tr.p.v) > 0.005) {
        cfgOut[key] = st;
      }
    }

    // 7) 底部固定按钮
    const fixedOut = stepButtonTrack(fixedBtn, targets.fixedBtn, dt, targets.mouseX, targets.mouseY, targets.fixedBtnRect, {
      stiffness: 310,
      damping: 22,
      magPx: 2.0,
      sheenDur: 0.48,
    });

    lastFrameSnapshot = {
      clock: lastEvalClock,
      activeLabel: targets.activeLabel,
      nav: navOut,
      navHoverIdx: targets.navIdx,
      navPill: { x: navPill.x.x, w: navPill.w.x, a: clamp01(navPill.a) },
      pip: {
        p: clamp01(pip.p.x),
        overshoot: pip.p.x,
        mx: pip.mx.x,
        my: pip.my.x,
        localX: pip.localX,
        localY: pip.localY,
      },
      brand: { p: clamp01(brand.x), overshoot: brand.x },
      settingsBtn: settingsBtnOut,
      warn: {
        p: clamp01(warn.p.x),
        overshoot: warn.p.x,
        sheen: warn.sheen,
        rect: targets.warnRect,
      },
      warnDetail: {
        p: clamp01(warnDetail.x),
        overshoot: warnDetail.x,
        close: warnDetailCloseOut.p > 0.001 ? warnDetailCloseOut : null,
      },
      blade: {
        p: clamp01(blade.p.x),
        overshoot: blade.p.x,
        rot: blade.rot.x,
      },
      footer: { p: clamp01(footer.x) },
      sectors: sectorsOut,
      maxSector,
      activeSectorId,
      bubbleBtns: bubbleBtnsOut,
      cfg: cfgOut,
      fixedBtn: fixedOut.p > 0.001 ? fixedOut : null,
    };
    return lastFrameSnapshot;
  }

  /** 将平滑扇区悬停数据应用到 S.specC.arcs（同时支持真实扫描数据与快照/demo 假数据） */
  function applyToState(S, L, opts) {
    evaluateTargets(S, L, opts);
    if (!lastFrameSnapshot) update(0);
    const hx = lastFrameSnapshot;
    S.hoverFx = hx;
    if (opts && opts.activePage && opts.activePage !== 'overview') {
      return hx;
    }

    // 同步扇区连续外浮（替代原先瞬间跳变的 0/1 悬停，保留真实扫描与假数据一致手感）
    if (S.specC && Array.isArray(S.specC.arcs) && S.specC.arcs.length > 0 && !opts?.startup && opts?.scanStatus !== 'scanning') {
      let totalBytes = 0;
      let totalSpan = 0;
      for (const a of S.specC.arcs) {
        if (a.ghost) continue;
        if (a.bytes > 0) totalBytes += a.bytes;
        totalSpan += Math.max(0, a.a1 - a.a0);
      }
      let anyPopped = false;
      const drillTransitioning = Boolean(S.analysisDrillMode && S.analysisDrillPhase !== 'active');
      for (const a of S.specC.arcs) {
        if (a.ghost) continue;
        if (a.baseR0 == null) a.baseR0 = a.r0;
        if (a.baseR1 == null) a.baseR1 = a.r1;
        if (drillTransitioning) {
          a.hover = 0;
          a.hoverOvershoot = 0;
          a.r0 = a.baseR0;
          a.r1 = a.baseR1;
          continue;
        }
        const id = a.drillSegment ? (a.interactive ? a.drillKey : null) : (S.analysisDrillMode ? null : (a.bucketId || a.cat));
        const st = id && hx.sectors[id] ? hx.sectors[id] : null;
        const h = st ? st.p : 0;
        const hOver = st ? Math.max(0, st.overshoot) : 0;
        // 统一从基准半径外浮（避免二次累加），带轻微弹性超调感
        a.hover = h;
        a.hoverOvershoot = hOver;
        a.r0 = a.baseR0 + 5.2 * hOver;
        a.r1 = a.baseR1 + 5.2 * hOver;
        if (a.sharePct == null) {
          if (totalBytes > 0 && a.bytes > 0) a.sharePct = (a.bytes / totalBytes) * 100;
          else if (totalSpan > 0) a.sharePct = ((a.a1 - a.a0) / totalSpan) * 100;
        }
        if (h > 0.002) anyPopped = true;
      }
      if (anyPopped) {
        // 悬停扇区排在后面绘制（paintRing 按顺序绘，后画的压在上层，投影更立体）
        S.specC.arcs.sort((x, y) => (x.hover || 0) - (y.hover || 0));
      }
    }

    // 同步停靠橙色拨片悬停外弹 / 微旋 / 辉光（仅在允许停靠交互时从基准几何叠加，离开平滑回稳归零）
    if (S.specC && S.specC.blade && S.spiritDocked && !opts?.startup && opts?.scanStatus !== 'scanning') {
      const bl = S.specC.blade;
      if (bl.baseAng == null) bl.baseAng = bl.ang;
      if (bl.baseRIn == null) bl.baseRIn = bl.rIn;
      if (bl.baseROut == null) bl.baseROut = bl.rOut;
      if (bl.baseHalf == null) bl.baseHalf = bl.half;
      if (bl.baseGlow == null) bl.baseGlow = bl.glow ?? 0;
      if (bl.baseLean == null) bl.baseLean = bl.lean ?? 0;
      const bp = hx.blade ? hx.blade.p : 0;
      const bOv = hx.blade ? Math.max(0, hx.blade.overshoot) : 0;
      const bRot = hx.blade ? hx.blade.rot || 0 : 0;
      if (isBladeInteractive(S, opts) && (bp > 0.001 || bOv > 0.001)) {
        bl.rIn = bl.baseRIn + 3.0 * bOv;
        bl.rOut = bl.baseROut + 5.2 * bOv;
        bl.half = bl.baseHalf + 0.65 * bOv;
        bl.ang = bl.baseAng - 2.0 * bOv + 1.4 * bRot;
        bl.lean = bl.baseLean + 2.4 * bOv + 2.0 * bRot;
        bl.glow = Math.max(bl.baseGlow, 0.82 * bp);
        bl.hover = bp;
        // 气泡尾巴若原本指向停靠拨片外弧，随拨片悬停外弹保持轻吻外缘，避免白尾巴刺入橙色三角内部
        if (
          S.aiBubble &&
          Array.isArray(S.aiBubble.tip) &&
          S.aiBubble.kind !== 'running' &&
          S.aiBubble.kind !== 'rescanRunning'
        ) {
          const pose = S.poseC || { cx: CX, cy: CY, s: 1 };
          const sc = pose.s || 1;
          const baseTipX = pose.cx + (bl.baseROut - 3) * sc * Math.cos(bl.baseAng * D2R);
          const baseTipY = pose.cy + (bl.baseROut - 3) * sc * Math.sin(bl.baseAng * D2R);
          if (Math.hypot(S.aiBubble.tip[0] - baseTipX, S.aiBubble.tip[1] - baseTipY) < 16) {
            const tipR = bl.rOut - 0.5;
            const tipAng = (bl.ang + (bl.lean || 0) * 0.55) * D2R;
            S.aiBubble.tip = [
              pose.cx + tipR * sc * Math.cos(tipAng),
              pose.cy + tipR * sc * Math.sin(tipAng),
            ];
          }
        }
      } else {
        bl.rIn = bl.baseRIn;
        bl.rOut = bl.baseROut;
        bl.half = bl.baseHalf;
        bl.ang = bl.baseAng;
        bl.lean = bl.baseLean;
        bl.glow = bl.baseGlow;
        bl.hover = 0;
      }
    }

    // 同步警告详情展开弹簧进度与关闭钮悬浮态
    if (S.warnDetail) {
      S.warnDetail.p = hx.warnDetail ? hx.warnDetail.p : 0;
      S.warnDetail.overshoot = hx.warnDetail ? hx.warnDetail.overshoot : 0;
      S.warnDetail.closeFx = hx.warnDetail ? hx.warnDetail.close : null;
    }

    // 同步气泡按钮悬停标记与连续值（兼容键盘导航确认气泡时的显式焦点态）
    if (S.aiBubble && Array.isArray(S.aiBubble.buttons)) {
      for (const b of S.aiBubble.buttons) {
        const st = hx.bubbleBtns[b.key];
        b.hov = Boolean(targets.bubbleBtnKey === b.key || b.keyboardFocus);
        b.hovFx = st || null;
      }
      S.aiBubble.hoverKey = targets.bubbleBtnKey || S.aiBubble.buttons.find((b) => b.keyboardFocus)?.key || null;
    }

    if (S.fixedAction) {
      S.fixedAction.hov = Boolean(targets.fixedBtn);
      S.fixedAction.hovFx = hx.fixedBtn || null;
    }

    return hx;
  }

  function getDebugSnapshot() {
    const hx = lastFrameSnapshot;
    if (!hx) {
      return {
        activeLabel: null,
        nav: [0, 0, 0],
        pip: 0,
        brand: 0,
        settingsBtn: 0,
        warn: 0,
        warnDetail: 0,
        warnDetailClose: 0,
        blade: 0,
        bladeOvershoot: 0,
        footer: 0,
        maxSector: 0,
        activeSectorId: null,
        bubbleBtns: {},
        cfg: {},
      };
    }
    const r3 = (v) => Math.round((v || 0) * 1000) / 1000;
    const bubbleBtns = {};
    for (const [k, v] of Object.entries(hx.bubbleBtns)) bubbleBtns[k] = r3(v.p);
    const cfg = {};
    for (const [k, v] of Object.entries(hx.cfg)) cfg[k] = r3(v.p);
    return {
      activeLabel: hx.activeLabel,
      nav: hx.nav.map((n) => r3(n.p)),
      navPillA: r3(hx.navPill.a),
      pip: r3(hx.pip.p),
      brand: r3(hx.brand.p),
      settingsBtn: hx.settingsBtn ? r3(hx.settingsBtn.p) : 0,
      warn: r3(hx.warn.p),
      warnDetail: hx.warnDetail ? r3(hx.warnDetail.p) : 0,
      warnDetailClose: hx.warnDetail && hx.warnDetail.close ? r3(hx.warnDetail.close.p) : 0,
      blade: hx.blade ? r3(hx.blade.p) : 0,
      bladeOvershoot: hx.blade ? r3(hx.blade.overshoot) : 0,
      footer: r3(hx.footer.p),
      maxSector: r3(hx.maxSector),
      activeSectorId: hx.activeSectorId,
      sectorTarget: targets.sectorId,
      drillTarget: targets.drillSegKey,
      drillUiAction: targets.drillUiAction,
      drillHitFromLabel: targets.drillHitFromLabel,
      bubbleBtns,
      cfg,
      fixedBtn: hx.fixedBtn ? r3(hx.fixedBtn.p) : 0,
    };
  }

  return {
    evaluateTargets,
    update,
    applyToState,
    clearTargets,
    getDebugSnapshot,
    getCurrent: () => lastFrameSnapshot,
    sectorTarget: () => targets.sectorId,
    drillTarget: () => targets.drillSegKey,
    drillUiAction: () => targets.drillUiAction,
    drillHitFromLabel: () => targets.drillHitFromLabel,
  };
}

export { E, lerp };
