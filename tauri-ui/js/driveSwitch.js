// 真实应用的盘符切换编排状态机（移植 Demo js/demo/driveScanDemo.js 状态机 + 棒 1/棒 2 双门槛与尾段映射）：
// - 所有核心几何与缓动参数直接同源于 demo 模块（TL.swap = 0.72s、E.inOutCubic、ring.js mixPose、PIP.s = 0.065、
//   yaw ±34°、bulge 0.16、BLADE_REST = 319°、ovLabelD [0.62s..0.97s]、mSwap 0.38s），绝不改动 js/demo/*。
// - 飞行落位后判定缓存命中（同卷且 ready 或只读 evidence_failed 终态）：
//   * 命中缓存：零 start_scan，直接落定回显缓存扇区/总量并恢复对应证据态；
//   * 未命中缓存（未扫/已停/出错/换卷）：落位后发 start_scan 进入 scanning（锁切盘）→ 容量完先进 preparing（90→99% 爬升、锁切盘）
//     → 同轮 evidence ready 才触发 0.38s 扇区变形与数字滚动 settling 落定；同轮 failed 走棒 2 自动补扫一次或只读终态。
// - 支持飞行中反点接续（零瞬移）、settling 中切盘保留已完成缓存、飞行期及跨轮迟到事件按 scanId + root 全量丢弃。

import { TL } from './demo/data.js';
import { CX, PIP, RING, SEAM } from './demo/layout.js';
import { BLADE_REST } from './demo/state.js';
import { E, clamp01, lerp, mix, seg, tw } from './demo/kit.js';
import { mixPose } from './demo/ring.js';
import {
  DESKTOP_CY,
  buildRealArcs,
  formatPipChipLabel,
  formatScanTotal,
  isCapacityAndEvidenceReady,
  isEvidenceFailedForScan,
  normRoot,
  rootDisplayLabel,
} from './flow.js';

/** 与 demo 完全同源的切盘编排参数（导出供验收与对照表核验）。 */
export const DRIVE_SWITCH_PARAMS = Object.freeze({
  swapDuration: TL.swap, // 0.72s（demo data.js TL.swap）
  swapEase: 'inOutCubic', // demo state.js:545 E.inOutCubic
  bulgeFactor: 0.16, // demo ring.js:35 mixPose off = bulge * sin(pi*u) * len * 0.16
  yawMaxDeg: 34, // demo ring.js:41 yaw += bulge * 34 * sin(pi*u)
  perspectiveF: 1500, // demo ring.js:12 f = 1500
  scaleInterp: 'logLinear', // demo ring.js:39 exp(lerp(log(a.s), log(b.s), u))
  heroCx: CX, // 640
  heroCy: DESKTOP_CY, // 400（桌面壳首页圆环轴心，对齐 alignStartupRing）
  pipScale: PIP.s, // 0.065（demo layout.js PIP.s）
  bladeRestDeg: BLADE_REST, // 319°（demo state.js BLADE_REST）
  labelOutDur: 0.18, // demo state.js:1298 clickC..clickC+0.18
  labelInStart: TL.swap - 0.1, // 0.62s（demo state.js:1297 clickD+swap-0.10）
  labelInEnd: TL.swap + 0.25, // 0.97s（demo state.js:1297 clickD+swap+0.25，E.outCubic）
  pipLabelCrossfadeStart: 0.35, // demo ui.js:1787 (heroMix - 0.35) / 0.30
  pipLabelCrossfadeSpan: 0.3,
  bubbleOutDur: 0.22, // demo aiBubble.js:469 win01 fin=0.22
  bubbleInDur: 0.24, // demo aiBubble.js:469 win01 fout=0.24
  rippleDur: 0.5, // demo state.js:812 0.50s
  settleDuration: 0.38, // demo state.js:1237 mSwap = E.inOutCubic(seg(t, scanDone, scanDone + 0.38))
  handoffDuration: 0.24, // 未缓存盘落位后向实时扫描态的平滑交接时长
  lockedPipAlpha: 0.58, // 复用 Demo driveScanDemo.js pipA 锁定淡态亮度
});

function cloneArcs(arcs) {
  if (!Array.isArray(arcs)) return [];
  return arcs.map((a) => ({
    ...a,
    r0: a.baseR0 != null ? a.baseR0 : a.r0,
    r1: a.baseR1 != null ? a.baseR1 : a.r1,
    hover: 0,
    hoverOvershoot: 0,
  }));
}

/** 未扫描盘在芯片泊位与首次切盘起飞期的中性浅灰单环（复用 Demo driveScanDemo.js 视觉语义，绝不伪造五类彩环）。 */
function buildUnscannedChipArcs(rIn = RING.in, rOut = RING.out) {
  return [
    {
      a0: SEAM + 1.5,
      a1: SEAM + 358.5,
      r0: rIn,
      r1: rOut,
      baseR0: rIn,
      baseR1: rOut,
      color: '#d8d3c8',
      rc: 3,
      cat: null,
      bucketId: null,
      val: '',
      valA: 0,
      alpha: 1,
      hover: 0,
      bytes: 0,
      isPreview: true,
    },
  ];
}

