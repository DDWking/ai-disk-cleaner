// 真实端展开棒 C：展开圆环内的拨片逐项领飞（停等模式）纯模块。
// - 只维护会话持有的单角/单目标与速度连续的 180°/s 巡航限速轨迹（按真实 dt 解析积分，帧内不另加缓动）；
// - 按 P4 稳定排序（与 aiPanel.js sortCards 一致）去重分批（每批 5 项），按 objectId / drillKey 匹配，严禁依赖 arcs 下标；
// - 首批（batchIndex=0）沿用棒 A 全桶 §3 投影，后续批（batchIndex>=1）按 §3 局部批次归一重绘段；
// - 焦点开 360ms / 收 200ms（outCubic，允许新旧重叠）；缺字段简述仅展示已有内容、禁止编造；
// - 零自动轮播、零自动勾选、零模型请求、不改动 js/demo/*、aiDrill.js 与后端。

import { E, clamp01 } from './demo/kit.js';
import { BLADE_REST } from './demo/state.js';
import {
  ATTRIBUTION_STATUS,
  DRILL_BATCH_SIZE,
  DRILL_GAP_DEG,
  computeDrillProjection,
  nearestSeamStart,
} from './aiDrill.js';

export const DRILL_TOUR_AUTO_DELAY_SEC = 1.30; // 展开 active 后 1.30s 自动启首项（金样 800ms + 1300ms = +2.10s）
export const DRILL_FOCUS_OPEN_SEC = 0.36;      // 当前项焦点开 360ms (outCubic)
export const DRILL_FOCUS_CLOSE_SEC = 0.20;     // 上一项焦点收 200ms (outCubic)
export const DRILL_FOCUS_LIFT_PX = 6.0;        // 焦点段微抬（非焦点段 0，保持棒 A/B 形态）

// 严格复用棒 B2 巡航最终常量（180°/s、1/30s 局部限步、C² 加速/减速比例 0.30/0.38）
export const DRILL_TOUR_MAX_SPEED_DEG = 180;
export const DRILL_TOUR_MAX_DT = 1 / 30;
export const DRILL_TOUR_ACCEL_RATIO = 0.30;
export const DRILL_TOUR_DECEL_RATIO = 0.38;
export const DRILL_TOUR_NOMINAL_DUR_SEC = 0.48;
export const DRILL_TOUR_MAX_BRAKE_SEC = 0.12;
export const DRILL_TOUR_EPS = 1e-9;

const RISK_RANK = Object.freeze({ protected: 0, review: 1, suggested: 2 });

function smoothstep01(u) {
  const x = clamp01(u);
  return x * x * (3 - 2 * x);
}

// ∫_0^u smoothstep(x) dx = u³ - u⁴/2（与 aiAnalysis.js 棒 B2 解析积分同源）
function intSmoothstep(u) {
  const x = clamp01(u);
  return x * x * x - 0.5 * x * x * x * x;
}

/**
 * 与棒 B2 同源的 C² 限速解析计划（速度严格 ≤ vMax，按真实 dt 积分保证 30/60/120Hz 同轨迹）：
 * - 短距高速直接纯 smoothstep 刹停（2*dist/v0 <= nomT），绝不过冲；
 * - 其余构造 [0,a] 平滑衔接 v0→vc、[a,T-b] 匀速 vc≤vMax、[T-b,T] 平滑收口 vc→0，精确满足 ∫v dt = dist。
 */
function makeRatePlan(distDeg, nominalDur, startSpeed, maxSpeed = DRILL_TOUR_MAX_SPEED_DEG) {
  const dist = Math.max(0, Number(distDeg) || 0);
  if (dist <= DRILL_TOUR_EPS) return null;
  const v0 = Math.min(maxSpeed, Math.max(0, Number(startSpeed) || 0));
  const nomT = Math.max(1e-3, Number(nominalDur) || DRILL_TOUR_NOMINAL_DUR_SEC);
  if (v0 > 1e-6 && (2 * dist) / v0 <= nomT) {
    const T = (2 * dist) / v0;
    return { dX: dist, T, a: 0, b: T, v0, vc: v0, elapsed: 0 };
  }
  const aCap = nomT * DRILL_TOUR_ACCEL_RATIO;
  const bCap = nomT * DRILL_TOUR_DECEL_RATIO;
  const tCap = (dist - 0.5 * aCap * v0) / maxSpeed + 0.5 * (aCap + bCap);
  const T = Math.max(nomT, tCap);
  const a = Math.min(aCap, T * DRILL_TOUR_ACCEL_RATIO);
  const b = Math.min(bCap, T * DRILL_TOUR_DECEL_RATIO);
  const denom = Math.max(1e-6, T - 0.5 * (a + b));
  const vc = Math.min(maxSpeed, Math.max(0, (dist - 0.5 * a * v0) / denom));
  return { dX: dist, T, a, b, v0, vc, elapsed: 0 };
}

