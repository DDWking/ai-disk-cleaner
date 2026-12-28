// 切盘扫描新盘符（+ 同轮证据就绪落定门槛）Demo 动画原型。
// 严格限定在 js/demo/ 内：复用 Demo 现有数据、几何、3D 轨道飞行、拨片与气泡语言，不接真实后端、不改动真实应用代码。
//
// 核心状态机（新规则 C：扫描/整理完成前禁止切盘，底部「停止」为逃生口）：
//   startup_splash ─(容量100%)→ startup_preparing_evidence ─(同轮 evidenceReady)→ startup_wake ─→ idle(C: cached)
//                                                          └─(evidenceFailed)───→ evidence_failed(C:)
//
//   idle(C:) ─(点左上盘芯片)→ switching(0.72s 双环交换飞行)
//            ├─ 目标盘已缓存(complete & evidenceReady) ──→ idle(目标盘完整态，不重扫)
//            └─ 目标盘未扫完(unscanned/stopped/failed) ──→ scanning(新盘扫描中，无分母用访问数推进；锁切盘，底部停止可用)
//                   ├─(点左上芯片)───────────────────────→ 忽略（零状态变化、无飞行、无 scanId 变化）
//                   ├─(点底部停止)───────────────────────→ stopped(收起底部条，停靠「重新扫描」，解锁切盘)
//                   └─(容量扫完)─────────────────────────→ preparing_evidence(弧停100%不超；锁切盘，底部停止可用)
//                          ├─(点左上芯片)────────────────→ 忽略（零状态变化）
//                          ├─(同轮 evidenceReady)────────→ settling(0.38s 扇区变形+数字滚动；允许切盘) ─→ idle(完整态+缓存)
//                          ├─(同轮 evidenceFailed)───────→ evidence_failed(不进完整态，停靠「补建索引/重扫」，解锁切盘)
//                          └─(点底部停止)────────────────→ stopped(收起底部条，停靠「重新扫描」，解锁切盘)

import { CATS_C, CATS_D, DISK, FOLDER_D_TOTAL, FOLDER_TOTAL, OTHER_DISK, TL } from './data.js';
import { CX, CY, PIP, RING, SEAM, buildLayout } from './layout.js';
import { D2R, E, clamp01, lerp, mix, seg, setPixelRatio, spring, text, win01 } from './kit.js';
import { LOGO_COLORS, computeSplashFrame, paintLogoSplash } from './logoSplash.js';
import { mixPose } from './ring.js';
import { BLADE_REST, OV_C, OV_D, computeState } from './state.js';
import {
  paintBackdrop,
  paintBrand,
  paintBubbles,
  paintCursor,
  paintNav,
  paintOverview,
  paintSplashCaption,
} from './ui.js';

const TAU = Math.PI * 2;
const FIXED_ANCHOR = Object.freeze({ x: 900, y: 176 });

/** 与 Demo 现有参数完全同源的时序与几何常量（导出供验收与报告核对）。 */
export const DRIVE_SCAN_DEMO_PARAMS = Object.freeze({
  // 启动段（保持与 Demo 原版完全一致：只扫系统盘 C:，弧与 % 同源于 headDeg）
  initialHold: 0.16,
  sweepDuration: 2.0,
  sweepGamma: 0.74,
  t0: 2.16,
  startupEvidenceHold: 0.48, // 启动容量 100% 后停在「正在整理扫描证据」的 Demo 演示时长
  wakeDuration: 1.0, // TL.wake = [0, 1.0]

  // 切盘飞行段（100% 复用 Demo data.js TL.swap / ring.js mixPose / layout.js PIP）
  swapDuration: TL.swap, // 0.72s
  swapEase: 'inOutCubic',
  swapBulgeFactor: 0.16,
  swapYawDeg: 34,
  perspectiveF: 1500,
  pipScale: PIP.s, // 0.065
  bladeRestDeg: BLADE_REST, // 319°
  labelOutDur: 0.18,
  labelInStart: TL.swap - 0.1, // 0.62s
  labelInEnd: TL.swap + 0.25, // 0.97s
  pipCrossfadeStart: 0.35,
  pipCrossfadeSpan: 0.3,
  rippleDuration: 0.5,

  // 切盘新盘扫描 + 证据整理 + 收尾变形落定
  scanDuration: 2.1, // 新盘扫描可见推进时长（无分母按访问数推进）
  evidenceHoldDuration: 0.6, // 容量 100% 后等待同轮 evidenceReady 的停留时长
  settleDuration: 0.38, // 同源 Demo state.js mSwap / driveSwitch.js 0.38s 扇区变形 + 数字滚动
  stopParkDuration: 0.55, // 点击停止或证据失败后拨片滑回 BLADE_REST 的时长
});

/** Demo 夹具盘定义（沿用 Demo data.js 的 DISK / OTHER_DISK / CATS_C / CATS_D，无真实路径/用户名）。 */
export const DRIVE_SCAN_DEMO_DRIVES = Object.freeze({
  C: Object.freeze({
    key: 'C',
    letter: DISK.letter,
    name: DISK.name,
    totalGb: FOLDER_TOTAL, // 762
    cats: CATS_C,
    ov: OV_C,
    visitedTotal: 2841206,
    defaultScanMode: 'mft',
  }),
  D: Object.freeze({
    key: 'D',
    letter: OTHER_DISK.letter,
    name: OTHER_DISK.name,
    totalGb: FOLDER_D_TOTAL, // 1124
    cats: CATS_D,
    ov: OV_D,
    visitedTotal: 1964800,
    defaultScanMode: 'directory', // 无分母口径：用已访问数推进，不编百分比
  }),
});

// D:/C: 模拟扫描阶段的各桶渐进权重（确保扫描中比例动态演化、完成时经 0.38s 平滑变形到最终比例）
const LIVE_BUCKET_CURVES = [
  { start: 0.0, end: 0.72, interimFactor: 0.91 },
  { start: 0.1, end: 0.84, interimFactor: 0.94 },
  { start: 0.22, end: 0.92, interimFactor: 0.88 },
  { start: 0.34, end: 0.96, interimFactor: 0.95 },
  { start: 0.48, end: 1.0, interimFactor: 0.92 },
];

const EMPTY_ITEMS = Array.from({ length: 6 }, () => ({
  labelA: 0,
  tagA: 0,
  incP: 0,
  keepP: 0,
  expand: 0,
  pulse: 0,
}));

function fmtInt(n) {
  return String(Math.max(0, Math.round(Number(n) || 0))).replace(/\B(?=(\d{3})+(?!\d))/g, ',');
}

function inRect(x, y, r, pad = 2) {
  return Boolean(r && x >= r.x - pad && x <= r.x + r.w + pad && y >= r.y - pad && y <= r.y + r.h + pad);
}

function unwrapAngleNear(target, from) {
  const delta = ((((target - from + 180) % 360) + 360) % 360) - 180;
  return from + delta;
}

function tailAttach(x, y, w, h, tx, ty) {
  if (tx < x) return [x, Math.max(y, Math.min(y + h, ty))];
  if (tx > x + w) return [x + w, Math.max(y, Math.min(y + h, ty))];
  if (ty < y) return [Math.max(x, Math.min(x + w, tx)), y];
  if (ty > y + h) return [Math.max(x, Math.min(x + w, tx)), y + h];
  const dL = tx - x;
  const dR = x + w - tx;
  const dT = ty - y;
  const dB = y + h - ty;
  const m = Math.min(dL, dR, dT, dB);
  if (m === dL) return [x, ty];
  if (m === dR) return [x + w, ty];
  if (m === dT) return [tx, y];
  return [tx, y + h];
}

function tailBasePts(x, y, w, h, ax, ay) {
  const horizontalEdge = ax <= x + 0.01 || ax >= x + w - 0.01;
  if (horizontalEdge) {
    return [
      [ax, Math.max(y + 14, ay - 7)],
      [ax, Math.min(y + h - 14, ay + 7)],
    ];
  }
  return [
    [Math.max(x + 14, ax - 7), ay],
    [Math.min(x + w - 14, ax + 7), ay],
  ];
}

function fixedBubbleShortTail(bx, by, bw, bh) {
  const cbx = bx + bw / 2;
  const cby = by + bh / 2;
  let dx = CX - cbx;
  let dy = CY - cby;
  const dl = Math.hypot(dx, dy) || 1;
  dx /= dl;
  dy /= dl;
  const tEdge = Math.min(bw / 2 / Math.abs(dx), bh / 2 / Math.abs(dy));
  const ax = cbx + dx * tEdge;
  const ay = cby + dy * tEdge;
  const tailBase = tailBasePts(bx, by, bw, bh, ax, ay);
  return { tip: [ax + dx * 18, ay + dy * 18], tailBase };
}

function buildCompleteArcs(drive, det = 1) {
  const gap = 0.9;
  return drive.ov.arcs.map((cat) => ({
    a0: cat.a0 + gap / 2,
    a1: cat.a1 - gap / 2,
    r0: RING.in,
    r1: RING.out,
    color: cat.color,
    rc: 3,
    cat: cat.id,
    val: String(Math.round(cat.gb)),
    valA: det,
    labelAt: cat.labelAt !== undefined ? cat.labelAt : cat.id === 'misc' ? 334 : undefined,
    alpha: 1,
    hover: 0,
  }));
}