function buildDriveRingSnapshot(drive, cacheEntry, bridgeState, rIn = RING.in, rOut = RING.out) {
  const title = drive ? `${drive.letter} ${drive.label || drive.kind || '本地磁盘'}` : '';
  const cachedRecord = cacheEntry && cacheEntry.record ? cacheEntry.record : null;
  if (cachedRecord && Array.isArray(cachedRecord.categories)) {
    const fmt = formatScanTotal(cachedRecord.totalBytes);
    const built = buildRealArcs(cachedRecord.categories, cachedRecord.totalBytes, {
      rIn,
      rOut,
      fillDeg: 360,
      partM: 1,
      divisor: fmt.divisor,
      showVals: true,
      mouse: null,
      allowHover: false,
    });
    const centerD = {
      A: '当前磁盘',
      B: fmt.num,
      U: fmt.unit,
      C: `当前 ${title || rootDisplayLabel(cachedRecord.root, bridgeState)} · ${built.nonZeroCount} 类`,
      D: '',
    };
    return {
      arcs: cloneArcs(built.arcs),
      track: built.arcs.length > 0 ? null : { a0: SEAM, a1: SEAM + 360, r0: rIn, r1: rOut, alpha: 1 },
      centerD,
      center: [{ ...centerD, alpha: 1, dy: 0 }],
      bladeAng: BLADE_REST,
      bladeGlow: 0,
      bladeLean: 0,
      scanTrail: 0,
      hasCachedData: true,
      hasLabels: built.arcs.length > 0,
      isPreview: false,
      totalBytes: cachedRecord.totalBytes,
      nonZeroCount: built.nonZeroCount,
    };
  }

  const previewCenterD = {
    A: '正在切换',
    B: drive ? drive.letter : '--',
    U: '',
    C: `当前 ${title || (drive ? drive.letter : '')} · 准备扫描`,
    D: '',
  };
  return {
    arcs: buildUnscannedChipArcs(rIn, rOut),
    track: null,
    centerD: previewCenterD,
    center: [{ ...previewCenterD, alpha: 1, dy: 0 }],
    bladeAng: BLADE_REST,
    bladeGlow: 0,
    bladeLean: 0,
    scanTrail: 0,
    hasCachedData: false,
    hasLabels: false,
    isPreview: true,
    totalBytes: 0,
    nonZeroCount: 0,
  };
}

function captureHeroSnapshot(lastFrame, realScan, drive, bridgeState) {
  const S = lastFrame && lastFrame.S ? lastFrame.S : null;
  const rIn = S && Number.isFinite(S.rIn) ? S.rIn : RING.in;
  const rOut = S && Number.isFinite(S.rOut) ? S.rOut : RING.out;

  if (S && S.specC) {
    const arcs = cloneArcs(S.specC.arcs);
    const track = S.specC.track ? { ...S.specC.track } : null;
    const center = Array.isArray(S.center) && S.center.length > 0
      ? S.center.map((segItem) => ({ ...segItem, alpha: 1, dy: 0 }))
      : [
          {
            A: '当前磁盘',
            B: drive ? drive.letter : '--',
            U: '',
            C: drive ? `当前 ${drive.letter} ${drive.label || drive.kind || '本地磁盘'}` : '',
            D: '',
            alpha: 1,
            dy: 0,
          },
        ];
    const center0 = center[0];
    const blade = S.specC.blade;
    const cacheEntry = drive ? realScan.getValidDriveCache(drive) : null;
    const totalBytes =
      realScan.state.status === 'complete' && realScan.state.complete
        ? realScan.state.complete.totalBytes
        : cacheEntry && cacheEntry.record
          ? cacheEntry.record.totalBytes
          : realScan.state.bytesSoFar || 0;

    return {
      arcs,
      track,
      center,
      centerD: {
        A: center0.A || '当前磁盘',
        B: center0.B || '--',
        U: center0.U || '',
        C: center0.C || '',
        D: center0.D || '',
      },
      bladeAng: blade && Number.isFinite(blade.ang) ? blade.ang : BLADE_REST,
      bladeGlow: blade && Number.isFinite(blade.glow) ? blade.glow : 0,
      bladeLean: blade && Number.isFinite(blade.lean) ? blade.lean : 0,
      scanTrail: S.scanTrail || 0,
      hasCachedData: Boolean(arcs.length > 0 && !arcs[0].isPreview),
      hasLabels: Boolean((S.ovLabelC || 0) > 0.05 && arcs.some((a) => Boolean(a.cat))),
      isPreview: Boolean(arcs.length > 0 && arcs[0].isPreview),
      totalBytes,
      bubble: S.aiBubble ? { ...S.aiBubble } : null,
    };
  }

  const cacheEntry = drive ? realScan.getValidDriveCache(drive) : null;
  const fallback = buildDriveRingSnapshot(drive, cacheEntry, bridgeState, rIn, rOut);
  return {
    ...fallback,
    center: [{ ...fallback.centerD, alpha: 1, dy: 0 }],
    bubble: null,
  };
}

function computePipPose(L, chromeOffset) {
  const baseCx = L && L.pip ? L.pip.cx : PIP.cx;
  const baseCy = L && L.pip ? L.pip.cy : PIP.cy;
  const baseS = L && L.pip ? L.pip.s : PIP.s;
  const isLeft = Boolean(L && L.topbarLeft);
  const hDx = chromeOffset ? (isLeft ? chromeOffset.leftDx || 0 : chromeOffset.rightDx || 0) : 0;
  const hDy = chromeOffset ? chromeOffset.topDy || 0 : 0;
  return {
    cx: baseCx + hDx,
    cy: baseCy + hDy,
    s: baseS,
    tilt: 0,
    yaw: 0,
  };
}

