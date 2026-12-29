import { analysisApi as api } from './bridge.js';
import {
  DESKTOP_CY,
  REAL_BUCKETS,
  evidenceFailedShortMessage,
  fixedBubbleShortTail,
  formatScanTotal,
  isEvidenceFailedForScan,
  isEvidenceReadyForScan,
  rootDisplayLabel,
  tailAttach,
  tailBasePts,
} from './flow.js';
import { CX, SEAM } from './demo/layout.js';
import { BLADE_REST } from './demo/state.js';
import { D2R, clamp01, lerp, seg } from './demo/kit.js';
import {
  ATTRIBUTION_REASON,
  ATTRIBUTION_STATUS,
  DRILL_BATCH_SIZE,
  DRILL_CENTER_IN_END_SEC,
  DRILL_CENTER_IN_START_SEC,
  DRILL_CENTER_OUT_END_SEC,
  DRILL_DELAY_SEC,
  DRILL_EXPAND_DUR_SEC,
  DRILL_LEAVE_DUR_SEC,
  DRILL_OV_LABEL_OUT_SEC,
  buildDrillRenderArcs,
  computeDrillPop,
  computeDrillProjection,
  drillEase,
  findRawBucketBounds,
  formatDrillCenterBytes,
  unattributedNoticeText,
  unattributedShortStatus,
} from './aiDrill.js';
import {
  DRILL_FOCUS_LIFT_PX,
  DRILL_TOUR_AUTO_DELAY_SEC,
  advanceFocusTracks,
  advanceTourBlade,
  buildTourQueue,
  closeAllFocusTracks,
  computeBatchProjection,
  createTourBladeState,
  findSegmentForObject,
  getFocusExpand,
  setTourBladeTarget,
  transitionFocusTracks,
} from './aiDrillTour.js';
import {
  computeBucketPendingCounts,
  computeDrillOverlay,
  computePublishMarkers,
} from './aiDrillOverlay.js';
import { renderAnalysis, sortCards, questions, emptyPlan, decisionPolicy, isLatestPublication } from './aiPanel.js';
import { createReviewOrb } from './aiOrb.js';

const pausable = ['preparing', 'running', 'refining', 'saving'];
const paused = phase => phase === 'pausing' || phase === 'paused';
const terminal = phase => ['published', 'cancelled', 'invalidated'].includes(phase);
const message = err => typeof err === 'string' ? err : '无法完成操作，请重新核对扫描和配置';

const MAX_AUTO_RETRY_ROUNDS = 2;
const TICKET_TTL_SEC = 300;
const CONFIRM_GROW_DUR = 0.24;
const STALE_DRIVE_NOTICE = '这个盘变过了，重新扫描一下';
// AI 拨片距离巡航与首尾入轨/收尾/闪现运动常量（对齐 ai-blade-smooth-gap.md §3–§5）：
// - CAP_DEG=180°/s (V=50 pp/s)、MAX_MOVE_DT=1/30s（仅 AI 局部限步，不改全局时钟）；
// - LOOKAHEAD=0.55s、VEL_TAU=0.11s、LAND_PP=0.40、LAND_SEC=0.60s：在已确认目标内连续巡航并平稳收口；
// - END_SEC=0.24s、ENTRY_SEC=0.24s、ACCEL=0.30、DECEL=0.38：发布收尾与入轨共用解析 C² 限速规划；
// - FLASH_SEC=1.50s：首次真正画到 100% 才启动计时（首帧 elapsed=0），累计可见时间 ≥1.5s 后 handoff。
const MAX_ANGULAR_SPEED_DEG = 180;
const MAX_PERCENT_SPEED = MAX_ANGULAR_SPEED_DEG / 3.6;
const MAX_MOVE_DT = 1 / 30;
const CRUISE_LOOKAHEAD_SEC = 0.55;
const CRUISE_VEL_TAU_SEC = 0.11;
const CRUISE_LAND_PP = 0.40;
const CRUISE_LAND_DUR_SEC = 0.60;
const PUBLISH_END_DUR_SEC = 0.24;
const ENTRY_DUR_SEC = CONFIRM_GROW_DUR;
const CATCHUP_ACCEL_RATIO = 0.30;
const CATCHUP_DECEL_RATIO = 0.38;
const FLASH_DUR_SEC = 1.50;
const DISPLAY_EPS = 1e-9;
const PHASE_LABELS = {
  preparing: '正在准备',
  running: '正在核对',
  refining: '正在补证',
  pausing: '正在暂停',
  paused: '已暂停',
  incomplete: '未完成',
  saving: '正在保存建议',
  saveFailed: '本机保存失败',
  cancelling: '正在取消',
};
// 非分栏覆盖模式（环心锁位）几何安全边界（逻辑坐标 1280×800）：
// 圆环中心 (640,400)、外径 208、拨片外缘 252、外标签点 238 + 8px 间距 + 5 字中文标签 ~68px = 954，取 958 留 4px 余量；
// 顶部避让拨片与上侧标签至 400 - 266 = 134；左置顶栏（品牌+三导航+设置）最右 ~468。
const RING_LABEL_SAFE_RIGHT = 958;
const RING_TOP_SAFE_Y = DESKTOP_CY - 266;
const TOPBAR_SAFE_RIGHT = 468;
const COMPACT_OVERLAY_MAX_W = 214;
// 棒 D 运行气泡与暂停静态气泡常量（对齐 Demo aiBubble.js #16 与 layout.js fixedAction）：
// 运行小气泡固定在舞台逻辑坐标 (900, 176)、高 64、零按钮，按本轮最大计数一次测宽定稳；
// 底部固定条对齐 Demo (cx=640, y=706, h=46) 并按舞台比例缩放；暂停静态气泡高 98 贴拨片避障。
const RUNNING_BUBBLE_ANCHOR = Object.freeze({ x: 900, y: 176 });
const RUNNING_BUBBLE_H = 64;
const STATIC_BUBBLE_H = 98;
const FIXED_BAR_LOGICAL_TOP = 706;
const FIXED_BAR_HEIGHT = 46;
const DRILL_TOUR_BAR_HEIGHT = 66;
const BUBBLE_VIEW = Object.freeze({ x0: 24, y0: 96, x1: 1256, y1: 756 });
const TOPBAR_AVOID_RECT = Object.freeze({ x: 24, y: 24, w: 460, h: 132 });

function rectOverlapArea(x, y, w, h, r) {
  const ox = Math.min(x + w, r.x + r.w) - Math.max(x, r.x);
  if (ox <= 0) return 0;
  const oy = Math.min(y + h, r.y + r.h) - Math.max(y, r.y);
  return oy > 0 ? ox * oy : 0;
}

function solveStaticBubblePos(w, h, pose, tipx, tipy, angRad) {
  const cs = Math.cos(angRad);
  const sn = Math.sin(angRad);
  const baseCx = pose.cx + (278 + Math.abs(cs) * (w / 2)) * cs;
  const baseCy = pose.cy + (278 + Math.abs(sn) * (h / 2)) * sn;
  const origX = baseCx - w / 2;
  const origY = baseCy - h / 2;
  const ringCircle = { cx: pose.cx, cy: pose.cy, r: 260 * (pose.s || 1) };
  const clampV = (x, y) => [
    Math.max(BUBBLE_VIEW.x0, Math.min(BUBBLE_VIEW.x1 - w, x)),
    Math.max(BUBBLE_VIEW.y0, Math.min(BUBBLE_VIEW.y1 - h, y)),
  ];
  const penalty = (x, y) => {
    let p = 0;
    const px = Math.max(x, Math.min(ringCircle.cx, x + w));
    const py = Math.max(y, Math.min(ringCircle.cy, y + h));
    const d = Math.hypot(px - ringCircle.cx, py - ringCircle.cy);
    if (d < ringCircle.r) {
      const gap = ringCircle.r - d;
      p += (gap * 4 + gap * gap * 0.25 + 12) * 1e4;
    }
    const topOv = rectOverlapArea(x, y, w, h, TOPBAR_AVOID_RECT);
    if (topOv > 0) p += (topOv + 40) * 1e4;
    if (tipx > x - 6 && tipx < x + w + 6 && tipy > y - 6 && tipy < y + h + 6) {
      p += 5e6;
    }
    return p;
  };
  let best = null;
  const consider = (cx, cy) => {
    const [vx, vy] = clampV(cx, cy);
    const p = penalty(vx, vy);
    const dist = Math.hypot(vx - origX, vy - origY);
    const cost = p + dist;
    if (!best || cost < best.cost) best = { x: vx, y: vy, cost, p };
  };
  consider(origX, origY);
  if (best.p > 0) {
    for (const rad of [24, 52, 84, 120, 165, 220, 290]) {
      for (let k = 0; k < 24; k++) {
        const a = (k / 24) * Math.PI * 2;
        consider(origX + rad * Math.cos(a), origY + rad * Math.sin(a));
      }
      if (best.p === 0) break;
    }
    // 兜底四个安全口袋，确保任意停靠角都不与圆环/顶栏相交
    consider(900, 176);
    consider(900, 560);
    consider(40, 260);
    consider(40, 560);
  }
  return [best.x, best.y];
}

function resolveBucketAttribution(overview, pageMetaList) {
  const sources = [];
  if (overview && typeof overview === 'object') {
    sources.push({
      status: overview.attributionStatus,
      reason: overview.attributionReason ?? null,
      bucketBytes: overview.bucketBytes,
      shareSumBytes: overview.shareSumBytes,
      residualBytes: overview.residualBytes,
    });
  }
  for (const pm of pageMetaList || []) {
    if (!pm || typeof pm !== 'object') continue;
    if (
      pm.attributionStatus !== undefined ||
      pm.attributionReason !== undefined ||
      pm.bucketBytes !== undefined ||
      pm.shareSumBytes !== undefined ||
      pm.residualBytes !== undefined
    ) {
      sources.push({
        status: pm.attributionStatus,
        reason: pm.attributionReason ?? null,
        bucketBytes: pm.bucketBytes,
        shareSumBytes: pm.shareSumBytes,
        residualBytes: pm.residualBytes,
      });
    }
  }
  if (sources.length === 0) return null;
  for (const src of sources) {
    if (src.status !== ATTRIBUTION_STATUS.TRUSTED) {
      return {
        status: ATTRIBUTION_STATUS.UNATTRIBUTED,
        reason:
          src.status === ATTRIBUTION_STATUS.UNATTRIBUTED
            ? src.reason || ATTRIBUTION_REASON.INVALID_SHARE
            : ATTRIBUTION_REASON.MISSING_SHARE,
        bucketBytes: src.bucketBytes ?? null,
        shareSumBytes: null,
        residualBytes: null,
      };
    }
  }
  let bucketBytes = null;
  let shareSumBytes = null;
  let residualBytes = null;
  for (const src of sources) {
    if (src.bucketBytes != null) {
      const v = Number(src.bucketBytes);
      if (!Number.isFinite(v) || (bucketBytes != null && Math.abs(bucketBytes - v) > 0.5)) {
        return {
          status: ATTRIBUTION_STATUS.UNATTRIBUTED,
          reason: ATTRIBUTION_REASON.INVALID_SHARE,
          bucketBytes: null,
          shareSumBytes: null,
          residualBytes: null,
        };
      }
      bucketBytes = v;
    }
    if (src.shareSumBytes != null) {
      const v = Number(src.shareSumBytes);
      if (!Number.isFinite(v) || (shareSumBytes != null && Math.abs(shareSumBytes - v) > 0.5)) {
        return {
          status: ATTRIBUTION_STATUS.UNATTRIBUTED,
          reason: ATTRIBUTION_REASON.INVALID_SHARE,
          bucketBytes: null,
          shareSumBytes: null,
          residualBytes: null,
        };
      }
      shareSumBytes = v;
    }
    if (src.residualBytes != null) {
      const v = Number(src.residualBytes);
      if (!Number.isFinite(v) || (residualBytes != null && Math.abs(residualBytes - v) > 0.5)) {
        return {
          status: ATTRIBUTION_STATUS.UNATTRIBUTED,
          reason: ATTRIBUTION_REASON.INVALID_SHARE,
          bucketBytes: null,
          shareSumBytes: null,
          residualBytes: null,
        };
      }
      residualBytes = v;
    }
  }
  return {
    status: ATTRIBUTION_STATUS.TRUSTED,
    reason: null,
    bucketBytes,
    shareSumBytes,
    residualBytes,
  };
}

function emptyAutoRetry() {
  return {
    roundsUsed: 0,
    maxRounds: MAX_AUTO_RETRY_ROUNDS,
    state: 'idle', // 'idle' | 'scheduled' | 'retrying' | 'abandoning' | 'paused' | 'stopped'
    timer: null,
    abandoned: false,
  };
}

function isScanInvalidatedError(err) {
  const text = typeof err === 'string' ? err : String(err?.message || '');
  return text.includes('本次扫描已失效')
    || text.includes('扫描已失效')
    || text.includes('扫描快照已失效')
    || text.includes('扫描根或保护范围已变化');
}

function outCubic(u) {
  const c = clamp01(u);
  return 1 - Math.pow(1 - c, 3);
}

function smoothstep01(u) {
  const x = clamp01(u);
  return x * x * (3 - 2 * x);
}

// ∫_0^u smoothstep(x) dx = u³ - u⁴/2，与 flow.js makeSmoothRatePlan 同源的精确解析积分
function intSmoothstep(u) {
  const x = clamp01(u);
  return x * x * x - 0.5 * x * x * x * x;
}

function wrapNearRest(ang) {
  const a = Number.isFinite(ang) ? ang : BLADE_REST;
  return BLADE_REST + ((((a - BLADE_REST) % 360) + 540) % 360 - 180);
}

/**
 * C² 平滑限速追赶计划（按真实 dt 解析求值，30/60/120Hz 同轨迹）：
 * - 若当前初速 v0 已足够在 nominalDur 内以纯 smoothstep 减速精确刹停到 dX，则直接纯减速收口，绝不过冲；
 * - 否则构造 [0,a] 平滑接续 v0→vc、[a,T-b] 匀速 vc≤vMax、[T-b,T] 平滑收口 vc→0，精确满足 ∫v dt = dX。
 */
function makeCatchupPlan(dX, nominalDur, v0, vMax) {
  const dist = Math.max(0, Number(dX) || 0);
  if (dist <= DISPLAY_EPS) return null;
  const startV = Math.min(vMax, Math.max(0, Number(v0) || 0));
  const nomT = Math.max(1e-3, Number(nominalDur) || PUBLISH_END_DUR_SEC);
  if (startV > 1e-6 && (2 * dist) / startV <= nomT) {
    const T = (2 * dist) / startV;
    return { dX: dist, T, a: 0, b: T, v0: startV, vc: startV, elapsed: 0 };
  }
  const aCap = nomT * CATCHUP_ACCEL_RATIO;
  const bCap = nomT * CATCHUP_DECEL_RATIO;
  const tCap = (dist - 0.5 * aCap * startV) / vMax + 0.5 * (aCap + bCap);
  const T = Math.max(nomT, tCap);
  const a = Math.min(aCap, T * CATCHUP_ACCEL_RATIO);
  const b = Math.min(bCap, T * CATCHUP_DECEL_RATIO);
  const denom = Math.max(1e-6, T - 0.5 * (a + b));
  const vc = Math.min(vMax, Math.max(0, (dist - 0.5 * a * startV) / denom));
  return { dX: dist, T, a, b, v0: startV, vc, elapsed: 0 };
}

function evalCatchupPlan(p, tau) {
  if (!p) return { dist: 0, v: 0, done: true };
  if (tau <= 0) return { dist: 0, v: p.v0, done: false };
  if (tau >= p.T) return { dist: p.dX, v: 0, done: true };
  const { T, a, b, v0, vc, dX } = p;
  const seg3Start = T - b;
  let dist;
  let v;
  if (a > 1e-9 && tau < a) {
    dist = v0 * tau + (vc - v0) * a * intSmoothstep(tau / a);
    v = v0 + (vc - v0) * smoothstep01(tau / a);
  } else if (tau < seg3Start || b <= 1e-9) {
    dist = 0.5 * a * (v0 + vc) + (tau - a) * vc;
    v = vc;
  } else {
    const d12 = 0.5 * a * (v0 + vc) + (seg3Start - a) * vc;
    const dt3 = tau - seg3Start;
    dist = d12 + vc * (dt3 - b * intSmoothstep(dt3 / b));
    v = vc * (1 - smoothstep01(dt3 / b));
  }
  return { dist: Math.min(dX, Math.max(0, dist)), v: Math.max(0, v), done: false };
}

function isPageHidden() {
  return typeof document !== 'undefined' && (document.hidden === true || document.visibilityState === 'hidden');
}

function createDisplayState(startBladeAng) {
  const fromAng = wrapNearRest(startBladeAng);
  const entryDelta = SEAM - fromAng;
  const entryPlan = Math.abs(entryDelta) > 1e-4
    ? makeCatchupPlan(Math.abs(entryDelta), ENTRY_DUR_SEC, 0, MAX_ANGULAR_SPEED_DEG)
    : null;
  return {
    phase: entryPlan ? 'entering' : 'tracking',
    entryFromAng: fromAng,
    entryDelta,
    entryPlan,
    percent: 0,
    vel: 0,
    target: 0,
    planFrom: 0,
    plan: null,
    planMode: null,
    settled: true,
    frozen: false,
    bladeAng: entryPlan ? fromAng : SEAM,
    published: false,
    finishing: false,
    publishPlanCreated: false,
    flashActive: false,
    flashElapsed: 0,
    flashShown: false,
    flashWasHidden: false,
    totalKnown: false,
    checked: 0,
    total: 0,
    jobPhase: 'preparing',
  };
}

function displayIntPercent(d) {
  const cap = d.published ? 100 : 95;
  return Math.min(cap, Math.max(0, Math.floor(d.percent + DISPLAY_EPS)));
}