function buildUnscannedChipArcs() {
  // 未扫描盘在芯片泊位与起飞期用中性浅灰单环（绝不冒充已扫完的五类彩环）
  return [
    {
      a0: SEAM + 1.5,
      a1: SEAM + 358.5,
      r0: RING.in,
      r1: RING.out,
      color: '#d8d3c8',
      rc: 3,
      cat: null,
      val: '',
      valA: 0,
      alpha: 1,
      hover: 0,
    },
  ];
}

function computeLiveScanSnapshot(drive, uRaw, fullCircle = false) {
  const u = clamp01(uRaw);
  const visited = Math.round(drive.visitedTotal * Math.pow(u, 0.72));
  const fillDeg = fullCircle ? 360 : 12 + 324 * E.inOutSine(u);
  const bucketGbs = drive.cats.map((c, idx) => {
    const curve = LIVE_BUCKET_CURVES[idx] || LIVE_BUCKET_CURVES[LIVE_BUCKET_CURVES.length - 1];
    const p = E.outCubic(seg(u, curve.start, curve.end));
    return c.gb * curve.interimFactor * p;
  });
  const discoveredGb = bucketGbs.reduce((s, v) => s + v, 0);
  const sum = discoveredGb > 0.01 ? discoveredGb : 1;
  const gap = 0.9;
  let a = SEAM;
  const arcs = [];
  let activeCatName = drive.cats[0].name;
  for (let i = 0; i < drive.cats.length; i++) {
    const gb = bucketGbs[i];
    if (gb <= 0.05) continue;
    const span = (gb / sum) * fillDeg;
    const a0 = a;
    const a1 = a + span;
    a = a1;
    activeCatName = drive.cats[i].name;
    if (span <= 0.5) continue;
    arcs.push({
      a0: a0 + Math.min(gap / 2, span * 0.15),
      a1: a1 - Math.min(gap / 2, span * 0.15),
      r0: RING.in,
      r1: RING.out,
      color: drive.cats[i].color,
      rc: 3,
      cat: drive.cats[i].id,
      val: '',
      valA: 0,
      labelAt: drive.cats[i].labelAt,
      alpha: 1,
      hover: 0,
    });
  }
  const track =
    fillDeg < 359.5
      ? { a0: SEAM + fillDeg, a1: SEAM + 360, r0: RING.in, r1: RING.out, alpha: 1 }
      : null;
  return {
    u,
    visited,
    discoveredGb: fullCircle ? drive.totalGb : discoveredGb,
    fillDeg,
    arcs,
    track,
    activeCatName,
  };
}

function morphArcsToFinal(fromArcs, drive, m) {
  const targetArcs = buildCompleteArcs(drive, 1);
  const byCat = new Map();
  for (const fa of fromArcs || []) {
    if (fa.cat) byCat.set(fa.cat, fa);
  }
  return targetArcs.map((t) => {
    const f = byCat.get(t.cat);
    const a0 = f ? lerp(f.a0, t.a0, m) : lerp(SEAM + 360, t.a0, m);
    const a1 = Math.max(a0 + 0.3, f ? lerp(f.a1, t.a1, m) : lerp(SEAM + 360, t.a1, m));
    return {
      ...t,
      a0,
      a1,
      valA: E.outCubic(m),
      alpha: 1,
    };
  });
}

function pipSubtitleFor(slot, drive) {
  if (slot.status === 'complete' && slot.evidenceReady) {
    return `已扫完 · ${drive.totalGb} GB`;
  }
  if (slot.status === 'stopped') {
    return '未扫完 · 点击继续';
  }
  if (slot.status === 'evidence_failed') {
    return '索引未就绪 · 点击重扫';
  }
  return '未扫描 · 点击扫描';
}

function makeDriveSlot(key) {
  return {
    key,
    status: 'unscanned', // 'unscanned' | 'scanning' | 'preparing_evidence' | 'complete' | 'stopped' | 'evidence_failed'
    scanId: 0,
    capacityComplete: false,
    capacityScanId: 0,
    evidenceReady: false,
    evidenceScanId: 0,
    evidenceError: null,
    visited: 0,
    discoveredGb: 0,
    hasCachedComplete: false,
    completeCount: 0,
  };
}

/**
 * 创建「切盘扫描新盘符 + 同轮证据就绪落定」Demo 控制器。
 * 支持确定性 step(dt) 驱动与交互点击（左上盘芯片 / 底部停止 / 停靠气泡重扫与补建索引）。
 */
