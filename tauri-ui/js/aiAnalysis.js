import { analysisApi as api } from './bridge.js';
import {
  DESKTOP_CY,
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
import { D2R, clamp01, lerp } from './demo/kit.js';
import { renderAnalysis, sortCards, questions, emptyPlan } from './aiPanel.js';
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
  let stageHidden = true;
  let renderedCompactOverlay = false;
  let lastReadyBubbleRect = null;
  const orb = createReviewOrb(panel, togglePlan);
  let generation = 0;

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
    const d = s?.display;
    if (!d || d.phase === 'done') return;
    if (Number.isFinite(d.bladeAng)) {
      scan.bladeAng = wrapNearRest(d.bladeAng);
      scan.aiHandoffClamp = { maxDegPerSec: MAX_ANGULAR_SPEED_DEG, maxDt: MAX_MOVE_DT };
    }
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

  function flushPendingIntent(s) {
    if (!s || s !== session || !s.pendingIntent) return;
    const intent = s.pendingIntent;
    s.pendingIntent = null;
    if (intent.type === 'openBucket') {
      openBucket(intent.bucket);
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
    }
    if (reason && session?.view) notify(`已${reason}，上次 AI 分析已失效`);
    session = null;
    layoutKey = null;
    barLayoutKey = null;
    renderedCompactOverlay = false;
    orb.hide();
    panel.hidden = bar.hidden = true;
    panel.removeAttribute('data-layout');
    panel.removeAttribute('data-compact');
    panel.replaceChildren();
    bar.replaceChildren();
    delete bar.dataset.barMode;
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
  // progress 运行态默认收起 DOM 大卡（改由画布运行小气泡 + 底部固定条呈现），仅展开详情或丢稿确认时显示 #ai-result。
  function isDomPanelView(s) {
    if (!takesAnalysisStage(s)) return false;
    if (s.view === 'progress') return Boolean(s.detailsOpen || s.question);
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
    const barRenderedH = FIXED_BAR_HEIGHT * barScale;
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
    if (takesAnalysisStage(s)) {
      const showPanel = isDomPanelView(s);
      const compactOverlay = !needsSplitLane(s) && renderedCompactOverlay;
      renderAnalysis(panel, bar, s, pausable.includes(s.job?.phase), {
        compactOverlay,
        showPanel,
        autoRetryActive: isAutoRetryActive(s),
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
    }
  }

  function sync(settingsVisible) {
    if (session && (scan.scanId !== session.scanId || scan.status !== 'complete')) invalidate('更新扫描');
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
    if (!session && isEvidenceReadyForScan(scan) && scan.status === 'complete'
      && !isSwitching() && configStore.getModelBadge()) prepare('history');
    if (session?.progressDirty) {
      session.progressDirty = false;
      renderDom(session);
    }
    stageHidden = settingsVisible || !!flow.state.startup || flow.state.stage === 'config' || isSwitching();
    const activeStage = takesAnalysisStage(session) && !stageHidden;
    const hidePanel = !activeStage || !isDomPanelView(session);
    if (panel.hidden !== hidePanel) panel.hidden = hidePanel;
    if (hidePanel) orb.hide();
    const hideBar = !activeStage || !bar.childElementCount;
    if (bar.hidden !== hideBar) bar.hidden = hideBar;
  }
  function update(s, view = s.view) {
    if (s !== session) return;
    s.view = view;
    s.progressDirty = false;
    renderDom(s);
    renderNow();
  }
  function overview(s) {
    s.drill = null;
    s.question = null;
    update(s, s.job ? 'progress' : s.receipt ? 'summary' : s.preview?.recovery ? 'recovery' : null);
  }
  function close() {
    const s = session;
    if (!s?.view || s.launching) return false;
    if (s.view === 'confirming') return cancelConfirm();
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
    else if (s.view === 'plan') update(s, s.drill ? 'cards' : 'summary');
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
    }
    session = null;
    layoutKey = null;
    barLayoutKey = null;
    renderedCompactOverlay = false;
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
      s.receipt = s.drill = null;
      s.pendingIntent = null;
      s.progressDirty = false;
      s.plan = emptyPlan();
      s.preview.recovery = null;
      scan.aiHandoffClamp = null;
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
    if (!j || !matches(j, e)) return;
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

  async function openBucket(bucket) {
    const s = session;
    if (s?.job || !s?.receipt || !['summary', 'cards'].includes(s.view)) return false;
    if (isPublishAnimActive(s)) {
      s.pendingIntent = { type: 'openBucket', bucket };
      return true;
    }
    const d = s.drill = { bucket, index: 0, cards: [], sort: 'risk', loading: true };
    update(s, 'cards');
    try {
      // P2 cursors use scan order. Collect the requested bucket, then sort globally and
      // page the small list locally. Only one cursor request is in flight at a time.
      let cursor = null;
      do {
        const page = await api.items(s.receipt.publicationId, bucket, cursor);
        if (s !== session || s.drill !== d) return;
        d.cards.push(...page.items);
        cursor = page.nextCursor;
      } while (cursor);
      d.loading = false;
      sortCards(d);
      update(s);
    } catch (err) {
      if (s !== session || s.drill !== d) return;
      d.cards = [];
      d.loading = false;
      d.error = message(err);
      s.plan = emptyPlan();
      update(s);
    }
    return true;
  }
  function select(s, index) {
    const d = s.drill;
    if (!d || !d.cards[index] || d.loading) return;
    d.followUp = null;
    d.index = index;
    d.expanded = false;
    update(s);
  }
  function togglePlan() {
    const s = session;
    if (s?.view === 'plan') return close();
    if (s?.receipt && ['cards', 'summary'].includes(s.view)) {
      if (isPublishAnimActive(s)) {
        s.pendingIntent = { type: 'togglePlan' };
        return true;
      }
      update(s, 'plan');
    }
  }
  async function follow(s) {
    const d = s.drill, q = d?.followUp;
    if (!q || q.pending || q.answer || s.view !== 'cards') return;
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
      if (current()) q.error = message(err);
    } finally {
      if (current()) { q.pending = false; update(s); }
    }
  }
  async function edit(s, action, id, target) {
    if (!s.receipt || s.editing) return;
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
      if (s !== session || s.receipt !== receipt) return;
      s.plan = emptyPlan();
      if (s.drill) { s.drill.cards = []; s.drill.error = message(err); s.drill.followUp = null; }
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
      s.plan = emptyPlan();
      s.receipt = next;
      overview(s);
    } catch (err) { if (s === session) notify(message(err)); }
    finally { s.editing = false; }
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
      case 'explain':
        if (Object.hasOwn(questions, value)) {
          s.drill.followUp = s.drill.followUp?.id === value ? null : { id: value };
          update(s);
          panel.querySelector('.ai-qa')?.scrollIntoView({ block: 'nearest' });
        }
        break;
      case 'follow': follow(s); break;
      case 'add': case 'remove': case 'keep': case 'unkeep': edit(s, action, value, b); break;
      case 'all': openBucket('all'); break;
      case 'select': select(s, Number(value)); break;
      case 'sort': s.drill.sort = value; sortCards(s.drill); select(s, 0); break;
      case 'path': s.drill.expanded = !s.drill.expanded; update(s); break;
    }
  }
  panel.addEventListener('click', click);
  bar.addEventListener('click', click);
  function keydown(ev) {
    const s = session;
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
  }

  function decorate(S, m, offset, L = null) {
    const s = session;
    if (S?.aiBubble && (S.aiBubble.kind === 'scanComplete' || S.aiBubble.kind === 'ready')) {
      lastReadyBubbleRect = { x: S.aiBubble.x, y: S.aiBubble.y, w: S.aiBubble.w, h: S.aiBubble.h };
    }
    if (!s || !S.specC?.blade) return;
    if (s.view === 'confirming' && s.preview && !isSwitching() && !flow.state.startup && flow.state.stage !== 'config') {
      S.aiBubble = buildConfirmingBubble(s, S, L);
      return;
    }
    if (!takesAnalysisStage(s) || stageHidden) {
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
    S.analysisPanel = true;
    S.analysisDrill = s.view === 'summary' || s.view === 'cards';
    S.aiBubble = S.fixedAction = null;
    // Stage-box is stage-relative; layout mode distinguishes split lane (cards/plan) from locked-ring overlay.
    const scale = m.viewScale;
    const layout = computePanelLayout(s, m, offset);
    const bKey = `${layout.barTop}/${layout.barScale}`;
    if (bKey !== barLayoutKey) {
      barLayoutKey = bKey;
      bar.style.top = `${layout.barTop}px`;
      bar.style.setProperty('--ai-bar-scale', String(layout.barScale));
    }
    if (isDomPanelView(s)) {
      if (layout.compact !== renderedCompactOverlay) {
        renderedCompactOverlay = layout.compact;
        renderAnalysis(panel, bar, s, pausable.includes(s.job?.phase), {
          compactOverlay: layout.compact,
          showPanel: true,
          autoRetryActive: isAutoRetryActive(s),
        });
        const hideBar = !bar.childElementCount;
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
    } else if (s.drill) {
      const id = s.drill.cards[s.drill.index]?.bucket || s.drill.bucket;
      const arc = S.specC.arcs.find(a => a.bucketId === id);
      if (arc) S.bladeAng = S.specC.blade.ang = (arc.a0 + arc.a1) / 2;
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
    orb.draw(s, S, m, layout.width);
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
    decorate,
    openBucket,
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
      publicationId: session?.receipt?.publicationId,
      bucket: session?.drill?.bucket,
    }),
  };
}