function morphArcsForSettle(fromArcs, toArcs, m, toFmt, fromWasPreview) {
  const result = [];
  const usedFrom = new Set();

  if (fromWasPreview && Array.isArray(fromArcs) && fromArcs.length > 0) {
    for (let i = 0; i < toArcs.length; i++) {
      const t = toArcs[i];
      const f = fromArcs[i] || fromArcs[fromArcs.length - 1];
      usedFrom.add(Math.min(i, fromArcs.length - 1));
      const a0 = lerp(f.a0, t.a0, m);
      const a1 = Math.max(a0 + 0.25, lerp(f.a1, t.a1, m));
      const curBytes = lerp(0, t.bytes || 0, m);
      const curVal = t.val ? (curBytes / toFmt.divisor).toFixed(1) : '';
      result.push({
        ...t,
        a0,
        a1,
        r0: lerp(f.r0 ?? RING.in, t.r0, m),
        r1: lerp(f.r1 ?? RING.out, t.r1, m),
        color: mix(f.color || t.color, t.color, m),
        val: curVal,
        valA: (t.valA ?? 0) * E.outCubic(m),
        alpha: 1,
        hover: 0,
      });
    }
    if (m < 0.995) {
      for (let j = toArcs.length; j < fromArcs.length; j++) {
        const f = fromArcs[j];
        const collapseA = SEAM + 360;
        const a0 = lerp(f.a0, collapseA, m);
        const a1 = Math.max(a0 + 0.25, lerp(f.a1, collapseA, m));
        result.push({
          ...f,
          a0,
          a1,
          cat: null,
          val: '',
          valA: 0,
          alpha: 1 - m,
          hover: 0,
        });
      }
    }
    return result;
  }

  const fromById = new Map();
  if (Array.isArray(fromArcs)) {
    for (let i = 0; i < fromArcs.length; i++) {
      const id = fromArcs[i].bucketId || fromArcs[i].cat;
      if (id) fromById.set(id, { arc: fromArcs[i], idx: i });
    }
  }

  for (const t of toArcs) {
    const id = t.bucketId || t.cat;
    const hit = id ? fromById.get(id) : null;
    if (hit) {
      usedFrom.add(hit.idx);
      const f = hit.arc;
      const a0 = lerp(f.a0, t.a0, m);
      const a1 = Math.max(a0 + 0.25, lerp(f.a1, t.a1, m));
      const curBytes = lerp(f.bytes || 0, t.bytes || 0, m);
      const curVal = t.val ? (curBytes / toFmt.divisor).toFixed(1) : '';
      result.push({
        ...t,
        a0,
        a1,
        r0: lerp(f.r0 ?? RING.in, t.r0, m),
        r1: lerp(f.r1 ?? RING.out, t.r1, m),
        color: mix(f.color || t.color, t.color, m),
        val: curVal,
        valA: lerp(f.valA ?? 0, t.valA ?? 0, m),
        alpha: 1,
        hover: 0,
      });
    } else {
      const mid = (t.a0 + t.a1) / 2;
      const a0 = lerp(mid, t.a0, m);
      const a1 = Math.max(a0 + 0.25, lerp(mid, t.a1, m));
      const curBytes = lerp(0, t.bytes || 0, m);
      const curVal = t.val ? (curBytes / toFmt.divisor).toFixed(1) : '';
      result.push({
        ...t,
        a0,
        a1,
        val: curVal,
        valA: (t.valA ?? 0) * E.outCubic(m),
        alpha: E.outCubic(m),
        hover: 0,
      });
    }
  }

  if (Array.isArray(fromArcs) && m < 0.995) {
    for (let i = 0; i < fromArcs.length; i++) {
      if (usedFrom.has(i)) continue;
      const f = fromArcs[i];
      const mid = (f.a0 + f.a1) / 2;
      const a0 = lerp(f.a0, mid, m);
      const a1 = Math.max(a0 + 0.2, lerp(f.a1, mid, m));
      result.push({
        ...f,
        a0,
        a1,
        cat: null,
        val: '',
        valA: 0,
        alpha: 1 - m,
        hover: 0,
      });
    }
  }

  return result;
}