export function createDriveScanDemo(options = {}) {
  const cfg = {
    width: options.width ?? 1280,
    height: options.height ?? 800,
    topbarLeft: options.topbarLeft ?? true,
    accent: options.accent ?? '#f25408',
    brandName: options.brandName ?? '大扫货',
    backdrop: options.backdrop ?? 'ceramic',
    logoScale: options.logoScale ?? 1.25,
    breath: options.breath ?? 1,
    scanDuration: options.scanDuration ?? DRIVE_SCAN_DEMO_PARAMS.scanDuration,
    evidenceHoldDuration: options.evidenceHoldDuration ?? DRIVE_SCAN_DEMO_PARAMS.evidenceHoldDuration,
    startupEvidenceHold: options.startupEvidenceHold ?? DRIVE_SCAN_DEMO_PARAMS.startupEvidenceHold,
    autoEvidenceOutcome: options.autoEvidenceOutcome ?? 'ready', // 'ready' | 'failed' | 'manual'
    dScanMode: options.dScanMode ?? DRIVE_SCAN_DEMO_DRIVES.D.defaultScanMode, // 'directory' | 'mft'
  };

  const slots = {
    C: makeDriveSlot('C'),
    D: makeDriveSlot('D'),
  };

  const st = {
    clock: 0,
    phase: 'startup_splash', // 'startup_splash' | 'startup_preparing_evidence' | 'startup_wake' | 'idle' | 'switching' | 'scanning' | 'preparing_evidence' | 'settling' | 'stopped' | 'evidence_failed'
    activeDrive: 'C',
    activeScanId: 1,
    nextScanId: 1,
    switchSeq: 0,
    autoEvidenceOutcome: cfg.autoEvidenceOutcome,

    // 启动段状态
    startupClock: 0,
    startupEvidenceElapsed: 0,
    wakeElapsed: 0,

    // 切盘飞行状态
    fromDrive: 'C',
    toDrive: 'D',
    flightElapsed: 0,
    flightDuration: DRIVE_SCAN_DEMO_PARAMS.swapDuration,
    startPoseC: null,
    startPoseD: null,
    startDetC: 1,
    startDetD: 0,
    lastPoseC: null,
    lastPoseD: null,
    lastDetC: 1,
    lastDetD: 0,
    heroMix: 0,
    swapDirection: 'toD',
    postLandElapsed: 999,
    landedWithCache: false,

    // 新盘扫描 / 整理证据 / 收尾变形 / 停止泊位状态
    scanElapsed: 0,
    scanMode: cfg.dScanMode,
    evidenceElapsed: 0,
    settleElapsed: 0,
    settleFromArcs: null,
    settleFromGb: 0,
    settleBladeFrom: BLADE_REST,
    parkElapsed: 0,
    parkBladeFrom: BLADE_REST,
    liveBladeAng: BLADE_REST,

    // 交互反馈
    mouse: { x: 0, y: 0, inside: false },
    ripples: [],
    lastBubble: null,
    lastFixedAction: null,
    lastLayout: null,

    // 验收遥测
    telemetry: {
      switchCount: 0,
      reverseSwitchCount: 0,
      blockedSwitchWhileScanningCount: 0,
      scanStartCountByDrive: { C: 1, D: 0 },
      cacheHitSwitchCount: 0,
      stopCount: 0,
      rescanCount: 0,
      rebuildIndexCount: 0,
      evidenceReadyCount: 0,
      evidenceFailedCount: 0,
      staleEventsDropped: 0,
      phaseHistory: ['startup_splash'],
    },
  };

  // 启动首扫：仅系统盘 C:（不预扫 D:）
  slots.C.status = 'scanning';
  slots.C.scanId = 1;

  function recordPhase(next) {
    if (st.phase !== next) {
      st.phase = next;
      st.telemetry.phaseHistory.push(next);
    }
  }

  function allocateScanId(driveKey) {
    st.nextScanId += 1;
    st.activeScanId = st.nextScanId;
    st.telemetry.scanStartCountByDrive[driveKey] = (st.telemetry.scanStartCountByDrive[driveKey] || 0) + 1;
    return st.activeScanId;
  }

  function addRipple(x, y) {
    st.ripples.push({ x, y, elapsed: 0 });
  }

  function pipPoseOf(L) {
    const pip = L && L.pip ? L.pip : PIP;
    return { cx: pip.cx, cy: pip.cy, s: pip.s, tilt: 0, yaw: 0 };
  }

  function centerPoseNow() {
    const breath = 1 + cfg.breath * 0.008 * Math.sin((TAU * st.clock) / 3.4);
    return { cx: CX, cy: CY, s: breath, tilt: 0, yaw: 0 };
  }

  function startDriveScan(driveKey, mode = null) {
    const drive = DRIVE_SCAN_DEMO_DRIVES[driveKey];
    const slot = slots[driveKey];
    const sid = allocateScanId(driveKey);
    slot.status = 'scanning';
    slot.scanId = sid;
    slot.capacityComplete = false;
    slot.capacityScanId = 0;
    slot.evidenceReady = false;
    slot.evidenceScanId = 0;
    slot.evidenceError = null;
    slot.visited = 0;
    slot.discoveredGb = 0;
    slot.hasCachedComplete = false;

    st.activeDrive = driveKey;
    st.scanElapsed = 0;
    st.evidenceElapsed = 0;
    st.scanMode = mode || (driveKey === 'D' ? cfg.dScanMode : drive.defaultScanMode);
    st.liveBladeAng = BLADE_REST;
    recordPhase('scanning');
    return sid;
  }

  function enterSettlingFromEvidence(driveKey) {
    const drive = DRIVE_SCAN_DEMO_DRIVES[driveKey];
    const slot = slots[driveKey];
    // 硬性同轮门槛：必须容量完成 AND 证据就绪 AND scanId 一致
    if (!slot.capacityComplete || !slot.evidenceReady || slot.capacityScanId !== slot.evidenceScanId || slot.evidenceScanId !== st.activeScanId) {
      return false;
    }
    const snap = computeLiveScanSnapshot(drive, 1, true);
    st.settleFromArcs = snap.arcs;
    st.settleFromGb = Math.max(0, slot.discoveredGb || drive.totalGb * 0.92);
    st.settleBladeFrom = st.liveBladeAng;
    st.settleElapsed = 0;
    recordPhase('settling');
    return true;
  }

  function enterEvidenceFailed(driveKey, reason = '索引目录未能完成校验') {
    const slot = slots[driveKey];
    slot.status = 'evidence_failed';
    slot.evidenceReady = false;
    slot.evidenceError = reason;
    slot.hasCachedComplete = false;
    st.parkBladeFrom = st.liveBladeAng;
    st.parkElapsed = 0;
    st.telemetry.evidenceFailedCount += 1;
    recordPhase('evidence_failed');
  }

  /**
   * 外部/脚本注入同轮扫描或证据事件，用于严格验证：
   * - 旧盘 / 旧 scanId 迟到事件 100% 丢弃（绝不污染当前盘）；
   * - 同轮 capacityComplete + evidenceReady 才允许落定；
   * - 同轮 evidenceFailed 进入 evidence_failed 出口。
   */
  function deliverEvent(ev) {
    if (!ev || typeof ev !== 'object') return false;
    const sid = Number(ev.scanId || 0);
    const dk = ev.driveKey;
    const validRound = sid > 0 && sid === st.activeScanId && dk === st.activeDrive;
    if (!validRound) {
      st.telemetry.staleEventsDropped += 1;
      return false;
    }
    const slot = slots[dk];
    if (ev.kind === 'progress') {
      if (st.phase !== 'scanning') {
        st.telemetry.staleEventsDropped += 1;
        return false;
      }
      if (Number.isFinite(ev.visited)) slot.visited = Math.max(slot.visited, ev.visited);
      if (Number.isFinite(ev.discoveredGb)) slot.discoveredGb = Math.max(slot.discoveredGb, ev.discoveredGb);
      return true;
    }
    if (ev.kind === 'evidence_ready') {
      if (st.phase === 'startup_preparing_evidence' && dk === 'C') {
        slot.evidenceReady = true;
        slot.evidenceScanId = sid;
        st.telemetry.evidenceReadyCount += 1;
        st.wakeElapsed = 0;
        recordPhase('startup_wake');
        return true;
      }
      if (st.phase === 'preparing_evidence' || st.phase === 'scanning') {
        slot.evidenceReady = true;
        slot.evidenceScanId = sid;
        st.telemetry.evidenceReadyCount += 1;
        if (slot.capacityComplete && slot.capacityScanId === sid) {
          enterSettlingFromEvidence(dk);
        }
        return true;
      }
      st.telemetry.staleEventsDropped += 1;
      return false;
    }
    if (ev.kind === 'evidence_failed') {
      if (st.phase === 'startup_preparing_evidence' && dk === 'C') {
        // 启动证据失败时先展开进首页骨架并直接进入 evidence_failed（绝不假装完整）
        st.activeDrive = 'C';
        st.heroMix = 0;
        enterEvidenceFailed('C', ev.reason || '启动目录索引生成失败');
        return true;
      }
      if (st.phase === 'preparing_evidence' || st.phase === 'scanning') {
        enterEvidenceFailed(dk, ev.reason || '目录索引生成失败');
        return true;
      }
      st.telemetry.staleEventsDropped += 1;
      return false;
    }
    return false;
  }

  /**
   * 规则 C：仅允许在 idle / settling / stopped / evidence_failed / switching 切盘；
   * 启动段与 scanning / preparing_evidence 一律禁止切盘（底部「停止」为逃生口）。
   */
  function canSwitchDriveNow() {
    return (
      st.phase === 'idle' ||
      st.phase === 'settling' ||
      st.phase === 'stopped' ||
      st.phase === 'evidence_failed' ||
      st.phase === 'switching'
    );
  }

  /** 点击左上盘芯片：在允许切盘状态下于 C: ↔ D: 间切换（扫描与整理证据阶段一律无效）。 */
  function triggerSwitch(L = st.lastLayout) {
    if (!canSwitchDriveNow()) {
      if (st.phase === 'scanning' || st.phase === 'preparing_evidence') {
        st.telemetry.blockedSwitchWhileScanningCount += 1;
      }
      return false;
    }
    const pip = L && L.pip ? L.pip : PIP;
    addRipple(pip.cx, pip.cy);

    const cPose = centerPoseNow();
    const pPose = pipPoseOf(L);

    if (st.phase === 'switching') {
      // 飞行中反点切回：从当前实时 pose / det 无跳变接续，废止未落地目标
      const prevFrom = st.fromDrive;
      const prevTo = st.toDrive;
      st.switchSeq += 1;
      st.telemetry.switchCount += 1;
      st.telemetry.reverseSwitchCount += 1;
      st.activeScanId = ++st.nextScanId; // 废止任何旧 scanId
      st.fromDrive = prevTo;
      st.toDrive = prevFrom;
      st.activeDrive = st.toDrive;
      st.swapDirection = st.toDrive === 'D' ? 'toD' : 'toC';
      st.startPoseC = st.lastPoseC ? { ...st.lastPoseC } : { ...cPose };
      st.startPoseD = st.lastPoseD ? { ...st.lastPoseD } : { ...pPose };
      st.startDetC = st.lastDetC;
      st.startDetD = st.lastDetD;

      const targetStart = st.toDrive === 'D' ? st.startPoseD : st.startPoseC;
      const fullDist = Math.hypot(cPose.cx - pPose.cx, cPose.cy - pPose.cy) || 1;
      const remDist = Math.hypot(cPose.cx - targetStart.cx, cPose.cy - targetStart.cy);
      const ratio = clamp01(remDist / fullDist);
      st.flightDuration = DRIVE_SCAN_DEMO_PARAMS.swapDuration * (0.45 + 0.55 * ratio);
      st.flightElapsed = 0;
      return true;
    }

    // settling 期间扫描与证据均已完成，允许中途切盘并保留该盘已完成缓存
    if (st.phase === 'settling') {
      const curDrive = DRIVE_SCAN_DEMO_DRIVES[st.activeDrive];
      const curSlot = slots[st.activeDrive];
      if (curSlot.capacityComplete && curSlot.evidenceReady && curSlot.capacityScanId === curSlot.evidenceScanId) {
        curSlot.status = 'complete';
        curSlot.hasCachedComplete = true;
        curSlot.discoveredGb = curDrive.totalGb;
        curSlot.visited = curDrive.visitedTotal;
        curSlot.completeCount += 1;
      }
      st.activeScanId = ++st.nextScanId;
    }

    const fromKey = st.activeDrive;
    const toKey = fromKey === 'C' ? 'D' : 'C';
    st.switchSeq += 1;
    st.telemetry.switchCount += 1;
    st.fromDrive = fromKey;
    st.toDrive = toKey;
    st.activeDrive = toKey;
    st.swapDirection = toKey === 'D' ? 'toD' : 'toC';

    st.startPoseC = fromKey === 'C' ? { ...cPose } : { ...pPose };
    st.startPoseD = fromKey === 'D' ? { ...cPose } : { ...pPose };
    st.startDetC = fromKey === 'C' ? 1 : 0;
    st.startDetD = fromKey === 'D' ? 1 : 0;
    st.flightDuration = DRIVE_SCAN_DEMO_PARAMS.swapDuration;
    st.flightElapsed = 0;
    st.postLandElapsed = 999;
    st.landedWithCache = false;
    recordPhase('switching');
    return true;
  }

  /** 点击底部固定「停止」按钮（扫描中或整理证据阶段均可用）。 */
  function triggerStop() {
    if (st.phase !== 'scanning' && st.phase !== 'preparing_evidence') return false;
    if (st.lastFixedAction && st.lastFixedAction.btn) {
      const b = st.lastFixedAction.btn;
      addRipple(b.x + b.w / 2, b.y + b.h / 2);
    }
    const slot = slots[st.activeDrive];
    slot.status = 'stopped';
    slot.capacityComplete = false;
    slot.evidenceReady = false;
    slot.hasCachedComplete = false;
    st.activeScanId = ++st.nextScanId; // 立即废止当前扫描轮次
    st.parkBladeFrom = st.liveBladeAng;
    st.parkElapsed = 0;
    st.telemetry.stopCount += 1;
    recordPhase('stopped');
    return true;
  }

  /** 点击停靠气泡「重新扫描」或「补建索引」。 */
  function triggerRescan(kind = 'rescan') {
    if (st.phase !== 'stopped' && st.phase !== 'evidence_failed' && st.phase !== 'idle') return false;
    if (st.lastBubble && st.lastBubble.buttons) {
      const btn = st.lastBubble.buttons.find((b) => b.key === kind) || st.lastBubble.buttons[0];
      if (btn && btn.r) addRipple(btn.r.x + btn.r.w / 2, btn.r.y + btn.r.h / 2);
    }
    if (kind === 'rebuildIndex') st.telemetry.rebuildIndexCount += 1;
    else st.telemetry.rescanCount += 1;
    return startDriveScan(st.activeDrive);
  }

  function setAutoEvidenceOutcome(outcome) {
    st.autoEvidenceOutcome = outcome;
  }

  function finishFlight() {
    const targetKey = st.toDrive;
    const slot = slots[targetKey];
    st.activeDrive = targetKey;
    st.heroMix = targetKey === 'D' ? 1 : 0;
    st.lastDetC = targetKey === 'C' ? 1 : 0;
    st.lastDetD = targetKey === 'D' ? 1 : 0;
    st.postLandElapsed = 0;

    if (slot.status === 'complete' && slot.hasCachedComplete && slot.evidenceReady) {
      // 已扫完且证据就绪的盘（默认假设：切回已扫系统盘命中缓存，只走飞行 + 落定，不重扫）
      st.landedWithCache = true;
      st.telemetry.cacheHitSwitchCount += 1;
      recordPhase('idle');
      return;
    }

    // 未扫完 / 已停止 / 证据失败的盘：落位后进入新盘扫描中状态
    st.landedWithCache = false;
    startDriveScan(targetKey);
  }

  function step(dtRaw) {
    const dt = Math.min(Math.max(Number(dtRaw) || 0, 0), 0.1);
    st.clock += dt;
    for (const rp of st.ripples) rp.elapsed += dt;
    st.ripples = st.ripples.filter((rp) => rp.elapsed < DRIVE_SCAN_DEMO_PARAMS.rippleDuration);

    if (st.postLandElapsed < 2) st.postLandElapsed += dt;

    if (st.phase === 'startup_splash') {
      st.startupClock += dt;
      const frame = computeSplashFrame(st.startupClock, {
        initialHold: DRIVE_SCAN_DEMO_PARAMS.initialHold,
        sweepDuration: DRIVE_SCAN_DEMO_PARAMS.sweepDuration,
        sweepGamma: DRIVE_SCAN_DEMO_PARAMS.sweepGamma,
      });
      slots.C.visited = Math.round(frame.progress * DRIVE_SCAN_DEMO_DRIVES.C.visitedTotal);
      if (st.startupClock >= DRIVE_SCAN_DEMO_PARAMS.t0) {
        slots.C.capacityComplete = true;
        slots.C.capacityScanId = st.activeScanId;
        slots.C.status = 'preparing_evidence';
        st.startupEvidenceElapsed = 0;
        recordPhase('startup_preparing_evidence');
      }
      return;
    }

    if (st.phase === 'startup_preparing_evidence') {
      st.startupEvidenceElapsed += dt;
      if (st.autoEvidenceOutcome !== 'manual' && st.startupEvidenceElapsed >= cfg.startupEvidenceHold) {
        if (st.autoEvidenceOutcome === 'failed') {
          deliverEvent({ kind: 'evidence_failed', scanId: st.activeScanId, driveKey: 'C', reason: '系统盘索引整理失败' });
        } else {
          deliverEvent({ kind: 'evidence_ready', scanId: st.activeScanId, driveKey: 'C' });
        }
      }
      return;
    }

    if (st.phase === 'startup_wake') {
      st.wakeElapsed += dt;
      if (st.wakeElapsed >= DRIVE_SCAN_DEMO_PARAMS.wakeDuration) {
        slots.C.status = 'complete';
        slots.C.hasCachedComplete = true;
        slots.C.discoveredGb = DRIVE_SCAN_DEMO_DRIVES.C.totalGb;
        slots.C.completeCount += 1;
        recordPhase('idle');
      }
      return;
    }

    if (st.phase === 'switching') {
      st.flightElapsed += dt;
      if (st.flightElapsed >= st.flightDuration) {
        finishFlight();
      }
      return;
    }

    if (st.phase === 'scanning') {
      st.scanElapsed += dt;
      const drive = DRIVE_SCAN_DEMO_DRIVES[st.activeDrive];
      const slot = slots[st.activeDrive];
      const u = clamp01(st.scanElapsed / Math.max(0.1, cfg.scanDuration));
      const snap = computeLiveScanSnapshot(drive, u, false);
      slot.visited = snap.visited;
      slot.discoveredGb = snap.discoveredGb;

      const hop = E.inOutCubic(seg(st.scanElapsed, 0, 0.22));
      const sweepTarget = SEAM + snap.fillDeg;
      st.liveBladeAng = lerp(BLADE_REST, sweepTarget, hop);

      if (st.scanElapsed >= cfg.scanDuration) {
        slot.capacityComplete = true;
        slot.capacityScanId = st.activeScanId;
        slot.visited = drive.visitedTotal;
        slot.status = 'preparing_evidence';
        st.evidenceElapsed = 0;
        st.liveBladeAng = SEAM + 360;
        recordPhase('preparing_evidence');
      }
      return;
    }

    if (st.phase === 'preparing_evidence') {
      st.evidenceElapsed += dt;
      const slot = slots[st.activeDrive];
      if (slot.evidenceReady && slot.evidenceScanId === st.activeScanId) {
        enterSettlingFromEvidence(st.activeDrive);
        return;
      }
      if (st.autoEvidenceOutcome !== 'manual' && st.evidenceElapsed >= cfg.evidenceHoldDuration) {
        if (st.autoEvidenceOutcome === 'failed') {
          deliverEvent({
            kind: 'evidence_failed',
            scanId: st.activeScanId,
            driveKey: st.activeDrive,
            reason: '目录索引未生成，无法进入可分析状态',
          });
        } else {
          deliverEvent({
            kind: 'evidence_ready',
            scanId: st.activeScanId,
            driveKey: st.activeDrive,
          });
        }
      }
      return;
    }

    if (st.phase === 'settling') {
      st.settleElapsed += dt;
      if (st.settleElapsed >= DRIVE_SCAN_DEMO_PARAMS.settleDuration) {
        const drive = DRIVE_SCAN_DEMO_DRIVES[st.activeDrive];
        const slot = slots[st.activeDrive];
        slot.status = 'complete';
        slot.hasCachedComplete = true;
        slot.discoveredGb = drive.totalGb;
        slot.visited = drive.visitedTotal;
        slot.completeCount += 1;
        st.liveBladeAng = BLADE_REST;
        recordPhase('idle');
      }
      return;
    }

    if (st.phase === 'stopped' || st.phase === 'evidence_failed') {
      if (st.parkElapsed < DRIVE_SCAN_DEMO_PARAMS.stopParkDuration) {
        st.parkElapsed += dt;
      }
    }
  }

  function buildDockedBubble(L, bladeAng, breath, spec) {
    const mText = L.measureText || ((s, sz) => s.length * sz * 0.72);
    const maxLineW = Math.max(...spec.lines.map((l) => mText(l.s, l.size, l.weight)));
    const btnMinW = spec.buttons.reduce((s, b) => s + (b.minW || 112), 0) + Math.max(0, spec.buttons.length - 1) * 10 + 28;
    const bw = Math.max(spec.minW || 248, btnMinW, Math.ceil(42 + maxLineW + 18));
    const bh = spec.h;
    const bx = Math.min(866, 1246 - bw);
    const by = spec.y || 184;

    const tipR = RING.out + 41;
    const tipx = CX + tipR * breath * Math.cos(bladeAng * D2R);
    const tipy = CY + tipR * breath * Math.sin(bladeAng * D2R);
    const [ax, ay] = tailAttach(bx, by, bw, bh, tipx, tipy);
    const tailBase = tailBasePts(bx, by, bw, bh, ax, ay);

    const gap = 10;
    const btnAreaW = bw - 28;
    const btnCount = spec.buttons.length;
    const singleW = btnCount > 0 ? Math.floor((btnAreaW - gap * (btnCount - 1)) / btnCount) : 0;
    const buttons = spec.buttons.map((b, i) => {
      const r = {
        x: bx + 14 + i * (singleW + gap),
        y: by + spec.btnY,
        w: i === btnCount - 1 ? bx + bw - 14 - (bx + 14 + i * (singleW + gap)) : singleW,
        h: 32,
      };
      const hov = Boolean(st.mouse.inside && inRect(st.mouse.x, st.mouse.y, r, 3));
      return {
        key: b.key,
        label: b.label,
        style: b.style,
        icon: b.icon,
        disabled: false,
        size: 13,
        radius: 10,
        r,
        hov,
        press: 0,
      };
    });

    const lines = spec.lines.map((l) => ({
      ...l,
      x: bx + l.dx,
      y: by + l.dy,
    }));
    const hoverBtn = buttons.find((b) => b.hov);

    return {
      kind: spec.kind,
      x: bx,
      y: by,
      w: bw,
      h: bh,
      r: 16,
      alpha: 1,
      pop: 1,
      tone: spec.tone,
      pulse: spec.pulse || 0,
      icon: spec.icon ? { ...spec.icon, x: bx + spec.icon.dx, y: by + spec.icon.dy } : null,
      lockIcon: null,
      lines,
      buttons,
      tip: [tipx, tipy],
      tailBase,
      hoverKey: hoverBtn ? hoverBtn.key : null,
    };
  }

  function buildFixedProgressBubble(L, line1, line2) {
    const mText = L.measureText || ((s, sz) => s.length * sz * 0.72);
    const bw = Math.max(236, Math.ceil(38 + Math.max(mText(line1, 13, 600), mText(line2, 11.5, 500)) + 20));
    const bh = 64;
    const bx = Math.max(24, Math.min(FIXED_ANCHOR.x, 1256 - bw));
    const by = FIXED_ANCHOR.y;
    const { tip, tailBase } = fixedBubbleShortTail(bx, by, bw, bh);
    return {
      kind: 'rescanRunning',
      x: bx,
      y: by,
      w: bw,
      h: bh,
      r: 16,
      alpha: 1,
      pop: 1,
      tone: 'normal',
      pulse: 0,
      icon: { type: 'refresh', x: bx + 20, y: by + 32, s: 15, colorRole: 'accent' },
      lockIcon: null,
      lines: [
        { s: line1, x: bx + 34, y: by + 22, size: 13, weight: 600, colorRole: 'ink' },
        { s: line2, x: bx + 34, y: by + 44, size: 11.5, weight: 500, colorRole: 'ink2' },
      ],
      buttons: [],
      tip,
      tailBase,
      hoverKey: null,
    };
  }

  function buildDriveVisual(key, det, isActive) {
    const drive = DRIVE_SCAN_DEMO_DRIVES[key];
    const slot = slots[key];
    const idleSway = 0.8 * Math.sin(st.clock * 2.2);

    // 1) 已缓存完整态
    if (slot.status === 'complete' && slot.hasCachedComplete) {
      return {
        spec: {
          arcs: buildCompleteArcs(drive, det),
          track: null,
          blade: {
            ang: BLADE_REST + (isActive ? idleSway : 0),
            rIn: RING.out - 16,
            rOut: RING.out + 44,
            half: 9,
            lean: 0,
            color: cfg.accent,
            alpha: 1,
            glow: 0,
            z: 6,
            thick: 5 * det,
          },
          disc: { r: RING.disc, alpha: 1 },
          h: 0,
          shadow: det,
        },
        centerSegs: [
          {
            A: '当前磁盘',
            B: String(drive.totalGb),
            U: 'GB',
            C: `当前 ${drive.letter} ${drive.name} · 5 类`,
            D: '',
            alpha: 1,
            dy: 0,
          },
        ],
        scanTrail: 0,
        scanBand: null,
        showOuterLabels: true,
        bladeAng: BLADE_REST + (isActive ? idleSway : 0),
      };
    }

    // 2) 新盘扫描中
    if (isActive && st.phase === 'scanning') {
      const u = clamp01(st.scanElapsed / Math.max(0.1, cfg.scanDuration));
      const snap = computeLiveScanSnapshot(drive, u, false);
      const isMft = st.scanMode === 'mft';
      const headPct = isMft ? Math.min(99, Math.floor((snap.fillDeg / 360) * 100)) : null;
      return {
        spec: {
          arcs: snap.arcs,
          track: snap.track,
          blade: {
            ang: st.liveBladeAng,
            rIn: RING.out - 16,
            rOut: RING.out + 44,
            half: 9,
            lean: 3.5,
            color: cfg.accent,
            alpha: 1,
            glow: 0.55 + 0.35 * Math.sin(st.clock * 5.2),
            z: 6,
            thick: 5 * det,
          },
          disc: { r: RING.disc, alpha: 1 },
          h: 0,
          shadow: det,
        },
        centerSegs: [
          {
            A: isMft ? '新盘扫描中 · MFT' : '新盘扫描中',
            B: isMft ? `${headPct}%` : snap.discoveredGb.toFixed(1),
            U: isMft ? '' : 'GB',
            C: `当前 ${drive.letter} ${drive.name} · 扫描中`,
            D: `已访问 ${fmtInt(snap.visited)} 项`,
            alpha: 1,
            dy: 0,
          },
        ],
        scanTrail: 1.0,
        scanBand: { alpha: 0.9 },
        showOuterLabels: false,
        bladeAng: st.liveBladeAng,
        liveSnap: snap,
      };
    }

    // 3) 容量 100% 但同轮证据尚未就绪：弧停在 100%（360°）不超、不编新百分比、不落定最终五类
    if (isActive && st.phase === 'preparing_evidence') {
      const snap = computeLiveScanSnapshot(drive, 1, true);
      const isMft = st.scanMode === 'mft';
      const pulse = 0.5 + 0.5 * Math.sin(st.clock * 4.8);
      return {
        spec: {
          arcs: snap.arcs,
          track: null, // 已满 360°，不再有未扫空槽，也不超出 100%
          blade: {
            ang: st.liveBladeAng,
            rIn: RING.out - 16,
            rOut: RING.out + 44,
            half: 9,
            lean: 0,
            color: cfg.accent,
            alpha: 1,
            glow: 0.38 + 0.25 * pulse,
            z: 6,
            thick: 5 * det,
          },
          disc: { r: RING.disc, alpha: 1, warm: 0.35 * pulse, warmColor: cfg.accent },
          h: 0,
          shadow: det,
        },
        centerSegs: [
          {
            A: '正在整理扫描证据',
            B: isMft ? '100%' : String(drive.totalGb),
            U: isMft ? '' : 'GB',
            C: `当前 ${drive.letter} ${drive.name} · 等待索引就绪`,
            D: `已访问 ${fmtInt(drive.visitedTotal)} 项`,
            alpha: 1,
            dy: 0,
          },
        ],
        scanTrail: 0.25 * pulse,
        scanBand: { alpha: 0.35 + 0.15 * pulse },
        showOuterLabels: false,
        bladeAng: st.liveBladeAng,
      };
    }

    // 4) 同轮容量完成 AND 证据就绪 → 0.38s 扇区变形 + 数字滚动落定
    if (isActive && st.phase === 'settling') {
      const rawU = clamp01(st.settleElapsed / DRIVE_SCAN_DEMO_PARAMS.settleDuration);
      const m = E.inOutCubic(rawU);
      const mRoll = E.outCubic(rawU);
      const morphedArcs = morphArcsToFinal(st.settleFromArcs, drive, m);
      const parkTarget = unwrapAngleNear(BLADE_REST, st.settleBladeFrom);
      const ang = lerp(st.settleBladeFrom, parkTarget, m);
      const rollingGb = lerp(st.settleFromGb, drive.totalGb, mRoll);
      const bStr = rawU >= 0.96 ? String(drive.totalGb) : rollingGb.toFixed(1);
      return {
        spec: {
          arcs: morphedArcs,
          track: null,
          blade: {
            ang,
            rIn: RING.out - 16,
            rOut: RING.out + 44,
            half: 9,
            lean: 0,
            color: cfg.accent,
            alpha: 1,
            glow: 0.35 * (1 - m),
            z: 6,
            thick: 5 * det,
          },
          disc: { r: RING.disc, alpha: 1 },
          h: 0,
          shadow: det,
        },
        centerSegs: [
          {
            A: '当前磁盘',
            B: bStr,
            U: 'GB',
            C: `当前 ${drive.letter} ${drive.name} · 5 类`,
            D: '',
            alpha: 1,
            dy: 0,
          },
        ],
        scanTrail: (1 - m) * 0.4,
        scanBand: null,
        showOuterLabels: true,
        outerLabelAlpha: mRoll,
        bladeAng: ang,
      };
    }

    // 5) 已停止（未扫完：空槽轨道，不假装完整）
    if (slot.status === 'stopped') {
      const parkU = E.inOutCubic(clamp01(st.parkElapsed / DRIVE_SCAN_DEMO_PARAMS.stopParkDuration));
      const parkTarget = unwrapAngleNear(BLADE_REST, st.parkBladeFrom);
      const ang = isActive ? lerp(st.parkBladeFrom, parkTarget, parkU) : BLADE_REST;
      return {
        spec: {
          arcs: det > 0.25 ? [] : buildUnscannedChipArcs(),
          track: det > 0.25 ? { a0: SEAM, a1: SEAM + 360, r0: RING.in, r1: RING.out, alpha: 1 } : null,
          blade: {
            ang,
            rIn: RING.out - 16,
            rOut: RING.out + 44,
            half: 9,
            lean: 0,
            color: cfg.accent,
            alpha: 1,
            glow: isActive ? 0.3 + 0.18 * Math.sin(st.clock * 4.5) : 0,
            z: 6,
            thick: 5 * det,
          },
          disc: { r: RING.disc, alpha: 1 },
          h: 0,
          shadow: det,
        },
        centerSegs: [
          {
            A: '扫描已停止',
            B: '--',
            U: '',
            C: `当前 ${drive.letter} ${drive.name} · 未扫完`,
            D: `已访问 ${fmtInt(slot.visited)} 项`,
            alpha: 1,
            dy: 0,
          },
        ],
        scanTrail: 0,
        scanBand: null,
        showOuterLabels: false,
        bladeAng: ang,
      };
    }

    // 6) 证据失败终态（不进完整态、不假装就绪）
    if (slot.status === 'evidence_failed') {
      const parkU = E.inOutCubic(clamp01(st.parkElapsed / DRIVE_SCAN_DEMO_PARAMS.stopParkDuration));
      const parkTarget = unwrapAngleNear(BLADE_REST, st.parkBladeFrom);
      const ang = isActive ? lerp(st.parkBladeFrom, parkTarget, parkU) : BLADE_REST;
      return {
        spec: {
          arcs: det > 0.25 ? [] : buildUnscannedChipArcs(),
          track: det > 0.25 ? { a0: SEAM, a1: SEAM + 360, r0: RING.in, r1: RING.out, alpha: 1 } : null,
          blade: {
            ang,
            rIn: RING.out - 16,
            rOut: RING.out + 44,
            half: 9,
            lean: 0,
            color: cfg.accent,
            alpha: 1,
            glow: isActive ? 0.25 : 0,
            z: 6,
            thick: 5 * det,
          },
          disc: { r: RING.disc, alpha: 1 },
          h: 0,
          shadow: det,
        },
        centerSegs: [
          {
            A: '扫描证据未就绪',
            B: '--',
            U: '',
            C: `当前 ${drive.letter} ${drive.name} · 索引未生成`,
            D: '需重新扫描或补建索引',
            alpha: 1,
            dy: 0,
          },
        ],
        scanTrail: 0,
        scanBand: null,
        showOuterLabels: false,
        bladeAng: ang,
      };
    }

    // 7) 未扫描（泊位芯片与首次切盘飞行进场态：绝不预演假五类彩环）
    return {
      spec: {
        arcs: buildUnscannedChipArcs(),
        track: null,
        blade: {
          ang: BLADE_REST,
          rIn: RING.out - 16,
          rOut: RING.out + 44,
          half: 9,
          lean: 0,
          color: cfg.accent,
          alpha: 1,
          glow: 0,
          z: 6,
          thick: 5 * det,
        },
        disc: { r: RING.disc, alpha: 1 },
        h: 0,
        shadow: det,
      },
      centerSegs: [
        {
          A: '正在切换',
          B: drive.letter,
          U: '',
          C: `当前 ${drive.letter} ${drive.name} · 准备扫描`,
          D: '',
          alpha: 1,
          dy: 0,
        },
      ],
      scanTrail: 0,
      scanBand: null,
      showOuterLabels: false,
      bladeAng: BLADE_REST,
    };
  }

  function buildFrameState(L) {
    st.lastLayout = L;
    const cPose = centerPoseNow();
    const pPose = pipPoseOf(L);

    // 1) 启动扫圈 & 启动等待同轮证据整理 & 启动 wake 舒展
    if (st.phase === 'startup_splash' || st.phase === 'startup_preparing_evidence') {
      const tClamped = Math.min(st.startupClock, DRIVE_SCAN_DEMO_PARAMS.t0);
      const frame = computeSplashFrame(tClamped, {
        initialHold: DRIVE_SCAN_DEMO_PARAMS.initialHold,
        sweepDuration: DRIVE_SCAN_DEMO_PARAMS.sweepDuration,
        sweepGamma: DRIVE_SCAN_DEMO_PARAMS.sweepGamma,
      });
      return {
        mode: st.phase,
        splashFrame: frame,
        S: {
          t: tClamped,
          t0: DRIVE_SCAN_DEMO_PARAMS.t0,
          accent: cfg.accent,
          brand: cfg.brandName,
          logoScale: cfg.logoScale,
          captionAlpha: win01(tClamped, 0.1, DRIVE_SCAN_DEMO_PARAMS.t0 + 10, 0.3, 0.16),
          captionDone: st.phase === 'startup_preparing_evidence' ? 1 : 0,
        },
      };
    }

    if (st.phase === 'startup_wake') {
      const t0 = DRIVE_SCAN_DEMO_PARAMS.t0;
      const t = t0 + st.wakeElapsed;
      const baseS = computeState(t, t0, L, {
        logoScale: cfg.logoScale,
        accent: cfg.accent,
        brandName: cfg.brandName,
        breath: cfg.breath,
        showCursor: false,
        voice: false,
      });
      // 仅替换左上芯片为「切换到 D: 数据盘 / 未扫描 · 点击扫描」与环心「当前 C: 系统盘」口径
      baseS.poseD = { ...pPose };
      baseS.specD = {
        ...baseS.specD,
        arcs: buildUnscannedChipArcs(),
      };
      baseS.pipLabels = {
        slot0: { title: `切换到 ${OTHER_DISK.letter} ${OTHER_DISK.name}`, sub: pipSubtitleFor(slots.D, DRIVE_SCAN_DEMO_DRIVES.D) },
        slot1: { title: `切换到 ${DISK.letter} ${DISK.name}`, sub: `已扫完 · ${FOLDER_TOTAL} GB` },
      };
      baseS.center = baseS.center.map((segItem) => ({
        ...segItem,
        A: '当前磁盘',
        C: `当前 ${DISK.letter} ${DISK.name} · 5 类`,
      }));
      baseS.aiBubble = null;
      baseS.fixedAction = null;
      st.lastBubble = null;
      st.lastFixedAction = null;
      return {
        mode: 'startup_wake',
        splashFrame: computeSplashFrame(t0, {
          initialHold: DRIVE_SCAN_DEMO_PARAMS.initialHold,
          sweepDuration: DRIVE_SCAN_DEMO_PARAMS.sweepDuration,
          sweepGamma: DRIVE_SCAN_DEMO_PARAMS.sweepGamma,
        }),
        S: baseS,
      };
    }

    // 2) 主界面态（idle / switching / scanning / preparing_evidence / settling / stopped / evidence_failed）
    let poseC;
    let poseD;
    let detC;
    let detD;
    let heroMix;

    if (st.phase === 'switching') {
      const u = E.inOutCubic(clamp01(st.flightElapsed / Math.max(0.05, st.flightDuration)));
      const targetPoseC = st.toDrive === 'C' ? cPose : pPose;
      const targetPoseD = st.toDrive === 'D' ? cPose : pPose;
      const sideSign = pPose.cx >= cPose.cx ? 1 : -1;
      const bulgeC = st.toDrive === 'D' ? sideSign : -sideSign;
      const bulgeD = st.toDrive === 'D' ? -sideSign : sideSign;
      poseC = mixPose(st.startPoseC || cPose, targetPoseC, u, bulgeC);
      poseD = mixPose(st.startPoseD || pPose, targetPoseD, u, bulgeD);
      detC = lerp(st.startDetC, st.toDrive === 'C' ? 1 : 0, u);
      detD = lerp(st.startDetD, st.toDrive === 'D' ? 1 : 0, u);
      heroMix = st.toDrive === 'D' ? lerp(1 - st.startDetC, 1, u) : lerp(st.startDetD, 0, u);
    } else {
      const isD = st.activeDrive === 'D';
      poseC = isD ? { ...pPose } : { ...cPose };
      poseD = isD ? { ...cPose } : { ...pPose };
      detC = isD ? 0 : 1;
      detD = isD ? 1 : 0;
      heroMix = isD ? 1 : 0;
    }

    st.lastPoseC = poseC;
    st.lastPoseD = poseD;
    st.lastDetC = detC;
    st.lastDetD = detD;
    st.heroMix = heroMix;

    const visC = buildDriveVisual('C', detC, st.activeDrive === 'C' && st.phase !== 'switching');
    const visD = buildDriveVisual('D', detD, st.activeDrive === 'D' && st.phase !== 'switching');

    // 外圈分类标签透明度（沿用 Demo labelOutDur=0.18s、labelIn [0.62s..0.97s]）
    let ovLabelC = 0;
    let ovLabelD = 0;
    if (st.phase === 'switching') {
      const outA = 1 - seg(st.flightElapsed, 0, DRIVE_SCAN_DEMO_PARAMS.labelOutDur);
      const inA = E.outCubic(seg(st.flightElapsed, DRIVE_SCAN_DEMO_PARAMS.labelInStart, DRIVE_SCAN_DEMO_PARAMS.labelInEnd));
      if (st.fromDrive === 'C' && visC.showOuterLabels) ovLabelC = outA;
      if (st.fromDrive === 'D' && visD.showOuterLabels) ovLabelD = outA;
      if (st.toDrive === 'C' && visC.showOuterLabels) ovLabelC = Math.max(ovLabelC, inA);
      if (st.toDrive === 'D' && visD.showOuterLabels) ovLabelD = Math.max(ovLabelD, inA);
    } else {
      const postFade = E.outCubic(
        seg(
          DRIVE_SCAN_DEMO_PARAMS.swapDuration + st.postLandElapsed,
          DRIVE_SCAN_DEMO_PARAMS.labelInStart,
          DRIVE_SCAN_DEMO_PARAMS.labelInEnd,
        ),
      );
      if (st.activeDrive === 'C' && visC.showOuterLabels) {
        ovLabelC = visC.outerLabelAlpha != null ? visC.outerLabelAlpha : postFade;
      }
      if (st.activeDrive === 'D' && visD.showOuterLabels) {
        ovLabelD = visD.outerLabelAlpha != null ? visD.outerLabelAlpha : postFade;
      }
    }

    // 气泡与底部停止胶囊（严格互斥：扫描/整理中只出右上固定进度气泡 + 底部停止胶囊；停止/失败/完成只出停靠气泡）
    const activeDriveObj = DRIVE_SCAN_DEMO_DRIVES[st.activeDrive];
    const activeVis = st.activeDrive === 'D' ? visD : visC;
    const activeSlot = slots[st.activeDrive];
    let aiBubble = null;
    let fixedAction = null;

    if (st.phase === 'scanning') {
      const snap = activeVis.liveSnap;
      const line1 = `正在扫描 ${activeDriveObj.letter} · ${snap ? snap.activeCatName : activeDriveObj.cats[0].name}`;
      const line2 =
        st.scanMode === 'mft'
          ? `已访问 ${fmtInt(activeSlot.visited)} 项 · MFT 索引中`
          : `已访问 ${fmtInt(activeSlot.visited)} 项 · 扫完更新总量`;
      aiBubble = buildFixedProgressBubble(L, line1, line2);
      const F = L.fixedAction;
      fixedAction = {
        kind: 'driveScanStop',
        x: F.x,
        y: F.y,
        w: F.w,
        h: F.h,
        r: F.r,
        btn: F.btn,
        status: '扫描中',
        label: '停止',
        icon: 'stop',
        statusDx: F.statusDx,
        dotX: F.dotX,
        hov: Boolean(st.mouse.inside && inRect(st.mouse.x, st.mouse.y, F.btn, 2)),
        press: 0,
      };
    } else if (st.phase === 'preparing_evidence') {
      aiBubble = buildFixedProgressBubble(
        L,
        '正在整理扫描证据',
        `${activeDriveObj.letter} 容量已就绪 · 准备分析索引`,
      );
      const F = L.fixedAction;
      fixedAction = {
        kind: 'driveScanStop',
        x: F.x,
        y: F.y,
        w: F.w,
        h: F.h,
        r: F.r,
        btn: F.btn,
        status: '整理中',
        label: '停止',
        icon: 'stop',
        statusDx: F.statusDx,
        dotX: F.dotX,
        hov: Boolean(st.mouse.inside && inRect(st.mouse.x, st.mouse.y, F.btn, 2)),
        press: 0,
      };
    } else if (st.phase === 'stopped') {
      aiBubble = buildDockedBubble(L, activeVis.bladeAng, cPose.s, {
        kind: 'rescanStopped',
        h: 88,
        y: 186,
        btnY: 42,
        tone: 'accentSoft',
        pulse: 0.25,
        icon: { type: 'stop', dx: 22, dy: 23, s: 13, colorRole: 'ink2' },
        lines: [{ s: `我先停啦，${activeDriveObj.letter} 还没扫完不算数`, dx: 36, dy: 23, size: 13, weight: 600, colorRole: 'ink' }],
        buttons: [{ key: 'rescan', label: '重新扫描', style: 'primaryBtn', icon: 'refresh', minW: 160 }],
      });
    } else if (st.phase === 'evidence_failed') {
      aiBubble = buildDockedBubble(L, activeVis.bladeAng, cPose.s, {
        kind: 'evidenceFailed',
        h: 106,
        y: 178,
        btnY: 60,
        minW: 296,
        tone: 'warn',
        pulse: 0.2,
        icon: { type: 'bang', dx: 22, dy: 23, s: 14, colorRole: 'warn' },
        lines: [
          { s: '索引没整理好，这份先不算数', dx: 36, dy: 22, size: 13, weight: 600, colorRole: 'ink' },
          { s: '需重新扫描或补建索引后再分析', dx: 36, dy: 42, size: 11.5, weight: 400, colorRole: 'ink3' },
        ],
        buttons: [
          { key: 'rebuildIndex', label: '补建索引', style: 'primaryBtn', icon: 'refresh', minW: 120 },
          { key: 'rescan', label: '重新扫描', style: 'outlineBtn', icon: 'refresh', minW: 120 },
        ],
      });
    } else if (st.phase === 'idle' && activeSlot.status === 'complete' && activeSlot.evidenceReady) {
      const doneLine1 = `扫完啦 · 当前 ${activeDriveObj.letter} ${activeDriveObj.name} · ${activeDriveObj.totalGb} GB`;
      const doneLine2 = `已访问 ${fmtInt(activeSlot.visited)} 项 · 证据已就绪`;
      aiBubble = buildDockedBubble(L, activeVis.bladeAng, cPose.s, {
        kind: 'scanComplete',
        h: 104,
        y: 180,
        btnY: 58,
        minW: 276,
        tone: 'accentSoft',
        pulse: 0,
        icon: { type: 'check', dx: 22, dy: 23, s: 14, colorRole: 'ok' },
        lines: [
          { s: doneLine1, dx: 36, dy: 22, size: 13, weight: 600, colorRole: 'ink' },
          { s: doneLine2, dx: 36, dy: 42, size: 11.5, weight: 400, colorRole: 'ink3' },
        ],
        buttons: [{ key: 'rescan', label: '重新扫描', style: 'outlineBtn', icon: 'refresh', minW: 140 }],
      });
    }

    st.lastBubble = aiBubble;
    st.lastFixedAction = fixedAction;

    const switchLocked = st.phase === 'scanning' || st.phase === 'preparing_evidence';
    const pipHover =
      !switchLocked &&
      st.phase !== 'switching' &&
      Boolean(st.mouse.inside && L.pipRect && inRect(st.mouse.x, st.mouse.y, L.pipRect, 4));
    const S = {
      t: DRIVE_SCAN_DEMO_PARAMS.t0 + 1.35 + st.clock,
      t0: DRIVE_SCAN_DEMO_PARAMS.t0,
      accent: cfg.accent,
      brand: cfg.brandName,
      showVoice: false,
      voiceA: 0,
      voices: [],
      ovA: 1,
      ovShift: { dx: 0, dy: 0, s: 1 },
      filesA: 0,
      recA: 0,
      navW: [1, 0, 0],
      navHoverIdx: -1,
      brandA: 1,
      pipA: switchLocked ? 0.58 : 1,
      pipHover: pipHover ? 1 : 0,
      pipLabels: {
        slot0: {
          title: `切换到 ${OTHER_DISK.letter} ${OTHER_DISK.name}`,
          sub: pipSubtitleFor(slots.D, DRIVE_SCAN_DEMO_DRIVES.D),
        },
        slot1: {
          title: `切换到 ${DISK.letter} ${DISK.name}`,
          sub: pipSubtitleFor(slots.C, DRIVE_SCAN_DEMO_DRIVES.C),
        },
      },
      swapDirection: st.swapDirection,
      heroMix,
      detC,
      detD,
      poseC,
      poseD,
      rIn: RING.in,
      rOut: RING.out,
      discR: RING.disc,
      breath: cPose.s,
      specC: visC.spec,
      specD: visD.spec,
      center: visC.centerSegs,
      centerD: visD.centerSegs[0],
      centerDSegs: visD.centerSegs,
      ovLabelC,
      ovLabelD,
      bladeAng: visC.bladeAng,
      scanTrail: visC.scanTrail,
      scanTrailD: visD.scanTrail,
      scanBandD: visD.scanBand,
      spiritDocked: true,
      spirit: null,
      photoArc: { a0: 0, a1: 0, r0: RING.in, r1: RING.out, color: '#d4546a', alpha: 0, keepP: 0 },
      channelA0: SEAM + 360,
      channelA: 0,
      items: EMPTY_ITEMS,
      legendA: 0,
      footerA: 0,
      protectA: 0,
      confirm: { alpha: 0, scale: 1, press: 0 },
      flyers: [],
      recycle: { alpha: 0, scale: 1, bump: 0, restoreA: 0, slotsA: 1 },
      ai: null,
      rescan: { a: 0, bandA: visC.scanBand ? visC.scanBand.alpha : 0, sectorP: [1, 1, 1, 1, 1], batchIdx: 4 },
      aiBubble,
      bubbles: [],
      fixedAction,
      cursor: { x: st.mouse.x, y: st.mouse.y, alpha: 0, press: 0 },
      ripples: st.ripples.map((rp) => ({
        x: rp.x,
        y: rp.y,
        p: clamp01(rp.elapsed / DRIVE_SCAN_DEMO_PARAMS.rippleDuration),
      })),
    };

    return { mode: 'overview', S };
  }

  function handleClick(x, y, L = st.lastLayout) {
    if (!L) return { handled: false, target: null };
    if (st.lastFixedAction && st.lastFixedAction.btn && inRect(x, y, st.lastFixedAction.btn, 3)) {
      const ok = triggerStop();
      return { handled: ok, target: 'stop' };
    }
    if (st.lastBubble && Array.isArray(st.lastBubble.buttons)) {
      for (const btn of st.lastBubble.buttons) {
        if (!btn.disabled && inRect(x, y, btn.r, 3)) {
          const ok = triggerRescan(btn.key);
          return { handled: ok, target: btn.key };
        }
      }
    }
    if (L.pipRect && inRect(x, y, L.pipRect, 4)) {
      const ok = triggerSwitch(L);
      return { handled: ok, target: 'pip' };
    }
    return { handled: false, target: null };
  }

  function setPointer(x, y, inside = true) {
    st.mouse.x = x;
    st.mouse.y = y;
    st.mouse.inside = Boolean(inside);
  }

  function getSnapshot() {
    const activeSlot = slots[st.activeDrive];
    const otherKey = st.activeDrive === 'C' ? 'D' : 'C';
    const otherSlot = slots[otherKey];
    const otherDrive = DRIVE_SCAN_DEMO_DRIVES[otherKey];
    const L = st.lastLayout;
    const frame = L ? buildFrameState(L) : null;
    const activeCenter =
      frame && frame.S
        ? st.activeDrive === 'D'
          ? frame.S.centerDSegs || [frame.S.centerD]
          : frame.S.center
        : null;
    return {
      clock: Number(st.clock.toFixed(3)),
      phase: st.phase,
      canSwitchDrive: canSwitchDriveNow(),
      activeDrive: st.activeDrive,
      activeScanId: st.activeScanId,
      switchSeq: st.switchSeq,
      heroMix: Number(st.heroMix.toFixed(4)),
      flightElapsed: Number(st.flightElapsed.toFixed(3)),
      scanElapsed: Number(st.scanElapsed.toFixed(3)),
      evidenceElapsed: Number(st.evidenceElapsed.toFixed(3)),
      settleElapsed: Number(st.settleElapsed.toFixed(3)),
      poseC: st.lastPoseC ? { ...st.lastPoseC } : null,
      poseD: st.lastPoseD ? { ...st.lastPoseD } : null,
      detC: Number(st.lastDetC.toFixed(4)),
      detD: Number(st.lastDetD.toFixed(4)),
      pipLabelVisible: {
        title: `切换到 ${otherDrive.letter} ${otherDrive.name}`,
        sub: pipSubtitleFor(otherSlot, otherDrive),
      },
      center: activeCenter,
      bubble: st.lastBubble
        ? {
            kind: st.lastBubble.kind,
            lines: st.lastBubble.lines.map((l) => l.s),
            buttons: st.lastBubble.buttons.map((b) => ({ key: b.key, label: b.label, r: b.r })),
          }
        : null,
      fixedAction: st.lastFixedAction
        ? {
            kind: st.lastFixedAction.kind,
            status: st.lastFixedAction.status,
            label: st.lastFixedAction.label,
            btn: st.lastFixedAction.btn,
          }
        : null,
      pipRect: L && L.pipRect ? { ...L.pipRect } : null,
      slots: {
        C: { ...slots.C },
        D: { ...slots.D },
      },
      activeSlot: { ...activeSlot },
      telemetry: {
        ...st.telemetry,
        scanStartCountByDrive: { ...st.telemetry.scanStartCountByDrive },
        phaseHistory: [...st.telemetry.phaseHistory],
      },
    };
  }

  return {
    config: cfg,
    step,
    buildFrameState,
    triggerSwitch,
    triggerStop,
    triggerRescan,
    deliverEvent,
    setAutoEvidenceOutcome,
    handleClick,
    setPointer,
    getSnapshot,
  };
}