function springPop(age) {
  if (age <= 0) return 0.88;
  const s = 1 - Math.exp(-7.5 * age) * Math.cos(2 * Math.PI * 2.6 * age);
  return 0.88 + 0.12 * s;
}

function truncateToFit(text, maxW, measure, size, weight) {
  if (!text || measure(text, size, weight) <= maxW) return text;
  let lo = 0;
  let hi = text.length;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (measure(`${text.slice(0, mid)}…`, size, weight) <= maxW) lo = mid;
    else hi = mid - 1;
  }
  return lo > 0 ? `${text.slice(0, lo)}…` : '…';
}

export function createAiAnalysis({
  configStore,
  scan,
  flow,
  bridgeState = null,
  renderNow,
  isSwitching,
  openSettings,
  onScanInvalidated = null,
}) {
  const panel = document.getElementById('ai-result');
  const bar = document.getElementById('ai-control');
  const notice = document.getElementById('ai-notice');
  let session, noticeTimer, layoutKey, barLayoutKey;
  let globalHidden = true;
  let offOverview = false;
  let overviewLayerVisible = true;
  let lastRenderedOffOverview = false;
  let stageHidden = true;
  let staleEventsDropped = 0;
  let renderedCompactOverlay = false;
  let lastReadyBubbleRect = null;
  let lastViewScale = 1;
  let lastPublishMarkers = null;
  let lastDrillOverlay = null;
  const orb = createReviewOrb(panel, togglePlan);
  let generation = 0;
  let drillRequestSeq = 0;

  if (typeof document !== 'undefined') {
    document.addEventListener('visibilitychange', () => {
      const d = session?.display;
      if (d?.flashActive && isPageHidden()) {
        d.flashWasHidden = true;
      }
    });
  }

  function isPublishAnimActive(s) {
    const d = s?.display;
    return Boolean(d && d.phase !== 'done' && (d.finishing || d.flashActive));
  }

  function notify(text) {
    clearTimeout(noticeTimer);
    notice.hidden = !text;
    notice.textContent = text;
    if (text) noticeTimer = setTimeout(() => { notice.hidden = true; }, 3800);
  }
  function guide() { notify('请先填写 API 密钥和模型，保存后再开始分析'); }

  function cancelAutoRetryTimer(s) {
    if (!s?.autoRetry) return;
    if (s.autoRetry.timer != null) {
      clearTimeout(s.autoRetry.timer);
      s.autoRetry.timer = null;
    }
  }
  function stopAutoRetry(s) {
    if (!s?.autoRetry) return;
    cancelAutoRetryTimer(s);
    s.autoRetry.state = 'stopped';
  }
  function resetAutoRetry(s) {
    if (!s) return;
    cancelAutoRetryTimer(s);
    s.autoRetry = emptyAutoRetry();
  }

  function handoffSessionBlade(s) {
    if (!s) return;
    let displayAng = null;
    let tourAng = null;
    const d = s.display;
    if (d && d.phase !== 'done') {
      if (Number.isFinite(d.bladeAng)) displayAng = d.bladeAng;
      d.phase = 'done';
      d.finishing = false;
      d.flashActive = false;
      d.flashShown = false;
      d.flashWasHidden = false;
      d.plan = null;
      d.planMode = null;
      d.entryPlan = null;
      d.vel = 0;
    }
    const tb = s.tourBlade;
    if (tb && tb.active) {
      if (Number.isFinite(tb.ang)) tourAng = tb.ang;
      tb.active = false;
      tb.vel = 0;
      tb.brakePlan = null;
      tb.movePlan = null;
      tb.settled = true;
    }
    scan.bladeOwnedByAi = false;
    if (Number.isFinite(tourAng)) {
      scan.bladeAng = tourAng;
      scan.aiHandoffClamp = { maxDegPerSec: MAX_ANGULAR_SPEED_DEG, maxDt: MAX_MOVE_DT };
    } else if (Number.isFinite(displayAng)) {
      scan.bladeAng = wrapNearRest(displayAng);
      scan.aiHandoffClamp = { maxDegPerSec: MAX_ANGULAR_SPEED_DEG, maxDt: MAX_MOVE_DT };
    }
  }

  function flushPendingIntent(s) {
    if (!s || s !== session || !s.pendingIntent) return;
    const intent = s.pendingIntent;
    s.pendingIntent = null;
    if (intent.type === 'openBucket') {
      openBucket(intent.bucket, intent.target);
    } else if (intent.type === 'close') {
      close();
    } else if (intent.type === 'togglePlan') {
      togglePlan();
    } else if (intent.type === 'switchVersion') {
      const next = s.versions.find(v => v.publicationId === intent.publicationId) || intent.version;
      if (next) switchVersion(s, next);
    }
  }

  function replanDisplayCatchup(d, nextTarget) {
    const cap = d.published ? 100 : 95;
    const clamped = Math.min(cap, Math.max(d.target, Number(nextTarget) || 0));
    if (clamped <= d.target + DISPLAY_EPS) {
      d.target = Math.max(d.target, clamped);
      return;
    }
    d.target = clamped;
    d.settled = false;
    // 新目标增大时撤销旧收口计划，但保留当前 x 与速度 v，由下一帧巡航分支连续接管
    if (!d.published && d.plan) {
      d.plan = null;
      d.planMode = null;
    }
  }

  function setDisplayFrozen(d, shouldFreeze) {
    if (!d || d.phase === 'done') return;
    if (shouldFreeze) {
      if (!d.frozen) {
        d.frozen = true;
        d.vel = 0;
        d.plan = null;
        d.planMode = null;
        if (d.phase === 'entering') {
          d.entryFromAng = d.bladeAng;
          d.entryDelta = SEAM - d.bladeAng;
          d.entryPlan = null;
        }
      }
      return;
    }
    if (!d.frozen) return;
    d.frozen = false;
    if (d.phase === 'entering') {
      const remAng = SEAM - d.bladeAng;
      if (Math.abs(remAng) <= 1e-4) {
        d.bladeAng = SEAM;
        d.phase = 'tracking';
        if (d.target > d.percent + DISPLAY_EPS) d.settled = false;
      } else {
        d.entryFromAng = d.bladeAng;
        d.entryDelta = remAng;
        d.entryPlan = makeCatchupPlan(Math.abs(remAng), ENTRY_DUR_SEC, 0, MAX_ANGULAR_SPEED_DEG);
      }
    } else if (d.phase === 'tracking' && d.target > d.percent + DISPLAY_EPS) {
      d.settled = false;
    }
  }

  function syncDisplayFromJob(s, j) {
    const d = s?.display;
    if (!d || !j) return;
    d.jobPhase = j.phase;
    if (j.progress) {
      d.totalKnown = Boolean(j.progress.total);
      d.checked = Number(j.progress.checked) || 0;
      d.total = Number(j.progress.total) || 0;
    }
    const isFrozen = paused(j.phase) || j.command === 'pause';
    setDisplayFrozen(d, isFrozen);
    if (!isFrozen && j.percent > d.target + DISPLAY_EPS) {
      replanDisplayCatchup(d, j.percent);
    }
  }

  function invalidate(reason, keepScan = false) {
    void keepScan;
    if (session) {
      session.pendingIntent = null;
      session.progressDirty = false;
      stopAutoRetry(session);
      handoffSessionBlade(session);
      clearReview(session);
    }
    if (reason && session?.view) notify(`已${reason}，上次 AI 分析已失效`);
    session = null;
    layoutKey = null;
    barLayoutKey = null;
    renderedCompactOverlay = false;
    lastPublishMarkers = null;
    lastDrillOverlay = null;
    orb.hide();
    panel.hidden = bar.hidden = true;
    panel.removeAttribute('data-layout');
    panel.removeAttribute('data-compact');
    panel.replaceChildren();
    bar.replaceChildren();
    delete bar.dataset.barMode;
    delete bar.dataset.drillTour;
  }
  function configChanged() {
    invalidate('更新配置', true);
  }
  // 证据状态统一由 realScan.state.evidence 单一数据源维护，此处保留空钩子兼容既有调用方。
  function enhanced() {}

  function expireConfirm(reasonText = '确认票据已过期，请重新点击开始分析') {
    const s = session;
    if (!s || s.view !== 'confirming' || s.launching) return false;
    s.request = null;
    s.view = null;
    s.confirmFocusKey = null;
    s.confirmFromRect = null;
    if (s.preview) s.preview.ticket = null;
    if (reasonText) notify(reasonText);
    renderNow();
    return true;
  }

  function cancelConfirm() {
    const s = session;
    if (!s || s.view !== 'confirming' || s.launching) return false;
    s.request = null;
    s.view = null;
    s.confirmFocusKey = null;
    s.confirmFromRect = null;
    if (s.preview) s.preview.ticket = null;
    renderNow();
    return true;
  }

  function confirmLaunch() {
    const s = session;
    if (!s || s.view !== 'confirming' || s.mode !== 'new' || !s.preview?.ticket || s.launching) return false;
    launch(s);
    return true;
  }

  function isAutoRetryActive(s) {
    return Boolean(s?.autoRetry && ['scheduled', 'retrying', 'abandoning'].includes(s.autoRetry.state));
  }

  function isStaticProgressBubble(s) {
    const j = s?.job;
    if (!s || !j || s.view !== 'progress' || s.question || s.detailsOpen) return false;
    if (j.phase === 'paused' || j.phase === 'saveFailed') return true;
    if (j.phase === 'incomplete' && !isAutoRetryActive(s)) return true;
    return false;
  }

  function hardErrorText(j, compact = false) {
    if (!j) return '';
    if (j.syncError) return j.syncError;
    const p = j.progress;
    if (!p) return '';
    if (j.phase === 'saveFailed') return p.error || p.storageWarning || '本机保存失败，建议未发布，请仅重试本机保存';
    if (p.storageWarning) return compact ? `存储异常 · ${p.storageWarning}` : `本轮不能跨重启续跑 · ${p.storageWarning}`;
    if (p.error) return p.error;
    return '';
  }

  function syncHardErrorNotice(s) {
    const text = hardErrorText(s?.job);
    if (text && s.lastHardNotice !== text) {
      s.lastHardNotice = text;
      notify(text);
    } else if (!text) {
      s.lastHardNotice = null;
    }
  }

  function staticProgressButtons(s) {
    const j = s?.job;
    if (!j) return [];
    const p = j.progress || {};
    const locked = Boolean(j.command);
    const out = [];
    if (j.phase === 'paused') {
      out.push({ key: 'resume', label: '继续', style: 'ink', icon: 'play', disabled: locked });
      if (p.failed) {
        out.push({ key: 'retry', label: '重试失败项', style: 'line', icon: 'undo', disabled: locked });
      }
      out.push({ key: 'cancel', label: '取消', style: 'line', icon: 'close', disabled: locked });
    } else if (j.phase === 'incomplete') {
      const remaining = (Number(p.notStarted) || 0) + (Number(p.checking) || 0);
      if (remaining > 0) {
        out.push({ key: 'resume', label: '继续未开始', style: 'primaryPill', icon: 'play', disabled: locked });
      }
      if (p.failed && (s.autoRetry?.roundsUsed || 0) < (s.autoRetry?.maxRounds || MAX_AUTO_RETRY_ROUNDS)) {
        out.push({ key: 'retry', label: '重试失败项', style: remaining > 0 ? 'line' : 'primaryPill', icon: 'undo', disabled: locked });
      }
      out.push({ key: 'cancel', label: '取消', style: 'line', icon: 'close', disabled: locked });
    } else if (j.phase === 'saveFailed') {
      out.push({ key: 'resume', label: '仅重试本机保存', style: 'primaryPill', icon: 'undo', disabled: locked });
      out.push({ key: 'cancel', label: '取消', style: 'line', icon: 'close', disabled: locked });
    }
    if (j.syncError) {
      out.push({ key: 'sync', label: '同步进度', style: 'line', icon: 'refresh', disabled: locked });
    }
    return out;
  }

  function askCancel(s) {
    if (!s || s !== session || !s.job) return;
    if (s.autoRetry?.state === 'scheduled') {
      cancelAutoRetryTimer(s);
      s.autoRetry.state = 'idle';
    }
    s.bubbleFocusKey = null;
    s.question = 'cancel';
    update(s);
  }

  function handleBubbleAction(key) {
    const s = session;
    const j = s?.job;
    if (!s || !j || s.view !== 'progress' || s.question || s.detailsOpen || j.command) return false;
    if (!isStaticProgressBubble(s)) return false;
    const btns = staticProgressButtons(s);
    const matched = btns.find(b => b.key === key && !b.disabled);
    if (!matched) return false;
    s.bubbleFocusKey = null;
    if (key === 'resume' || key === 'retry') {
      control(s, key);
      return true;
    }
    if (key === 'cancel') {
      askCancel(s);
      return true;
    }
    if (key === 'sync') {
      resync(s, j);
      return true;
    }
    return false;
  }

  // 判定 1：分析是否接管主画面（清除画布气泡/固定底条、锁停靠拨片点击、驱动拨片/环心进度与扇区下钻）
  function takesAnalysisStage(s) {
    if (!s?.view) return false;
    if (s.view === 'confirming') return false;
    if (s.view === 'loading' && s.mode === 'new') return false;
    return true;
  }

  // 判定 2：是否显示 DOM 详情/摘要/下钻卡片（#ai-result）
  // progress 运行态默认收起 DOM 大卡（改由画布运行小气泡 + 底部固定条呈现），仅展开详情或丢稿确认时显示 #ai-result；
  // drill 原位展开态不显示右侧 DOM 卡片（环心锁位，由画布原位子圆环 + 底部返回条承载）。
  function isDomPanelView(s) {
    if (!takesAnalysisStage(s)) return false;
    if (s.view === 'progress') return Boolean(s.detailsOpen || s.question);
    if (s.view === 'drill') return false;
    return true;
  }

  // 判定 3：是否需要分栏（lane，允许左移圆环腾出独立阅读区）
  // 首页流程（首次准备、confirming、启动回执至首包、progress 全子态含详情展开/暂停/补齐/保存/取消确认、summary）
  // 及断点/历史入口（recovery、续跑 loading、断点二级 confirm）均继承 realScan 原位锁心；
  // 仅显式打开的独立阅读视图（cards / plan）启用分栏。
  function needsSplitLane(s) {
    if (!takesAnalysisStage(s)) return false;
    return s.view === 'cards' || s.view === 'plan';
  }

  function computePanelLayout(s, m, offset) {
    const scale = m.viewScale;
    const barScale = Math.max(0.78, Math.min(1.25, scale));
    const isDrillTourItem = Boolean(s?.view === 'drill' && s.drill?.phase === 'active' && s.drill?.tour?.currentObjectId);
    const barBaseH = isDrillTourItem ? DRILL_TOUR_BAR_HEIGHT : FIXED_BAR_HEIGHT;
    const barRenderedH = barBaseH * barScale;
    const idealBarVpTop = m.stageY + FIXED_BAR_LOGICAL_TOP * scale;
    const barVpTop = Math.min(idealBarVpTop, m.vpH - barRenderedH - 8);
    const barTop = barVpTop - m.stageY;
    const stageRightOffset = m.vpW - m.stageX - m.stageW;

    if (needsSplitLane(s)) {
      const width = Math.min(382, Math.max(268, Math.round(m.vpW * 0.35)));
      const inset = Math.round(24 * scale);
      const top = Math.max(60, Math.round(124 * scale));
      const panelTop = top + (offset?.topDy || 0) * scale;
      const panelRight = inset - (offset?.rightDx || 0) * scale;
      const maxHeight = Math.max(120, m.vpH - m.headerTopY - top - inset);
      return {
        mode: 'lane',
        compact: false,
        width,
        inset,
        barScale,
        barTop,
        panelTop,
        panelRight,
        maxHeight,
      };
    }

    const inset = Math.max(10, Math.round(20 * scale));
    const vpTop = Math.max(m.headerTopY + 34, Math.round(72 * scale));
    const rightEdge = m.vpW - inset;
    const safeLeftFromRing = Math.ceil(m.stageX + RING_LABEL_SAFE_RIGHT * scale);
    const availSideW = Math.floor(rightEdge - safeLeftFromRing);
    const ringTopClearY = Math.floor(m.stageY + RING_TOP_SAFE_Y * scale);
    const availTopH = ringTopClearY - vpTop - 10;

    // 窄高视口（如 720×900）：圆环上方、顶栏右侧存在大块空区，信息层停靠顶部安全口袋而不挤压右侧
    if (availSideW < 220 && availTopH >= 180) {
      const topbarRight = Math.ceil(m.stageX + TOPBAR_SAFE_RIGHT * scale) + 14;
      const maxTopW = Math.max(160, Math.floor(rightEdge - topbarRight));
      const width = Math.min(316, maxTopW, Math.max(220, Math.round(m.vpW * 0.42)));
      return {
        mode: 'overlay-top',
        compact: width <= COMPACT_OVERLAY_MAX_W,
        width,
        inset,
        barScale,
        barTop,
        panelTop: vpTop - m.stageY,
        panelRight: inset - stageRightOffset,
        maxHeight: Math.max(140, availTopH),
      };
    }

    // 窄矮视口下的运行详情/取消确认（如 720×450、854×533@1.5）：改用顶栏下方全宽薄层覆盖，不挡环心读数与底部固定条
    if (s.view === 'progress' && availSideW < 220) {
      const bandVpTop = Math.max(m.headerTopY + 34, Math.ceil(m.headerTopY + 72 * scale));
      const ringDiscTop = Math.floor(m.stageY + (DESKTOP_CY - 116) * scale);
      const bandMaxH = Math.max(108, Math.min(ringDiscTop - bandVpTop - 4, Math.floor(barVpTop - bandVpTop - 10)));
      const bandW = Math.max(260, m.vpW - 2 * inset);
      return {
        mode: 'overlay-band',
        compact: true,
        width: bandW,
        inset,
        barScale,
        barTop,
        panelTop: bandVpTop - m.stageY,
        panelRight: inset - stageRightOffset,
        maxHeight: bandMaxH,
      };
    }

    const width = Math.min(316, Math.max(156, availSideW));
    const maxHeight = Math.max(120, Math.floor(barVpTop - vpTop - 10));
    return {
      mode: 'overlay',
      compact: width <= COMPACT_OVERLAY_MAX_W,
      width,
      inset,
      barScale,
      barTop,
      panelTop: vpTop - m.stageY,
      panelRight: inset - stageRightOffset,
      maxHeight,
    };
  }

  function renderDom(s) {
    lastRenderedOffOverview = offOverview;
    if (takesAnalysisStage(s)) {
      const showPanel = isDomPanelView(s) && (!offOverview || (s.view === 'progress' && Boolean(s.detailsOpen || s.question)));
      const compactOverlay = !needsSplitLane(s) && renderedCompactOverlay;
      renderAnalysis(panel, bar, s, pausable.includes(s.job?.phase), {
        compactOverlay,
        showPanel,
        autoRetryActive: isAutoRetryActive(s),
        offOverview,
      });
      if (!showPanel) {
        layoutKey = null;
        renderedCompactOverlay = false;
        panel.hidden = true;
        panel.removeAttribute('data-layout');
        panel.removeAttribute('data-compact');
      }
    } else {
      layoutKey = null;
      barLayoutKey = null;
      renderedCompactOverlay = false;
      panel.hidden = bar.hidden = true;
      panel.removeAttribute('data-layout');
      panel.removeAttribute('data-compact');
      panel.replaceChildren();
      bar.replaceChildren();
      delete bar.dataset.barMode;
      delete bar.dataset.drillTour;
    }
  }

  function sync(settingsVisible, activePage = 'overview', overviewAlpha = 1) {
    if (session && (scan.scanId !== session.scanId || scan.status !== 'complete')) invalidate('更新扫描');
    globalHidden = settingsVisible || !!flow.state.startup || flow.state.stage === 'config' || isSwitching();
    offOverview = activePage !== 'overview';
    overviewLayerVisible = !offOverview && overviewAlpha > 0.003;
    stageHidden = globalHidden || offOverview;
    if (
      session &&
      session.view === 'confirming' &&
      !session.launching &&
      (settingsVisible || isSwitching() || flow.state.stage === 'config' || !configStore.getModelBadge())
    ) {
      session.request = null;
      session.view = null;
      session.confirmFocusKey = null;
      session.confirmFromRect = null;
      if (session.preview) session.preview.ticket = null;
    }
    // A single local history read once enhanced data and configuration have both arrived.
    // Drive switches may hold scan-complete until the transition finishes.
    if (!session && !offOverview && isEvidenceReadyForScan(scan) && scan.status === 'complete'
      && !isSwitching() && configStore.getModelBadge()) prepare('history');
    if (session && (session.progressDirty || offOverview !== lastRenderedOffOverview)) {
      session.progressDirty = false;
      renderDom(session);
    }
    const isProgressJob = Boolean(session && session.view === 'progress' && session.job);
    const activeStage = takesAnalysisStage(session) && !globalHidden;
    const showOverviewAi = activeStage && overviewLayerVisible;
    const showPanel = (showOverviewAi && isDomPanelView(session))
      || (activeStage && offOverview && isProgressJob && Boolean(session.detailsOpen || session.question));
    const hidePanel = !showPanel;
    if (panel.hidden !== hidePanel) panel.hidden = hidePanel;
    if (!showOverviewAi) orb.hide();
    const allowBar = showOverviewAi || (activeStage && offOverview && isProgressJob);
    const hideBar = !allowBar || !bar.childElementCount;
    if (bar.hidden !== hideBar) bar.hidden = hideBar;
  }
  function update(s, view = s.view) {
    if (s !== session) return;
    s.view = view;
    s.progressDirty = false;
    renderDom(s);
    renderNow();
  }
  function saveDrillMemory(s, d) {
    if (!s || !d || !d.bucket || d.bucket === 'all' || !d.publicationId) return;
    s.drillMemory ??= new Map();
    s.drillMemory.set(`${d.publicationId}:${d.bucket}`, {
      bucket: d.bucket,
      publicationId: d.publicationId,
      scanId: s.scanId,
      cards: Array.isArray(d.cards) ? d.cards.slice() : [],
      pageMetaList: Array.isArray(d.pageMetaList) ? d.pageMetaList.slice() : [],
      bucketAttribution: d.bucketAttribution ? { ...d.bucketAttribution } : null,
      attributionStatus: d.attributionStatus || null,
      attributionReason: d.attributionReason ?? null,
      complete: Boolean(d.complete),
      pagesLoaded: d.pagesLoaded || 0,
      nextCursor: d.nextCursor ?? null,
      lastCursor: d.lastCursor ?? null,
      sort: d.sort || 'risk',
      index: d.index || 0,
      focusedKey: d.focusedKey || null,
      focusedObjectId: d.focusedObjectId || null,
      focusedGroupId: d.focusedGroupId || null,
      focusedLabel: d.focusedLabel || null,
    });
  }
  function clearReview(s) {
    s.sources = [];
    s.drill = s.tourBlade = s.p4Sort = null;
    s.drillMemory?.clear();
    lastDrillOverlay = null;
  }
  // A refused action still returns a plan. An expired publication must instead drop
  // the entire review context, including any suspended cards and partial pages.
  function reviewExpired(s, err) {
    if (isScanInvalidatedError(err)) {
      handleScanInvalidated(s, err);
      return true;
    }
    if (!['当前扫描、配置或目录已变化', '扫描、保护范围、目录证据或 AI 配置已变化',
      '没有对应的已发布版本', '仅当前发布版可修改清单'].some(prefix => message(err).startsWith(prefix))) return false;
    invalidate(null);
    notify(message(err));
    renderNow();
    return true;
  }
  // Each layer owns its list/order. A suspended drill keeps the exact projection,
  // focus tracks and in-flight blade plan; advanceDrill only ticks the visible layer.
  function pushSource(s) {
    const d = s.drill;
    const tour = s.view === 'drill' ? d.tour : null;
    if (tour) {
      tour.autoPending = false;
      tour.autoCancelled = true;
    }
    (s.sources ??= []).push({
      view: s.view, publicationId: s.receipt.publicationId, bucket: d?.bucket,
      objectId: tour ? tour.currentObjectId : d?.cards[d.index]?.objectId,
      batchIndex: tour ? tour.batchIndex : Math.floor((d?.index || 0) / DRILL_BATCH_SIZE),
      sort: d?.sort, context: d, blade: s.tourBlade,
    });
  }
  function revealCard(s) {
    if (s.view !== 'cards') return;
    panel.querySelector('.ai-row[aria-current="true"]')?.scrollIntoView({ block: 'nearest' });
  }
  function popSource(s) {
    const source = s.sources?.pop();
    if (!source || source.publicationId !== s.receipt?.publicationId) return overview(s);
    const d = s.drill = source.context;
    s.tourBlade = source.blade;
    if (s.tourBlade?.active) {
      scan.bladeOwnedByAi = true;
      scan.aiHandoffClamp = null;
    }
    if (source.view === 'cards' && source.objectId) {
      d.index = d.cards.findIndex(c => c.objectId === source.objectId);
      if (d.index < 0) return overview(s);
    }
    if (source.view === 'drill' && d?.projection?.status === 'ok' && d.focusedObjectId) {
      const rawBounds = findRawBucketBounds(scan.complete?.categories, scan.complete?.totalBytes, d.bucket);
      const found = findSegmentForObject(d.projection, rawBounds, d.focusedObjectId);
      if (found) {
        d.focusedKey = found.segItem.key;
        d.focusedGroupId = found.segItem.groupId || null;
      }
    }
    update(s, source.view);
    revealCard(s);
  }
  function overview(s) {
    if (s.view === 'drill' && s.drill) saveDrillMemory(s, s.drill);
    if (s.tourBlade?.active) handoffSessionBlade(s);
    s.sources = [];
    s.drill = s.tourBlade = null;
    s.question = null;
    update(s, s.job ? 'progress' : s.receipt ? 'summary' : s.preview?.recovery ? 'recovery' : null);
  }
  function close() {
    const s = session;
    if (!s?.view || s.launching) return false;
    if (s.view === 'confirming') return cancelConfirm();
    if (s.view === 'drill') {
      const d = s.drill;
      if (!d) {
        handoffSessionBlade(s);
        popSource(s);
        return true;
      }
      if (d.phase === 'leaving') return true;
      if (d.tour) {
        d.tour.autoPending = false;
        d.tour.autoCancelled = true;
        closeAllFocusTracks(d.tour.focusTracks);
      }
      saveDrillMemory(s, d);
      if (d.phase === 'loading' || d.progress <= DISPLAY_EPS || d.projection?.status !== 'ok') {
        handoffSessionBlade(s);
        popSource(s);
        return true;
      }
      d.leaveStartProgress = d.progress;
      d.leaveStartPop = d.popDrill || 0;
      d.phase = 'leaving';
      if (s.tourBlade?.active) {
        setTourBladeTarget(s.tourBlade, BLADE_REST);
      }
      renderDom(s);
      renderNow();
      return true;
    }
    if (s.view === 'progress') {
      if (s.question) {
        s.question = null;
        update(s);
        if (s.job?.phase === 'incomplete') maybeScheduleAutoRetry(s, s.job);
        return true;
      }
      if (s.detailsOpen) {
        s.detailsOpen = false;
        update(s);
        return true;
      }
      return false;
    }
    s.request = null;
    if (s.question) {
      s.question = null;
      update(s);
    }
    else if (s.view === 'plan' || s.view === 'cards') popSource(s);
    else if (s.view === 'summary' || s.view === 'recovery') {
      if (s.view === 'summary' && isPublishAnimActive(s)) {
        s.pendingIntent = { type: 'close' };
        return true;
      }
      if (s.view === 'summary') handoffSessionBlade(s);
      update(s, null);
    }
    else overview(s);
    return true;
  }
  function start() {
    if (isSwitching() || flow.state.startup || session?.launching || session?.view) return;
    if (isEvidenceFailedForScan(scan)) {
      notify(evidenceFailedShortMessage(scan.evidence?.reason));
      return;
    }
    if (!configStore.getModelBadge()) { guide(); openSettings(); return; }
    if (scan.status !== 'complete' || !scan.scanId) return notify('请先完成磁盘扫描，再开始分析');
    flow.closeWarnDetail();
    flow.enterHomeInteractive();
    notify('');
    if (session?.receipt || session?.preview?.recovery) return overview(session);
    prepare('new');
  }

  function notifyEvidenceLocked(reason = scan.evidence?.reason) {
    notify(evidenceFailedShortMessage(reason));
  }

  function handleScanInvalidated(s, err) {
    const failedScanId = s?.scanId || scan.scanId;
    const failedRoot = scan.root;
    if (session) {
      session.pendingIntent = null;
      session.progressDirty = false;
      stopAutoRetry(session);
      handoffSessionBlade(session);
      clearReview(session);
    }
    session = null;
    layoutKey = null;
    barLayoutKey = null;
    renderedCompactOverlay = false;
    lastPublishMarkers = null;
    lastDrillOverlay = null;
    orb.hide();
    panel.hidden = bar.hidden = true;
    panel.removeAttribute('data-layout');
    panel.removeAttribute('data-compact');
    panel.replaceChildren();
    bar.replaceChildren();
    delete bar.dataset.barMode;
    onScanInvalidated?.(failedScanId, failedRoot, err);
    notify(STALE_DRIVE_NOTICE);
    renderNow();
  }

  async function prepare(mode) {
    // 前端不提供全量 refresh 重跑入口
    if (mode === 'refresh') return;
    const s = session ??= { scanId: scan.scanId, view: null, versions: [], plan: emptyPlan(), autoRetry: emptyAutoRetry() };
    const request = s.request = {};
    s.mode = mode;
    resetAutoRetry(s);
    if (mode !== 'history') {
      if (isEvidenceFailedForScan(scan)) {
        notify(evidenceFailedShortMessage(scan.evidence?.reason));
        session = null;
        return;
      }
      if (!isEvidenceReadyForScan(scan)) {
        notify('目录还在整理中，请稍等一下再试');
        session = null;
        return;
      }
      if (mode === 'new') {
        s.view = 'loading';
        renderNow();
      } else {
        update(s, 'loading');
      }
    } else if (isEvidenceFailedForScan(scan)) {
      session = null;
      return;
    }
    try {
      const p = await api.prepare(s.scanId);
      if (s !== session || request !== s.request) return;
      if (p.scope.scanId !== s.scanId) throw '扫描已变化，请重新确认';
      if (!p.configured || !p.model) {
        configChanged();
        session = { scanId: scan.scanId, view: null, versions: [], plan: emptyPlan(), autoRetry: emptyAutoRetry() };
        if (mode !== 'history') { guide(); openSettings(); }
        return;
      }
      s.preview = p;
      s.versions = p.publications || [];
      if (mode === 'history') {
        s.receipt = s.versions[0];
        s.publishAge = 0;
        s.publishAgePubId = s.receipt?.publicationId || null;
        if (s.receipt) notify('');
        return overview(s);
      }
      if (p.recovery && mode === 'new') return update(s, 'recovery');
      if (['resume', 'retryFailed'].includes(mode)) {
        if (!p.recovery) throw '断点已失效，请重新核对范围';
        return update(s, 'confirm');
      }
      // 首次分析：同一张 prepare 票据直接驱动画布冒泡 confirming 气泡，不弹 DOM 确认面板
      const g = p.scanGaps || {};
      const empty = !p.scope?.total;
      const blocked = Boolean(g.needsIndex || g.truncated || !p.evidenceReady);
      if (blocked || empty || !p.ticket) {
        s.view = null;
        notify(
          blocked
            ? '扫描索引不完整，请重新扫描后再试。'
            : empty
              ? '没有符合条件的目录，无需发送请求。'
              : '当前范围无法核对，请重新扫描。',
        );
        renderNow();
        return;
      }
      s.view = 'confirming';
      s.confirmAge = 0;
      s.confirmIssuedAt = performance.now();
      s.confirmFocusKey = null;
      s.confirmFromRect = lastReadyBubbleRect ? { ...lastReadyBubbleRect } : null;
      panel.hidden = bar.hidden = true;
      panel.replaceChildren();
      bar.replaceChildren();
      renderNow();
    } catch (err) {
      if (s !== session || request !== s.request) return;
      if (isScanInvalidatedError(err)) {
        handleScanInvalidated(s, err);
        return;
      }
      if (mode !== 'history') { notify(message(err)); overview(s); }
    }
  }

  async function launch(s) {
    if (!['confirm', 'confirming'].includes(s.view) || !s.preview?.ticket || s.launching) return;
    if (s.mode === 'refresh') return;
    const fromConfirming = s.view === 'confirming';
    // No item payload or credentials cross this boundary. Authority belongs to the ticket.
    const ticket = s.preview.ticket;
    s.preview.ticket = null;
    s.launching = true;
    resetAutoRetry(s);
    if (fromConfirming) renderNow();
    else update(s);
    try {
      const id = await api.start(ticket, s.mode);
      if (s !== session) return;
      s.launching = false;
      s.confirmFocusKey = null;
      s.confirmFromRect = null;
      s.detailsOpen = false;
      s.bubbleFocusKey = null;
      s.lastHardNotice = null;
      s.staticBubbleKind = null;
      s.staticBubbleAge = 0;
      s.receipt = null;
      s.publishAge = 0;
      s.publishAgePubId = null;
      clearReview(s);
      s.pendingIntent = null;
      s.progressDirty = false;
      s.plan = emptyPlan();
      s.preview.recovery = null;
      scan.aiHandoffClamp = null;
      scan.bladeOwnedByAi = false;
      const job = s.job = { id, seq: 0, phase: 'preparing', percent: 0, pending: new Map(), bubbleW: null };
      s.display = createDisplayState(scan.bladeAng);
      update(s, 'progress');
      // The backend can emit even the terminal event before the IPC response.
      // A single authoritative read also pins generation before admitting buffered events.
      resync(s, job);
    } catch (err) {
      if (s !== session) return;
      s.launching = false;
      if (isScanInvalidatedError(err)) {
        handleScanInvalidated(s, err);
        return;
      }
      notify(message(err));
      if (fromConfirming) {
        s.view = null;
        s.confirmFocusKey = null;
        s.confirmFromRect = null;
        renderNow();
      } else {
        overview(s);
      }
    }
  }

  function maybeScheduleAutoRetry(s, j) {
    if (!s || s !== session || !j || j !== s.job || j.phase !== 'incomplete') return;
    if (s.question) return;
    const ar = s.autoRetry ??= emptyAutoRetry();
    if (ar.state === 'paused' || ar.state === 'stopped' || ar.abandoned) return;
    if (ar.timer != null) return;
    const p = j.progress || {};
    const failed = Number(p.failed) || 0;
    const unresolved = failed + (Number(p.notStarted) || 0) + (Number(p.checking) || 0);
    if (unresolved <= 0) return;

    let nextAction = null;
    if (failed > 0 && ar.roundsUsed < ar.maxRounds) {
      nextAction = 'retry';
    } else if (ar.roundsUsed >= ar.maxRounds && unresolved > 0) {
      nextAction = 'abandonFailed';
    }
    if (!nextAction) {
      if (ar.state === 'retrying') {
        ar.state = 'idle';
        update(s);
      }
      return;
    }

    ar.state = 'scheduled';
    update(s);
    ar.timer = setTimeout(() => {
      ar.timer = null;
      if (s !== session || s.job !== j || j.phase !== 'incomplete') return;
      if (ar.state !== 'scheduled' || s.question || j.command) return;
      if (nextAction === 'retry') {
        if (ar.roundsUsed >= ar.maxRounds) return;
        ar.roundsUsed += 1;
        ar.state = 'retrying';
        control(s, 'retry');
      } else if (nextAction === 'abandonFailed') {
        if (ar.abandoned) return;
        ar.abandoned = true;
        ar.state = 'abandoning';
        control(s, 'abandonFailed');
      }
    }, 0);
  }

  function matches(j, e) {
    return e && e.scanId === session?.scanId && e.jobId === j.id && (!j.generation || e.generation === j.generation)
      && e.seq > j.seq && !terminal(j.phase);
  }
  function accept(s, j, e) {
    if (!matches(j, e)) return;
    const p = e.payload;
    if (e.type === 'published' && (!p.publicationId || !p.summary || !p.publishedAt || !p.scopeTotal)) return;
    const prevPhase = j.phase;
    const prevHardError = hardErrorText(j);
    const prevHadProgress = Boolean(j.progress);
    const prevTotalKnown = Boolean(j.progress?.total);
    j.generation = e.generation;
    j.seq = e.seq;
    j.phase = e.type;
    j.progress = p;
    if (j.phase === 'published') {
      stopAutoRetry(s);
      j.percent = 100;
      s.receipt = p;
      s.publishAge = 0;
      s.publishAgePubId = p.publicationId;
      clearReview(s);
      s.plan = emptyPlan();
      s.question = null;
      s.detailsOpen = false;
      s.bubbleFocusKey = null;
      s.lastHardNotice = null;
      s.staticBubbleKind = null;
      s.pendingIntent = null;
      s.progressDirty = false;
      s.preview.recovery = null;
      s.versions = [p, ...s.versions.filter(v => v.publicationId !== p.publicationId)].slice(0, 5);
      s.job = null;
      const d = s.display ??= createDisplayState(scan.bladeAng);
      d.published = true;
      d.finishing = true;
      d.publishPlanCreated = false;
      d.totalKnown = true;
      if (p.total) {
        d.checked = Number(p.checked) || 0;
        d.total = Number(p.total) || 0;
      }
      d.jobPhase = 'published';
      d.target = 100;
      d.settled = false;
      d.plan = null;
      d.planMode = null;
      d.flashActive = false;
      d.flashElapsed = 0;
      d.flashShown = false;
      d.flashWasHidden = false;
      if (d.phase === 'done') {
        d.phase = 'tracking';
        d.bladeAng = SEAM + 3.6 * d.percent;
      }
      setDisplayFrozen(d, false);
      update(s, 'summary');
    } else if (terminal(j.phase)) {
      stopAutoRetry(s);
      // A cancelled job drops its draft, not the current scan or its published history.
      invalidate(null, j.phase === 'cancelled');
      notify(p.error || '本轮已取消，草稿已丢弃');
      renderNow();
    } else {
      if (paused(j.phase)) {
        cancelAutoRetryTimer(s);
        if (s.autoRetry && s.autoRetry.state !== 'stopped') s.autoRetry.state = 'paused';
      }
      if (j.phase === 'paused' || j.phase === 'saveFailed') {
        s.detailsOpen = false;
      }
      if (j.command !== 'pause' && (!paused(j.phase) || j.frozen == null)) j.percent = Math.max(j.percent, Math.min(95, p.percent || 0));
      j.frozen = paused(j.phase) || j.command === 'pause' ? j.percent : null;
      syncDisplayFromJob(s, j);
      syncHardErrorNotice(s);
      if (j.phase === 'incomplete') {
        maybeScheduleAutoRetry(s, j);
        if (!isAutoRetryActive(s)) s.detailsOpen = false;
      }
      const nextHardError = hardErrorText(j);
      const nextTotalKnown = Boolean(p?.total);
      const deferPaint = (j.phase === 'running' || j.phase === 'refining')
        && prevPhase === j.phase
        && prevHadProgress
        && prevTotalKnown === nextTotalKnown
        && !j.command
        && !j.syncError
        && !s.question
        && prevHardError === nextHardError;
      if (deferPaint) {
        s.progressDirty = true;
      } else {
        update(s);
      }
    }
  }
  async function resync(s, j) {
    if (j.syncing) return;
    j.syncing = true;
    try {
      const e = await api.snapshot(j.id);
      if (s !== session || j !== s.job) return;
      j.syncError = null;
      accept(s, j, e);
      for (const [seq, next] of j.pending) {
        if (seq <= j.seq || next.generation !== j.generation) j.pending.delete(seq);
      }
      while (j.pending.has(j.seq + 1) && !terminal(j.phase)) {
        const next = j.pending.get(j.seq + 1);
        j.pending.delete(j.seq + 1);
        accept(s, j, next);
      }
      if (j.pending.size && !terminal(j.phase)) throw '进度事件不连续，请同步进度';
    } catch (err) {
      if (s !== session || j !== s.job) return;
      j.syncError = message(err);
      syncHardErrorNotice(s);
      update(s);
    } finally { j.syncing = false; }
  }
  function onProgress(e) {
    const j = session?.job;
    if (!j || !matches(j, e)) {
      staleEventsDropped += 1;
      return;
    }
    if (j.syncing || !j.generation || e.seq !== j.seq + 1 || j.pending.size) {
      j.pending.set(e.seq, e);
      return resync(session, j);
    }
    accept(session, j, e);
  }
  async function control(s, action) {
    const j = s.job;
    if (!j || j.command || s.view !== 'progress') return;
    if (action === 'pause') {
      cancelAutoRetryTimer(s);
      if (s.autoRetry && s.autoRetry.state !== 'stopped') s.autoRetry.state = 'paused';
      s.detailsOpen = false;
    } else if (action === 'resume') {
      if (s.autoRetry?.state === 'paused') s.autoRetry.state = 'idle';
    } else if (action === 'cancel') {
      stopAutoRetry(s);
      s.detailsOpen = false;
    }
    s.bubbleFocusKey = null;
    j.command = action;
    s.question = null;
    if (action === 'pause') {
      j.frozen = j.percent;
      setDisplayFrozen(s.display, true);
    }
    update(s);
    try { await api[action](j.id); }
    catch (err) {
      if (s !== session || s.job !== j) return;
      if (action === 'abandonFailed' && s.autoRetry) s.autoRetry.state = 'stopped';
      notify(message(err));
      resync(s, j);
    } finally {
      j.command = null;
      if (s === session && s.job === j) {
        syncDisplayFromJob(s, j);
        update(s);
        if (j.phase === 'incomplete' && action !== 'cancel' && action !== 'pause' && action !== 'abandonFailed') {
          maybeScheduleAutoRetry(s, j);
        }
      }
    }
  }

  // 领飞读取该版本最近的 P4 顺序；每次「查看全部」仍从原来的按风险排序开始。
  function sortP4(s, d) {
    sortCards(d);
    s.p4Sort = { publicationId: d.publicationId, mode: d.sort, order: new Map(d.cards.map((c, i) => [c.objectId, i])) };
  }

  function openDetails(s, objectId, asking = false) {
    const d = s.drill;
    if (s.view !== 'drill' || d?.phase !== 'active' || d.publicationId !== s.receipt?.publicationId
      || !objectId || objectId !== d.tour?.currentObjectId) return false;
    // Keep scan order intact for the ring. The card list starts in the exact tour order,
    // including stable ties inherited from a previous P4 sort.
    const cards = d.tour.queue.slice();
    const index = cards.findIndex(c => c.objectId === objectId && c.bucket === d.bucket);
    if (index < 0) return false;
    pushSource(s);
    s.drill = {
      publicationId: d.publicationId,
      bucket: d.bucket,
      sort: d.sort,
      cards,
      index,
      followUp: d.followUp,
      attributionStatus: d.attributionStatus,
      attributionReason: d.attributionReason,
    };
    d.followUp = null;
    update(s, 'cards');
    if (asking) panel.querySelector('.ai-qa')?.scrollIntoView({ block: 'nearest' });
    else revealCard(s);
    return true;
  }

  function openDrillList(s) {
    const d = s.drill;
    if (s.view !== 'drill' || d?.phase !== 'active' || d.publicationId !== s.receipt?.publicationId) return false;
    const cards = Array.isArray(d.tour?.queue) && d.tour.queue.length ? d.tour.queue.slice() : (d.cards || []).slice();
    if (!cards.length) return false;
    pushSource(s);
    s.drill = {
      publicationId: d.publicationId,
      bucket: d.bucket,
      sort: d.sort,
      cards,
      index: 0,
      followUp: null,
      attributionStatus: d.attributionStatus,
      attributionReason: d.attributionReason,
    };
    update(s, 'cards');
    revealCard(s);
    return true;
  }

  function matchesPublishedCard(target) {
    return Boolean(target?.objectId && target.publicationId && session?.scanId === target.scanId &&
      scan.evidence?.generation === target.generation && session?.receipt?.publicationId === target.publicationId &&
      !session.job && ['summary', 'cards', 'drill'].includes(session.view));
  }

  async function openBucket(bucket, target = null) {
    if (target && !matchesPublishedCard(target)) return false;
    const s = session;
    if (s?.job || !s?.receipt || !s.receipt.publicationId || !['summary', 'cards', 'drill'].includes(s.view)) {
      return false;
    }
    if (isPublishAnimActive(s)) {
      s.pendingIntent = { type: 'openBucket', bucket, target };
      return true;
    }
    if (s.drill?.loading || (s.view === 'drill' && s.drill.phase !== 'active')) return false;
    if (s.view === 'cards' && s.drill.followUp?.pending) s.drill.followUp = null;

    // 「查看全部」仍直接进入 P4 cards 分栏，行为不变
    if (bucket === 'all') {
      pushSource(s);
      const pubId = s.receipt.publicationId;
      const reqScanId = s.scanId;
      const token = ++drillRequestSeq;
      const d = (s.drill = {
        bucket: 'all',
        publicationId: pubId,
        requestToken: token,
        index: 0,
        cards: [],
        sort: 'risk',
        loading: true,
      });
      update(s, 'cards');
      try {
        // P2 cursors use scan order. Collect the requested bucket, then sort globally and
        // page the small list locally. Only one cursor request is in flight at a time.
        let cursor = null;
        do {
          const page = await api.items(pubId, 'all', cursor);
          if (
            s !== session
            || s.scanId !== reqScanId
            || s.receipt?.publicationId !== pubId
            || s.drill !== d
            || d.requestToken !== token
          ) return false;
          d.cards.push(...page.items);
          cursor = page.nextCursor;
        } while (cursor);
        d.loading = false;
        sortP4(s, d);
        if (target) {
          const index = d.cards.findIndex(c => c.objectId === target.objectId);
          if (index < 0 || !matchesPublishedCard(target)) {
            popSource(s);
            notify('卡片已变化，请重新查看分析结果');
            return false;
          }
          d.index = index;
        }
        update(s);
        if (target) revealCard(s);
      } catch (err) {
        if (
          s !== session
          || s.scanId !== reqScanId
          || s.receipt?.publicationId !== pubId
          || s.drill !== d
          || d.requestToken !== token
        ) return false;
        if (reviewExpired(s, err)) return false;
        d.cards = [];
        d.loading = false;
        d.error = message(err);
        update(s);
      }
      return true;
    }

    // 点击扇区：summary → drill（原位展开成子圆环，不走 lane，不改动清单）
    const rec = scan.complete;
    const rawBounds = findRawBucketBounds(rec?.categories, rec?.totalBytes, bucket);
    if (!rawBounds || !(rawBounds.bytes > 0)) {
      notify('该分类暂无可展开数据');
      return false;
    }
    if (s.view === 'drill' && s.drill && s.drill.bucket !== bucket) {
      saveDrillMemory(s, s.drill);
    }
    notify('');
    pushSource(s);

    // 会话接管展开态拨片所有权（继承当前实际角，防止 realScan.update 闲置归位把拨片拉回）
    const entryBladeAng =
      s.tourBlade?.active && Number.isFinite(s.tourBlade.ang)
        ? s.tourBlade.ang
        : s.display && s.display.phase !== 'done' && Number.isFinite(s.display.bladeAng)
          ? s.display.bladeAng
          : Number.isFinite(scan.bladeAng)
            ? scan.bladeAng
            : BLADE_REST;
    s.tourBlade = createTourBladeState(entryBladeAng);
    scan.bladeOwnedByAi = true;
    scan.aiHandoffClamp = null;

    const pubId = s.receipt.publicationId;
    const reqScanId = s.scanId;
    const token = ++drillRequestSeq;
    const memKey = `${pubId}:${bucket}`;
    const mem = s.drillMemory?.get(memKey) || null;
    const reuseComplete = Boolean(mem && mem.scanId === reqScanId && mem.complete && mem.cards.length > 0);
    const reusePartial = Boolean(mem && mem.scanId === reqScanId && !mem.complete && mem.nextCursor && mem.cards.length > 0);

    const d = (s.drill = {
      bucket,
      publicationId: pubId,
      requestToken: token,
      phase: 'loading',
      clickElapsed: 0,
      progress: 0,
      m: 0,
      popDrill: 0,
      leaveStartProgress: 0,
      leaveStartPop: 0,
      dataReady: false,
      dataReadyAt: null,
      expandStartAt: null,
      bucketBytes: rawBounds.bytes,
      totalBytes: Number(rec?.totalBytes) || rawBounds.bytes,
      cards: reuseComplete || reusePartial ? mem.cards.slice() : [],
      pageMetaList: reuseComplete || reusePartial ? (mem.pageMetaList ? mem.pageMetaList.slice() : []) : [],
      bucketAttribution: reuseComplete && mem.bucketAttribution ? { ...mem.bucketAttribution } : null,
      attributionStatus: reuseComplete ? (mem.attributionStatus || null) : null,
      attributionReason: reuseComplete ? (mem.attributionReason ?? null) : null,
      complete: reuseComplete,
      pagesLoaded: reuseComplete || reusePartial ? mem.pagesLoaded : 0,
      nextCursor: reusePartial ? mem.nextCursor : null,
      lastCursor: reuseComplete || reusePartial ? mem.lastCursor : null,
      sort: s.p4Sort?.publicationId === pubId ? s.p4Sort.mode : mem?.sort || 'risk',
      index: mem?.index || 0,
      focusedKey: null,
      focusedObjectId: null,
      focusedGroupId: null,
      focusedLabel: null,
      expandedLabelKey: null,
      legendCollapsed: false,
      legendUserToggled: false,
      projection: null,
      fullProjectionStatus: null,
      isBatchLocal: false,
      projectionScale: lastViewScale,
      tour: null,
      loading: !reuseComplete,
      error: null,
    });

    const isCurrent = () => (
      s === session
      && s.scanId === reqScanId
      && s.receipt?.publicationId === pubId
      && s.drill === d
      && d.bucket === bucket
      && d.requestToken === token
      && s.view === 'drill'
      && d.phase === 'loading'
    );

    const finalizeLoaded = () => {
      if (!isCurrent()) return false;
      d.loading = false;
      d.complete = true;
      // 分页边界可能重发同一完全一致 ID：保留首次出现记录；若同 ID 携带矛盾状态或份额则整桶判无效。
      const seen = new Map();
      let dupConflict = false;
      d.cards = d.cards.filter(c => {
        if (!c?.objectId) return false;
        const prev = seen.get(c.objectId);
        if (prev) {
          if (prev.attributionStatus !== c.attributionStatus || prev.shareBytes !== c.shareBytes) {
            dupConflict = true;
          }
          return false;
        }
        seen.set(c.objectId, c);
        return true;
      });
      const resolvedAttr = dupConflict
        ? {
            status: ATTRIBUTION_STATUS.UNATTRIBUTED,
            reason: ATTRIBUTION_REASON.INVALID_SHARE,
            bucketBytes: null,
            shareSumBytes: null,
            residualBytes: null,
          }
        : resolveBucketAttribution(s.receipt?.bucketOverview?.[bucket], d.pageMetaList);
      d.bucketAttribution = resolvedAttr;
      const proj = computeDrillProjection(d.cards, d.bucketBytes, {
        viewScale: lastViewScale,
        poseScale: 1,
        attribution: resolvedAttr,
      });
      d.projection = proj;
      d.fullProjectionStatus = proj.status;
      d.attributionStatus = proj.attributionStatus;
      d.attributionReason = proj.attributionReason;
      d.isBatchLocal = false;
      d.projectionScale = lastViewScale;
      if (proj.status === 'empty') {
        handoffSessionBlade(s);
        notify('该分类暂无可展开的建议项');
        popSource(s);
        return false;
      }
      const tourQueue = buildTourQueue(d.cards, d.sort, s.p4Sort?.publicationId === pubId ? s.p4Sort.order : null);
      const batchCount = Math.ceil(tourQueue.length / DRILL_BATCH_SIZE);
      d.tour = {
        queue: tourQueue,
        batchIndex: 0,
        batchCount,
        index: -1,
        currentObjectId: null,
        currentItem: null,
        autoPending: proj.status === 'ok' && proj.attributionStatus === ATTRIBUTION_STATUS.TRUSTED && tourQueue.length > 0,
        autoCancelled: proj.status !== 'ok' || proj.attributionStatus !== ATTRIBUTION_STATUS.TRUSTED,
        activeElapsed: 0,
        focusTracks: {},
      };
      if (d.focusedKey && !proj.segments.some(segItem => segItem.key === d.focusedKey)) {
        d.focusedKey = null;
        d.focusedObjectId = null;
        d.focusedGroupId = null;
        d.focusedLabel = null;
      }
      saveDrillMemory(s, d);
      d.dataReady = true;
      d.dataReadyAt = d.clickElapsed;
      if (proj.status === 'unattributed') {
        d.expandStartAt = Math.max(DRILL_DELAY_SEC, d.clickElapsed);
        d.phase = 'active';
        d.progress = 0;
        d.m = 0;
        d.popDrill = 0;
        notify(unattributedNoticeText(proj.attributionReason));
        update(s);
        return true;
      }
      d.expandStartAt = Math.max(DRILL_DELAY_SEC, d.clickElapsed);
      if (d.clickElapsed >= DRILL_DELAY_SEC - DISPLAY_EPS) {
        d.phase = 'entering';
        d.progress = 0;
        d.m = 0;
        d.popDrill = 0;
      }
      update(s);
      return true;
    };

    update(s, 'drill');

    if (reuseComplete) {
      return finalizeLoaded();
    }

    try {
      let cursor = reusePartial ? d.nextCursor : null;
      do {
        const page = await api.items(pubId, bucket, cursor);
        if (!isCurrent()) return false;
        const items = Array.isArray(page?.items) ? page.items : [];
        d.cards.push(...items);
        if (
          page &&
          typeof page === 'object' &&
          (page.attributionStatus !== undefined ||
            page.attributionReason !== undefined ||
            page.bucketBytes !== undefined ||
            page.shareSumBytes !== undefined ||
            page.residualBytes !== undefined)
        ) {
          d.pageMetaList.push({
            attributionStatus: page.attributionStatus,
            attributionReason: page.attributionReason,
            bucketBytes: page.bucketBytes,
            shareSumBytes: page.shareSumBytes,
            residualBytes: page.residualBytes,
          });
        }
        d.pagesLoaded += 1;
        d.lastCursor = cursor;
        cursor = page?.nextCursor || null;
        d.nextCursor = cursor;
        saveDrillMemory(s, d);
      } while (cursor);
      return finalizeLoaded();
    } catch (err) {
      if (!isCurrent() || reviewExpired(s, err)) return false;
      handoffSessionBlade(s);
      notify(message(err));
      popSource(s);
      return false;
    }
  }
  function syncTourTarget(s, d) {
    const rawBounds = findRawBucketBounds(scan.complete?.categories, scan.complete?.totalBytes, d.bucket);
    const found = findSegmentForObject(d.projection, rawBounds, d.focusedObjectId);
    const nextKey = found?.segItem.key || null;
    if (d.expandedLabelKey !== nextKey) d.expandedLabelKey = null;
    transitionFocusTracks(d.tour.focusTracks, d.focusedKey, nextKey);
    d.focusedKey = nextKey;
    d.focusedGroupId = found?.segItem.groupId || null;
    // 零份额仍逐项展示，但不能继续飞向上一项，也不为其编造新弧。
    const blade = s.tourBlade;
    if (blade?.active && blade.rawTargetDeg !== found?.midAng) {
      setTourBladeTarget(blade, found?.midAng ?? blade.ang);
    }
  }

  function focusTourItem(s, targetIndex, opts = null) {
    if (!s || s.view !== 'drill' || !s.drill) return false;
    const d = s.drill;
    if (d.fullProjectionStatus !== 'ok' || d.attributionStatus !== ATTRIBUTION_STATUS.TRUSTED) return false;
    const t = d.tour;
    if (!t || !t.queue.length) return false;
    const idx = Math.max(0, Math.min(t.queue.length - 1, Number(targetIndex) || 0));
    const item = t.queue[idx];
    if (!item) return false;

    const nextBatchIndex = Math.floor(idx / DRILL_BATCH_SIZE);
    const batchChanged = nextBatchIndex !== t.batchIndex;

    if (!opts?.auto) {
      t.autoPending = false;
      t.autoCancelled = true;
    }

    if (t.currentObjectId !== item.objectId) d.followUp = null;
    t.index = idx;
    t.batchIndex = nextBatchIndex;
    t.currentObjectId = String(item.objectId);
    t.currentItem = item;

    if (batchChanged) {
      const bp = computeBatchProjection(
        d.cards,
        t.queue,
        d.bucketBytes,
        nextBatchIndex,
        d.fullProjectionStatus,
        { viewScale: lastViewScale, poseScale: 1, attribution: d.bucketAttribution },
      );
      d.projection = bp.projection;
      d.isBatchLocal = bp.isBatchLocal;
      d.projectionScale = lastViewScale;
      d.expandedLabelKey = null;
    }

    d.focusedObjectId = t.currentObjectId;
    d.focusedLabel = item.displayName || t.currentObjectId;
    syncTourTarget(s, d);

    const cardIdx = d.cards.findIndex((c) => c.objectId === t.currentObjectId);
    if (cardIdx >= 0) d.index = cardIdx;

    saveDrillMemory(s, d);
    if (!opts?.silentRender) {
      renderDom(s);
      renderNow();
    }
    return true;
  }
  function stepDrillTour(delta) {
    const s = session;
    if (!s || s.view !== 'drill' || !s.drill || s.drill.phase !== 'active') return false;
    const t = s.drill.tour;
    if (!t || !t.queue.length || s.drill.projection?.status !== 'ok') return false;
    const step = Number(delta) || 0;
    if (step === 0) return false;
    if (t.index < 0) {
      if (step > 0) return focusTourItem(s, 0);
      return false;
    }
    const nextIdx = t.index + step;
    if (nextIdx < 0 || nextIdx >= t.queue.length) return false;
    return focusTourItem(s, nextIdx);
  }
  function nextDrillBatch() {
    const s = session;
    if (!s || s.view !== 'drill' || !s.drill || s.drill.phase !== 'active') return false;
    const t = s.drill.tour;
    if (!t || !t.queue.length || s.drill.projection?.status !== 'ok') return false;
    const nextBatch = t.batchIndex + 1;
    if (nextBatch >= t.batchCount) return false;
    return focusTourItem(s, nextBatch * DRILL_BATCH_SIZE);
  }
  function selectDrillSegment(segKey, opts = null) {
    const s = session;
    if (!s || s.view !== 'drill' || !s.drill || s.drill.phase !== 'active') return false;
    const d = s.drill;
    const segItem = d.projection?.segments?.find(
      x => x.key === segKey && (x.interactive || (opts?.fromLabel && x.kind !== 'residual' && x.memberIds?.length > 0)),
    );
    if (!segItem) return false;

    // 组/尾不代表单个 verdict，进入其在 P4 顺序中的首个成员（可能跨批）。
    const members = new Set(segItem.objectId ? [segItem.objectId] : segItem.memberIds);
    const idx = d.tour?.queue.findIndex(c => members.has(c.objectId)) ?? -1;
    if (idx < 0) return false;
    const label = opts?.fromLabel && lastDrillOverlay?.labels?.find(x => x.drillKey === segKey);
    if (!focusTourItem(s, idx, { silentRender: true })) return false;
    if (label && d.focusedKey === segKey) {
      d.expandedLabelKey = label.truncated && d.expandedLabelKey !== segKey ? segKey : null;
    }
    renderDom(s);
    renderNow();
    return true;
  }
  function toggleDrillLegend() {
    const s = session;
    if (!s || s.view !== 'drill' || !s.drill || s.drill.phase === 'leaving') return false;
    const d = s.drill;
    const cur = d.legendUserToggled
      ? Boolean(d.legendCollapsed)
      : Boolean(lastDrillOverlay?.legend?.collapsed);
    d.legendUserToggled = true;
    d.legendCollapsed = !cur;
    renderNow();
    return true;
  }
  function collapseExpandedLabel() {
    const s = session;
    if (!s || s.view !== 'drill' || !s.drill || !s.drill.expandedLabelKey) return false;
    s.drill.expandedLabelKey = null;
    renderNow();
    return true;
  }
  function select(s, index) {
    const d = s.drill;
    if (s.view !== 'cards' || !d || !d.cards[index] || d.loading) return;
    d.followUp = null;
    d.index = index;
    d.expanded = false;
    update(s);
  }
  function togglePlan() {
    const s = session;
    if (s?.view === 'plan') return close();
    if (s?.receipt && ['cards', 'summary', 'drill'].includes(s.view)) {
      if (isPublishAnimActive(s)) {
        s.pendingIntent = { type: 'togglePlan' };
        return true;
      }
      if (s.view === 'drill' && s.drill.phase !== 'active') return false;
      pushSource(s);
      update(s, 'plan');
    }
  }
  async function follow(s) {
    const d = s.drill, q = d?.followUp;
    if (!q || q.pending || q.answer || s.view !== 'cards' || q.objectId !== d.cards[d.index]?.objectId
      || d.publicationId !== s.receipt?.publicationId) return;
    const { publicationId } = s.receipt;
    const { objectId } = d.cards[d.index];
    const request = ++generation;
    const current = () => session === s && s.receipt?.publicationId === publicationId && s.drill === d
      && d.cards[d.index]?.objectId === objectId && d.followUp === q && request === generation;
    q.pending = true;
    q.error = null;
    update(s);
    try {
      const answer = await api.ask(publicationId, objectId, q.id);
      if (current()) q.answer = answer;
    } catch (err) {
      if (current() && !reviewExpired(s, err)) q.error = message(err);
    } finally {
      if (current()) { q.pending = false; update(s); }
    }
  }
  async function edit(s, action, id, target) {
    if (!isLatestPublication(s) || s.editing) return;
    if (s.view === 'plan') {
      if (action !== 'remove' || !s.plan.items.some(row => row.objectId === id)) return;
    } else {
      const item = reviewItem(s);
      if (!item || item.objectId !== id || !decisionPolicy(s, item)[action]) return;
    }
    const receipt = s.receipt, previous = s.plan;
    const point = target.getBoundingClientRect();
    s.editing = true;
    update(s);
    try {
      const plan = await api.plan(receipt.publicationId, id, action);
      if (s !== session || s.receipt !== receipt) return;
      s.plan = plan;
      if (plan.notice) notify(plan.notice);
      const added = plan.items.find(item => item.objectId === id);
      const ids = new Set(plan.items.map(item => item.objectId));
      const removed = previous.items.find(item => !ids.has(item.objectId));
      if (action === 'add' && added && !previous.items.some(item => item.objectId === id)) orb.fly(added, true, point);
      else if (removed) orb.fly(removed, false, point);
    } catch (err) {
      if (s !== session || s.receipt !== receipt || reviewExpired(s, err)) return;
      notify(message(err));
    } finally {
      if (s === session) { s.editing = false; update(s); }
    }
  }
  async function switchVersion(s, next) {
    if (s.editing || !next) return;
    if (isPublishAnimActive(s)) {
      s.pendingIntent = { type: 'switchVersion', publicationId: next.publicationId, version: next };
      return;
    }
    s.editing = true;
    try {
      await api.plan(s.receipt.publicationId, '', 'reset');
      if (s !== session) return;
      handoffSessionBlade(s);
      clearReview(s);
      s.plan = emptyPlan();
      s.receipt = next;
      s.publishAge = 0;
      s.publishAgePubId = null;
      lastPublishMarkers = null;
      lastDrillOverlay = null;
      overview(s);
    } catch (err) { if (s === session && !reviewExpired(s, err)) notify(message(err)); }
    finally { s.editing = false; }
  }
  function reviewItem(s) {
    const d = s.drill;
    if (!d || d.loading || d.publicationId !== s.receipt?.publicationId) return null;
    if (s.view === 'cards') return d.cards[d.index];
    if (s.view === 'drill' && d.phase === 'active') return d.tour?.currentItem;
    return null;
  }
  async function click(ev) {
    const b = ev.target.closest('button[data-action]');
    const s = session;
    if (!b || !s || s.launching || b.disabled) return;
    const { action, value } = b.dataset;
    switch (action) {
      case 'close': close(); break;
      case 'details':
        if (s.view === 'progress' && s.job && !s.question) {
          s.detailsOpen = !s.detailsOpen;
          s.bubbleFocusKey = null;
          update(s);
        }
        break;
      case 'prepare': prepare(value); break;
      case 'launch': launch(s); break;
      case 'pause': case 'resume': case 'retry': case 'cancel': control(s, action); break;
      case 'sync': resync(s, s.job); break;
      case 'ask':
        if (value === 'cancel') {
          askCancel(s);
        } else {
          s.question = value;
          update(s);
        }
        break;
      case 'clear':
        try {
          await api.clear();
          if (s === session) { s.preview.recovery = null; overview(s); notify('已清除本机全部续跑断点'); }
        } catch (err) { if (s === session) notify(message(err)); }
        break;
      case 'version': switchVersion(s, s.versions[Number(value)]); break;
      case 'plan': togglePlan(); break;
      case 'drill-list': openDrillList(s); break;
      case 'tour-details': openDetails(s, value); break;
      case 'explain': {
        const item = reviewItem(s);
        if (Object.hasOwn(questions, value) && item) {
          s.drill.followUp = s.drill.followUp?.id === value ? null : { id: value, objectId: item.objectId };
          update(s);
          panel.querySelector('.ai-qa')?.scrollIntoView({ block: 'nearest' });
        }
        break;
      }
      case 'follow':
        if (s.view === 'drill' && !openDetails(s, s.drill.followUp?.objectId, true)) break;
        follow(s);
        break;
      case 'add': case 'remove': case 'keep': case 'unkeep': edit(s, action, value, b); break;
      case 'all': openBucket('all'); break;
      case 'tour-prev': stepDrillTour(-1); break;
      case 'tour-next': stepDrillTour(1); break;
      case 'tour-next-batch': nextDrillBatch(); break;
      case 'select': select(s, Number(value)); break;
      case 'sort': s.drill.sort = value; sortP4(s, s.drill); select(s, 0); break;
      case 'path': s.drill.expanded = !s.drill.expanded; update(s); break;
    }
  }
  panel.addEventListener('click', click);
  bar.addEventListener('click', click);
  function keydown(ev) {
    const s = session;
    if (offOverview) {
      // 非概览页严禁概览气泡/展开/对象卡劫持键盘；仅当用户主动打开进度详情或取消确认弹窗时由 Esc 关闭该弹窗
      if (s?.view === 'progress' && (s.question || s.detailsOpen) && ev.key === 'Escape') {
        ev.preventDefault();
        return close();
      }
      return false;
    }
    if (s?.view === 'confirming') {
      if (ev.key === 'Escape') {
        ev.preventDefault();
        return cancelConfirm();
      }
      if (ev.key === 'Tab' || ev.key === 'ArrowLeft' || ev.key === 'ArrowRight') {
        ev.preventDefault();
        if (s.launching) return true;
        if (!s.confirmFocusKey) {
          s.confirmFocusKey = ev.key === 'ArrowRight' ? 'confirmOk' : 'cancelConfirm';
        } else {
          s.confirmFocusKey = s.confirmFocusKey === 'cancelConfirm' ? 'confirmOk' : 'cancelConfirm';
        }
        renderNow();
        return true;
      }
      if ((ev.key === 'Enter' || ev.key === ' ') && s.confirmFocusKey) {
        ev.preventDefault();
        if (s.launching) return true;
        if (s.confirmFocusKey === 'confirmOk') return confirmLaunch();
        if (s.confirmFocusKey === 'cancelConfirm') return cancelConfirm();
      }
      return false;
    }
    if (s?.view === 'progress' && !s.question && !s.detailsOpen && isStaticProgressBubble(s)) {
      const enabledBtns = staticProgressButtons(s).filter(b => !b.disabled);
      if (ev.key === 'Tab' || ev.key === 'ArrowLeft' || ev.key === 'ArrowRight') {
        ev.preventDefault();
        if (!enabledBtns.length) return true;
        const keys = enabledBtns.map(b => b.key);
        const idx = keys.indexOf(s.bubbleFocusKey);
        const backward = (ev.key === 'Tab' && ev.shiftKey) || ev.key === 'ArrowLeft';
        if (idx < 0) {
          s.bubbleFocusKey = backward ? keys[keys.length - 1] : keys[0];
        } else {
          s.bubbleFocusKey = keys[(idx + (backward ? keys.length - 1 : 1)) % keys.length];
        }
        renderNow();
        return true;
      }
      if ((ev.key === 'Enter' || ev.key === ' ') && s.bubbleFocusKey) {
        ev.preventDefault();
        return handleBubbleAction(s.bubbleFocusKey);
      }
      return false;
    }
    if (s?.view === 'drill') {
      if (ev.key === 'Escape') {
        ev.preventDefault();
        return close();
      }
      if (['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(ev.key)) {
        const isTextInput = (el) => {
          if (!el) return false;
          if (el.isContentEditable) return true;
          const tag = el.tagName ? String(el.tagName).toUpperCase() : '';
          return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT';
        };
        const activeEl = typeof document !== 'undefined' ? document.activeElement : null;
        if (ev.isComposing || ev.ctrlKey || ev.metaKey || ev.altKey || isTextInput(ev.target) || isTextInput(activeEl)) {
          return false;
        }
        if (s.drill?.phase === 'active') {
          ev.preventDefault();
          return stepDrillTour(['ArrowLeft', 'ArrowUp'].includes(ev.key) ? -1 : 1);
        }
      }
      return false;
    }
    if (panel.hidden) return false;
    if (ev.key === 'Escape') return close();
    if (session.view !== 'cards' || !session.drill || !['ArrowLeft','ArrowRight','ArrowUp','ArrowDown'].includes(ev.key)) return false;
    ev.preventDefault();
    select(session, session.drill.index + (['ArrowLeft','ArrowUp'].includes(ev.key) ? -1 : 1));
    return true;
  }

  function buildConfirmingBubble(s, S, L) {
    const p = s.preview;
    const rec = scan.complete;
    const mText = (L && L.measureText) || ((str, sz) => String(str || '').length * sz * 0.72);
    const fmt = formatScanTotal(rec?.totalBytes || 0);
    const rootTitle = rootDisplayLabel(rec?.root || scan.root, bridgeState);
    const nonZeroCats = Array.isArray(rec?.categories) ? rec.categories.filter(c => Number(c?.bytes) > 0).length : 0;
    const catCount = nonZeroCats || 5;
    const dirTotal = Number(p?.scope?.total) || 0;

    const line1 = '我想分析整个磁盘，可以吗？';
    const line2 = `范围锁定：${rootTitle} ${fmt.num} ${fmt.unit} · ${catCount} 类 · ${dirTotal} 个目录`;
    const providerLabel = String(p?.provider || '').trim() || 'AI 服务';
    const modelLabel = String(p?.model || '').trim() || '默认模型';
    const billingSuffix = ' · 可能分多次请求计费';
    const rawLine3 = `${providerLabel} · ${modelLabel}${billingSuffix}`;
    const line4 = '只发脱敏线索 · 默认 0 勾选 · 仅给建议';
    const line5 = '确认前不发送任何请求，取消零计费';

    const okLabel = s.launching ? '启动中…' : '确认分析整个磁盘';
    const okW = Math.max(132, Math.ceil(mText(okLabel, 13, 600) + 30));
    const canW = 76;
    const gap = 10;
    const padR = 18;
    const btnRowW = canW + gap + okW + 36;

    const maxBubbleW = 396;
    const contentW = Math.max(
      Math.ceil(48 + mText(line1, 14.5, 700) + 18),
      Math.ceil(18 + mText(line2, 12, 600) + 18),
      Math.ceil(18 + mText(rawLine3, 12, 500) + 18),
      Math.ceil(18 + mText(line4, 12, 400) + 18),
      Math.ceil(38 + mText(line5, 11.5, 600) + 18),
      btnRowW,
    );
    const targetW = Math.min(maxBubbleW, Math.max(336, contentW));
    const targetH = 182;
    const targetX = Math.min(860, 1246 - targetW);
    const targetY = 108;

    const line2Fit = truncateToFit(line2, targetW - 36, mText, 12, 600);
    const line3Fit = mText(rawLine3, 12, 500) <= targetW - 36
      ? rawLine3
      : `${truncateToFit(`${providerLabel} · ${modelLabel}`, Math.max(60, targetW - 36 - mText(billingSuffix, 12, 500)), mText, 12, 500)}${billingSuffix}`;

    // 同一个气泡原地变高（对齐 Demo aiBubble.js：保持内部固定行距，位置底部锚定上浮 + 弹簧缩放，绝不压字）
    const age = Math.max(0, Number(s.confirmAge) || 0);
    const w = targetW;
    const h = targetH;
    let x = targetX;
    let y = targetY;
    if (s.confirmFromRect && age < CONFIRM_GROW_DUR) {
      const u = outCubic(age / CONFIRM_GROW_DUR);
      const fr = s.confirmFromRect;
      x = lerp(fr.x, targetX, u);
      const prevBottom = fr.y + fr.h;
      const curBottom = targetY + targetH;
      y = lerp(prevBottom, curBottom, u) - targetH;
    }

    const canX = x + w - padR - canW - gap - okW;
    const btnY = y + 134;
    const canR = { x: canX, y: btnY, w: canW, h: 32 };
    const okR = { x: canX + canW + gap, y: btnY, w: okW, h: 32 };

    const pose = S.poseC || { cx: CX, cy: DESKTOP_CY, s: 1 };
    const tipR = ((S.bladeROut ?? (S.specC?.blade?.rOut || 252)) - 3) * (S.breath || 1) * (pose.s || 1);
    const ang = (S.bladeAng ?? S.specC?.blade?.ang ?? 319) * D2R;
    const tipx = pose.cx + tipR * Math.cos(ang);
    const tipy = pose.cy + tipR * Math.sin(ang);
    const [ax, ay] = tailAttach(x, y, w, h, tipx, tipy);
    const tailBase = tailBasePts(x, y, w, h, ax, ay);

    return {
      kind: 'confirming',
      x,
      y,
      w,
      h,
      r: 20,
      alpha: 1,
      pop: springPop(age),
      tone: 'accentSoft',
      pulse: 0,
      icon: { type: 'sparkle', x: x + 28, y: y + 24, s: 14, colorRole: 'accent', circle: true },
      lockIcon: { x: x + 24, y: y + 117, s: 13, colorRole: 'ok' },
      lines: [
        { s: line1, x: x + 48, y: y + 24, size: 14.5, weight: 700, colorRole: 'ink' },
        { s: line2Fit, x: x + 18, y: y + 50, size: 12, weight: 600, colorRole: 'ink2' },
        { s: line3Fit, x: x + 18, y: y + 72, size: 12, weight: 500, colorRole: 'ink2' },
        { s: line4, x: x + 18, y: y + 94, size: 12, weight: 400, colorRole: 'ink2' },
        { s: line5, x: x + 38, y: y + 117, size: 11.5, weight: 600, colorRole: 'ok' },
      ],
      buttons: [
        {
          key: 'cancelConfirm',
          label: '取消',
          style: 'outlineBtn',
          icon: null,
          disabled: Boolean(s.launching),
          size: 13,
          radius: 10,
          r: canR,
          hov: s.confirmFocusKey === 'cancelConfirm',
          keyboardFocus: s.confirmFocusKey === 'cancelConfirm',
          press: 0,
        },
        {
          key: 'confirmOk',
          label: okLabel,
          style: 'primaryBtn',
          icon: null,
          disabled: Boolean(s.launching),
          size: 13,
          radius: 10,
          r: okR,
          hov: s.confirmFocusKey === 'confirmOk',
          keyboardFocus: s.confirmFocusKey === 'confirmOk',
          press: 0,
        },
      ],
      tip: [tipx, tipy],
      tailBase,
      hoverKey: s.confirmFocusKey || null,
    };
  }

  function measureRunningBubbleWidth(s, j, L) {
    if (j.bubbleW != null) return j.bubbleW;
    const mText = L && L.measureText;
    const measure = mText || ((str, sz) => String(str || '').length * sz * 0.72);
    const scopeTotal = Math.max(Number(s.preview?.scope?.total) || 0, Number(j.progress?.total) || 0);
    const digits = Math.max(3, String(scopeTotal || 999).length);
    const maxN = '9'.repeat(digits);
    const sample1 = `已核对 ${maxN}/${maxN} · 其中缓存 ${maxN}`;
    const sample2 = `失败 ${maxN} · 未开始 ${maxN} · 核对中 ${maxN}`;
    let maxLineW = Math.max(
      measure(sample1, 13, 600),
      measure(sample2, 11.5, 500),
      measure('正在保存建议', 13, 600),
      measure('等待首批进度…', 11.5, 500),
      measure('正在统计范围进度…', 11.5, 500),
    );
    const w = Math.max(205, Math.min(356, Math.ceil(34 + maxLineW + 20)));
    if (mText) j.bubbleW = w;
    return w;
  }

  function buildRunningBubble(s, S, L) {
    void S;
    const j = s.job;
    const p = j.progress;
    const mText = (L && L.measureText) || ((str, sz) => String(str || '').length * sz * 0.72);
    const w = measureRunningBubbleWidth(s, j, L);
    const h = RUNNING_BUBBLE_H;
    const x = Math.max(24, Math.min(RUNNING_BUBBLE_ANCHOR.x, 1256 - w));
    const y = RUNNING_BUBBLE_ANCHOR.y;
    const maxTextW = Math.max(120, w - 50);

    const hasTotal = Boolean(p && Number(p.total) > 0);
    const hardErr = hardErrorText(j, true);
    const rawLine1 = hasTotal
      ? `已核对 ${p.checked}/${p.total} · 其中缓存 ${p.cached}`
      : (PHASE_LABELS[j.phase] || '正在准备');
    let rawLine2;
    let line2Role = 'ink2';
    if (hardErr) {
      rawLine2 = hardErr;
      line2Role = 'warn';
    } else if (hasTotal) {
      rawLine2 = `失败 ${p.failed} · 未开始 ${p.notStarted} · 核对中 ${p.checking}`;
    } else if (s.autoRetry?.state === 'retrying' || s.autoRetry?.state === 'scheduled') {
      const round = Math.min(s.autoRetry.maxRounds || 2, Math.max(1, s.autoRetry.roundsUsed || 1));
      rawLine2 = `正在自动补齐失败项（第 ${round}/${s.autoRetry.maxRounds || 2} 轮）…`;
    } else if (j.phase === 'preparing') {
      rawLine2 = '等待首批进度…';
    } else {
      rawLine2 = '正在统计范围进度…';
    }

    const line1 = truncateToFit(rawLine1, maxTextW, mText, 13, 600);
    const line2 = truncateToFit(rawLine2, maxTextW, mText, 11.5, 500);
    const { tip, tailBase } = fixedBubbleShortTail(x, y, w, h);

    return {
      kind: 'running',
      x,
      y,
      w,
      h,
      r: 16,
      alpha: 1,
      pop: 1,
      tone: hardErr ? 'warn' : 'normal',
      pulse: 0,
      icon: { type: hardErr ? 'bang' : 'sparkle', x: x + 20, y: y + 32, s: 15, colorRole: hardErr ? 'warn' : 'accent' },
      lockIcon: null,
      lines: [
        { s: line1, x: x + 34, y: y + 22, size: 13, weight: 600, colorRole: 'ink' },
        { s: line2, x: x + 34, y: y + 44, size: 11.5, weight: 500, colorRole: line2Role },
      ],
      buttons: [],
      tip,
      tailBase,
      hoverKey: null,
    };
  }

  function buildStaticProgressBubble(s, S, L) {
    const j = s.job;
    const p = j.progress || {};
    const d = s.display;
    const mText = (L && L.measureText) || ((str, sz) => String(str || '').length * sz * 0.72);
    const kind = j.phase === 'saveFailed' ? 'saveFailed' : j.phase === 'incomplete' ? 'incomplete' : 'paused';
    if (s.staticBubbleKind !== kind) {
      s.staticBubbleKind = kind;
      s.staticBubbleAge = 0;
    }

    const hardErr = hardErrorText(j);
    let rawLine1;
    let rawLine2;
    let line2Role = 'ink3';
    let iconSpec;
    let tone = 'normal';

    if (kind === 'saveFailed') {
      tone = 'warn';
      iconSpec = { type: 'bang', colorRole: 'warn' };
      rawLine1 = '本机保存失败 · 建议未发布';
      rawLine2 = hardErr || '仅重试本机保存，无需重新请求模型';
      line2Role = 'warn';
    } else if (kind === 'incomplete') {
      tone = 'warn';
      iconSpec = { type: 'bang', colorRole: 'warn' };
      const remaining = (Number(p.notStarted) || 0) + (Number(p.checking) || 0);
      rawLine1 = p.failed
        ? `${p.failed} 项失败 · 补齐前不发布`
        : remaining > 0
          ? `${remaining} 项未开始 · 补齐前不发布`
          : '未完成 · 补齐前不发布';
      if (hardErr) {
        rawLine2 = hardErr;
        line2Role = 'warn';
      } else if (p.saved != null) {
        rawLine2 = `已保存 ${p.saved} 项 · 补齐缺口后才会发布建议`;
        line2Role = 'ink2';
      } else {
        rawLine2 = '补齐缺口后才会发布建议';
      }
    } else {
      tone = hardErr ? 'warn' : 'normal';
      iconSpec = { type: 'pause', colorRole: hardErr ? 'warn' : 'ink2' };
      rawLine1 = d?.totalKnown
        ? `已暂停 · ${displayIntPercent(d)}% · 不会发布建议`
        : '已暂停 · 不会发布建议';
      if (hardErr) {
        rawLine2 = hardErr;
        line2Role = 'warn';
      } else if (p.saved != null) {
        rawLine2 = p.failed
          ? `已保存 ${p.saved} 项 · 未发布 · 失败 ${p.failed} 项`
          : `已保存 ${p.saved} 项 · 未发布`;
        line2Role = 'ink2';
      } else {
        rawLine2 = '我先停在这，你说了算';
      }
    }

    const rawBtns = staticProgressButtons(s);
    const btnSize = rawBtns.length >= 3 ? 12 : 12.5;
    const btnGap = rawBtns.length >= 3 ? 8 : 10;
    const btnWidths = rawBtns.map(b => Math.ceil(mText(b.label, btnSize, 600) + (b.icon ? 40 : 26)));
    const btnRowW = btnWidths.reduce((acc, bw) => acc + bw, 0) + Math.max(0, rawBtns.length - 1) * btnGap;

    const textW1 = 34 + mText(rawLine1, 13, 600) + 18;
    const textW2 = 34 + mText(rawLine2, 11.5, 500) + 18;
    const w = Math.min(430, Math.max(236, Math.ceil(Math.max(textW1, textW2, btnRowW + 44))));
    const h = STATIC_BUBBLE_H;

    const pose = S.poseC || { cx: CX, cy: DESKTOP_CY, s: 1 };
    const tipR = ((S.bladeROut ?? (S.specC?.blade?.rOut || 252)) - 3) * (S.breath || 1) * (pose.s || 1);
    const angRad = (S.bladeAng ?? S.specC?.blade?.ang ?? BLADE_REST) * D2R;
    const tipx = pose.cx + tipR * Math.cos(angRad);
    const tipy = pose.cy + tipR * Math.sin(angRad);
    const [x, y] = solveStaticBubblePos(w, h, pose, tipx, tipy, angRad);

    const maxTextW = Math.max(120, w - 52);
    const line1 = truncateToFit(rawLine1, maxTextW, mText, 13, 600);
    const line2 = truncateToFit(rawLine2, maxTextW, mText, 11.5, 500);

    let bx = rawBtns.length >= 3 ? Math.round(x + (w - btnRowW) / 2) : x + 32;
    if (bx + btnRowW > x + w - 14) bx = Math.max(x + 14, x + w - 14 - btnRowW);
    const by = y + 56;
    const buttons = rawBtns.map((b, idx) => {
      const bw = btnWidths[idx];
      const r = { x: bx, y: by, w: bw, h: 28 };
      bx += bw + btnGap;
      const focused = s.bubbleFocusKey === b.key;
      return {
        key: b.key,
        label: b.label,
        style: b.style,
        icon: b.icon,
        disabled: b.disabled,
        size: btnSize,
        r,
        hov: focused,
        keyboardFocus: focused,
        press: 0,
      };
    });

    const [ax, ay] = tailAttach(x, y, w, h, tipx, tipy);
    const tailBase = tailBasePts(x, y, w, h, ax, ay);
    const age = Math.max(0, Number(s.staticBubbleAge) || 0);

    return {
      kind,
      x,
      y,
      w,
      h,
      r: 16,
      alpha: 1,
      pop: age < 0.5 ? springPop(age) : 1,
      tone,
      pulse: 0,
      icon: { type: iconSpec.type, x: x + 20, y: y + 23, s: 14.5, colorRole: iconSpec.colorRole },
      lockIcon: null,
      lines: [
        { s: line1, x: x + 34, y: y + 23, size: 13, weight: 600, colorRole: 'ink' },
        { s: line2, x: x + 34, y: y + 43, size: 11.5, weight: 500, colorRole: line2Role },
      ],
      buttons,
      tip: [tipx, tipy],
      tailBase,
      hoverKey: s.bubbleFocusKey || null,
    };
  }

  function advanceDisplay(s, stepDt) {
    const d = s?.display;
    if (!d || d.phase === 'done') return;
    const rawDt = Math.max(0, Number(stepDt) || 0);
    if (rawDt <= 0) return;
    const h = Math.min(rawDt, MAX_MOVE_DT);

    let remH = h;
    if (!d.frozen && d.phase === 'entering') {
      if (!d.entryPlan) {
        d.bladeAng = SEAM;
        d.phase = 'tracking';
      } else {
        const before = d.entryPlan.elapsed;
        const next = before + remH;
        const ev = evalCatchupPlan(d.entryPlan, next);
        const dir = d.entryDelta >= 0 ? 1 : -1;
        d.bladeAng = d.entryFromAng + dir * ev.dist;
        d.entryPlan.elapsed = next;
        if (ev.done) {
          remH = Math.max(0, next - d.entryPlan.T);
          d.bladeAng = SEAM;
          d.entryPlan = null;
          d.phase = 'tracking';
        } else {
          remH = 0;
        }
      }
    }

    let enteredFlashThisTick = false;
    if (!d.frozen && d.phase === 'tracking') {
      const g = d.target - d.percent;
      if (d.published) {
        if (!d.publishPlanCreated && !d.settled) {
          d.publishPlanCreated = true;
          if (g <= DISPLAY_EPS) {
            d.percent = 100;
            d.vel = 0;
            d.plan = null;
            d.planMode = null;
            d.settled = true;
          } else {
            d.planFrom = d.percent;
            d.plan = makeCatchupPlan(100 - d.percent, PUBLISH_END_DUR_SEC, d.vel, MAX_PERCENT_SPEED);
            d.planMode = 'publish';
          }
        }
      } else if (!d.plan && !d.settled && g > DISPLAY_EPS && g <= CRUISE_LAND_PP) {
        d.planFrom = d.percent;
        d.plan = makeCatchupPlan(g, CRUISE_LAND_DUR_SEC, d.vel, MAX_PERCENT_SPEED);
        d.planMode = 'land';
      }

      if (remH > 0) {
        if (d.plan) {
          d.plan.elapsed += remH;
          const ev = evalCatchupPlan(d.plan, d.plan.elapsed);
          const nextPct = Math.min(d.target, Math.max(d.percent, d.planFrom + ev.dist));
          d.percent = nextPct;
          d.vel = ev.done ? 0 : ev.v;
          if (ev.done) {
            d.percent = d.target;
            d.vel = 0;
            d.plan = null;
            d.planMode = null;
            d.settled = true;
          }
        } else if (!d.settled && g > CRUISE_LAND_PP) {
          const desired = Math.min(MAX_PERCENT_SPEED, g / CRUISE_LOOKAHEAD_SEC);
          d.vel += (desired - d.vel) * (-Math.expm1(-remH / CRUISE_VEL_TAU_SEC));
          d.percent = Math.min(d.target, d.percent + d.vel * remH);
          if (d.target - d.percent <= DISPLAY_EPS) {
            d.percent = d.target;
            d.vel = 0;
            d.settled = true;
          }
        } else if (g <= DISPLAY_EPS) {
          d.vel = 0;
          d.settled = true;
        }
      }
      d.bladeAng = SEAM + 3.6 * d.percent;

      if (d.published && d.finishing && d.settled && d.percent >= 100 - DISPLAY_EPS && !d.plan) {
        d.percent = 100;
        d.vel = 0;
        d.bladeAng = SEAM + 3.6 * 100;
        d.finishing = false;
        d.flashActive = true;
        d.flashElapsed = 0;
        d.flashShown = false;
        d.flashWasHidden = false;
        enteredFlashThisTick = true;
      }
    }

    if (d.flashActive && !enteredFlashThisTick && d.flashShown) {
      if (isPageHidden() || stageHidden) {
        d.flashWasHidden = true;
      } else if (d.flashWasHidden) {
        // 隐藏/最小化恢复首帧不补耗时
        d.flashWasHidden = false;
      } else {
        d.flashElapsed += rawDt;
        if (d.flashElapsed >= FLASH_DUR_SEC - DISPLAY_EPS) {
          handoffSessionBlade(s);
          flushPendingIntent(s);
        }
      }
    }
  }

  function advanceDrill(s, stepDt) {
    if (!s || s.view !== 'drill' || !s.drill) return;
    const d = s.drill;
    const rawDt = Math.max(0, Number(stepDt) || 0);
    if (rawDt <= 0) return;

    d.clickElapsed = (d.clickElapsed || 0) + rawDt;
    if (d.tour?.focusTracks) {
      advanceFocusTracks(d.tour.focusTracks, rawDt);
    }

    if (d.phase === 'loading') {
      if (d.dataReady && d.projection?.status === 'ok' && d.clickElapsed >= DRILL_DELAY_SEC - DISPLAY_EPS) {
        const overshoot = Math.max(0, d.clickElapsed - DRILL_DELAY_SEC);
        d.phase = 'entering';
        d.expandStartAt = DRILL_DELAY_SEC;
        const rawProg = overshoot / DRILL_EXPAND_DUR_SEC;
        d.progress = clamp01(rawProg);
        d.m = drillEase(d.progress);
        d.popDrill = computeDrillPop('entering', d.progress);
        if (d.progress >= 1 - DISPLAY_EPS) {
          const activeOvershoot = Math.max(0, overshoot - DRILL_EXPAND_DUR_SEC);
          d.progress = 1;
          d.m = 1;
          d.popDrill = 0;
          d.phase = 'active';
          if (d.tour) d.tour.activeElapsed = activeOvershoot;
          renderDom(s);
        }
      }
    } else if (d.phase === 'entering') {
      const nextRawProg = d.progress + rawDt / DRILL_EXPAND_DUR_SEC;
      d.progress = clamp01(nextRawProg);
      d.m = drillEase(d.progress);
      d.popDrill = computeDrillPop('entering', d.progress);
      if (d.progress >= 1 - DISPLAY_EPS) {
        const activeOvershoot = Math.max(0, (nextRawProg - 1) * DRILL_EXPAND_DUR_SEC);
        d.progress = 1;
        d.m = 1;
        d.popDrill = 0;
        d.phase = 'active';
        if (d.tour) d.tour.activeElapsed = activeOvershoot;
        renderDom(s);
      }
    } else if (d.phase === 'active') {
      const t = d.tour;
      if (t && d.projection?.status === 'ok') {
        t.activeElapsed = (t.activeElapsed || 0) + rawDt;
        if (
          t.autoPending &&
          !t.autoCancelled &&
          t.queue.length > 0 &&
          t.activeElapsed >= DRILL_TOUR_AUTO_DELAY_SEC - DISPLAY_EPS
        ) {
          t.autoPending = false;
          focusTourItem(s, 0, { auto: true, silentRender: true });
          renderDom(s);
        }
      }
    } else if (d.phase === 'leaving') {
      d.progress = Math.max(0, d.progress - rawDt / DRILL_LEAVE_DUR_SEC);
      d.m = drillEase(d.progress);
      d.popDrill = computeDrillPop('leaving', d.progress, d.leaveStartProgress, d.leaveStartPop);
      if (d.progress <= DISPLAY_EPS) {
        d.progress = 0;
        d.m = 0;
        d.popDrill = 0;
        if (s.tourBlade?.active) {
          advanceTourBlade(s.tourBlade, rawDt);
        }
        handoffSessionBlade(s);
        saveDrillMemory(s, d);
        popSource(s);
        return;
      }
    }

    if (s.tourBlade?.active) {
      advanceTourBlade(s.tourBlade, rawDt);
    }
  }

  function advance(dt) {
    orb.advance(dt);
    const s = session;
    if (!s) return;
    if (s.view === 'confirming' && !s.launching) {
      s.confirmAge = (s.confirmAge || 0) + Math.max(0, Number(dt) || 0);
      if (
        s.confirmAge >= TICKET_TTL_SEC ||
        (s.confirmIssuedAt && performance.now() - s.confirmIssuedAt >= TICKET_TTL_SEC * 1000)
      ) {
        expireConfirm('确认票据已过期，请重新点击开始分析');
      }
      return;
    }
    if (isStaticProgressBubble(s)) {
      s.staticBubbleAge = (s.staticBubbleAge || 0) + Math.max(0, Number(dt) || 0);
    }
    advanceDisplay(s, dt);
    if (!offOverview) {
      advanceDrill(s, dt);
    }
    const rawDt = Math.max(0, Number(dt) || 0);
    if (
      !offOverview &&
      rawDt > 0 &&
      s.receipt &&
      isLatestPublication(s) &&
      !s.job &&
      (s.view === 'summary' || s.view === 'drill')
    ) {
      const finishingNow = Boolean(s.display && s.display.phase !== 'done' && s.display.finishing);
      if (!finishingNow) {
        if (s.publishAgePubId !== s.receipt.publicationId) {
          s.publishAge = 0;
          s.publishAgePubId = s.receipt.publicationId;
        }
        s.publishAge = (s.publishAge || 0) + rawDt;
      }
    }
  }

  // 视口变化可把独立弧并入尾段。先按 ID 重定位，decorate 只消费当前投影和角度。
  function syncDrillScale(viewScale, poseScale = 1) {
    lastViewScale = (viewScale || 1) * poseScale;
    const s = session;
    const d = s?.view === 'drill' && s.drill;
    if (
      !d?.dataReady ||
      d.projection?.status !== 'ok' ||
      d.attributionStatus !== ATTRIBUTION_STATUS.TRUSTED ||
      d.projectionScale === lastViewScale
    ) return;
    const bp = computeBatchProjection(d.cards, d.tour.queue, d.bucketBytes, d.tour.batchIndex,
      d.fullProjectionStatus, { viewScale, poseScale, attribution: d.bucketAttribution });
    d.projection = bp.projection;
    d.isBatchLocal = bp.isBatchLocal;
    d.projectionScale = lastViewScale;
    if (d.phase === 'active' && d.focusedObjectId) syncTourTarget(s, d);
  }

  function decorate(S, m, offset, L = null) {
    const s = session;
    S.publishMarkers = null;
    S.drillOverlay = null;
    lastPublishMarkers = null;
    lastDrillOverlay = null;
    if (S?.aiBubble && (S.aiBubble.kind === 'scanComplete' || S.aiBubble.kind === 'ready')) {
      lastReadyBubbleRect = { x: S.aiBubble.x, y: S.aiBubble.y, w: S.aiBubble.w, h: S.aiBubble.h };
    }
    if (!s || !S.specC?.blade) return;
    if (s.view === 'confirming' && s.preview && !isSwitching() && !flow.state.startup && flow.state.stage !== 'config') {
      if (offOverview && (S.ovA || 0) <= 0.003) {
        S.aiBubble = null;
        return;
      }
      S.aiBubble = buildConfirmingBubble(s, S, L);
      return;
    }
    if (!takesAnalysisStage(s) || globalHidden) {
      S.analysisDrillMode = false;
      S.analysisDrillPhase = null;
      const button = S.aiBubble?.buttons?.find(b => b.key === 'start');
      if (button) {
        if (s.view === 'loading' && s.mode === 'new') {
          button.label = '准备中…';
          button.disabled = true;
        } else if (s.receipt || s.preview?.recovery) {
          button.label = s.preview.recovery ? '查看断点' : '查看分析';
        }
      }
      return;
    }
    const isProgressJob = Boolean(s.view === 'progress' && s.job);
    const scale = m.viewScale;
    const layout = computePanelLayout(s, m, offset);
    if (!offOverview || isProgressJob) {
      const bKey = `${layout.barTop}/${layout.barScale}`;
      if (bKey !== barLayoutKey) {
        barLayoutKey = bKey;
        bar.style.top = `${layout.barTop}px`;
        bar.style.setProperty('--ai-bar-scale', String(layout.barScale));
      }
    }
    const showDomNow = (!offOverview && overviewLayerVisible && isDomPanelView(s))
      || (offOverview && isProgressJob && Boolean(s.detailsOpen || s.question));
    if (showDomNow) {
      if (layout.compact !== renderedCompactOverlay) {
        renderedCompactOverlay = layout.compact;
        renderAnalysis(panel, bar, s, pausable.includes(s.job?.phase), {
          compactOverlay: layout.compact,
          showPanel: true,
          autoRetryActive: isAutoRetryActive(s),
          offOverview,
        });
        const allowBarNow = (!offOverview && overviewLayerVisible) || (offOverview && isProgressJob);
        const hideBar = !allowBarNow || !bar.childElementCount;
        if (bar.hidden !== hideBar) bar.hidden = hideBar;
      }
      const key = `${layout.mode}/${layout.compact ? 1 : 0}/${m.vpW}/${m.vpH}/${scale}/${m.stageX}/${m.stageY}/${m.headerTopY}/${layout.width}/${layout.panelTop}/${layout.panelRight}/${layout.maxHeight}`;
      if (key !== layoutKey) {
        layoutKey = key;
        panel.dataset.layout = layout.mode;
        if (layout.compact) panel.dataset.compact = '1';
        else panel.removeAttribute('data-compact');
        Object.assign(panel.style, {
          top: `${layout.panelTop}px`,
          right: `${layout.panelRight}px`,
          width: `${layout.width}px`,
          maxHeight: `${layout.maxHeight}px`,
        });
      }
    }
    const overviewVisualActive = (S.ovA || 0) > 0.003;
    if (offOverview || !overviewVisualActive) {
      // 非概览页（及退场期）严禁开放概览命中门禁与 DOM 灵核
      S.analysisPanel = false;
      S.analysisDrill = false;
      S.analysisDrillMode = false;
      S.analysisDrillPhase = null;
      orb.hide();
      if (!overviewVisualActive) {
        S.aiBubble = S.fixedAction = null;
        return;
      }
    } else {
      S.analysisPanel = true;
      S.analysisDrill = s.view === 'summary' || s.view === 'cards';
      S.analysisDrillMode = s.view === 'drill';
      S.analysisDrillPhase = s.view === 'drill' ? (s.drill?.phase || 'loading') : null;
    }
    S.aiBubble = S.fixedAction = null;
    if (layout.mode === 'lane') {
      const lane = (m.vpW - layout.inset - layout.width) / scale;
      S.poseC.cx = Math.min(S.poseC.cx, (lane / 2 - m.stageX / scale));
    }
    const j = s.job;
    const d = s.display;
    const finishing = Boolean(s.view === 'summary' && d && d.phase !== 'done' && d.finishing);
    const flash = Boolean(s.view === 'summary' && d && d.phase !== 'done' && d.flashActive);
    const jobActive = Boolean(j && d && d.phase !== 'done');
    if (jobActive || finishing || flash) {
      if (d.phase === 'entering') {
        S.bladeAng = S.specC.blade.ang = d.bladeAng;
        S.center = [{
          A: finishing ? '分析完成' : 'AI 分析',
          B: '--',
          U: '',
          C: finishing ? '进度收尾' : (PHASE_LABELS[j?.phase || d.jobPhase] || '正在准备'),
          D: '',
          alpha: 1,
          dy: 0,
        }];
      } else if (flash) {
        S.bladeAng = S.specC.blade.ang = SEAM + 3.6 * 100;
        S.center = [{
          A: '已发布',
          B: '100',
          U: '%',
          C: '建议已保存',
          D: '',
          alpha: 1,
          dy: 0,
        }];
        if (!isPageHidden() && !stageHidden && !d.flashShown) {
          d.flashShown = true;
          d.flashWasHidden = false;
        }
      } else if (finishing) {
        const shownPct = Math.min(99, displayIntPercent(d));
        S.bladeAng = S.specC.blade.ang = SEAM + 3.6 * d.percent;
        S.center = [{
          A: '分析完成',
          B: String(shownPct),
          U: '%',
          C: '进度收尾',
          D: '',
          alpha: 1,
          dy: 0,
        }];
      } else if (d.totalKnown) {
        const shownPct = displayIntPercent(d);
        S.bladeAng = S.specC.blade.ang = SEAM + 3.6 * d.percent;
        S.center = [{
          A: 'AI 分析',
          B: String(shownPct),
          U: '%',
          C: `已核对 ${d.checked} / ${d.total} 项`,
          D: '',
          alpha: 1,
          dy: 0,
        }];
      } else {
        S.bladeAng = S.specC.blade.ang = d.bladeAng;
        S.center = [{
          A: 'AI 分析',
          B: '--',
          U: '',
          C: PHASE_LABELS[j?.phase || d.jobPhase] || '正在准备',
          D: '',
          alpha: 1,
          dy: 0,
        }];
      }
    } else if (s.view === 'drill' && s.drill) {
      const dr = s.drill;
      const effScale = (m.viewScale || 1) * (S.poseC?.s || 1);
      const rawBounds = findRawBucketBounds(scan.complete?.categories, scan.complete?.totalBytes, dr.bucket);
      const drillArcs = buildDrillRenderArcs({
        origArcs: S.specC.arcs,
        rawBounds,
        projection: dr.projection,
        bucket: dr.bucket,
        m: dr.m,
        popDrill: dr.popDrill,
        rIn: S.rIn,
        rOut: S.rOut,
        effectiveScale: effScale,
        measureText: L?.measureText || null,
        focusedKey: dr.focusedKey,
      });
      if (drillArcs) {
        // 焦点动画只读消费（开 360ms / 收 200ms，非焦点段 focusExpand=0 保持棒 A/B 原形）
        const tracks = dr.tour?.focusTracks;
        for (const arc of drillArcs) {
          if (!arc.drillSegment) continue;
          const fe = getFocusExpand(tracks, arc.drillKey);
          arc.focusExpand = fe;
          if (fe > 0.001) {
            const lift = DRILL_FOCUS_LIFT_PX * fe;
            arc.baseR0 += lift;
            arc.baseR1 += lift;
            arc.r0 = arc.baseR0;
            arc.r1 = arc.baseR1;
          }
        }
        S.specC.arcs = drillArcs;
        S.specC.track = null;
      }
      const origOvLabelC = S.ovLabelC || 0;
      if (dr.projection?.status === 'unattributed') {
        S.ovLabelC = origOvLabelC;
      } else if (dr.phase === 'leaving') {
        S.ovLabelC = origOvLabelC * (1 - seg(dr.m, 0, 0.35));
      } else {
        S.ovLabelC = origOvLabelC * (1 - seg(dr.clickElapsed, 0, DRILL_OV_LABEL_OUT_SEC));
      }
      // 环心互斥单套过渡：点击后前 120ms 旧套退、120..150ms 留 30ms 净隙、150..360ms 新套入场（最迟 +360ms 单套）
      const origCenter = Array.isArray(S.center) && S.center.length > 0 ? S.center[0] : null;
      const totalFmt = formatScanTotal(dr.totalBytes);
      const bucketLabel = REAL_BUCKETS.find(b => b.id === dr.bucket)?.label || dr.bucket;
      const bucketCounts = computeBucketPendingCounts(dr.cards, s.plan, dr.bucket);
      const buildDrillCenter = (alpha, dy) => {
        const curBytes = lerp(dr.totalBytes, dr.bucketBytes, dr.m);
        const useRef = dr.m < 0.999 || dr.bucketBytes >= 0.05 * totalFmt.divisor;
        const numFmt = useRef
          ? formatDrillCenterBytes(curBytes, totalFmt.divisor, totalFmt.unit)
          : formatDrillCenterBytes(curBytes);
        const subLine = !dr.dataReady
          ? '正在读取建议…'
          : dr.projection?.status === 'unattributed'
            ? `${dr.cards.length} 项 · ${unattributedShortStatus(dr.attributionReason)}`
            : dr.isBatchLocal && dr.tour
              ? `${dr.cards.length} 项 · 第 ${dr.tour.batchIndex + 1}/${dr.tour.batchCount} 批 · 本批占比`
              : bucketCounts.pendingSummaryText;
        return [{
          A: bucketLabel,
          B: numFmt.num,
          U: numFmt.unit,
          C: subLine,
          D: '',
          alpha,
          dy,
        }];
      };
      if (dr.phase === 'leaving') {
        if (dr.progress > 0.15) {
          const a = seg(dr.progress, 0.15, 0.28);
          S.center = a > 0.003 ? buildDrillCenter(a, -(1 - a) * 5) : [];
        } else if (dr.progress > 0.10) {
          S.center = [];
        } else if (origCenter) {
          const a = seg(0.10 - dr.progress, 0, 0.10);
          S.center = a > 0.003 ? [{ ...origCenter, alpha: a, dy: (1 - a) * 6 }] : [];
        } else {
          S.center = [];
        }
      } else if (dr.clickElapsed < DRILL_CENTER_OUT_END_SEC) {
        const aOut = 1 - seg(dr.clickElapsed, 0, DRILL_CENTER_OUT_END_SEC);
        S.center = aOut > 0.003 && origCenter ? [{ ...origCenter, alpha: aOut, dy: -(1 - aOut) * 5 }] : [];
      } else if (dr.clickElapsed < DRILL_CENTER_IN_START_SEC) {
        S.center = [];
      } else {
        const aIn = seg(dr.clickElapsed, DRILL_CENTER_IN_START_SEC, DRILL_CENTER_IN_END_SEC);
        S.center = aIn > 0.003 ? buildDrillCenter(aIn, (1 - aIn) * 6) : [];
      }
      // 棒 C：decorate 只读会话持有的单一领飞拨片角（帧内不另加缓动）
      if (s.tourBlade?.active && Number.isFinite(s.tourBlade.ang)) {
        S.bladeAng = S.specC.blade.ang = s.tourBlade.ang;
      }
    } else if (s.tourBlade?.active && (s.view === 'cards' || s.view === 'plan')) {
      S.bladeAng = S.specC.blade.ang = s.tourBlade.ang;
    } else if (s.view === 'cards' && s.drill) {
      const id = s.drill.cards[s.drill.index]?.bucket || s.drill.bucket;
      const arc = S.specC.arcs.find(a => a.bucketId === id);
      if (arc) S.bladeAng = S.specC.blade.ang = (arc.a0 + arc.a1) / 2;
    }
    if (!jobActive && !finishing && s.receipt && (s.view === 'summary' || s.view === 'drill')) {
      const pm = computePublishMarkers({
        receipt: s.receipt,
        isLatest: isLatestPublication(s),
        view: s.view,
        finishing,
        arcs: S.specC.arcs,
        rawCategories: scan.complete?.categories,
        rawTotalBytes: scan.complete?.totalBytes,
        pose: S.poseC,
        viewScale: m.viewScale,
        publishAge: s.publishAge || 0,
        drill: s.view === 'drill' ? s.drill : null,
      });
      S.publishMarkers = pm;
      lastPublishMarkers = pm;
    }
    if (s.view === 'drill' && s.drill && s.receipt) {
      const drOv = computeDrillOverlay({
        drill: s.drill,
        receipt: s.receipt,
        plan: s.plan,
        scanCategories: scan.complete?.categories,
        arcs: S.specC.arcs,
        pose: S.poseC,
        metrics: m,
        L,
        S,
        publishMarkers: S.publishMarkers,
      });
      S.drillOverlay = drOv;
      lastDrillOverlay = drOv;
    }
    if (s.view === 'progress' && j && !s.detailsOpen && !s.question) {
      if (isStaticProgressBubble(s)) {
        S.aiBubble = buildStaticProgressBubble(s, S, L);
      } else {
        s.staticBubbleKind = null;
        S.aiBubble = buildRunningBubble(s, S, L);
      }
    } else {
      s.staticBubbleKind = null;
    }
    if (!offOverview && overviewLayerVisible) {
      orb.draw(s, S, m, layout);
    } else {
      orb.hide();
    }
  }
  function isSessionActive() {
    return Boolean(session && (session.launching || (session.job && !terminal(session.job.phase))));
  }
  return {
    advance,
    start,
    confirmLaunch,
    cancelConfirm,
    handleBubbleAction,
    guide,
    notifyEvidenceLocked,
    invalidate,
    enhanced,
    configChanged,
    sync,
    onProgress,
    syncDrillScale,
    decorate,
    openBucket,
    matchesPublishedCard,
    openDrillList: () => openDrillList(session),
    selectDrillSegment,
    toggleDrillLegend,
    collapseExpandedLabel,
    close,
    keydown,
    isSessionActive,
    snapshot: () => ({
      phase: session?.job?.phase || session?.view || 'idle',
      busy: !!session?.job,
      active: isSessionActive(),
      confirmBubble: session?.view === 'confirming',
      confirmFocusKey: session?.confirmFocusKey || null,
      bubbleFocusKey: session?.bubbleFocusKey || null,
      detailsOpen: Boolean(session?.detailsOpen),
      barVisible: !bar.hidden,
      autoRetry: session?.autoRetry
        ? {
            roundsUsed: session.autoRetry.roundsUsed,
            maxRounds: session.autoRetry.maxRounds,
            state: session.autoRetry.state,
            abandoned: session.autoRetry.abandoned,
          }
        : null,
      scanId: session?.scanId ?? null,
      visible: !panel.hidden,
      layoutMode: !takesAnalysisStage(session) ? 'none' : needsSplitLane(session) ? 'lane' : (panel.dataset.layout || 'overlay'),
      percent: session?.job?.percent,
      displayPercent: session?.display ? Number(session.display.percent.toFixed(6)) : null,
      displayVel: session?.display ? Number(session.display.vel.toFixed(6)) : 0,
      displayPhase: session?.display?.phase || 'idle',
      displayFrozen: Boolean(session?.display?.frozen),
      displayTarget: session?.display ? session.display.target : null,
      finishing: Boolean(session?.display?.finishing),
      flashActive: Boolean(session?.display?.flashActive),
      flashElapsed: session?.display ? Number(session.display.flashElapsed.toFixed(6)) : 0,
      pendingIntent: session?.pendingIntent?.type || null,
      evidenceStatus: scan.evidence?.status || 'idle',
      selected: session?.plan.items.length || 0,
      bytes: session?.plan.bytes || 0,
      orb: orb.snapshot(),
      seq: session?.job?.seq,
      staleEventsDropped,
      publicationId: session?.receipt?.publicationId,
      sources: session?.sources?.map(({ view, publicationId, bucket, objectId, batchIndex, sort }) =>
        ({ view, publicationId, bucket, objectId, batchIndex, sort })) || [],
      bucket: session?.drill?.bucket,
      drill: session?.view === 'drill' && session.drill
        ? {
            phase: session.drill.phase,
            bucket: session.drill.bucket,
            progress: Number((session.drill.progress || 0).toFixed(6)),
            m: Number((session.drill.m || 0).toFixed(6)),
            clickElapsed: Number((session.drill.clickElapsed || 0).toFixed(6)),
            dataReady: Boolean(session.drill.dataReady),
            dataReadyAt: session.drill.dataReadyAt != null ? Number(session.drill.dataReadyAt.toFixed(6)) : null,
            expandStartAt: session.drill.expandStartAt != null ? Number(session.drill.expandStartAt.toFixed(6)) : null,
            popDrill: Number((session.drill.popDrill || 0).toFixed(6)),
            projectionStatus: session.drill.projection?.status || null,
            attributionStatus: session.drill.projection?.attributionStatus || session.drill.attributionStatus || null,
            attributionReason: session.drill.projection?.attributionReason ?? session.drill.attributionReason ?? null,
            bucketBytes: session.drill.bucketBytes || 0,
            weightSum: session.drill.projection?.weightSum ?? 0,
            residualBytes: session.drill.projection?.residualBytes ?? 0,
            segmentCount: session.drill.projection?.segments?.length ?? 0,
            itemCount: session.drill.cards?.length ?? 0,
            batchCount: session.drill.tour?.batchCount ?? 0,
            focusedKey: session.drill.focusedKey || null,
            focusedObjectId: session.drill.focusedObjectId || null,
            focusedGroupId: session.drill.focusedGroupId || null,
            pagesLoaded: session.drill.pagesLoaded || 0,
            nextCursor: session.drill.nextCursor ?? null,
            lastCursor: session.drill.lastCursor ?? null,
            sort: session.drill.sort || 'risk',
            expandedLabelKey: session.drill.expandedLabelKey || null,
            legendCollapsed: lastDrillOverlay?.legend ? Boolean(lastDrillOverlay.legend.collapsed) : Boolean(session.drill.legendCollapsed),
            isBatchLocal: Boolean(session.drill.isBatchLocal),
            tour: session.drill.tour
              ? (() => {
                  const t = session.drill.tour;
                  const bLen = Math.max(0, Math.min(DRILL_BATCH_SIZE, t.queue.length - t.batchIndex * DRILL_BATCH_SIZE));
                  const inBatchIdx = t.index >= 0 ? t.index - t.batchIndex * DRILL_BATCH_SIZE : -1;
                  const tracksSnap = {};
                  for (const [k, tr] of Object.entries(t.focusTracks || {})) {
                    tracksSnap[k] = {
                      dir: tr.dir,
                      val: Number((tr.val || 0).toFixed(6)),
                      elapsed: Number((tr.elapsed || 0).toFixed(6)),
                      duration: tr.duration,
                    };
                  }
                  return {
                    autoPending: Boolean(t.autoPending),
                    autoCancelled: Boolean(t.autoCancelled),
                    activeElapsed: Number((t.activeElapsed || 0).toFixed(6)),
                    index: t.index,
                    objectId: t.currentObjectId || null,
                    batchIndex: t.batchIndex,
                    batchNum: t.batchIndex + 1,
                    batchCount: t.batchCount,
                    batchLen: bLen,
                    inBatchIndex: inBatchIdx,
                    queueIds: t.queue.map((x) => x.objectId),
                    bladeActive: Boolean(session.tourBlade?.active),
                    bladeAng: session.tourBlade ? Number(session.tourBlade.ang.toFixed(6)) : null,
                    bladeTargetAng: session.tourBlade ? Number(session.tourBlade.targetAng.toFixed(6)) : null,
                    bladeVel: session.tourBlade ? Number(session.tourBlade.vel.toFixed(6)) : 0,
                    bladeSettled: Boolean(session.tourBlade?.settled),
                    focusTracks: tracksSnap,
                  };
                })()
              : null,
          }
        : null,
      publishMarkers: lastPublishMarkers
        ? {
            publicationId: lastPublishMarkers.publicationId,
            publishAge: Number((lastPublishMarkers.publishAge || 0).toFixed(6)),
            dotMasterAlpha: Number((lastPublishMarkers.dotMasterAlpha || 0).toFixed(6)),
            minDistCss: Number((lastPublishMarkers.minDistCss || 0).toFixed(3)),
            dots: (lastPublishMarkers.dots || []).map((dtItem) => ({
              index: dtItem.index,
              bucketId: dtItem.bucketId,
              ang: Number(dtItem.ang.toFixed(4)),
              verdict: dtItem.verdict,
              color: dtItem.color,
              isMixed: Boolean(dtItem.isMixed),
              count: dtItem.count,
              staggerAt: dtItem.staggerAt,
              pop: Number(dtItem.pop.toFixed(5)),
              alpha: Number(dtItem.alpha.toFixed(5)),
              r: dtItem.r,
              x: Number(dtItem.x.toFixed(2)),
              y: Number(dtItem.y.toFixed(2)),
            })),
            protectedSegments: (lastPublishMarkers.protectedSegments || []).map((ps) => ({
              bucketId: ps.bucketId,
              a0: Number(ps.a0.toFixed(4)),
              a1: Number(ps.a1.toFixed(4)),
              midAng: Number(ps.midAng.toFixed(4)),
              protectedCount: ps.protectedCount,
              protectedBytes: ps.protectedBytes,
              alpha: Number(ps.alpha.toFixed(5)),
              color: ps.color,
              onGhost: Boolean(ps.onGhost),
            })),
          }
        : null,
      drillOverlay: lastDrillOverlay
        ? {
            bucket: lastDrillOverlay.bucket,
            phase: lastDrillOverlay.phase,
            projectionStatus: lastDrillOverlay.projectionStatus,
            viewScale: lastDrillOverlay.viewScale,
            labelBudget: lastDrillOverlay.labelBudget,
            safeBounds: lastDrillOverlay.safeBounds,
            bladeRect: lastDrillOverlay.bladeRect,
            barRect: lastDrillOverlay.barRect,
            ringAvoidR: lastDrillOverlay.ringAvoidR,
            title: {
              introText: lastDrillOverlay.title.introText,
              pendingText: lastDrillOverlay.title.pendingText,
              pendingCount: lastDrillOverlay.title.pendingCount,
              introAlpha: Number(lastDrillOverlay.title.introAlpha.toFixed(5)),
              pendingAlpha: Number(lastDrillOverlay.title.pendingAlpha.toFixed(5)),
              startAtSec: lastDrillOverlay.title.startAtSec,
              rect: lastDrillOverlay.title.rect,
            },
            legend: {
              alpha: Number(lastDrillOverlay.legend.alpha.toFixed(5)),
              startAtSec: lastDrillOverlay.legend.startAtSec,
              collapsed: Boolean(lastDrillOverlay.legend.collapsed),
              narrowDefault: Boolean(lastDrillOverlay.legend.narrowDefault),
              headerText: lastDrillOverlay.legend.headerText,
              otherHeaderText: lastDrillOverlay.legend.otherHeaderText,
              expandedBucketText: lastDrillOverlay.legend.expandedBucketText,
              mappedText: lastDrillOverlay.legend.mappedText,
              residualText: lastDrillOverlay.legend.residualText,
              hasResidual: Boolean(lastDrillOverlay.legend.hasResidual),
              residualSwatch: lastDrillOverlay.legend.residualSwatch || null,
              mappedPctText: lastDrillOverlay.legend.mappedPctText,
              residualPctText: lastDrillOverlay.legend.residualPctText,
              globalLine1: lastDrillOverlay.legend.globalLine1,
              globalLine2: lastDrillOverlay.legend.globalLine2,
              overflowCount: lastDrillOverlay.legend.overflowCount || 0,
              overflowText: lastDrillOverlay.legend.overflowText || '',
              overflowItems: lastDrillOverlay.legend.overflowItems || [],
              overflowActionRect: lastDrillOverlay.legend.overflowActionRect || null,
              currentBucket: lastDrillOverlay.legend.currentBucket,
              otherBuckets: lastDrillOverlay.legend.otherBuckets,
              otherTotalBytes: lastDrillOverlay.legend.otherTotalBytes,
              globalCounts: lastDrillOverlay.legend.globalCounts,
              rect: lastDrillOverlay.legend.rect,
              toggleRect: lastDrillOverlay.legend.toggleRect,
            },
            residualTexture: lastDrillOverlay.residualTexture
              ? {
                  drillKey: lastDrillOverlay.residualTexture.drillKey,
                  a0: Number(lastDrillOverlay.residualTexture.a0.toFixed(4)),
                  a1: Number(lastDrillOverlay.residualTexture.a1.toFixed(4)),
                  bytes: lastDrillOverlay.residualTexture.bytes,
                  baseColor: lastDrillOverlay.residualTexture.baseColor,
                  stripeColor: lastDrillOverlay.residualTexture.stripeColor,
                  angleDeg: lastDrillOverlay.residualTexture.angleDeg,
                  spacingPx: lastDrillOverlay.residualTexture.spacingPx,
                  alpha: Number(lastDrillOverlay.residualTexture.alpha.toFixed(5)),
                }
              : null,
            brackets: (lastDrillOverlay.brackets || []).map((br) => ({
              drillKey: br.drillKey,
              objectId: br.objectId,
              verdict: br.verdict,
              color: br.color,
              dash: br.dash,
              a0: Number(br.a0.toFixed(4)),
              a1: Number(br.a1.toFixed(4)),
              alpha: Number(br.alpha.toFixed(5)),
            })),
            microMarkers: (lastDrillOverlay.microMarkers || []).map((mk) => ({
              drillKey: mk.drillKey,
              objectId: mk.objectId,
              groupId: mk.groupId,
              segKind: mk.segKind,
              midAng: Number(mk.midAng.toFixed(5)),
              rawSpanDeg: Number(mk.rawSpanDeg.toFixed(5)),
              verdict: mk.verdict,
              color: mk.color,
              dash: mk.dash,
              pinRadiusPx: mk.pinRadiusPx,
              x: Number(mk.x.toFixed(2)),
              y: Number(mk.y.toFixed(2)),
              alpha: Number(mk.alpha.toFixed(5)),
            })),
            labels: (lastDrillOverlay.labels || []).map((lb) => ({
              index: lb.index,
              drillKey: lb.drillKey,
              objectId: lb.objectId,
              groupId: lb.groupId,
              memberIds: lb.memberIds,
              segKind: lb.segKind,
              fullName: lb.fullName,
              displayName: lb.displayName,
              truncated: Boolean(lb.truncated),
              gbStr: lb.gbStr,
              ownTag: lb.ownTag,
              phrase: lb.phrase,
              labelText: lb.labelText,
              fullLabelText: lb.fullLabelText,
              verdict: lb.verdict,
              verdictSwatch: lb.verdictSwatch || null,
              color: lb.palette.rim,
              midAng: Number(lb.midAng.toFixed(4)),
              rawSpanDeg: Number((lb.rawSpanDeg || 0).toFixed(5)),
              p0: [Number(lb.p0[0].toFixed(2)), Number(lb.p0[1].toFixed(2))],
              align: lb.align,
              anchorX: lb.anchorX,
              anchorY: lb.anchorY,
              hitRect: lb.hitRect,
              interactive: Boolean(lb.interactive),
              isMicro: Boolean(lb.isMicro),
              isOuterContext: Boolean(lb.isOuterContext),
              focused: Boolean(lb.focused),
              inGroupIndex: lb.inGroupIndex ?? null,
              inGroupTotal: lb.inGroupTotal ?? null,
              expanded: Boolean(lb.expanded),
              suppressedByExpanded: Boolean(lb.suppressedByExpanded),
              startAtSec: lb.startAtSec,
              alpha: Number(lb.alpha.toFixed(5)),
            })),
            overflowLabels: lastDrillOverlay.overflowLabels || [],
            expandedCard: lastDrillOverlay.expandedCard
              ? {
                  drillKey: lastDrillOverlay.expandedCard.drillKey,
                  objectId: lastDrillOverlay.expandedCard.objectId,
                  groupId: lastDrillOverlay.expandedCard.groupId,
                  fullName: lastDrillOverlay.expandedCard.fullName,
                  lines: lastDrillOverlay.expandedCard.lines,
                  metaText: lastDrillOverlay.expandedCard.metaText,
                  rect: lastDrillOverlay.expandedCard.rect,
                  closeRect: lastDrillOverlay.expandedCard.closeRect,
                  alpha: Number(lastDrillOverlay.expandedCard.alpha.toFixed(5)),
                }
              : null,
          }
        : null,
      drillMemory: session?.drillMemory
        ? Object.fromEntries(
            [...session.drillMemory.entries()].map(([k, v]) => [
              k,
              {
                bucket: v.bucket,
                publicationId: v.publicationId,
                complete: Boolean(v.complete),
                itemCount: v.cards.length,
                pagesLoaded: v.pagesLoaded,
                nextCursor: v.nextCursor,
                lastCursor: v.lastCursor,
                sort: v.sort,
                attributionStatus: v.attributionStatus || null,
                attributionReason: v.attributionReason ?? null,
                focusedKey: v.focusedKey,
                focusedObjectId: v.focusedObjectId,
                focusedGroupId: v.focusedGroupId,
              },
            ]),
          )
        : {},
    }),
  };
}