export function createDriveSwitchController({ realScan, onNeedScan = null }) {
  const ds = {
    phase: 'idle', // 'idle' | 'flying' | 'settling'
    seq: 0,
    drives: null,
    fromIndex: -1,
    toIndex: -1,
    fromDrive: null,
    toDrive: null,
    nextPipDrive: null,

    flightElapsed: 0,
    flightDuration: DRIVE_SWITCH_PARAMS.swapDuration,
    startFromPose: null,
    startToPose: null,
    startDetFrom: 1,
    startDetTo: 0,
    heroMix: 0,
    lastDetC: 1,
    lastDetD: 0,
    lastPoseC: null,
    lastPoseD: null,

    fromSnapshot: null,
    toSnapshot: null,

    rippleElapsed: 999,
    rippleActive: false,

    awaitingDriveSettleRoot: null,
    preSettleSnap: null,

    settleElapsed: 0,
    settleDuration: DRIVE_SWITCH_PARAMS.settleDuration,
    settleKind: null, // 'complete' | 'scanning' | 'error' | 'stopped'
    settleFromArcs: null,
    settleFromBytes: 0,
    settleFromWasPreview: false,
    settleToRecord: null,
    settleLandedWithLabels: false,

    postFlightElapsed: 999,
    postFlightActive: false,
    landedWithCache: false,

    // 验收遥测计数
    flightCount: 0,
    retargetCount: 0,
    cacheHitCount: 0,
    staleEventsDropped: 0,
    settleCount: 0,
    lastTransition: null,
  };

  function isFlying() {
    return ds.phase === 'flying';
  }

  function hasStagedTerminal() {
    return false;
  }

  function isActive() {
    return ds.phase !== 'idle';
  }

  function cancelSettle({ keepAwaiting = false } = {}) {
    if (ds.phase === 'settling') {
      ds.phase = 'idle';
      ds.settleKind = null;
      ds.settleFromArcs = null;
      ds.settleToRecord = null;
    }
    if (!keepAwaiting) {
      ds.awaitingDriveSettleRoot = null;
      ds.preSettleSnap = null;
    }
  }

  function markAwaitingDriveSettle(root) {
    ds.awaitingDriveSettleRoot = root || null;
  }

  function currentTargetIndex(fallbackIdx = 0) {
    if (ds.phase === 'flying' && ds.toIndex >= 0) return ds.toIndex;
    return fallbackIdx;
  }

  function isSameRoot(a, b) {
    const na = normRoot(a);
    const nb = normRoot(b);
    return Boolean(na && nb && na === nb);
  }

  function updateFreshDrives(freshDrives) {
    if (!Array.isArray(freshDrives) || freshDrives.length === 0) return;
    ds.drives = freshDrives;
    const findByKey = (prev) => (prev ? freshDrives.find((d) => d.key === prev.key) || prev : null);
    if (ds.fromDrive) {
      ds.fromDrive = findByKey(ds.fromDrive);
      const fi = freshDrives.findIndex((d) => d.key === ds.fromDrive.key);
      if (fi >= 0) ds.fromIndex = fi;
    }
    if (ds.toDrive) {
      ds.toDrive = findByKey(ds.toDrive);
      const ti = freshDrives.findIndex((d) => d.key === ds.toDrive.key);
      if (ti >= 0) ds.toIndex = ti;
    }
    if (ds.nextPipDrive) {
      ds.nextPipDrive = findByKey(ds.nextPipDrive);
    }
  }

  /**
   * 发起或重定盘符切换动画（立即启动 0.72s 轨道交换）：
   * - 不在起飞时发 start_scan，避免飞行中反点触发废扫描、并严格遵守「落位后无缓存才扫新盘」；
   * - 若从 settling(complete) 中途切盘，当前盘的完整+ready 缓存已落库保留；
   * - 飞行中反点从当前实时 pose/det 无跳变接续。
   */
  function beginSwitch({ drives, currentActiveIndex, targetIndex = -1, lastFrame, bridgeState, chromeOffset }) {
    if (!Array.isArray(drives) || drives.length < 2) return null;

    const baseIdx = currentActiveIndex >= 0 && currentActiveIndex < drives.length ? currentActiveIndex : 0;
    const nextIdx =
      targetIndex >= 0 && targetIndex < drives.length
        ? targetIndex
        : (baseIdx + 1) % drives.length;
    if (nextIdx === baseIdx && ds.phase === 'idle') return null;

    const L = lastFrame && lastFrame.L ? lastFrame.L : null;
    const pipPose = computePipPose(L, chromeOffset);
    const centerPose = { cx: CX, cy: DESKTOP_CY, s: 1, tilt: 0, yaw: 0 };

    const seq = ++ds.seq;
    const wasFlying = ds.phase === 'flying';
    const nextPipIdx = (nextIdx + 1) % drives.length;

    if (wasFlying) {
      const prevFromIdx = ds.fromIndex;
      const prevToIdx = ds.toIndex;
      const prevFromSnap = ds.fromSnapshot;
      const prevToSnap = ds.toSnapshot;
      const prevPoseC = ds.lastPoseC ? { ...ds.lastPoseC } : { ...centerPose };
      const prevPoseD = ds.lastPoseD ? { ...ds.lastPoseD } : { ...pipPose };
      const prevDetC = ds.lastDetC;
      const prevDetD = ds.lastDetD;

      ds.retargetCount += 1;
      ds.drives = drives;
      ds.fromIndex = prevToIdx;
      ds.toIndex = nextIdx;
      ds.fromDrive = drives[ds.fromIndex];
      ds.toDrive = drives[ds.toIndex];
      ds.nextPipDrive = drives[nextPipIdx];

      ds.fromSnapshot = prevToSnap;
      ds.startFromPose = prevPoseD;
      ds.startDetFrom = prevDetD;

      if (nextIdx === prevFromIdx) {
        ds.toSnapshot = prevFromSnap;
        ds.startToPose = prevPoseC;
        ds.startDetTo = prevDetC;
      } else {
        const cacheEntry = realScan.getValidDriveCache(ds.toDrive);
        ds.toSnapshot = buildDriveRingSnapshot(ds.toDrive, cacheEntry, bridgeState);
        ds.startToPose = { ...pipPose };
        ds.startDetTo = 0;
      }

      const fullDist = Math.hypot(centerPose.cx - pipPose.cx, centerPose.cy - pipPose.cy) || 1;
      const remDist = Math.hypot(centerPose.cx - ds.startToPose.cx, centerPose.cy - ds.startToPose.cy);
      const distRatio = clamp01(remDist / fullDist);
      ds.flightDuration = DRIVE_SWITCH_PARAMS.swapDuration * (0.45 + 0.55 * distRatio);
      ds.flightElapsed = 0;
      ds.heroMix = 0.001;
      ds.lastPoseC = { ...ds.startFromPose };
      ds.lastPoseD = { ...ds.startToPose };
      ds.lastDetC = ds.startDetFrom;
      ds.lastDetD = ds.startDetTo;
    } else {
      const fromIdx = baseIdx;
      ds.drives = drives;
      ds.fromIndex = fromIdx;
      ds.toIndex = nextIdx;
      ds.fromDrive = drives[fromIdx];
      ds.toDrive = drives[nextIdx];
      ds.nextPipDrive = drives[nextPipIdx];

      ds.fromSnapshot = captureHeroSnapshot(lastFrame, realScan, ds.fromDrive, bridgeState);
      const cacheEntry = realScan.getValidDriveCache(ds.toDrive);
      ds.toSnapshot = buildDriveRingSnapshot(ds.toDrive, cacheEntry, bridgeState);

      ds.startFromPose = null;
      ds.startToPose = null;
      ds.startDetFrom = 1;
      ds.startDetTo = 0;
      ds.flightDuration = DRIVE_SWITCH_PARAMS.swapDuration;
      ds.flightElapsed = 0;
      ds.heroMix = 0.001;
      ds.lastDetC = 1;
      ds.lastDetD = 0;
      ds.lastPoseC = { ...centerPose };
      ds.lastPoseD = { ...pipPose };
    }

    ds.phase = 'flying';
    ds.flightCount += 1;
    ds.settleKind = null;
    ds.settleFromArcs = null;
    ds.settleToRecord = null;
    ds.postFlightActive = false;
    ds.landedWithCache = false;
    ds.awaitingDriveSettleRoot = null;
    ds.preSettleSnap = null;
    ds.rippleElapsed = 0;
    ds.rippleActive = true;
    ds.lastTransition = `flight:${ds.fromDrive.key}->${ds.toDrive.key}#${seq}`;

    return {
      seq,
      fromIndex: ds.fromIndex,
      toIndex: ds.toIndex,
      targetDrive: ds.toDrive,
      root: ds.toDrive.root,
    };
  }

  /** 落位后发起的 start_scan ack / 错误回调。 */
  function onScanStartResult(seq, res, targetRoot) {
    const ackId = res && res.ok && res.ack ? Number(res.ack.scanId ?? res.ack.scan_id ?? 0) : 0;
    if (ackId > 0) {
      realScan.noteExternalScanId(ackId);
    }
    if (seq !== ds.seq || ds.phase === 'flying') {
      return false;
    }
    if (res && res.ok && res.ack) {
      realScan.bindAck({
        scanId: ackId,
        root: res.ack.root || targetRoot,
      });
    } else {
      ds.awaitingDriveSettleRoot = null;
      ds.preSettleSnap = null;
      realScan.onError({
        scanId: ackId,
        root: targetRoot,
        message: (res && res.error) || '未能启动扫描',
      });
      if (ds.phase === 'settling' && ds.settleKind === 'scanning') {
        ds.settleKind = 'error';
        ds.settleElapsed = 0;
        ds.settleDuration = DRIVE_SWITCH_PARAMS.handoffDuration;
        ds.lastTransition = `settle:error#${ds.seq}`;
      }
    }
    return true;
  }

  function startCompleteSettle(fromArcs, fromBytes, fromWasPreview, toRecord, landedWithLabels) {
    ds.phase = 'settling';
    ds.settleKind = 'complete';
    ds.settleElapsed = 0;
    ds.settleDuration = DRIVE_SWITCH_PARAMS.settleDuration;
    ds.settleFromArcs = cloneArcs(fromArcs);
    ds.settleFromBytes = Math.max(0, Number(fromBytes) || 0);
    ds.settleFromWasPreview = Boolean(fromWasPreview);
    ds.settleToRecord = toRecord;
    ds.settleLandedWithLabels = Boolean(landedWithLabels);
    ds.settleCount += 1;
    ds.lastTransition = `settle:complete#${ds.seq}`;
  }

  function maybeSettleAfterEvidence(beforeSnap) {
    if (!ds.awaitingDriveSettleRoot || ds.phase === 'flying') return false;
    if (!isSameRoot(realScan.state.root, ds.awaitingDriveSettleRoot)) return false;

    if (isCapacityAndEvidenceReady(realScan.state)) {
      const rec = realScan.state.complete;
      const baseSnap = beforeSnap || ds.preSettleSnap;
      const fromArcs = baseSnap && baseSnap.arcs && baseSnap.arcs.length > 0 ? baseSnap.arcs : buildUnscannedChipArcs();
      const fromWasPreview = Boolean(!baseSnap || baseSnap.isPreview || !baseSnap.arcs || baseSnap.arcs.length === 0);
      const fromBytes =
        baseSnap && Number.isFinite(baseSnap.totalBytes) && baseSnap.totalBytes < rec.totalBytes
          ? baseSnap.totalBytes
          : Math.round(rec.totalBytes * 0.72);
      ds.awaitingDriveSettleRoot = null;
      ds.preSettleSnap = null;
      startCompleteSettle(fromArcs, fromBytes, fromWasPreview, rec, false);
      return true;
    }

    if (
      isEvidenceFailedForScan(realScan.state) &&
      !realScan.canAutoRebuild(realScan.state.evidence?.reason, realScan.state.root)
    ) {
      ds.awaitingDriveSettleRoot = null;
      ds.preSettleSnap = null;
      if (ds.phase === 'settling' && ds.settleKind === 'scanning') {
        ds.phase = 'idle';
        ds.settleKind = null;
      }
      ds.lastTransition = `evidenceFailed#${ds.seq}`;
      return true;
    }

    return false;
  }

  /**
   * 路由后端事件：
   * - 飞行中：新盘尚未发扫描，任何迟到/旧盘事件（progress/complete/enhanced/cancelled/error）全部按旧轮丢弃；
   * - 落位扫描中：复用棒 1 双门槛谓词，容量完先进 preparing 等待，同轮 evidence ready 才触发 0.38s settling 落定。
   */
  function interceptScanEvent(kind, payload, lastFrame, bridgeState) {
    const rawRoot = payload && payload.root != null ? String(payload.root) : '';

    if (ds.phase === 'flying') {
      ds.staleEventsDropped += 1;
      realScan.state.staleEventsDropped += 1;
      return true;
    }

    if (!ds.awaitingDriveSettleRoot) {
      return false;
    }

    if (kind === 'complete') {
      if (rawRoot && !isSameRoot(rawRoot, ds.awaitingDriveSettleRoot)) {
        ds.staleEventsDropped += 1;
        realScan.state.staleEventsDropped += 1;
        return true;
      }
      const curDrive = bridgeState && bridgeState.mapping ? bridgeState.mapping.primary : ds.toDrive;
      const beforeSnap = captureHeroSnapshot(lastFrame, realScan, curDrive, bridgeState);
      ds.preSettleSnap = beforeSnap;
      realScan.onComplete(payload);
      maybeSettleAfterEvidence(beforeSnap);
      return true;
    }

    if (kind === 'enhanced') {
      const curDrive = bridgeState && bridgeState.mapping ? bridgeState.mapping.primary : ds.toDrive;
      const beforeSnap = captureHeroSnapshot(lastFrame, realScan, curDrive, bridgeState);
      const accepted = realScan.onEnhanced(payload);
      if (!accepted) {
        ds.staleEventsDropped += 1;
      } else {
        maybeSettleAfterEvidence(beforeSnap);
      }
      return true;
    }

    if (kind === 'error' || kind === 'cancelled') {
      const pid = Number(payload && (payload.scanId ?? payload.scan_id ?? 0)) || 0;
      const isStaleId =
        pid > 0 &&
        ((realScan.state.scanId > 0 && pid < realScan.state.scanId) ||
          (realScan.state.scanId === 0 && pid <= realScan.state.minAcceptedScanId));
      if (!isStaleId && (!rawRoot || isSameRoot(rawRoot, ds.awaitingDriveSettleRoot))) {
        ds.awaitingDriveSettleRoot = null;
        ds.preSettleSnap = null;
      }
    }

    return false;
  }

  /** 只读回读轮询或超时更新证据状态后通知切盘机核验双门槛落定。 */
  function onEvidenceResolved(lastFrame, bridgeState) {
    if (!ds.awaitingDriveSettleRoot || ds.phase === 'flying') return false;
    const curDrive = bridgeState && bridgeState.mapping ? bridgeState.mapping.primary : ds.toDrive;
    const beforeSnap = captureHeroSnapshot(lastFrame, realScan, curDrive, bridgeState);
    return maybeSettleAfterEvidence(beforeSnap);
  }

  function finishFlight() {
    const toDrive = ds.toDrive;
    const toSnap = ds.toSnapshot;

    ds.heroMix = 0;
    ds.startFromPose = null;
    ds.startToPose = null;
    ds.postFlightElapsed = 0;
    ds.postFlightActive = true;
    realScan.state.bladeAng = BLADE_REST;

    // 决策 9（缓存切回）：同卷且有完整缓存（ready 或只读 evidence_failed 终态）→ 零 start_scan 直接落定恢复证据态
    const cacheEntry = toDrive ? realScan.getValidDriveCache(toDrive) : null;
    if (cacheEntry && realScan.restoreFromCache(toDrive)) {
      ds.landedWithCache = true;
      ds.cacheHitCount += 1;
      ds.awaitingDriveSettleRoot = null;
      ds.preSettleSnap = null;
      ds.phase = 'idle';
      ds.settleKind = null;
      ds.lastTransition = `cacheHit:${toDrive.key}#${ds.seq}`;
      return;
    }

    // 决策 1（未命中缓存或已换卷）：落位后才发起新盘扫描，进入 scanning（芯片立即锁定）
    ds.landedWithCache = false;
    if (toDrive) {
      realScan.invalidateCache(toDrive.root);
    }
    ds.awaitingDriveSettleRoot = toDrive ? toDrive.root : null;
    ds.preSettleSnap = null;
    ds.phase = 'settling';
    ds.settleKind = 'scanning';
    ds.settleElapsed = 0;
    ds.settleDuration = DRIVE_SWITCH_PARAMS.handoffDuration;
    ds.settleFromArcs = cloneArcs(toSnap ? toSnap.arcs : []);
    ds.settleFromWasPreview = Boolean(toSnap && toSnap.isPreview);
    ds.settleToRecord = null;
    ds.settleLandedWithLabels = Boolean(toSnap && toSnap.hasLabels);
    ds.settleCount += 1;
    ds.lastTransition = `scanOnLand:${toDrive ? toDrive.key : '?'}#${ds.seq}`;

    if (toDrive && typeof onNeedScan === 'function') {
      onNeedScan({ seq: ds.seq, drive: toDrive, root: toDrive.root });
    }
  }

  function update(dtReal) {
    const dt = Math.min(Math.max(Number(dtReal) || 0, 0), 0.1);
    if (ds.rippleActive) {
      ds.rippleElapsed += dt;
      if (ds.rippleElapsed >= DRIVE_SWITCH_PARAMS.rippleDur) {
        ds.rippleActive = false;
      }
    }

    if (ds.phase === 'flying') {
      ds.flightElapsed += dt;
      if (ds.flightElapsed >= ds.flightDuration) {
        finishFlight();
      }
      return;
    }

    if (ds.postFlightActive) {
      ds.postFlightElapsed += dt;
      if (ds.postFlightElapsed >= 0.45) {
        ds.postFlightActive = false;
      }
    }

    if (ds.phase === 'settling') {
      ds.settleElapsed += dt;
      if (ds.settleElapsed >= ds.settleDuration) {
        ds.phase = 'idle';
        ds.settleKind = null;
        ds.settleFromArcs = null;
        ds.settleToRecord = null;
        ds.lastTransition = `idle#${ds.seq}`;
      }
    }
  }

  /**
   * 将切盘飞行/收尾态、芯片口径与锁定淡态注入到渲染帧 S 中（在 realScan.applyOverrides 之后、flow.applyHoverFx 之前调用）。
   */
  function applyOverrides(S, L, { bridgeState, chromeOffset = null, switchLocked = false, lockReason = null }) {
    if (!S || S.t < S.t0) return S;

    const pipPose = computePipPose(L, chromeOffset);
    const centerPose = { cx: CX, cy: DESKTOP_CY, s: 1, tilt: 0, yaw: 0 };

    // 统一左上芯片文案口径：「切换到 {盘符} {标签}」 + 「已扫完 · {容量}」或「未扫描 · 点击扫描」
    if (bridgeState && bridgeState.real && bridgeState.mapping && bridgeState.mapping.otherIsReal) {
      if (ds.phase === 'flying') {
        const slot0Drive = ds.toDrive;
        const slot1Drive = ds.nextPipDrive || ds.fromDrive;
        S.pipLabels = {
          slot0: formatPipChipLabel(slot0Drive, realScan.getValidDriveCache(slot0Drive)),
          slot1: formatPipChipLabel(slot1Drive, realScan.getValidDriveCache(slot1Drive)),
        };
      } else {
        const otherDrive = bridgeState.mapping.other;
        const primaryDrive = bridgeState.mapping.primary;
        S.pipLabels = {
          slot0: formatPipChipLabel(otherDrive, realScan.getValidDriveCache(otherDrive)),
          slot1: formatPipChipLabel(primaryDrive, realScan.getValidDriveCache(primaryDrive)),
        };
      }
    }

    // 稳态下：另一块盘有有效缓存时展示真实五类比例，未扫描/换卷时展示中性浅灰单环（绝不冒充已扫完彩环）
    if (ds.phase === 'idle') {
      S.driveSwitching = false;
      if (bridgeState && bridgeState.mapping && bridgeState.mapping.other && S.specD) {
        const otherCache = realScan.getValidDriveCache(bridgeState.mapping.other);
        if (otherCache && otherCache.record) {
          const fmt = formatScanTotal(otherCache.record.totalBytes);
          const built = buildRealArcs(otherCache.record.categories, otherCache.record.totalBytes, {
            rIn: RING.in,
            rOut: RING.out,
            fillDeg: 360,
            partM: 1,
            divisor: fmt.divisor,
            showVals: false,
            mouse: null,
            allowHover: false,
          });
          S.specD.arcs = built.arcs.length > 0 ? built.arcs : buildUnscannedChipArcs();
        } else {
          S.specD.arcs = buildUnscannedChipArcs();
        }
      }
      if (ds.postFlightActive && ds.landedWithCache && S.specC && S.specC.arcs.some((a) => Boolean(a.cat))) {
        S.ovLabelC = tw(
          DRIVE_SWITCH_PARAMS.swapDuration + ds.postFlightElapsed,
          DRIVE_SWITCH_PARAMS.labelInStart,
          DRIVE_SWITCH_PARAMS.labelInEnd,
          E.outCubic,
        );
      }
      if (switchLocked) {
        S.pipA = DRIVE_SWITCH_PARAMS.lockedPipAlpha;
        S.pipLocked = true;
        S.pipLockReason = lockReason || 'locked';
        S.pipHover = false;
      } else {
        S.pipLocked = false;
        S.pipLockReason = null;
      }
      if (ds.rippleActive && ds.rippleElapsed < DRIVE_SWITCH_PARAMS.rippleDur) {
        S.ripples = [{ x: pipPose.cx, y: pipPose.cy, p: clamp01(ds.rippleElapsed / DRIVE_SWITCH_PARAMS.rippleDur) }];
      }
      return S;
    }

    S.driveSwitching = true;

    // --------------------------------------------------------- PHASE 1: 0.72s 双环 3D 轨道飞行
    if (ds.phase === 'flying') {
      const rawU = clamp01(ds.flightElapsed / Math.max(1e-4, ds.flightDuration));
      const u = E.inOutCubic(rawU);
      const heroMix = Math.min(0.999, Math.max(0.001, u));
      ds.heroMix = heroMix;

      const detC = clamp01(lerp(ds.startDetFrom, 0, u));
      const detD = clamp01(lerp(ds.startDetTo, 1, u));
      ds.lastDetC = detC;
      ds.lastDetD = detD;

      const sideSign = pipPose.cx >= centerPose.cx ? 1 : -1;
      const fromOrigin = ds.startFromPose || centerPose;
      const toOrigin = ds.startToPose || pipPose;
      const poseC = mixPose(fromOrigin, pipPose, u, sideSign);
      const poseD = mixPose(toOrigin, centerPose, u, -sideSign);
      ds.lastPoseC = { ...poseC };
      ds.lastPoseD = { ...poseD };

      S.heroMix = heroMix;
      S.detC = detC;
      S.detD = detD;
      S.poseC = poseC;
      S.poseD = poseD;
      S._posesInStageSpace = true;

      const fromSnap = ds.fromSnapshot;
      const toSnap = ds.toSnapshot;
      const accent = S.accent || '#f25408';

      S.specC = {
        arcs: fromSnap ? cloneArcs(fromSnap.arcs) : [],
        track: fromSnap && fromSnap.track ? { ...fromSnap.track } : null,
        blade: {
          ang: fromSnap ? fromSnap.bladeAng : BLADE_REST,
          rIn: RING.out - 16,
          rOut: RING.out + 44,
          half: 9,
          lean: fromSnap ? fromSnap.bladeLean * (1 - u) : 0,
          color: accent,
          alpha: 1,
          glow: fromSnap ? fromSnap.bladeGlow * (1 - u) : 0,
          z: 6,
          thick: 5 * detC,
        },
        disc: { r: RING.disc, alpha: 1 },
        h: 0,
        shadow: detC,
      };
      S.center = fromSnap && fromSnap.center ? fromSnap.center.map((item) => ({ ...item })) : [];
      S.scanTrail = fromSnap ? (fromSnap.scanTrail || 0) * (1 - u) : 0;

      S.specD = {
        arcs: toSnap
          ? toSnap.arcs.map((a) => ({
              ...a,
              valA: a.val ? 1 : 0,
            }))
          : buildUnscannedChipArcs(),
        track: toSnap && toSnap.track ? { ...toSnap.track } : null,
        blade: {
          ang: BLADE_REST,
          rIn: RING.out - 16,
          rOut: RING.out + 44,
          half: 9,
          lean: 0,
          color: accent,
          alpha: 1,
          glow: 0,
          z: 6,
          thick: 5 * detD,
        },
        disc: { r: RING.disc, alpha: 1 },
        h: 0,
        shadow: detD,
      };
      S.centerD = toSnap ? { ...toSnap.centerD } : { A: '正在切换', B: '--', U: '', C: '', D: '' };

      S.ovLabelC = fromSnap && fromSnap.hasLabels ? 1 - seg(ds.flightElapsed, 0, DRIVE_SWITCH_PARAMS.labelOutDur) : 0;
      const lblStart = Math.max(0, ds.flightDuration - 0.1);
      S.ovLabelD =
        toSnap && toSnap.hasLabels
          ? tw(ds.flightElapsed, lblStart, lblStart + 0.35, E.outCubic)
          : 0;

      if (fromSnap && fromSnap.bubble && ds.flightElapsed < DRIVE_SWITCH_PARAMS.bubbleOutDur) {
        const bAlpha = (fromSnap.bubble.alpha ?? 1) * (1 - seg(ds.flightElapsed, 0, DRIVE_SWITCH_PARAMS.bubbleOutDur));
        S.aiBubble = bAlpha > 0.004 ? { ...fromSnap.bubble, alpha: bAlpha } : null;
      } else {
        S.aiBubble = null;
      }

      S.fixedAction = null;
      S.spiritDocked = true;
      S.spirit = null;
      S.pipA = 1;
      S.pipLocked = false;
      S.pipLockReason = null;
      S.pipHover = false;
      if (S.rescan) {
        S.rescan.a = 0;
        S.rescan.line1 = null;
        S.rescan.line2 = null;
      }
      if (S.warnDetail) {
        S.warnDetail.available = false;
        S.warnDetail.open = false;
        S.warnDetail.p = 0;
      }
      if (ds.rippleActive && ds.rippleElapsed < DRIVE_SWITCH_PARAMS.rippleDur) {
        S.ripples = [{ x: pipPose.cx, y: pipPose.cy, p: clamp01(ds.rippleElapsed / DRIVE_SWITCH_PARAMS.rippleDur) }];
      }

      S._pipLabelOverride = {
        outgoingDrive: ds.toDrive,
        incomingDrive: ds.nextPipDrive || ds.fromDrive,
      };
      return S;
    }

    // --------------------------------------------------------- PHASE 2: 落地收尾段（扇区变形 + 数字滚动 / 扫描交接）
    if (ds.phase === 'settling') {
      const rawS = clamp01(ds.settleElapsed / Math.max(1e-4, ds.settleDuration));
      const m = E.inOutCubic(rawS);

      if (bridgeState && bridgeState.mapping && bridgeState.mapping.other && S.specD) {
        const otherCache = realScan.getValidDriveCache(bridgeState.mapping.other);
        if (otherCache && otherCache.record) {
          const fmt = formatScanTotal(otherCache.record.totalBytes);
          const built = buildRealArcs(otherCache.record.categories, otherCache.record.totalBytes, {
            rIn: RING.in,
            rOut: RING.out,
            fillDeg: 360,
            partM: 1,
            divisor: fmt.divisor,
            showVals: false,
            mouse: null,
            allowHover: false,
          });
          S.specD.arcs = built.arcs.length > 0 ? built.arcs : buildUnscannedChipArcs();
        } else {
          S.specD.arcs = buildUnscannedChipArcs();
        }
      }

      if (ds.settleKind === 'complete' && ds.settleToRecord && S.specC) {
        const rec = ds.settleToRecord;
        const toFmt = formatScanTotal(rec.totalBytes);
        const targetArcs = S.specC.arcs || [];

        if (targetArcs.length > 0 && Array.isArray(ds.settleFromArcs) && ds.settleFromArcs.length > 0) {
          S.specC.arcs = morphArcsForSettle(ds.settleFromArcs, targetArcs, m, toFmt, ds.settleFromWasPreview);
        } else if (targetArcs.length === 0 && Array.isArray(ds.settleFromArcs) && ds.settleFromArcs.length > 0) {
          S.specC.arcs = ds.settleFromArcs.map((a) => ({
            ...a,
            alpha: 1 - m,
            valA: 0,
            cat: null,
          }));
        }

        if (Array.isArray(S.center) && S.center.length > 0) {
          const curBytes = lerp(ds.settleFromBytes, rec.totalBytes, m);
          const rolledNum = rawS >= 0.999 ? toFmt.num : (curBytes / toFmt.divisor).toFixed(1);
          S.center = S.center.map((segItem) => ({
            ...segItem,
            B: rolledNum,
            U: toFmt.unit,
          }));
        }

        if (S.specC.arcs.some((a) => Boolean(a.cat))) {
          if (ds.settleLandedWithLabels) {
            S.ovLabelC = tw(DRIVE_SWITCH_PARAMS.swapDuration + ds.postFlightElapsed, DRIVE_SWITCH_PARAMS.labelInStart, DRIVE_SWITCH_PARAMS.labelInEnd, E.outCubic);
          } else {
            S.ovLabelC = tw(ds.settleElapsed, 0, 0.35, E.outCubic);
          }
        }

        if (S.aiBubble) {
          const bIn = seg(ds.settleElapsed, 0.14, 0.38);
          if (bIn <= 0.004) S.aiBubble = null;
          else S.aiBubble = { ...S.aiBubble, alpha: (S.aiBubble.alpha ?? 1) * bIn };
        }
      } else if (ds.settleKind === 'scanning') {
        const fadeOut = 1 - E.outCubic(rawS);
        if (ds.settleFromWasPreview && Array.isArray(ds.settleFromArcs) && S.specC && (!S.specC.arcs || S.specC.arcs.length === 0)) {
          S.specC.arcs = ds.settleFromArcs.map((a) => ({
            ...a,
            alpha: fadeOut,
            valA: 0,
            cat: null,
          }));
        }
        S.scanTrail = (S.scanTrail || 1) * E.outCubic(rawS);
        if (S.aiBubble) {
          const bIn = E.outCubic(rawS);
          S.aiBubble = bIn > 0.004 ? { ...S.aiBubble, alpha: (S.aiBubble.alpha ?? 1) * bIn } : null;
        }
      } else if (ds.settleKind === 'error' || ds.settleKind === 'stopped') {
        const fadeOut = 1 - E.outCubic(rawS);
        if (ds.settleFromWasPreview && Array.isArray(ds.settleFromArcs) && S.specC && (!S.specC.arcs || S.specC.arcs.length === 0)) {
          S.specC.arcs = ds.settleFromArcs.map((a) => ({
            ...a,
            alpha: fadeOut,
            valA: 0,
            cat: null,
          }));
        }
        if (S.aiBubble) {
          const bIn = E.outCubic(rawS);
          S.aiBubble = bIn > 0.004 ? { ...S.aiBubble, alpha: (S.aiBubble.alpha ?? 1) * bIn } : null;
        }
      }

      if (switchLocked) {
        S.pipA = DRIVE_SWITCH_PARAMS.lockedPipAlpha;
        S.pipLocked = true;
        S.pipLockReason = lockReason || 'locked';
        S.pipHover = false;
      } else {
        S.pipLocked = false;
        S.pipLockReason = null;
      }

      if (ds.rippleActive && ds.rippleElapsed < DRIVE_SWITCH_PARAMS.rippleDur) {
        S.ripples = [{ x: pipPose.cx, y: pipPose.cy, p: clamp01(ds.rippleElapsed / DRIVE_SWITCH_PARAMS.rippleDur) }];
      }
      return S;
    }

    return S;
  }

  function getSnapshot() {
    const r3 = (v) => (Number.isFinite(v) ? Number(v.toFixed(3)) : null);
    return {
      phase: ds.phase,
      seq: ds.seq,
      fromIndex: ds.fromIndex,
      toIndex: ds.toIndex,
      fromKey: ds.fromDrive ? ds.fromDrive.key : null,
      toKey: ds.toDrive ? ds.toDrive.key : null,
      nextPipKey: ds.nextPipDrive ? ds.nextPipDrive.key : null,
      flightElapsed: r3(ds.flightElapsed),
      flightDuration: r3(ds.flightDuration),
      heroMix: r3(ds.heroMix),
      detC: r3(ds.lastDetC),
      detD: r3(ds.lastDetD),
      poseC: ds.lastPoseC
        ? {
            cx: r3(ds.lastPoseC.cx),
            cy: r3(ds.lastPoseC.cy),
            s: r3(ds.lastPoseC.s),
            yaw: r3(ds.lastPoseC.yaw),
          }
        : null,
      poseD: ds.lastPoseD
        ? {
            cx: r3(ds.lastPoseD.cx),
            cy: r3(ds.lastPoseD.cy),
            s: r3(ds.lastPoseD.s),
            yaw: r3(ds.lastPoseD.yaw),
          }
        : null,
      settleKind: ds.settleKind,
      settleElapsed: r3(ds.settleElapsed),
      settleDuration: r3(ds.settleDuration),
      awaitingDriveSettleRoot: ds.awaitingDriveSettleRoot,
      landedWithCache: ds.landedWithCache,
      flightCount: ds.flightCount,
      retargetCount: ds.retargetCount,
      cacheHitCount: ds.cacheHitCount,
      staleEventsDropped: ds.staleEventsDropped,
      settleCount: ds.settleCount,
      lastTransition: ds.lastTransition,
      params: DRIVE_SWITCH_PARAMS,
    };
  }

  return {
    isFlying,
    hasStagedTerminal,
    isActive,
    cancelSettle,
    markAwaitingDriveSettle,
    currentTargetIndex,
    updateFreshDrives,
    beginSwitch,
    onScanStartResult,
    interceptScanEvent,
    onEvidenceResolved,
    update,
    applyOverrides,
    getSnapshot,
  };
}