/**
 * 挂载独立可交互 / 可脚本驱动的「切盘扫描新盘符」Demo 画布宿主。
 */
export function mountDriveScanDemo({
  root,
  width = 1280,
  height = 800,
  pixelRatio = 1,
  topbarLeft = true,
  accent = '#f25408',
  brandName = '大扫货',
  backdrop = 'ceramic',
  autoplay = false,
  ...rest
}) {
  const canvas = document.createElement('canvas');
  canvas.style.width = `${width}px`;
  canvas.style.height = `${height}px`;
  canvas.style.display = 'block';
  canvas.width = Math.round(width * pixelRatio);
  canvas.height = Math.round(height * pixelRatio);

  const ctx = canvas.getContext('2d');
  setPixelRatio(pixelRatio);
  root.style.margin = '0';
  root.style.overflow = 'hidden';
  root.append(canvas);

  const L = buildLayout(ctx, width, height, brandName, { topbarLeft });
  const ctrl = createDriveScanDemo({ width, height, topbarLeft, accent, brandName, backdrop, ...rest });

  function paintStartupEvidenceCaption(S) {
    const y = height / 2 + 101.3 * S.logoScale + 44;
    text(ctx, '正在整理扫描证据', width / 2, y, {
      size: 13.5,
      weight: 600,
      color: '#181817',
      align: 'center',
    });
    text(ctx, `${DISK.letter} ${DISK.name} · 容量已统计完成，正在生成目录索引`, width / 2, y + 22, {
      size: 12,
      color: '#8d887e',
      align: 'center',
    });
  }

  function render() {
    const built = ctrl.buildFrameState(L);
    const { mode, S, splashFrame } = built;

    ctx.save();
    ctx.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
    ctx.clearRect(0, 0, width, height);
    paintBackdrop(ctx, width, height, backdrop);
    LOGO_COLORS.bladeOrange = accent;

    if (mode === 'startup_splash') {
      paintLogoSplash(ctx, width / 2, height / 2, splashFrame, S.logoScale, 1);
      paintSplashCaption(ctx, S, splashFrame, width, height);
    } else if (mode === 'startup_preparing_evidence') {
      paintLogoSplash(ctx, width / 2, height / 2, splashFrame, S.logoScale, 1);
      paintStartupEvidenceCaption(S);
    } else if (mode === 'startup_wake') {
      paintOverview(ctx, L, S);
      paintBrand(ctx, S);
      paintNav(ctx, L, S);
      paintBubbles(ctx, L, S);
      if (S.logoAlpha > 0.003) {
        paintLogoSplash(ctx, S.poseC.cx, S.poseC.cy, splashFrame, S.rOut / 84, S.logoAlpha);
      }
    } else {
      paintOverview(ctx, L, S);
      paintBrand(ctx, S);
      paintNav(ctx, L, S);
      paintBubbles(ctx, L, S);
      paintCursor(ctx, S);
    }
    ctx.restore();
    return built;
  }

  function logicalFromEvent(ev) {
    const rect = canvas.getBoundingClientRect();
    return {
      x: ((ev.clientX - rect.left) / Math.max(1, rect.width)) * width,
      y: ((ev.clientY - rect.top) / Math.max(1, rect.height)) * height,
    };
  }

  const onMove = (ev) => {
    const pt = logicalFromEvent(ev);
    ctrl.setPointer(pt.x, pt.y, true);
    render();
  };
  const onLeave = () => {
    ctrl.setPointer(0, 0, false);
    render();
  };
  const onClick = (ev) => {
    const pt = logicalFromEvent(ev);
    ctrl.setPointer(pt.x, pt.y, true);
    ctrl.handleClick(pt.x, pt.y, L);
    render();
  };

  canvas.addEventListener('pointermove', onMove);
  canvas.addEventListener('pointerleave', onLeave);
  canvas.addEventListener('click', onClick);

  let rafId = 0;
  let lastTs = null;
  function rafLoop(ts) {
    if (lastTs != null) {
      ctrl.step((ts - lastTs) / 1000);
    }
    lastTs = ts;
    render();
    rafId = requestAnimationFrame(rafLoop);
  }
  if (autoplay) {
    rafId = requestAnimationFrame(rafLoop);
  } else {
    render();
  }

  return {
    canvas,
    layout: L,
    controller: ctrl,
    render,
    tick(dt) {
      ctrl.step(dt);
      return render();
    },
    advance(totalSec, stepSec = 0.02) {
      const steps = Math.max(1, Math.round(totalSec / stepSec));
      const dt = totalSec / steps;
      for (let i = 0; i < steps; i++) ctrl.step(dt);
      return render();
    },
    clickLogical(x, y) {
      ctrl.setPointer(x, y, true);
      const res = ctrl.handleClick(x, y, L);
      render();
      return res;
    },
    triggerSwitch() {
      const ok = ctrl.triggerSwitch(L);
      render();
      return ok;
    },
    triggerStop() {
      const ok = ctrl.triggerStop();
      render();
      return ok;
    },
    triggerRescan(kind = 'rescan') {
      const ok = ctrl.triggerRescan(kind);
      render();
      return ok;
    },
    deliverEvent(ev) {
      const ok = ctrl.deliverEvent(ev);
      render();
      return ok;
    },
    setAutoEvidenceOutcome(outcome) {
      ctrl.setAutoEvidenceOutcome(outcome);
    },
    getState() {
      return ctrl.getSnapshot();
    },
    dispose() {
      if (rafId) cancelAnimationFrame(rafId);
      canvas.removeEventListener('pointermove', onMove);
      canvas.removeEventListener('pointerleave', onLeave);
      canvas.removeEventListener('click', onClick);
      canvas.remove();
    },
  };
}