function evalRatePlan(p, tau) {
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

/**
 * 按模 360° 选取距离当前角最近的等价展开角（逆向与跨零点绝不跳角）。
 */
export function nearestEquivAngle(curAng, rawTargetDeg) {
  const cur = Number.isFinite(curAng) ? curAng : BLADE_REST;
  const raw = Number.isFinite(rawTargetDeg) ? rawTargetDeg : cur;
  const delta = ((((raw - cur) % 360) + 540) % 360) - 180;
  return cur + delta;
}

/** 创建会话持有的展开领飞单拨片状态（全会话仅维护一个当前角与一个目标角）。 */
export function createTourBladeState(startAng) {
  const ang = Number.isFinite(startAng) ? startAng : BLADE_REST;
  return {
    active: true,
    ang,
    targetAng: ang,
    rawTargetDeg: ang,
    vel: 0,
    brakePlan: null,
    brakeFrom: ang,
    brakeDir: 1,
    movePlan: null,
    moveFrom: ang,
    moveDir: 1,
    settled: true,
  };
}

/**
 * 切换领飞目标角：
 * - 选距当前角最近的模 360° 等价角；
 * - 中途改目标从当前角与有符号速度连续接续：同向直接衔接 C² 计划，反向先以 C² 短刹停再反向巡航；
 * - 全程瞬时角速度严格 ≤ 180°/s。
 */
export function setTourBladeTarget(blade, rawTargetDeg) {
  if (!blade || !blade.active) return;
  const nextTarget = nearestEquivAngle(blade.ang, rawTargetDeg);
  blade.rawTargetDeg = Number.isFinite(rawTargetDeg) ? rawTargetDeg : nextTarget;
  blade.targetAng = nextTarget;

  const err = nextTarget - blade.ang;
  const curV = Number.isFinite(blade.vel) ? blade.vel : 0;

  if (Math.abs(err) <= 1e-4 && Math.abs(curV) <= 1e-3) {
    blade.ang = nextTarget;
    blade.vel = 0;
    blade.brakePlan = null;
    blade.movePlan = null;
    blade.settled = true;
    return;
  }

  blade.settled = false;
  const desiredDir = err >= 0 ? 1 : -1;

  // 若当前正在反向运动（与新目标方向相反），先做平滑 C² 刹停再反向起程，保证速度连续且零跳角
  if (Math.abs(curV) > 1e-3 && curV * desiredDir < 0) {
    const vAbs = Math.min(DRILL_TOUR_MAX_SPEED_DEG, Math.abs(curV));
    const brakeDur = Math.max(0.03, Math.min(DRILL_TOUR_MAX_BRAKE_SEC, vAbs / 1500));
    const brakeDist = 0.5 * vAbs * brakeDur;
    blade.brakeFrom = blade.ang;
    blade.brakeDir = curV > 0 ? 1 : -1;
    blade.brakePlan = {
      dX: brakeDist,
      T: brakeDur,
      a: 0,
      b: brakeDur,
      v0: vAbs,
      vc: vAbs,
      elapsed: 0,
    };
    blade.movePlan = null;
    return;
  }

  // 同向或静止：直接从当前角与当前速度构造解析 C² 计划
  blade.brakePlan = null;
  blade.moveFrom = blade.ang;
  blade.moveDir = desiredDir;
  blade.movePlan = makeRatePlan(
    Math.abs(err),
    DRILL_TOUR_NOMINAL_DUR_SEC,
    Math.abs(curV),
    DRILL_TOUR_MAX_SPEED_DEG,
  );
  if (!blade.movePlan) {
    blade.ang = nextTarget;
    blade.vel = 0;
    blade.settled = true;
  }
}

/**
 * 按真实 dt 步进单拨片状态（局部限步 h = min(dt, 1/30)，单帧步进严格 ≤ 180 * h）：
 * - 帧内不另加二次缓动；到位后 settled=true、vel=0，静置多久角度恒定不变。
 */
export function advanceTourBlade(blade, rawDt) {
  if (!blade || !blade.active || blade.settled) return;
  const dt = Math.max(0, Number(rawDt) || 0);
  if (dt <= 0) return;
  let remH = Math.min(dt, DRILL_TOUR_MAX_DT);

  if (blade.brakePlan) {
    const nextT = blade.brakePlan.elapsed + remH;
    const ev = evalRatePlan(blade.brakePlan, nextT);
    blade.ang = blade.brakeFrom + blade.brakeDir * ev.dist;
    blade.vel = ev.done ? 0 : blade.brakeDir * ev.v;
    blade.brakePlan.elapsed = nextT;
    if (ev.done) {
      remH = Math.max(0, nextT - blade.brakePlan.T);
      blade.brakePlan = null;
      // 刹停完成，按最新位置重选最近等价角并开启反向 C² 巡航
      const nextTarget = nearestEquivAngle(blade.ang, blade.rawTargetDeg);
      blade.targetAng = nextTarget;
      const err = nextTarget - blade.ang;
      if (Math.abs(err) <= 1e-4) {
        blade.ang = nextTarget;
        blade.vel = 0;
        blade.movePlan = null;
        blade.settled = true;
        return;
      }
      blade.moveFrom = blade.ang;
      blade.moveDir = err >= 0 ? 1 : -1;
      blade.movePlan = makeRatePlan(
        Math.abs(err),
        DRILL_TOUR_NOMINAL_DUR_SEC,
        0,
        DRILL_TOUR_MAX_SPEED_DEG,
      );
    } else {
      return;
    }
  }

  if (remH > 0 && blade.movePlan) {
    const nextT = blade.movePlan.elapsed + remH;
    const ev = evalRatePlan(blade.movePlan, nextT);
    blade.ang = blade.moveFrom + blade.moveDir * ev.dist;
    blade.vel = ev.done ? 0 : blade.moveDir * ev.v;
    blade.movePlan.elapsed = nextT;
    if (ev.done) {
      blade.ang = blade.targetAng;
      blade.vel = 0;
      blade.movePlan = null;
      blade.settled = true;
    }
  } else if (!blade.brakePlan && !blade.movePlan) {
    blade.ang = blade.targetAng;
    blade.vel = 0;
    blade.settled = true;
  }
}

/** 严格只读 trusted 项的 shareBytes，禁止任何回退至原始 bytes 的比例计算分支。 */
export function computeItemWeight(item) {
  if (!item || item.attributionStatus !== ATTRIBUTION_STATUS.TRUSTED) return 0;
  if (item.shareBytes === null || item.shareBytes === undefined) return 0;
  const rawW = Number(item.shareBytes);
  return Number.isFinite(rawW) && rawW > 0 ? rawW : 0;
}

/**
 * 按 P4 稳定排序（与 aiPanel.js sortCards 完全一致）构建领飞队列：
 * - 每个 objectId 严格只入队一次；
 * - sort === 'risk'：protected -> review -> suggested，同级按 bytes 降序，再按输入原序稳定保序；
 * - sort === 'size'：按 bytes 降序，同量按输入原序稳定保序。
 */
export function buildTourQueue(cards, sort = 'risk', p4Order = null) {
  if (!Array.isArray(cards) || cards.length === 0) return [];
  const seen = new Set();
  const indexed = [];
  for (const item of cards) {
    if (!item || !item.objectId) continue;
    const id = String(item.objectId);
    if (seen.has(id)) continue;
    seen.add(id);
    indexed.push({ item, origIndex: indexed.length });
  }
  const rank = (v) => (Object.hasOwn(RISK_RANK, v) ? RISK_RANK[v] : 3);
  indexed.sort((a, b) => {
    if (sort === 'risk') {
      const dr = rank(a.item.verdict) - rank(b.item.verdict);
      if (dr !== 0) return dr;
    }
    const db = (Number(b.item.bytes) || 0) - (Number(a.item.bytes) || 0);
    if (db !== 0) return db;
    // P4 在当前列表上稳定重排；切换排序后同体积对象可能已不再是扫描顺序。
    if (p4Order) {
      const ia = p4Order.get(a.item.objectId) ?? Infinity;
      const ib = p4Order.get(b.item.objectId) ?? Infinity;
      if (ia !== ib) return ia - ib;
    }
    return a.origIndex - b.origIndex;
  });
  return indexed.map((x) => x.item);
}

/**
 * 计算当前批次对应的圆环投影：
 * - 首批与后批严格共用同一桶级可信度门禁（fullProjectionStatus !== 'ok' 或桶级非 trusted 时严禁后批复活伪段）；
 * - 首批（batchIndex === 0）：沿用棒 A 全桶投影 computeDrillProjection(fullCards, bucketBytes, { attribution })；
 * - 后续批（batchIndex >= 1）：仅在全桶 trusted 且本批各项均 trusted 带合法 shareBytes 时按本批 shareBytes 归一重绘段。
 */
export function computeBatchProjection(
  fullCards,
  tourQueue,
  bucketBytes,
  batchIndex,
  fullProjectionStatus,
  { viewScale = 1, poseScale = 1, attribution = null } = {},
) {
  if (
    fullProjectionStatus !== 'ok' ||
    (attribution && attribution.status !== ATTRIBUTION_STATUS.TRUSTED)
  ) {
    return {
      projection: computeDrillProjection(fullCards, bucketBytes, { viewScale, poseScale, attribution }),
      isBatchLocal: false,
    };
  }
  const bIdx = Math.max(0, Number(batchIndex) || 0);
  if (bIdx === 0 || !Array.isArray(tourQueue) || tourQueue.length <= DRILL_BATCH_SIZE) {
    return {
      projection: computeDrillProjection(fullCards, bucketBytes, { viewScale, poseScale, attribution }),
      isBatchLocal: false,
    };
  }
  const start = bIdx * DRILL_BATCH_SIZE;
  const batchItems = tourQueue.slice(start, start + DRILL_BATCH_SIZE);
  if (
    batchItems.length === 0 ||
    batchItems.some(
      (it) =>
        !it ||
        it.attributionStatus !== ATTRIBUTION_STATUS.TRUSTED ||
        it.shareBytes === null ||
        it.shareBytes === undefined,
    )
  ) {
    return {
      projection: computeDrillProjection(fullCards, bucketBytes, { viewScale, poseScale, attribution }),
      isBatchLocal: false,
    };
  }
  const batchBytes = batchItems.reduce((acc, it) => acc + computeItemWeight(it), 0);
  if (batchBytes <= 0) {
    return {
      projection: computeDrillProjection(fullCards, bucketBytes, { viewScale, poseScale, attribution }),
      isBatchLocal: false,
    };
  }
  const batchProj = computeDrillProjection(batchItems, batchBytes, {
    viewScale,
    poseScale,
    attribution: { status: ATTRIBUTION_STATUS.TRUSTED, reason: null },
  });
  if (batchProj.status !== 'ok' || batchProj.attributionStatus !== ATTRIBUTION_STATUS.TRUSTED) {
    return {
      projection: computeDrillProjection(fullCards, bucketBytes, { viewScale, poseScale, attribution }),
      isBatchLocal: false,
    };
  }
  return {
    projection: batchProj,
    isBatchLocal: true,
  };
}

/** 计算指定段在完全展开（m = 1）时的精确段中角，与 buildDrillRenderArcs 严格同源。 */
export function segmentExpandedMidAngle(projection, rawBounds, segItem) {
  if (!projection || projection.status !== 'ok' || !rawBounds || !segItem) return null;
  const targetStart = nearestSeamStart(rawBounds.a0);
  const segCount = projection.segments.length;
  const baseG = segCount > 1 ? DRILL_GAP_DEG : 0;
  const rawA0 = targetStart + 360 * segItem.p0;
  const rawA1 = targetStart + 360 * segItem.p1;
  const rawSpan = rawA1 - rawA0;
  const effGap = segCount > 1 ? Math.min(baseG, rawSpan * 0.25) : 0;
  const a0 = rawA0 + effGap / 2;
  const a1 = Math.max(a0 + 0.01, rawA1 - effGap / 2);
  return (a0 + a1) / 2;
}

/** 按 objectId（优先独立段，其次所属 group/tail 的 memberIds）查找段与精确展开中角；绝不依赖数组下标。 */
export function findSegmentForObject(projection, rawBounds, objectId) {
  if (!projection || projection.status !== 'ok' || !objectId) return null;
  const id = String(objectId);
  let segItem = projection.segments.find((s) => s.objectId === id) || null;
  if (!segItem) {
    segItem = projection.segments.find((s) => Array.isArray(s.memberIds) && s.memberIds.includes(id)) || null;
  }
  if (!segItem) return null;
  const midAng = segmentExpandedMidAngle(projection, rawBounds, segItem);
  return midAng != null ? { segItem, midAng } : null;
}

/** 按 drillKey 查找段与精确展开中角。 */
export function findSegmentByKey(projection, rawBounds, segKey) {
  if (!projection || projection.status !== 'ok' || !segKey) return null;
  const segItem = projection.segments.find((s) => s.key === segKey) || null;
  if (!segItem) return null;
  const midAng = segmentExpandedMidAngle(projection, rawBounds, segItem);
  return midAng != null ? { segItem, midAng } : null;
}

/**
 * 构造当前项用途/依据/影响一句简述：
 * - 严格取 ai_items 既有字段（purpose / reason / impact）；
 * - 缺字段时仅展示已有非空内容，全部缺失返回空串，绝不编造。
 */
export function buildDrillItemBrief(item) {
  if (!item || typeof item !== 'object') return '';
  const parts = [];
  const push = (prefix, raw) => {
    const s = typeof raw === 'string' ? raw.trim() : '';
    if (!s) return;
    parts.push(`${prefix}：${s}`);
  };
  push('用途', item.purpose);
  push('依据', item.reason);
  push('影响', item.impact);
  return parts.join(' · ');
}

/**
 * 焦点段展开/收起独立轨道（开 360ms / 收 200ms，均 outCubic，允许上一项收起与新项展开重叠）。
 */
export function transitionFocusTracks(tracks, prevKey, nextKey) {
  if (!tracks) return;
  if (prevKey && prevKey === nextKey && tracks[nextKey]?.dir === 'in') return;
  if (prevKey && prevKey !== nextKey) {
    const prev = tracks[prevKey];
    if (prev && prev.val > DRILL_TOUR_EPS) {
      tracks[prevKey] = {
        dir: 'out',
        fromVal: prev.val,
        elapsed: 0,
        duration: DRILL_FOCUS_CLOSE_SEC,
        val: prev.val,
      };
    } else if (prev) {
      delete tracks[prevKey];
    }
  }
  // 将除 nextKey 外的其他仍在打开态的轨道一并转入平滑收起
  for (const [k, tr] of Object.entries(tracks)) {
    if (k === nextKey || tr.dir === 'out') continue;
    if (tr.val > DRILL_TOUR_EPS) {
      tracks[k] = {
        dir: 'out',
        fromVal: tr.val,
        elapsed: 0,
        duration: DRILL_FOCUS_CLOSE_SEC,
        val: tr.val,
      };
    } else {
      delete tracks[k];
    }
  }
  if (nextKey) {
    const existing = tracks[nextKey];
    const startVal = existing && Number.isFinite(existing.val) ? clamp01(existing.val) : 0;
    if (startVal >= 1 - DRILL_TOUR_EPS && existing?.dir === 'in') {
      tracks[nextKey] = {
        dir: 'in',
        fromVal: 1,
        elapsed: DRILL_FOCUS_OPEN_SEC,
        duration: DRILL_FOCUS_OPEN_SEC,
        val: 1,
      };
    } else {
      tracks[nextKey] = {
        dir: 'in',
        fromVal: startVal,
        elapsed: 0,
        duration: DRILL_FOCUS_OPEN_SEC,
        val: startVal,
      };
    }
  }
}

export function closeAllFocusTracks(tracks) {
  if (!tracks) return;
  transitionFocusTracks(tracks, null, null);
}

export function advanceFocusTracks(tracks, rawDt) {
  if (!tracks) return;
  const dt = Math.max(0, Number(rawDt) || 0);
  if (dt <= 0) return;
  for (const [k, tr] of Object.entries(tracks)) {
    tr.elapsed = Math.min(tr.duration, (tr.elapsed || 0) + dt);
    const u = tr.duration > 0 ? clamp01(tr.elapsed / tr.duration) : 1;
    const ease = E.outCubic(u);
    if (tr.dir === 'in') {
      tr.val = u >= 1 - DRILL_TOUR_EPS ? 1 : tr.fromVal + (1 - tr.fromVal) * ease;
    } else {
      tr.val = u >= 1 - DRILL_TOUR_EPS ? 0 : tr.fromVal * (1 - ease);
      if (u >= 1 - DRILL_TOUR_EPS || tr.val <= DRILL_TOUR_EPS) {
        delete tracks[k];
      }
    }
  }
}

export function getFocusExpand(tracks, key) {
  if (!tracks || !key || !tracks[key]) return 0;
  return clamp01(tracks[key].val || 0);
}
