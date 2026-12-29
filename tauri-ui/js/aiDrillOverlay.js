// 真实端展开棒 B：发布态概览等级标记、展开态外圈引线标签、动态图例与顶部标题纯模块。
// - 不改动 js/demo/*、不改动棒 A 几何常量与状态机、不做领飞（C）与详情联动（D）；
// - 全部弧段查找均按 bucketId / drillKey / objectId / groupId 匹配，严禁依赖 S.specC.arcs 数组下标（hover 会重排）；
// - hover 命中、点击路由与画布绘制严格共用本模块产出的同一份布局几何（hitRect / toggleRect / expandedCloseRect）。

import {
  D2R,
  E,
  circle,
  clamp01,
  clearShadow,
  fillRR,
  lerp,
  mix,
  rgba,
  ring,
  seg,
  setShadow,
  spring,
  strokeRR,
  text,
  textW,
  wrapLines,
} from './demo/kit.js';
import { CX, RING } from './demo/layout.js';
import { makeProjector, paintBlock, paintRim, sectorPath } from './demo/ring.js';
import { DESKTOP_CY, REAL_BUCKETS, formatScanTotal } from './flow.js';
import {
  ATTRIBUTION_STATUS,
  DRILL_MICRO_ARC_PX,
  DRILL_RESIDUAL_HATCH,
  findRawBucketBounds,
} from './aiDrill.js';

const INK = '#181817';
const INK2 = '#5b574f';
const INK3 = '#8d887e';
const SURFACE = '#fffef9';
const HAIR = 'rgba(24,24,23,0.12)';
const FIXED_BAR_LOGICAL_TOP = 706;
const FIXED_BAR_HEIGHT = 46;
const DRILL_TOUR_BAR_HEIGHT = 66;
const DRILL_TOUR_BAR_WIDTH = 540;
const DRILL_ACTIVE_IDLE_BAR_WIDTH = 360;

/**
 * 等级语义色表：与 js/demo/data.js VERDICTS 逐项对齐，同时保留 P4 全局四数口径。
 * - suggested (建议清理 / 建议整理) = 橙 (#f25408)
 * - review    (待核对 / 按需核对)   = 黄 (#d9952b)
 * - protected (个人数据保护 / 已保护) = 粉红 (#d4546a)
 * - mixed     (过密聚合混合点)       = 中性描边 (#7a7469)
 */
export const VERDICT_PALETTE = Object.freeze({
  suggested: Object.freeze({
    key: 'suggested',
    demoKey: 'clean',
    label: '建议清理',
    p4Label: '建议整理',
    color: '#c2400a',
    bg: '#fdeee3',
    rim: '#f25408',
    dash: null,
  }),
  review: Object.freeze({
    key: 'review',
    demoKey: 'verify',
    label: '待核对',
    demoLabel: '按需核对',
    p4Label: '待核对',
    color: '#9a6409',
    bg: '#fbefd6',
    rim: '#d9952b',
    dash: Object.freeze([5, 5]),
  }),
  protected: Object.freeze({
    key: 'protected',
    demoKey: 'protect',
    label: '个人数据保护',
    bucketLabel: '已保护',
    p4Label: '已保护',
    color: '#a83248',
    bg: '#fbe3e7',
    rim: '#d4546a',
    dash: null,
  }),
  mixed: Object.freeze({
    key: 'mixed',
    demoKey: null,
    label: '多项汇总',
    p4Label: '多项汇总',
    color: '#5b574f',
    bg: '#f1ede4',
    rim: '#7a7469',
    dash: null,
  }),
  neutral: Object.freeze({
    key: 'neutral',
    demoKey: null,
    label: '',
    p4Label: '',
    color: '#5b574f',
    bg: '#f1ede4',
    rim: '#8d867a',
    dash: null,
  }),
});

export const PUBLISH_DOT_STAGGER_SEC = 0.06;
export const PUBLISH_DOT_IN_SEC = 0.30;
export const PUBLISH_DOT_OUT_SEC = 0.22;
export const PUBLISH_PROTECT_DELAY_SEC = 0.30;
export const PUBLISH_PROTECT_IN_SEC = 0.20;
export const PUBLISH_DOT_RADIUS = 142;
export const PUBLISH_DOT_MAX_PER_BUCKET = 5;
export const PUBLISH_DOT_MAX_TOTAL = 20;

export const DRILL_LABEL_FIRST_OFFSET_SEC = 0.36; // expandStartAt(0.12) + 0.36 = +480ms
export const DRILL_LABEL_STAGGER_SEC = 0.07;
export const DRILL_LABEL_IN_SEC = 0.30;
export const DRILL_LEGEND_OFFSET_SEC = 0.58; // expandStartAt(0.12) + 0.58 = +700ms
export const DRILL_LEGEND_IN_SEC = 0.40;
export const DRILL_TITLE_OFFSET_SEC = 0.70; // expandStartAt(0.12) + 0.70 = +820ms
export const DRILL_TITLE_IN_SEC = 0.16;

// 棒 E2 呈现阈值与标签预算常量（仅作用于投影后呈现，不改数据口径与领飞运动学）
export const DRILL_LABEL_BUDGET = Object.freeze({
  wide: 6,
  medium: 4,
  narrow: 2,
  wideMinScale: 0.9,
  mediumMinScale: 0.7,
});
export const DRILL_MICRO_PIN_RADIUS_PX = 4.6;
export const DRILL_VERDICT_SWATCH_W = 18;
export const DRILL_BRACKET_MIN_SPAN_DEG = 4.0;
export const DRILL_MICRO_THRESHOLD_PX = DRILL_MICRO_ARC_PX;

export function formatMappedResidualPercents(weightSum, residualBytes, bucketBytes) {
  const T = Math.max(0, Number(bucketBytes) || 0);
  const W = Math.max(0, Number(weightSum) || 0);
  const R = Math.max(0, Number(residualBytes) || 0);
  if (T <= 0) return { mappedPctText: '0%', residualPctText: '0%' };
  if (R <= 0.5) return { mappedPctText: '100%', residualPctText: '0%' };
  if (W <= 0.5) return { mappedPctText: '0%', residualPctText: '100%' };
  const wPct = (W / T) * 100;
  const rPct = (R / T) * 100;
  if (wPct < 0.01) return { mappedPctText: '<0.01%', residualPctText: '>99.99%' };
  if (wPct < 1) {
    const wFixed = Number(wPct.toFixed(2));
    const rFixed = Number((100 - wFixed).toFixed(2));
    return { mappedPctText: `${wFixed.toFixed(2)}%`, residualPctText: `${rFixed.toFixed(2)}%` };
  }
  if (rPct < 0.01) return { mappedPctText: '>99.99%', residualPctText: '<0.01%' };
  if (rPct < 1) {
    const rFixed = Number(rPct.toFixed(2));
    const wFixed = Number((100 - rFixed).toFixed(2));
    return { mappedPctText: `${wFixed.toFixed(2)}%`, residualPctText: `${rFixed.toFixed(2)}%` };
  }
  const wFixed = Number(wPct.toFixed(1));
  const rFixed = Number((100 - wFixed).toFixed(1));
  return { mappedPctText: `${wFixed.toFixed(1)}%`, residualPctText: `${rFixed.toFixed(1)}%` };
}

/** 按桶内真实卡片与清单状态计算待定/待核对/已保护计数及副行/标题文案（不写死单项例）。 */
export function computeBucketPendingCounts(cards, plan, bucket) {
  const list = Array.isArray(cards) ? cards : [];
  const selectedIds = new Set((plan?.items || []).map((x) => x.objectId));
  const keptIds = new Set(plan?.kept || []);
  const bucketSelected = (plan?.items || []).filter((x) => x.bucket === bucket).length;
  const protectedInBucket = list.filter((c) => c.verdict === 'protected').length;
  const pendingCards = list.filter(
    (c) => c.verdict !== 'protected' && !selectedIds.has(c.objectId) && !keptIds.has(c.objectId),
  );
  const pendingCount = pendingCards.length;
  const pendingReviewCount = pendingCards.filter((c) => c.verdict === 'review').length;
  const pendingSuggestedCount = pendingCards.filter((c) => c.verdict === 'suggested').length;
  const allPendingAreReview = pendingCount > 0 && pendingReviewCount === pendingCount;
  const pendingSummaryText =
    bucketSelected > 0
      ? `${pendingCount} 项待定 · 已选 ${bucketSelected} 项`
      : pendingCount === 0 && protectedInBucket > 0
        ? `${protectedInBucket} 项已保护 · 默认 0 项预选`
        : allPendingAreReview
          ? `${pendingReviewCount} 项待核对 · 默认 0 项预选`
          : `${pendingCount} 项待定 · 默认 0 项预选`;
  return {
    pendingCount,
    pendingReviewCount,
    pendingSuggestedCount,
    protectedInBucket,
    bucketSelected,
    allPendingAreReview,
    pendingSummaryText,
  };
}

function verdictPhraseFor(verdict, bucketId) {
  if (verdict === 'suggested') return VERDICT_PALETTE.suggested.label;
  if (verdict === 'review') return VERDICT_PALETTE.review.label;
  if (verdict === 'protected') {
    return bucketId === 'data' ? VERDICT_PALETTE.protected.label : VERDICT_PALETTE.protected.bucketLabel;
  }
  return '';
}

export function formatBytesShort(bytes) {
  const b = Math.max(0, Number(bytes) || 0);
  const fmt = formatScanTotal(b);
  return `${fmt.num} ${fmt.unit}`;
}

function formatBytesLegendHeader(bytes) {
  const b = Math.max(0, Number(bytes) || 0);
  const fmt = formatScanTotal(b);
  const v = b / fmt.divisor;
  const num = v >= 99.95 ? String(Math.round(v)) : fmt.num;
  return `${num} ${fmt.unit}`;
}

function truncateText(str, maxW, measure, size, weight) {
  const s = String(str || '');
  if (!s) return { text: '', truncated: false };
  if (measure(s, size, weight) <= maxW) return { text: s, truncated: false };
  let lo = 0;
  let hi = s.length;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (measure(`${s.slice(0, mid)}…`, size, weight) <= maxW) lo = mid;
    else hi = mid - 1;
  }
  return { text: lo > 0 ? `${s.slice(0, lo)}…` : '…', truncated: true };
}

function rectsOverlap(a, b, pad = 0) {
  if (!a || !b) return false;
  return (
    a.x < b.x + b.w + pad &&
    a.x + a.w + pad > b.x &&
    a.y < b.y + b.h + pad &&
    a.y + a.h + pad > b.y
  );
}

function rectIntersectsCircle(r, cx, cy, rad) {
  if (!r) return false;
  const nx = Math.max(r.x, Math.min(cx, r.x + r.w));
  const ny = Math.max(r.y, Math.min(cy, r.y + r.h));
  return Math.hypot(nx - cx, ny - cy) < rad;
}

function computeBladeAvoidRect(S, pose) {
  const bl = S?.specC?.blade;
  if (!bl || (bl.alpha ?? 1) <= 0.05) return null;
  const ang = bl.baseAng != null ? bl.baseAng : bl.ang;
  const rIn = bl.baseRIn != null ? bl.baseRIn : bl.rIn;
  const rOut = (bl.baseROut != null ? bl.baseROut : bl.rOut) + 8;
  const half = (bl.baseHalf != null ? bl.baseHalf : bl.half) + 3;
  const sc = pose?.s || 1;
  const cx = pose?.cx ?? CX;
  const cy = pose?.cy ?? DESKTOP_CY;
  const pts = [];
  for (const r of [rIn, rOut]) {
    for (let k = -2; k <= 2; k++) {
      const a = (ang + (half * k) / 2) * D2R;
      pts.push([cx + r * sc * Math.cos(a), cy + r * sc * Math.sin(a)]);
    }
  }
  let minX = Infinity;
  let maxX = -Infinity;
  let minY = Infinity;
  let maxY = -Infinity;
  for (const [px, py] of pts) {
    if (px < minX) minX = px;
    if (px > maxX) maxX = px;
    if (py < minY) minY = py;
    if (py > maxY) maxY = py;
  }
  const pad = 6;
  return { x: minX - pad, y: minY - pad, w: maxX - minX + pad * 2, h: maxY - minY + pad * 2 };
}

function normDeg(deg) {
  return ((deg % 360) + 360) % 360;
}

function angDistDeg(a, b) {
  const d = Math.abs(normDeg(a) - normDeg(b));
  return Math.min(d, 360 - d);
}

function chordDistAtRadius(degA, degB, r) {
  const d = angDistDeg(degA, degB);
  return 2 * r * Math.sin((d * D2R) / 2);
}

function mergeDotGroup(list) {
  const first = list[0].verdict;
  const allSame = list.every((d) => d.verdict === first);
  const totalCount = list.reduce((acc, d) => acc + (d.count || 1), 0);
  const totalWeight = list.reduce((acc, d) => acc + Math.max(1, d.weight || 0), 0);
  // Circular-safe weighted average around first dot angle
  const baseAng = list[0].ang;
  let sumDelta = 0;
  for (const d of list) {
    let delta = ((d.ang - baseAng + 540) % 360) - 180;
    sumDelta += delta * Math.max(1, d.weight || 0);
  }
  const ang = baseAng + sumDelta / Math.max(1, totalWeight);
  const verdict = allSame ? first : 'mixed';
  return {
    bucketId: list[0].bucketId,
    ang,
    verdict,
    weight: list.reduce((acc, d) => acc + (d.weight || 0), 0),
    count: totalCount,
    isMixed: verdict === 'mixed',
  };
}

/**
 * 计算发布态概览环的建议等级点与保护段数据（§3 概览点口径）。
 * - 发布前、finishing 尾段、撤销会话后、切盘后、切版到历史版本、旧回执无 bucketOverview 时一律返回 null（零标记）。
 * - 零预选时只画等级点与保护段，不画计划数字角标；首屏零额外 ai_items IPC 请求。
 */
export function computePublishMarkers({
  receipt,
  isLatest = false,
  view = null,
  finishing = false,
  arcs = [],
  rawCategories = null,
  rawTotalBytes = 0,
  pose = null,
  viewScale = 1,
  publishAge = 0,
  drill = null,
}) {
  if (!receipt || !receipt.publicationId || !isLatest || finishing) return null;
  if (view !== 'summary' && view !== 'drill') return null;
  const overview = receipt.bucketOverview;
  if (!overview || typeof overview !== 'object' || Object.keys(overview).length === 0) return null;
  if (!Array.isArray(arcs) || arcs.length === 0) return null;

  const pPose = pose || { cx: CX, cy: DESKTOP_CY, s: 1 };
  const scale = Math.max(0.25, Number(viewScale) || 1);
  const effS = scale * (pPose.s || 1);
  const minDistCss = Math.max(15 * effS, 12);
  const minDistLogical = minDistCss / effS;
  const age = Math.max(0, Number(publishAge) || 0);

  let dotMasterAlpha = E.outCubic(seg(age, 0, PUBLISH_DOT_IN_SEC));
  if (view === 'drill' && drill) {
    if (drill.projection?.status === 'unattributed') {
      // unattributed 回退保留原分类环，不清空概览发布标记
    } else if (drill.phase === 'leaving') {
      dotMasterAlpha *= E.outCubic(seg(0.35 - (drill.m || 0), 0, 0.35));
    } else {
      dotMasterAlpha *= 1 - seg(drill.clickElapsed || 0, 0, PUBLISH_DOT_OUT_SEC);
    }
  }

  // 1) 先收集所有桶的原始等级点（每桶 <= 5，优先按 shareBytes 比例取 SUB_OV 中角；
  //    进入 drill 后 120..220ms 即使该桶已分裂成 drillSegment，仍凭 rawBounds 保留点位淡出至 +220ms 清空）
  const rawDotList = [];
  for (const b of REAL_BUCKETS) {
    const ov = overview[b.id];
    if (!ov || !Array.isArray(ov.dots) || ov.dots.length === 0) continue;
    const arc = arcs.find((a) => a.bucketId === b.id && !a.drillSegment);
    const rawBounds = findRawBucketBounds(rawCategories, rawTotalBytes, b.id);
    if (!arc && !rawBounds) continue;
    const spanA0 = rawBounds ? rawBounds.a0 : arc.a0;
    const spanA1 = rawBounds ? rawBounds.a1 : arc.a1;
    const span = Math.max(0.1, spanA1 - spanA0);

    // 若调用方传入 > 5 个点，按连续段聚合到 5 个
    let sourceDots = ov.dots;
    if (sourceDots.length > PUBLISH_DOT_MAX_PER_BUCKET) {
      const cap = PUBLISH_DOT_MAX_PER_BUCKET;
      const folded = [];
      for (let j = 0; j < cap; j++) {
        const s0 = Math.floor((j * sourceDots.length) / cap);
        const s1 = Math.floor(((j + 1) * sourceDots.length) / cap);
        if (s1 <= s0) continue;
        const sl = sourceDots.slice(s0, s1);
        const v0 = sl[0]?.verdict || 'review';
        const same = sl.every((x) => (x?.verdict || 'review') === v0);
        folded.push({
          verdict: same ? v0 : 'mixed',
          shareBytes: sl.reduce((acc, x) => acc + Math.max(0, Number(x?.shareBytes) || 0), 0),
          count: sl.reduce((acc, x) => acc + Math.max(1, Number(x?.count) || 1), 0),
        });
      }
      sourceDots = folded;
    }

    const trustedOverview = ov.attributionStatus === ATTRIBUTION_STATUS.TRUSTED;
    const rawWeights = trustedOverview
      ? sourceDots.map((d) => Math.max(0, Number(d?.shareBytes) || 0))
      : sourceDots.map(() => 0);
    const totalW = rawWeights.reduce((acc, w) => acc + w, 0);
    const useUniform = !trustedOverview || totalW <= 0;
    let curA = spanA0;
    const bucketDots = [];
    for (let i = 0; i < sourceDots.length; i++) {
      const w = useUniform ? 1 : rawWeights[i];
      const frac = useUniform ? 1 / sourceDots.length : w / totalW;
      const s0 = curA;
      const s1 = curA + span * frac;
      curA = s1;
      const rawMid = (s0 + s1) / 2;
      const boundA0 = arc ? arc.a0 : spanA0;
      const boundA1 = arc ? arc.a1 : spanA1;
      const safeLo = boundA0 + Math.min(2, (boundA1 - boundA0) * 0.2);
      const safeHi = boundA1 - Math.min(2, (boundA1 - boundA0) * 0.2);
      const ang = Math.max(safeLo, Math.min(safeHi, rawMid));
      const vKey = sourceDots[i]?.verdict;
      const verdict = vKey === 'suggested' || vKey === 'review' || vKey === 'mixed' ? vKey : 'review';
      bucketDots.push({
        bucketId: b.id,
        ang,
        verdict,
        weight: rawWeights[i],
        count: Math.max(1, Number(sourceDots[i]?.count) || 1),
        isMixed: verdict === 'mixed',
      });
    }

    // 桶内间距检查（过密按连续段聚合）
    const compacted = [];
    for (const d of bucketDots) {
      if (compacted.length > 0 && chordDistAtRadius(compacted[compacted.length - 1].ang, d.ang, PUBLISH_DOT_RADIUS) < minDistLogical) {
        compacted[compacted.length - 1] = mergeDotGroup([compacted[compacted.length - 1], d]);
      } else {
        compacted.push(d);
      }
    }
    rawDotList.push(...compacted);
  }

  // 全局间距检查（含跨 0° 边界）与全盘 ≤ 20 上限
  const allDots = rawDotList.slice();
  const compactGlobalPass = () => {
    if (allDots.length <= 1) return false;
    // 找最近的一对（含首尾跨 0°）
    let bestIdx = -1;
    let bestDist = Infinity;
    for (let i = 0; i < allDots.length; i++) {
      const j = (i + 1) % allDots.length;
      const dist = chordDistAtRadius(allDots[i].ang, allDots[j].ang, PUBLISH_DOT_RADIUS);
      if (dist < bestDist) {
        bestDist = dist;
        bestIdx = i;
      }
    }
    if (bestIdx < 0) return false;
    if (bestDist >= minDistLogical && allDots.length <= PUBLISH_DOT_MAX_TOTAL) return false;
    const j = (bestIdx + 1) % allDots.length;
    const merged = mergeDotGroup([allDots[bestIdx], allDots[j]]);
    if (j > bestIdx) {
      allDots.splice(bestIdx, 2, merged);
    } else {
      // wrap-around merge: last + first
      allDots.splice(bestIdx, 1);
      allDots[0] = merged;
    }
    return true;
  };
  let guard = 0;
  while (guard++ < 40 && compactGlobalPass()) {
    // repeat until spacing & global cap satisfied
  }

  // 2) 错峰 60ms 弹簧求值
  const dots = [];
  if (dotMasterAlpha > 0.003) {
    allDots.forEach((d, idx) => {
      const staggerAt = idx * PUBLISH_DOT_STAGGER_SEC;
      const rawPop = age > staggerAt ? spring(age, staggerAt, { freq: 2.2, damp: 7 }) : 0;
      const pop = Math.max(0, rawPop);
      const pal = VERDICT_PALETTE[d.verdict] || VERDICT_PALETTE.mixed;
      const rad = d.ang * D2R;
      const x = pPose.cx + PUBLISH_DOT_RADIUS * (pPose.s || 1) * Math.cos(rad);
      const y = pPose.cy + PUBLISH_DOT_RADIUS * (pPose.s || 1) * Math.sin(rad);
      dots.push({
        index: idx,
        bucketId: d.bucketId,
        ang: d.ang,
        verdict: d.verdict,
        color: pal.rim,
        isMixed: d.isMixed,
        count: d.count,
        staggerAt,
        pop,
        alpha: pop > 0.004 ? dotMasterAlpha : 0,
        r: PUBLISH_DOT_RADIUS,
        x,
        y,
      });
    });
  }

  // 3) 保护段（已保护 = 保护段着色 + 粉红护边 r1+5.5）：
  // 概览态显示于对应桶弧；展开态保留于非展开桶外细环（作上下文标识，不跨桶领飞）
  const protectDelay = Math.min(PUBLISH_PROTECT_DELAY_SEC, allDots.length * PUBLISH_DOT_STAGGER_SEC);
  const protectAlpha = E.outCubic(seg(age, protectDelay, protectDelay + PUBLISH_PROTECT_IN_SEC));
  const protectedSegments = [];
  if (protectAlpha > 0.003) {
    for (const b of REAL_BUCKETS) {
      const ov = overview[b.id];
      if (!ov || !(Number(ov.protected) > 0)) continue;
      if (view === 'drill' && drill && drill.bucket === b.id && (drill.m || 0) > 0.02) continue;
      const arc = arcs.find((a) => a.bucketId === b.id && !a.drillSegment);
      if (!arc) continue;
      const rawBounds = findRawBucketBounds(rawCategories, rawTotalBytes, b.id);
      const bucketBytes = rawBounds?.bytes || arc.bytes || 0;
      const rawSpan = rawBounds ? rawBounds.span : arc.a1 - arc.a0;
      const trustedOverview = ov.attributionStatus === ATTRIBUTION_STATUS.TRUSTED;
      const pBytes = trustedOverview ? Math.max(0, Number(ov.protectedBytes) || 0) : 0;
      const frac = bucketBytes > 0 && pBytes > 0 ? clamp01(pBytes / bucketBytes) : 0.22;
      const arcSpan = Math.max(0.5, arc.a1 - arc.a0);
      const segSpan = Math.min(arcSpan, Math.max(Math.min(arcSpan, 4), rawSpan * frac));
      const inset = Math.min(0.5, segSpan * 0.15);
      const segA0 = arc.a0 + inset;
      const segA1 = Math.min(arc.a1 - inset, arc.a0 + segSpan - inset);
      if (segA1 <= segA0 + 0.1) continue;
      protectedSegments.push({
        bucketId: b.id,
        a0: segA0,
        a1: segA1,
        midAng: (segA0 + segA1) / 2,
        protectedCount: Number(ov.protected) || 0,
        protectedBytes: pBytes,
        alpha: protectAlpha,
        color: VERDICT_PALETTE.protected.rim,
        onGhost: Boolean(arc.ghost || arc.drillGhost),
      });
    }
  }

  return {
    publicationId: receipt.publicationId,
    publishAge: age,
    dotMasterAlpha,
    minDistCss,
    dots,
    protectedSegments,
  };
}

/**
 * 计算展开态完整信息层布局：
 * - 等级描边（brackets）
 * - 顶部标题（intro + pending，+820ms 起）
 * - 右下动态图例（当前展开桶 + 其余桶合计 + 全局四数；窄窗默认折叠可点开，+700ms 起）
 * - 外圈引线与标签（+480ms 首标签，70ms 错峰；基准锚点误差 ≤4px；可点矩形 ≥32×32 CSS px；零交集裁切；长名称可展开）
 */
export function computeDrillOverlay({
  drill,
  receipt,
  plan,
  scanCategories = [],
  arcs = [],
  pose = null,
  metrics = null,
  L = null,
  S = null,
  publishMarkers = null,
}) {
  if (!drill || !receipt) return null;

  const pPose = pose || { cx: CX, cy: DESKTOP_CY, s: 1 };
  const sc = pPose.s || 1;
  const viewScale = Math.max(0.25, Number(metrics?.viewScale) || 1);
  const effS = viewScale * sc;
  const mText = (L && L.measureText) || ((str, sz = 12) => String(str || '').length * sz * 0.72);

  const fullVp = Boolean(metrics?.fullViewportMode);
  const lDx = fullVp ? metrics?.headerLeftDx || 0 : 0;
  const tDy = fullVp ? metrics?.headerTopDy || 0 : 0;
  const padCss = 10;
  const vpLeft = fullVp ? (-metrics.stageX + padCss) / viewScale : padCss;
  const vpRight = fullVp ? (metrics.vpW - metrics.stageX - padCss) / viewScale : 1280 - padCss;
  const vpTop = fullVp ? (metrics.headerTopY - metrics.stageY + 8) / viewScale : padCss;
  const vpBottom = fullVp ? (metrics.vpH - metrics.stageY - padCss) / viewScale : 800 - padCss;
  const safeLeft = Math.max(vpLeft, 14);
  const safeRight = Math.min(vpRight, 1266);
  const safeTop = Math.max(vpTop, 14);
  const safeBottom = Math.min(vpBottom, 788);

  const leaving = drill.phase === 'leaving';
  const expandStart = drill.expandStartAt != null ? drill.expandStartAt : 0.12;
  const elapsed = Math.max(0, Number(drill.clickElapsed) || 0);
  const leaveFade = E.outCubic(seg(drill.progress || 0, 0.72, 1.0));

  const bucketMeta = REAL_BUCKETS.find((b) => b.id === drill.bucket) || REAL_BUCKETS[4];
  const bucketLabel = bucketMeta.label;
  const cards = Array.isArray(drill.cards) ? drill.cards : [];
  const cardsById = new Map(cards.map((c) => [c.objectId, c]));
  const bucketCounts = computeBucketPendingCounts(cards, plan, drill.bucket);
  const pendingCount = bucketCounts.pendingCount;

  // ---- 1) 顶部标题（intro 0..+820ms，pending +820ms 起）
  const tPendingStart = expandStart + DRILL_TITLE_OFFSET_SEC; // 0.12 + 0.70 = 0.82s
  const introText = `下钻 · ${bucketLabel} ${formatBytesLegendHeader(drill.bucketBytes)}`;
  const pendingText = !drill.dataReady ? '' : bucketCounts.pendingSummaryText;

  const proj = drill.projection;
  const isUnattributed = Boolean(drill.dataReady && proj && proj.status === 'unattributed');

  let introAlpha = 0;
  let pendingAlpha = 0;
  if (isUnattributed) {
    introAlpha = 0;
    pendingAlpha = 0;
  } else if (leaving) {
    pendingAlpha = drill.dataReady ? leaveFade : 0;
  } else {
    introAlpha =
      E.outCubic(seg(elapsed, 0, DRILL_TITLE_IN_SEC)) *
      (drill.dataReady ? 1 - seg(elapsed, tPendingStart - 0.12, tPendingStart) : 1);
    pendingAlpha = drill.dataReady
      ? E.outCubic(seg(elapsed, tPendingStart, tPendingStart + DRILL_TITLE_IN_SEC))
      : 0;
  }

  const titleBaselineY = 68 + tDy;
  const activeTitleText = pendingAlpha >= introAlpha && pendingText ? pendingText : introText;
  const activeTitleW = Math.ceil(mText(activeTitleText, 16.5, 600));
  // 若顶栏左块（品牌+导航+设置）靠近中线，保证标题右移/居中后不与其相交
  const topbarRightX = 468 + lDx;
  const titlebarCtrlLeft =
    fullVp && typeof document !== 'undefined' && document.body?.dataset?.tauri === '1'
      ? (metrics.vpW - 120 - metrics.stageX) / viewScale
      : safeRight;
  let titleCenterX = CX;
  if (titleCenterX - activeTitleW / 2 < topbarRightX + 16) {
    titleCenterX = Math.min(titlebarCtrlLeft - activeTitleW / 2 - 12, topbarRightX + 16 + activeTitleW / 2);
  }
  const titleRect = {
    x: titleCenterX - activeTitleW / 2 - 8,
    y: titleBaselineY - 19,
    w: activeTitleW + 16,
    h: 26,
  };
  const title = {
    introText,
    pendingText,
    pendingCount,
    introAlpha,
    pendingAlpha,
    startAtSec: tPendingStart,
    x: titleCenterX,
    y: titleBaselineY,
    rect: titleRect,
    tDy,
  };

  // ---- 2) 基础静态障碍列表（顶栏、标题、底条、底脚、拨片、圆环/外细环）
  const obstacles = [];
  obstacles.push({ x: 30 + lDx, y: 30 + tDy, w: 444, h: 54 });
  if (L?.pip?.card && (S?.pipA || 0) > 0.01) {
    obstacles.push({
      x: L.pip.card.x - 4 + lDx,
      y: L.pip.card.y - 4 + tDy,
      w: L.pip.card.w + 8,
      h: L.pip.card.h + 8,
    });
  }
  if (L?.warn && S?.rescan && S.rescan.a > 0.01 && S.rescan.line1 && S.rescan.line1.alpha > 0.01) {
    obstacles.push({
      x: L.warn.x - 10 + lDx,
      y: L.warn.line1Y - 18 + tDy,
      w: 288,
      h: 36,
    });
  }
  if (introAlpha > 0.01 || pendingAlpha > 0.01) {
    obstacles.push({
      x: titleRect.x - 6,
      y: titleRect.y - 4,
      w: titleRect.w + 12,
      h: titleRect.h + 10,
    });
  }
  // 底部 #ai-control 返回/领飞条障碍（与 aiAnalysis.js computePanelLayout 同源公式）
  const barScale = Math.max(0.78, Math.min(1.25, viewScale));
  const isTourItemBar = Boolean(drill.phase === 'active' && drill.tour?.currentObjectId);
  const isActiveIdleBar = Boolean(drill.phase === 'active' && !isTourItemBar && drill.projection?.status === 'ok');
  const barRawH = isTourItemBar ? DRILL_TOUR_BAR_HEIGHT : FIXED_BAR_HEIGHT;
  const barRawW = isTourItemBar ? DRILL_TOUR_BAR_WIDTH : isActiveIdleBar ? DRILL_ACTIVE_IDLE_BAR_WIDTH : 310;
  const barRenderedH = barRawH * barScale;
  const barVpTop = metrics
    ? Math.min(metrics.stageY + FIXED_BAR_LOGICAL_TOP * viewScale, metrics.vpH - barRenderedH - 8)
    : FIXED_BAR_LOGICAL_TOP;
  const barTopLog = metrics ? (barVpTop - metrics.stageY) / viewScale : FIXED_BAR_LOGICAL_TOP;
  const barHLog = barRenderedH / viewScale;
  const barWLog = Math.max(250, (barRawW * barScale) / viewScale);
  const barRect = {
    x: CX - barWLog / 2 - 8,
    y: barTopLog - 6,
    w: barWLog + 16,
    h: barHLog + 12,
  };
  obstacles.push(barRect);

  if ((S?.footerA || 0) > 0.01) {
    obstacles.push({ x: 38, y: 744, w: 328, h: 32 });
  }
  const bladeRect = computeBladeAvoidRect(S, pPose);
  if (bladeRect) obstacles.push(bladeRect);

  const ringAvoidR = (RING.ghostOut + 10) * sc;

  // ---- 2.5) 预筛选展开态候选与 6/4/2 标签预算（先算超预算清单，供右下图例统一承载可达入口）
  const hasDrillRing = Boolean(
    drill.dataReady &&
    proj &&
    proj.status === 'ok' &&
    proj.attributionStatus === ATTRIBUTION_STATUS.TRUSTED &&
    (drill.m || 0) > 0.01,
  );
  const labelBudget =
    effS >= DRILL_LABEL_BUDGET.wideMinScale
      ? DRILL_LABEL_BUDGET.wide
      : effS >= DRILL_LABEL_BUDGET.mediumMinScale
        ? DRILL_LABEL_BUDGET.medium
        : DRILL_LABEL_BUDGET.narrow;

  let chosenCandidates = [];
  let budgetOverflow = [];
  const tourQueue = Array.isArray(drill.tour?.queue) ? drill.tour.queue : [];
  const tourOrderById = new Map(tourQueue.map((item, idx) => [String(item.objectId), idx]));

  if (hasDrillRing) {
    const rawCandidates = proj.segments
      .filter((segItem) => segItem.kind !== 'residual')
      .map((segItem) => {
        const arc = arcs.find((a) => a.drillSegment && a.drillKey === segItem.key);
        if (!arc) return null;
        const memberIds = Array.isArray(segItem.memberIds) ? segItem.memberIds : [];
        const focusedObjId = drill.focusedObjectId ? String(drill.focusedObjectId) : null;
        const isMultiAggregate = (segItem.kind === 'tail' || segItem.kind === 'group') && memberIds.length > 1;
        const focused = Boolean(
          (drill.focusedKey && drill.focusedKey === segItem.key) ||
          (focusedObjId && (segItem.objectId === focusedObjId || memberIds.includes(focusedObjId))),
        );
        const card = segItem.objectId ? cardsById.get(segItem.objectId) : null;
        const isMicro = Boolean(segItem.isMicro);
        let fullName = segItem.label;
        let displayBytes = segItem.bytes;
        let origBytes = card ? Number(card.bytes) || segItem.bytes : segItem.bytes;
        let isOwnShare = Boolean(
          card && Number.isFinite(Number(card.bytes)) && Number(card.bytes) > segItem.bytes + 0.5,
        );
        let inGroupIndex = null;
        let inGroupTotal = null;

        if (isMultiAggregate && focused && focusedObjId && memberIds.includes(focusedObjId)) {
          const orderedMembers = memberIds.slice().sort((a, b) => {
            const ia = tourOrderById.has(a) ? tourOrderById.get(a) : Infinity;
            const ib = tourOrderById.has(b) ? tourOrderById.get(b) : Infinity;
            return ia - ib;
          });
          const pos = orderedMembers.indexOf(focusedObjId);
          inGroupTotal = orderedMembers.length;
          inGroupIndex = pos >= 0 ? pos + 1 : 1;
          const focusedCard = cardsById.get(focusedObjId);
          const focusedName = focusedCard?.displayName || focusedObjId;
          fullName = `当前 ${focusedName} · 组内 ${inGroupIndex}/${inGroupTotal}`;
          if (focusedCard && Number.isFinite(Number(focusedCard.shareBytes)) && Number(focusedCard.shareBytes) > 0) {
            displayBytes = Number(focusedCard.shareBytes);
            origBytes = Number(focusedCard.bytes) || displayBytes;
            isOwnShare = Number.isFinite(Number(focusedCard.bytes)) && Number(focusedCard.bytes) > displayBytes + 0.5;
          }
        }

        const pal =
          segItem.verdict && VERDICT_PALETTE[segItem.verdict]
            ? VERDICT_PALETTE[segItem.verdict]
            : VERDICT_PALETTE.neutral;
        const phrase = verdictPhraseFor(segItem.verdict, drill.bucket);
        const verdictSwatch =
          isMicro && segItem.verdict && VERDICT_PALETTE[segItem.verdict]
            ? {
                color: pal.rim,
                dash: pal.dash ? [...pal.dash] : null,
                style: pal.dash ? 'dashed' : 'solid',
              }
            : null;
        const ownTagText = isOwnShare ? (isMicro ? '本项份额' : '自身占比') : '';
        return {
          drillKey: segItem.key,
          objectId: segItem.objectId || null,
          groupId: segItem.groupId || null,
          memberIds,
          segKind: segItem.kind,
          segIndex: segItem.index,
          fullName,
          bytes: displayBytes,
          segBytes: segItem.bytes,
          origBytes,
          isOwnShare,
          ownTagText,
          verdict: segItem.verdict || null,
          verdictPhrase: phrase,
          verdictSwatch,
          palette: pal,
          midAng: (arc.a0 + arc.a1) / 2,
          rawSpanDeg: Number.isFinite(arc.rawSpanDeg) ? arc.rawSpanDeg : Math.max(0, arc.a1 - arc.a0),
          rEdgeBase: (arc.baseR1 != null ? arc.baseR1 : RING.out) + 7,
          interactive: Boolean(segItem.labelInteractive ?? segItem.interactive),
          isMicro,
          isOuterContext: false,
          focused,
          inGroupIndex,
          inGroupTotal,
        };
      })
      .filter(Boolean);

    if (rawCandidates.length <= labelBudget) {
      chosenCandidates = rawCandidates.slice();
      budgetOverflow = [];
    } else {
      const scored = rawCandidates.map((c) => {
        let tier = 3;
        if (c.focused || (drill.expandedLabelKey && drill.expandedLabelKey === c.drillKey)) tier = 0;
        else if (c.verdict === 'protected') tier = 1;
        else if (c.isMicro || c.segKind === 'tail') tier = 2;
        return { c, tier };
      });
      scored.sort(
        (a, b) =>
          a.tier - b.tier ||
          b.c.segBytes - a.c.segBytes ||
          (a.c.drillKey < b.c.drillKey ? -1 : a.c.drillKey > b.c.drillKey ? 1 : 0),
      );
      chosenCandidates = scored.slice(0, labelBudget).map((x) => x.c);
      chosenCandidates.sort((a, b) => a.segIndex - b.segIndex);
      budgetOverflow = scored.slice(labelBudget).map((x) => x.c);
      budgetOverflow.sort((a, b) => a.segIndex - b.segIndex);
    }

    // 外桶真实保护上下文标识（仅当 s>=0.9 且尚有空余预算槽位时添加，不跨桶领飞、不可点选入本桶）
    if (chosenCandidates.length < labelBudget && effS >= DRILL_LABEL_BUDGET.wideMinScale && publishMarkers?.protectedSegments?.length) {
      const outerProt = publishMarkers.protectedSegments.find((ps) => ps.bucketId !== drill.bucket);
      if (outerProt) {
        const outerBm = REAL_BUCKETS.find((b) => b.id === outerProt.bucketId);
        const outerLabel = outerProt.bucketId === 'data' ? '个人数据保护' : `${outerBm?.label || outerProt.bucketId}已保护`;
        chosenCandidates.push({
          drillKey: `drill:outer-protect:${outerProt.bucketId}`,
          objectId: null,
          groupId: null,
          memberIds: [],
          segKind: 'outerProtected',
          segIndex: 999,
          fullName: outerLabel,
          bytes: outerProt.protectedBytes,
          segBytes: outerProt.protectedBytes,
          origBytes: outerProt.protectedBytes,
          isOwnShare: false,
          ownTagText: '',
          verdict: 'protected',
          verdictPhrase: `${outerProt.protectedCount} 项已保护`,
          verdictSwatch: null,
          palette: VERDICT_PALETTE.protected,
          midAng: outerProt.midAng,
          rawSpanDeg: Math.max(0, outerProt.a1 - outerProt.a0),
          rEdgeBase: RING.ghostOut + 7,
          interactive: false,
          isMicro: false,
          isOuterContext: true,
          focused: false,
          inGroupIndex: null,
          inGroupTotal: null,
        });
      }
    }
  }

  // ---- 3) 右下动态图例（+700ms 起，三段分开说明 + 同底纹小样 + 超预算列表可达；unattributed 保留原分类环时不叠加）
  const tLegendStart = expandStart + DRILL_LEGEND_OFFSET_SEC; // 0.12 + 0.58 = 0.70s
  const legendAlpha = isUnattributed
    ? 0
    : leaving
      ? leaveFade
      : drill.dataReady
        ? E.outCubic(seg(elapsed, tLegendStart, tLegendStart + DRILL_LEGEND_IN_SEC))
        : 0;

  const nonZeroCats = Array.isArray(scanCategories) ? scanCategories.filter((c) => Number(c?.bytes) > 0) : [];
  const otherBuckets = nonZeroCats
    .filter((c) => c.id !== drill.bucket)
    .map((c) => {
      const bm = REAL_BUCKETS.find((x) => x.id === c.id) || { id: c.id, label: c.id, color: '#8d867a' };
      const hasProtected = Boolean(Number(receipt.bucketOverview?.[c.id]?.protected) > 0);
      return {
        id: c.id,
        label: bm.label,
        bytes: Number(c.bytes) || 0,
        fmt: formatBytesShort(c.bytes),
        color: hasProtected ? VERDICT_PALETTE.protected.rim : bm.color,
        baseColor: bm.color,
        hasProtected,
      };
    });
  const otherTotalBytes = otherBuckets.reduce((acc, x) => acc + x.bytes, 0);
  const sum = receipt.summary || {};
  const globalCounts = {
    suggested: Number(sum.suggested) || 0,
    review: Number(sum.review) || 0,
    protected: Number(sum.protected) || 0,
    insufficient: Number(sum.insufficient) || 0,
  };

  const projTrusted = Boolean(proj && proj.status === 'ok' && proj.attributionStatus === ATTRIBUTION_STATUS.TRUSTED);
  const legendW = projTrusted ? Math.max(0, Number(proj.weightSum) || 0) : 0;
  const legendR = projTrusted && !drill.isBatchLocal ? Math.max(0, Number(proj.residualBytes) || 0) : 0;
  const legendT = Math.max(0, Number(drill.bucketBytes) || 0);
  const hasLegendResidual = Boolean(projTrusted && !drill.isBatchLocal && legendR > 0.5);
  const { mappedPctText, residualPctText } = formatMappedResidualPercents(legendW, legendR, legendT);
  const residualRoundsToTotal =
    hasLegendResidual &&
    (formatBytesShort(legendR) === formatBytesShort(legendT) ||
      formatBytesLegendHeader(legendR) === formatBytesLegendHeader(legendT));
  const residualValueLabel = residualRoundsToTotal
    ? residualPctText
    : `${formatBytesShort(legendR)}（${residualPctText}）`;

  const expandedBucketText = `展开：${bucketLabel} ${formatBytesLegendHeader(legendT)}`;
  const mappedText = drill.isBatchLocal && drill.tour
    ? `第 ${drill.tour.batchIndex + 1}/${drill.tour.batchCount} 批 · 本批 ${formatBytesShort(legendW)}`
    : `本类已映射 ${hasLegendResidual ? formatBytesShort(legendW) : formatBytesLegendHeader(legendW)}（${mappedPctText}）`;
  const residualText = hasLegendResidual ? `本类其余 ${residualValueLabel} · 未归入建议卡` : '';
  const residualSwatch = hasLegendResidual
    ? {
        baseColor: DRILL_RESIDUAL_HATCH.base,
        stripeColor: DRILL_RESIDUAL_HATCH.swatchStripe,
        angleDeg: DRILL_RESIDUAL_HATCH.angleDeg,
      }
    : null;
  const otherHeaderText = `其他分类合计 ${formatBytesLegendHeader(otherTotalBytes)}`;
  const headerText = otherHeaderText;
  const globalLine1 = `建议整理 ${globalCounts.suggested} · 待核对 ${globalCounts.review}`;
  const globalLine2 = `已保护 ${globalCounts.protected} · 依据不足 ${globalCounts.insufficient}`;
  const overflowCount = budgetOverflow.length;
  const overflowText = overflowCount > 0 ? `另有 ${overflowCount} 项折叠 · 查看列表` : '';
  const overflowItems = budgetOverflow.map((c) => ({
    drillKey: c.drillKey,
    objectId: c.objectId,
    groupId: c.groupId,
    memberIds: c.memberIds,
    fullName: c.fullName,
    bytes: c.bytes,
    verdict: c.verdict,
    isMicro: c.isMicro,
  }));

  const minHitLogical = Math.ceil(32 / viewScale);
  const narrowDefault = viewScale < 0.72 || safeRight - (pPose.cx + 256 * sc) < 248;
  const collapsed = drill.legendUserToggled ? Boolean(drill.legendCollapsed) : narrowDefault;

  let legendRect;
  let legendToggleRect;
  let legendOverflowRect = null;
  let legendLayout;

  if (collapsed) {
    const pillText = hasLegendResidual
      ? `图例 · 本类其余 ${residualPctText}`
      : `图例 · 其他分类 ${formatBytesLegendHeader(otherTotalBytes)}`;
    const pillH = Math.max(32, minHitLogical);
    const pillTextW = mText(pillText, 12, 600);
    const pillW = Math.min(
      Math.max(minHitLogical, Math.ceil(pillTextW + 38)),
      Math.max(minHitLogical, Math.floor(safeRight - (barRect.x + barRect.w + 10))),
    );
    const lx = safeRight - pillW;
    const ly = Math.min(safeBottom - pillH, Math.max(safeTop, barTopLog + (barHLog - pillH) / 2));
    legendRect = { x: lx, y: ly, w: pillW, h: pillH };
    legendToggleRect = { ...legendRect };
    legendLayout = {
      collapsed: true,
      narrowDefault,
      pillText,
      headerText,
      otherHeaderText,
      expandedBucketText,
      mappedText,
      residualText,
      hasResidual: hasLegendResidual,
      residualSwatch,
      mappedPctText,
      residualPctText,
      globalLine1,
      globalLine2,
      overflowCount,
      overflowText,
      overflowItems,
      overflowActionRect: null,
      rect: legendRect,
      toggleRect: legendToggleRect,
      padX: 12,
    };
  } else {
    const toggleH = Math.max(26, minHitLogical);
    const toggleLabel = '收起';
    const toggleW = Math.max(minHitLogical, Math.ceil(mText(toggleLabel, 11.5, 600) + 18));
    const padX = 12;
    const padY = 10;
    const rowStep = 17;
    const overflowBtnH = overflowCount > 0 ? Math.max(28, minHitLogical) : 0;
    const maxNameW = otherBuckets.reduce((acc, r) => Math.max(acc, mText(r.label, 11.5, 500)), 48);
    const maxValW = otherBuckets.reduce((acc, r) => Math.max(acc, mText(r.fmt, 11.5, 600)), 52);
    const contentW = Math.max(
      mText(expandedBucketText, 11.5, 700) + toggleW + 12,
      16 + mText(mappedText, 11, 600),
      hasLegendResidual ? 18 + mText(residualText, 10.5, 600) : 0,
      mText(otherHeaderText, 11, 700),
      14 + maxNameW + 16 + maxValW,
      mText(globalLine1, 11, 600),
      mText(globalLine2, 11, 600),
      overflowCount > 0 ? mText(overflowText, 11, 600) + 18 : 0,
    );
    const sideAvailW = Math.floor(safeRight - (barRect.x + barRect.w + 10));
    const maxAllowedW = Math.max(216, sideAvailW >= 216 ? sideAvailW : Math.min(280, Math.floor(safeRight - safeLeft)));
    const cardW = Math.min(maxAllowedW, Math.max(224, Math.ceil(contentW + padX * 2)));
    const headRowH = Math.max(22, toggleH);
    const bucketRowsH = 18 + (hasLegendResidual ? 18 : 0);
    const cardH =
      padY +
      headRowH +
      bucketRowsH +
      8 +
      16 +
      otherBuckets.length * rowStep +
      8 +
      15 +
      15 +
      (overflowCount > 0 ? 6 + overflowBtnH : 0) +
      padY;
    let lx = safeRight - cardW;
    let ly = Math.min(safeBottom - cardH, 774 - cardH);
    if (ly < safeTop) ly = safeTop;
    if (rectsOverlap({ x: lx, y: ly, w: cardW, h: cardH }, barRect, 2)) {
      ly = Math.max(safeTop, Math.min(ly, barRect.y - cardH - 6));
    }
    // 确保不与圆环/外细环相交：向右贴边或微调 y
    if (rectIntersectsCircle({ x: lx, y: ly, w: cardW, h: cardH }, pPose.cx, pPose.cy, ringAvoidR)) {
      const dy = Math.max(0, ly - pPose.cy);
      const minClearX = pPose.cx + Math.sqrt(Math.max(0, ringAvoidR * ringAvoidR - dy * dy)) + 8;
      if (minClearX + cardW <= safeRight + 1) {
        lx = Math.max(lx, minClearX);
      } else {
        ly = Math.min(
          safeBottom - cardH,
          Math.max(
            ly,
            pPose.cy + Math.sqrt(Math.max(0, ringAvoidR * ringAvoidR - Math.pow(Math.max(0, lx - pPose.cx), 2))) + 6,
          ),
        );
      }
    }
    legendRect = { x: lx, y: ly, w: cardW, h: cardH };
    legendToggleRect = {
      x: lx + cardW - padX - toggleW,
      y: ly + padY + (headRowH - toggleH) / 2,
      w: toggleW,
      h: toggleH,
    };
    if (overflowCount > 0) {
      legendOverflowRect = {
        x: lx + padX,
        y: ly + cardH - padY - overflowBtnH,
        w: cardW - padX * 2,
        h: overflowBtnH,
      };
    }
    legendLayout = {
      collapsed: false,
      narrowDefault,
      toggleLabel,
      headerText,
      otherHeaderText,
      expandedBucketText,
      mappedText,
      residualText,
      hasResidual: hasLegendResidual,
      residualSwatch,
      mappedPctText,
      residualPctText,
      globalLine1,
      globalLine2,
      overflowCount,
      overflowText,
      overflowItems,
      overflowActionRect: legendOverflowRect,
      rect: legendRect,
      toggleRect: legendToggleRect,
      padX,
      padY,
      headRowH,
      rowStep,
      overflowBtnH,
    };
  }

  const legend = {
    ...legendLayout,
    alpha: legendAlpha,
    startAtSec: tLegendStart,
    currentBucket: {
      id: drill.bucket,
      label: bucketLabel,
      bytes: drill.bucketBytes,
      fmt: formatBytesShort(drill.bucketBytes),
      color: bucketMeta.color,
    },
    otherBuckets,
    otherTotalBytes,
    globalCounts,
  };
  if (legendAlpha > 0.003 || !leaving) {
    obstacles.push({
      x: legendRect.x - 6,
      y: legendRect.y - 6,
      w: legendRect.w + 12,
      h: legendRect.h + 12,
    });
  }

  // ---- 4) 余量底纹、等级描边（brackets）、微项固定像素标点（microMarkers）与外圈引线标签（labels）
  const brackets = [];
  const microMarkers = [];
  const labels = [];
  let residualTexture = null;
  let expandedCard = null;
  let expandedCloseRect = null;

  if (hasDrillRing) {
    const bracketAlpha = leaving ? leaveFade : E.outCubic(seg(drill.m || 0, 0.2, 0.85));

    // 4a-0) 单段中性暗底细纹余量弧（满覆盖 R=0 时为 null，绝不留空白底纹段）
    const resSeg = proj.segments.find((s) => s.kind === 'residual');
    if (resSeg) {
      const resArc = arcs.find((a) => a.drillSegment && a.segKind === 'residual');
      if (resArc && resArc.a1 - resArc.a0 > 0.05) {
        residualTexture = {
          drillKey: resSeg.key,
          a0: resArc.a0,
          a1: resArc.a1,
          r0: resArc.r0,
          r1: resArc.r1,
          bytes: resSeg.bytes,
          baseColor: DRILL_RESIDUAL_HATCH.base,
          stripeColor: DRILL_RESIDUAL_HATCH.stripe,
          angleDeg: DRILL_RESIDUAL_HATCH.angleDeg,
          spacingPx: DRILL_RESIDUAL_HATCH.spacingPx,
          alpha: clamp01(drill.m || 0),
        };
      }
    }

    // 4a) 为每个带明确 verdict 的标准展开段构建等级描边；微项不在极细弧上强拉描边，改用固定像素标点 + 标签样例
    for (const segItem of proj.segments) {
      if (segItem.kind === 'residual') continue;
      const arc = arcs.find((a) => a.drillSegment && a.drillKey === segItem.key);
      if (!arc) continue;
      const span = Math.max(0, arc.a1 - arc.a0);
      if (segItem.isMicro) {
        const pal =
          segItem.verdict && VERDICT_PALETTE[segItem.verdict]
            ? VERDICT_PALETTE[segItem.verdict]
            : VERDICT_PALETTE.neutral;
        const midAng = (arc.a0 + arc.a1) / 2;
        const pinR = (arc.baseR1 != null ? arc.baseR1 : RING.out) + 6;
        microMarkers.push({
          drillKey: segItem.key,
          objectId: segItem.objectId || null,
          groupId: segItem.groupId || null,
          segKind: segItem.kind,
          midAng,
          rawSpanDeg: Number.isFinite(arc.rawSpanDeg) ? arc.rawSpanDeg : span,
          verdict: segItem.verdict || null,
          color: pal.rim,
          dash: pal.dash ? [...pal.dash] : null,
          pinRadiusPx: DRILL_MICRO_PIN_RADIUS_PX,
          x: pPose.cx + pinR * sc * Math.cos(midAng * D2R),
          y: pPose.cy + pinR * sc * Math.sin(midAng * D2R),
          alpha: bracketAlpha,
        });
        continue;
      }
      if (!segItem.verdict || !VERDICT_PALETTE[segItem.verdict] || span < DRILL_BRACKET_MIN_SPAN_DEG) continue;
      const pal = VERDICT_PALETTE[segItem.verdict];
      const inset = Math.min(1.4, span * 0.2);
      brackets.push({
        drillKey: segItem.key,
        objectId: segItem.objectId || null,
        verdict: segItem.verdict,
        color: pal.rim,
        dash: pal.dash ? [...pal.dash] : null,
        a0: arc.a0 + inset,
        a1: arc.a1 - inset,
        rOffset: 6,
        alpha: bracketAlpha,
      });
    }

    const chosen = chosenCandidates;

    // 4c) 几何布局：按中角分右列 / 左列 / 底部槽，基准锚点对齐 Demo 相对坐标（误差 ≤ 4px），严格避障与 ≥32×32 CSS px
    const rowH = Math.max(32, minHitLogical);
    const minHitW = Math.max(32, minHitLogical);
    const minGap = Math.max(8, Math.ceil(8 / viewScale));
    const rightColX = Math.round(pPose.cx + 268 * sc);
    const leftColX = Math.round(pPose.cx - 268 * sc);
    const maxRightW = Math.max(minHitW, Math.floor(safeRight - rightColX));
    const maxLeftW = Math.max(minHitW, Math.floor(leftColX - safeLeft));
    const bottomSlotY = Math.round(pPose.cy + 246 * sc);
    const canUseBottomSlot =
      effS >= 0.85 &&
      bottomSlotY + rowH + minGap <= barRect.y &&
      bottomSlotY >= pPose.cy + RING.ghostOut * sc + 3;

    const placedRects = [];
    const collidesAny = (r) => {
      if (r.x < safeLeft - 0.5 || r.x + r.w > safeRight + 0.5 || r.y < safeTop - 0.5 || r.y + r.h > safeBottom + 0.5) {
        return true;
      }
      if (rectIntersectsCircle(r, pPose.cx, pPose.cy, (RING.ghostOut + 4) * sc)) return true;
      for (const ob of obstacles) {
        if (rectsOverlap(r, ob, 2)) return true;
      }
      for (const pr of placedRects) {
        if (rectsOverlap(r, pr, minGap)) return true;
      }
      return false;
    };

    const tFirstLabel = expandStart + DRILL_LABEL_FIRST_OFFSET_SEC; // 0.12 + 0.36 = 0.48s

    const sepText = ' · ';
    const sepW = mText(sepText, 11.5, 500);
    const measureAndBuildText = (item, maxW) => {
      const gbStr = item.bytes > 0 ? formatBytesShort(item.bytes) : '';
      const ownTag = item.ownTagText || '';
      const phrase = item.isOuterContext ? '' : item.verdictPhrase;
      const gbW = gbStr ? mText(gbStr, 12, 700) : 0;
      const ownW = ownTag ? mText(ownTag, 10.5, 600) : 0;
      const phraseW = phrase ? mText(phrase, 11, 600) : 0;
      const dotLead = item.verdictSwatch ? DRILL_VERDICT_SWATCH_W + 10 : 15;
      const padH = 16; // 左右内边距
      const fixedW =
        dotLead +
        padH +
        (gbW > 0 ? sepW + gbW : 0) +
        (ownW > 0 ? sepW + ownW : 0) +
        (phraseW > 0 ? sepW + phraseW : 0);
      const availNameW = Math.max(36, maxW - fixedW);
      const nameFit = truncateText(item.fullName, availNameW, mText, 13, 700);
      const nameW = mText(nameFit.text, 13, 700);
      const totalW = Math.min(maxW, Math.max(minHitW, Math.ceil(fixedW + nameW)));
      const labelText = [nameFit.text, gbStr, ownTag, phrase].filter(Boolean).join(' · ');
      const fullLabelText = [item.fullName, gbStr, ownTag, phrase].filter(Boolean).join(' · ');
      return {
        displayName: nameFit.text,
        truncated: nameFit.truncated,
        gbStr,
        ownTag,
        phrase,
        labelText,
        fullLabelText,
        sepW,
        nameW,
        gbW,
        ownW,
        phraseW,
        pillW: totalW,
      };
    };

    // 预分配每条候选的侧别与理想锚点
    let bottomTaken = false;
    const positioned = chosen.map((item, idx) => {
      const midNorm = normDeg(item.midAng);
      const cs = Math.cos(midNorm * D2R);
      const sn = Math.sin(midNorm * D2R);

      let side;
      let idealX;
      let idealY;
      let align;
      let maxW;

      if (!item.isOuterContext && !bottomTaken && canUseBottomSlot && midNorm >= 72 && midNorm <= 122) {
        bottomTaken = true;
        side = 'bottom';
        align = 'center';
        idealX = Math.round(pPose.cx + 302 * sc * cs);
        idealY = bottomSlotY;
        maxW = Math.min(340, Math.floor((safeRight - safeLeft) * 0.45));
      } else if (cs >= 0 && !item.isOuterContext) {
        side = 'right';
        align = 'left';
        idealX = rightColX;
        maxW = maxRightW;
        if (sn < -0.35) idealY = Math.round(pPose.cy - 222 * sc);
        else if (sn >= 0.15 && sn < 0.85) idealY = Math.round(pPose.cy + 44 * sc);
        else idealY = Math.round(pPose.cy + 232 * sc * sn - rowH / 2);
      } else {
        side = 'left';
        align = 'right';
        idealX = leftColX;
        maxW = maxLeftW;
        if (item.isOuterContext && Math.abs(sn) <= 0.78) idealY = Math.round(pPose.cy - 52 * sc);
        else if (sn < -0.2) idealY = Math.round(pPose.cy - 196 * sc);
        else if (sn > 0.2) idealY = Math.round(pPose.cy + 92 * sc);
        else idealY = Math.round(pPose.cy + 232 * sc * sn - rowH / 2);
      }

      return { item, idx, side, align, idealX, idealY, maxW, sn };
    });

    // 同侧同象限若出现多条非外保护标签，按环缘竖向出口 sin(midAng) 从上到下排布，避免相邻引线交叉
    const sameSideOrder = positioned.slice().sort((a, b) => {
      if (a.side !== b.side) return 0;
      if (a.item.isOuterContext !== b.item.isOuterContext) return a.item.isOuterContext ? 1 : -1;
      if (Math.abs(a.idealY - b.idealY) < 2) return a.sn - b.sn;
      return a.idx - b.idx;
    });

    // 先放置低偏移、高确定性的条目，逐条做无交集落位
    const findCollisionFreeRect = (side, align, idealX, idealY, w, h) => {
      const makeRect = (ax, ay) => {
        if (align === 'right') return { x: ax - w, y: ay, w, h, anchorX: ax, anchorY: ay };
        if (align === 'center') return { x: ax - w / 2, y: ay, w, h, anchorX: ax, anchorY: ay };
        return { x: ax, y: ay, w, h, anchorX: ax, anchorY: ay };
      };
      const clampedX =
        align === 'right'
          ? Math.max(safeLeft + w, Math.min(safeRight, idealX))
          : align === 'center'
            ? Math.max(safeLeft + w / 2, Math.min(safeRight - w / 2, idealX))
            : Math.max(safeLeft, Math.min(safeRight - w, idealX));
      const clampedY = Math.max(safeTop, Math.min(safeBottom - h, idealY));

      const first = makeRect(clampedX, clampedY);
      if (!collidesAny(first)) return first;

      // 沿垂直方向（最近优先）搜索零碰撞槽位
      for (let d = 4; d <= 560; d += 4) {
        for (const dir of [1, -1]) {
          const cy = clampedY + dir * d;
          if (cy < safeTop || cy > safeBottom - h) continue;
          const cand = makeRect(clampedX, cy);
          if (!collidesAny(cand)) return cand;
        }
      }
      // 底部槽被占时回退左/右列再搜索一次
      if (side === 'bottom') {
        for (const fallback of [
          { al: 'left', fx: rightColX, fw: Math.min(w, maxRightW) },
          { al: 'right', fx: leftColX, fw: Math.min(w, maxLeftW) },
        ]) {
          for (let d = 0; d <= 520; d += 6) {
            for (const dir of [1, -1]) {
              const cy = Math.max(safeTop, Math.min(safeBottom - h, pPose.cy + dir * d));
              const r =
                fallback.al === 'right'
                  ? { x: fallback.fx - fallback.fw, y: cy, w: fallback.fw, h, anchorX: fallback.fx, anchorY: cy, alignOverride: 'right' }
                  : { x: fallback.fx, y: cy, w: fallback.fw, h, anchorX: fallback.fx, anchorY: cy, alignOverride: 'left' };
              if (!collidesAny(r)) return r;
            }
          }
        }
      }
      return null;
    };

    for (const entry of sameSideOrder) {
      const { item, idx, side, align, idealX, idealY, maxW } = entry;
      const measured = measureAndBuildText(item, maxW);
      let placed = findCollisionFreeRect(side, align, idealX, idealY, measured.pillW, rowH);
      let finalMeasured = measured;
      let finalAlign = placed?.alignOverride || align;
      // 若宽度偏宽导致与右下图例等微擦，再以更紧凑宽度重测一次
      if (!placed && maxW > minHitW + 40) {
        const tighterW = Math.max(minHitW + 24, Math.floor(maxW * 0.78));
        finalMeasured = measureAndBuildText(item, tighterW);
        placed = findCollisionFreeRect(side, align, idealX, idealY, finalMeasured.pillW, rowH);
        finalAlign = placed?.alignOverride || align;
      }
      if (!placed) continue;

      placedRects.push(placed);
      const startAt = tFirstLabel + idx * DRILL_LABEL_STAGGER_SEC;
      const labelAlpha = leaving
        ? leaveFade
        : E.outCubic(seg(elapsed, startAt, startAt + DRILL_LABEL_IN_SEC));
      const p0x = pPose.cx + item.rEdgeBase * sc * Math.cos(item.midAng * D2R);
      const p0y = pPose.cy + item.rEdgeBase * sc * Math.sin(item.midAng * D2R);

      labels.push({
        index: idx,
        drillKey: item.drillKey,
        objectId: item.objectId,
        groupId: item.groupId,
        memberIds: item.memberIds,
        segKind: item.segKind,
        fullName: item.fullName,
        displayName: finalMeasured.displayName,
        truncated: finalMeasured.truncated,
        gbStr: finalMeasured.gbStr,
        ownTag: finalMeasured.ownTag,
        phrase: finalMeasured.phrase,
        labelText: finalMeasured.labelText,
        fullLabelText: finalMeasured.fullLabelText,
        sepW: finalMeasured.sepW,
        nameW: finalMeasured.nameW,
        gbW: finalMeasured.gbW,
        ownW: finalMeasured.ownW,
        phraseW: finalMeasured.phraseW,
        verdict: item.verdict,
        verdictSwatch: item.verdictSwatch,
        palette: item.palette,
        midAng: item.midAng,
        rawSpanDeg: item.rawSpanDeg,
        rEdgeBase: item.rEdgeBase,
        p0: [p0x, p0y],
        align: finalAlign,
        anchorX: placed.anchorX,
        anchorY: placed.anchorY,
        hitRect: { x: placed.x, y: placed.y, w: placed.w, h: placed.h },
        interactive: item.interactive,
        isMicro: item.isMicro,
        isOuterContext: item.isOuterContext,
        focused: item.focused,
        inGroupIndex: item.inGroupIndex,
        inGroupTotal: item.inGroupTotal,
        expanded: Boolean(drill.expandedLabelKey && drill.expandedLabelKey === item.drillKey && finalMeasured.truncated),
        startAtSec: startAt,
        alpha: labelAlpha,
        suppressedByExpanded: false,
      });
    }
    labels.sort((a, b) => a.index - b.index);

    // 4d) 长名称展开卡（仅当用户点击/展开被截断的标签时呈现完整未截断全名，零重叠零裁切）
    if (drill.expandedLabelKey && !leaving) {
      const target = labels.find((lb) => lb.drillKey === drill.expandedLabelKey && lb.truncated && lb.alpha > 0.1);
      if (target) {
        const cardPadX = 12;
        const cardPadY = 10;
        const closeSize = Math.max(26, minHitLogical);
        const colAvailW =
          target.align === 'right'
            ? Math.max(180, leftColX - safeLeft)
            : target.align === 'left'
              ? Math.max(180, safeRight - rightColX)
              : Math.min(340, safeRight - safeLeft - 20);
        const cardW = Math.min(340, Math.max(minHitW + 120, Math.floor(colAvailW)));
        const textMaxW = Math.max(110, cardW - cardPadX * 2 - closeSize - 6);
        const wrapped = wrapTextFallback(target.fullName, textMaxW, mText, 13, 700);
        const metaParts = [target.gbStr, target.ownTag, target.phrase].filter(Boolean);
        const metaText = metaParts.join(' · ');
        const lineH = 18;
        const cardH = Math.max(
          closeSize + cardPadY * 2,
          cardPadY + wrapped.length * lineH + 22 + cardPadY,
        );
        let cx0 =
          target.align === 'right'
            ? target.anchorX - cardW
            : target.align === 'center'
              ? target.anchorX - cardW / 2
              : target.anchorX;
        cx0 = Math.max(safeLeft, Math.min(safeRight - cardW, cx0));
        let cy0 = Math.max(safeTop, Math.min(safeBottom - cardH, target.hitRect.y));

        const cardCollidesStatic = (r) => {
          if (r.x < safeLeft - 0.5 || r.x + r.w > safeRight + 0.5 || r.y < safeTop - 0.5 || r.y + r.h > safeBottom + 0.5) {
            return true;
          }
          if (rectIntersectsCircle(r, pPose.cx, pPose.cy, (RING.ghostOut + 4) * sc)) return true;
          for (const ob of obstacles) {
            if (rectsOverlap(r, ob, 2)) return true;
          }
          return false;
        };

        let cardRect = { x: cx0, y: cy0, w: cardW, h: cardH };
        if (cardCollidesStatic(cardRect)) {
          for (let d = 4; d <= 520; d += 4) {
            let found = false;
            for (const dir of [-1, 1]) {
              const ty = cy0 + dir * d;
              if (ty < safeTop || ty > safeBottom - cardH) continue;
              const cand = { x: cx0, y: ty, w: cardW, h: cardH };
              if (!cardCollidesStatic(cand)) {
                cardRect = cand;
                found = true;
                break;
              }
            }
            if (found) break;
          }
        }
        expandedCloseRect = {
          x: cardRect.x + cardRect.w - cardPadX - closeSize,
          y: cardRect.y + cardPadY,
          w: closeSize,
          h: closeSize,
        };
        expandedCard = {
          drillKey: target.drillKey,
          objectId: target.objectId,
          groupId: target.groupId,
          fullName: target.fullName,
          lines: wrapped,
          metaText,
          palette: target.palette,
          rect: cardRect,
          closeRect: expandedCloseRect,
          padX: cardPadX,
          padY: cardPadY,
          lineH,
          alpha: target.alpha,
        };
        // 隐藏与展开卡冲突的邻近标签，保证严格零交集
        for (const lb of labels) {
          if (lb.drillKey === target.drillKey) continue;
          if (rectsOverlap(lb.hitRect, cardRect, minGap)) {
            lb.suppressedByExpanded = true;
          }
        }
      }
    }
  }

  return {
    bucket: drill.bucket,
    phase: drill.phase,
    projectionStatus: proj?.status || null,
    viewScale,
    labelBudget,
    safeBounds: { left: safeLeft, top: safeTop, right: safeRight, bottom: safeBottom },
    bladeRect,
    barRect,
    ringAvoidR,
    title,
    legend,
    residualTexture,
    brackets,
    microMarkers,
    labels,
    overflowLabels: overflowItems,
    expandedCard,
    expandedCloseRect,
  };
}

function wrapTextFallback(str, maxW, measure, size, weight) {
  const s = String(str || '');
  if (!s) return [''];
  const lines = [];
  let cur = '';
  for (const ch of s) {
    const next = cur + ch;
    if (cur && measure(next, size, weight) > maxW) {
      lines.push(cur);
      cur = ch;
    } else {
      cur = next;
    }
  }
  if (cur) lines.push(cur);
  return lines;
}

// =========================================================================
// 画布绘制函数（与 compute* 共享完全相同的几何对象，按 bucketId / drillKey 查找活弧）
// =========================================================================

/** 绘制发布态概览环的保护段着色/护边与建议等级点（零修改 js/demo/*）。 */
export function paintPublishMarkers(ctx, S) {
  const pm = S?.publishMarkers;
  if (!pm || !S?.poseC || !S?.specC?.arcs) return;
  const det = S.detC != null ? S.detC : 1;
  if (det <= 0.003) return;
  const P = makeProjector(S.poseC);

  // 1) 保护段着色 + 粉红护边（匹配活弧 bucketId，自动跟随悬停浮起与外细环半径）
  for (const segProt of pm.protectedSegments || []) {
    if (segProt.alpha <= 0.003) continue;
    const arc = S.specC.arcs.find((a) => a.bucketId === segProt.bucketId && !a.drillSegment);
    if (!arc) continue;
    const fillCol = mix(arc.color || '#5d5952', segProt.color, 0.25);
    const a = segProt.alpha * det;
    paintBlock(ctx, P, segProt.a0, segProt.a1, arc.r0, arc.r1, fillCol, {
      h: 0,
      rc: 2,
      alpha: a,
      shadow: 0,
    });
    paintRim(ctx, P, segProt.a0, segProt.a1, arc.r1 + 5.5, segProt.color, a, {
      lw: 3,
      glow: 0.35,
    });
  }

  // 2) 建议等级点（r = 142，白底 6.2 + 色芯 4.2；悬停同桶时同步微浮）
  for (const dot of pm.dots || []) {
    if (dot.alpha <= 0.003 || dot.pop <= 0.004) continue;
    const arc = S.specC.arcs.find((a) => a.bucketId === dot.bucketId && !a.drillSegment);
    const hoverLift = arc && arc.baseR0 != null ? Math.max(0, arc.r0 - arc.baseR0) : 0;
    const r = dot.r + hoverLift;
    const pt = P(r * Math.cos(dot.ang * D2R), r * Math.sin(dot.ang * D2R), 0);
    ctx.save();
    ctx.globalAlpha *= clamp01(dot.alpha * det);
    circle(ctx, pt[0], pt[1], 6.2 * dot.pop, '#fffdf9');
    if (dot.isMixed) {
      circle(ctx, pt[0], pt[1], 4.2 * dot.pop, '#f1ede4');
      ring(ctx, pt[0], pt[1], 4.2 * dot.pop, dot.color, 1.8 * Math.min(1, dot.pop));
    } else {
      circle(ctx, pt[0], pt[1], 4.2 * dot.pop, dot.color);
    }
    ctx.restore();
  }
}

function paintResidualSwatch(ctx, x, y, w, h) {
  ctx.save();
  fillRR(ctx, x, y, w, h, 3, DRILL_RESIDUAL_HATCH.base);
  ctx.beginPath();
  if (typeof ctx.roundRect === 'function') ctx.roundRect(x, y, w, h, 3);
  else ctx.rect(x, y, w, h);
  ctx.clip();
  ctx.translate(x + w / 2, y + h / 2);
  ctx.rotate(DRILL_RESIDUAL_HATCH.angleDeg * D2R);
  ctx.beginPath();
  const span = Math.max(w, h) * 1.6;
  for (let sx = -span; sx <= span; sx += 3.6) {
    ctx.moveTo(sx, -span);
    ctx.lineTo(sx, span);
  }
  ctx.strokeStyle = DRILL_RESIDUAL_HATCH.swatchStripe;
  ctx.lineWidth = 1.1;
  ctx.stroke();
  ctx.restore();
  strokeRR(ctx, x + 0.25, y + 0.25, w - 0.5, h - 0.5, 3, DRILL_RESIDUAL_HATCH.border, 0.8);
}

/** 绘制展开态余量底纹、等级描边、微项固定像素标点、外圈引线标签、长名展开卡与右下三段图例。 */
export function paintDrillOverlay(ctx, L, S) {
  const ov = S?.drillOverlay;
  if (!ov || !S?.poseC || !S?.specC?.arcs) return;
  const det = S.detC != null ? S.detC : 1;
  if (det <= 0.003) return;
  const P = makeProjector(S.poseC);
  const accent = S.accent || '#f25408';
  const hoverSectors = S.hoverFx?.sectors || {};
  const mText = (L && L.measureText) || ((str, sz = 11) => String(str || '').length * sz * 0.72);

  // 0) 余量段细纹底纹（单段中性暗底 + 45° 细纹；严格裁切到余量扇区并避让拨片楔形，满覆盖 R=0 时不绘制）
  const rt = ov.residualTexture;
  if (rt && rt.alpha > 0.003) {
    const resArc = S.specC.arcs.find((a) => a.drillSegment && a.segKind === 'residual');
    if (resArc && resArc.a1 - resArc.a0 > 0.05) {
      ctx.save();
      sectorPath(ctx, P, resArc.a0, resArc.a1, resArc.r0, resArc.r1, 0, Math.min(resArc.rc || 0, 1.5));
      ctx.clip();
      const bl = S.specC.blade;
      if (bl && (bl.alpha ?? 1) > 0.003) {
        const bHalf = (bl.half || 15.5) + 0.5;
        const bAng = bl.ang;
        const bLean = bl.lean ?? 0;
        const bZ = bl.z ?? 6;
        const bn = Math.max(3, Math.ceil((bHalf * 2) / 1.5));
        ctx.beginPath();
        ctx.rect(-4000, -4000, 8000, 8000);
        const pm = P((bl.rIn - 2) * Math.cos(bAng * D2R), (bl.rIn - 2) * Math.sin(bAng * D2R), bZ);
        ctx.moveTo(pm[0], pm[1]);
        for (let i = 0; i <= bn; i++) {
          const ang = (bAng + bLean - bHalf + (bHalf * 2 * i) / bn) * D2R;
          const pt = P((bl.rOut + 2) * Math.cos(ang), (bl.rOut + 2) * Math.sin(ang), bZ);
          ctx.lineTo(pt[0], pt[1]);
        }
        ctx.closePath();
        ctx.clip('evenodd');
      }
      const cx = S.poseC.cx;
      const cy = S.poseC.cy;
      const sc = S.poseC.s || 1;
      const rad = (resArc.r1 + 8) * sc;
      const step = DRILL_RESIDUAL_HATCH.spacingPx * sc;
      ctx.globalAlpha *= clamp01(rt.alpha * det);
      ctx.translate(cx, cy);
      ctx.rotate(DRILL_RESIDUAL_HATCH.angleDeg * D2R);
      ctx.beginPath();
      for (let hx = -rad * 1.5; hx <= rad * 1.5; hx += step) {
        ctx.moveTo(hx, -rad * 1.5);
        ctx.lineTo(hx, rad * 1.5);
      }
      ctx.strokeStyle = DRILL_RESIDUAL_HATCH.stripe;
      ctx.lineWidth = DRILL_RESIDUAL_HATCH.lineWidthPx * sc;
      ctx.stroke();
      ctx.restore();
    }
  }

  // 1) 展开段外沿等级描边（按 drillKey 查找活弧，自动跟随 hover 外浮）
  for (const br of ov.brackets || []) {
    if (br.alpha <= 0.003) continue;
    const arc = S.specC.arcs.find((a) => a.drillSegment && a.drillKey === br.drillKey);
    if (!arc) continue;
    const hp = hoverSectors[br.drillKey]?.p || 0;
    const fe = arc.focusExpand || 0;
    const glow = Math.max(0.35, 0.35 + 0.55 * Math.max(fe, hp));
    paintRim(ctx, P, br.a0, br.a1, arc.r1 + br.rOffset, br.color, br.alpha * det, {
      lw: 3 + 1.0 * fe,
      dash: br.dash,
      glow,
    });
  }

  // 1.5) 微项固定像素标点（原中角指示，不扩角、不参与字节/面积统计、不抢邻段命中）
  for (const mk of ov.microMarkers || []) {
    if (mk.alpha <= 0.003) continue;
    const arc = S.specC.arcs.find((a) => a.drillSegment && a.drillKey === mk.drillKey);
    if (!arc) continue;
    const hp = hoverSectors[mk.drillKey]?.p || 0;
    const fe = arc.focusExpand || 0;
    const emph = clamp01(Math.max(fe, hp));
    const rad = mk.midAng * D2R;
    const pIn = P((arc.r0 + 2) * Math.cos(rad), (arc.r0 + 2) * Math.sin(rad), 0);
    const pOut = P((arc.r1 + 5.5) * Math.cos(rad), (arc.r1 + 5.5) * Math.sin(rad), 0);
    const pPin = P((arc.r1 + 6) * Math.cos(rad), (arc.r1 + 6) * Math.sin(rad), 0);
    const sc = P.scale || 1;
    ctx.save();
    ctx.globalAlpha *= clamp01(mk.alpha * det);
    // 细径向定位刻度（白描边托底 + 等级色）
    ctx.beginPath();
    ctx.moveTo(pIn[0], pIn[1]);
    ctx.lineTo(pOut[0], pOut[1]);
    ctx.lineCap = 'round';
    ctx.strokeStyle = 'rgba(255,254,249,0.88)';
    ctx.lineWidth = (3.4 + 0.6 * emph) * sc;
    ctx.stroke();

    ctx.beginPath();
    ctx.moveTo(pIn[0], pIn[1]);
    ctx.lineTo(pOut[0], pOut[1]);
    ctx.strokeStyle = mk.color;
    ctx.lineWidth = (2.0 + 0.5 * emph) * sc;
    if (mk.dash) ctx.setLineDash([4 * sc, 3 * sc]);
    ctx.stroke();
    ctx.setLineDash([]);

    // 外缘固定像素标点（白环 + 等级芯，核对态虚线样式与 Demo 一致）
    const outerR = (mk.pinRadiusPx + 1.0 + 0.8 * emph) * sc;
    const innerR = (mk.pinRadiusPx - 1.1 + 0.5 * emph) * sc;
    if (emph > 0.05) setShadow(ctx, rgba(mk.color, 0.55 * emph), 10 * sc, 0);
    circle(ctx, pPin[0], pPin[1], outerR, '#fffdf9');
    clearShadow(ctx);
    if (mk.dash) {
      circle(ctx, pPin[0], pPin[1], innerR, VERDICT_PALETTE.review.bg);
      ring(ctx, pPin[0], pPin[1], innerR, mk.color, 1.8 * sc);
    } else {
      circle(ctx, pPin[0], pPin[1], innerR, mk.color);
    }
    ctx.restore();
  }

  // 2) 外圈引线 + 标签（非展开态覆盖层下的全部可见标签）
  for (const lb of ov.labels || []) {
    if (lb.alpha <= 0.003 || lb.suppressedByExpanded) continue;
    if (ov.expandedCard && ov.expandedCard.drillKey === lb.drillKey) continue;
    const arc = lb.isOuterContext
      ? null
      : S.specC.arcs.find((a) => a.drillSegment && a.drillKey === lb.drillKey);
    const liveREdge = arc ? arc.r1 + 7 : lb.rEdgeBase;
    const hp = lb.interactive ? hoverSectors[lb.drillKey]?.p || 0 : 0;
    const fe = arc ? (arc.focusExpand || 0) : 0;
    const emph = clamp01(Math.max(fe, hp));
    const p0 = P(liveREdge * Math.cos(lb.midAng * D2R), liveREdge * Math.sin(lb.midAng * D2R), 0);
    const r = lb.hitRect;
    const yMid = r.y + r.h / 2;
    const end =
      lb.align === 'right'
        ? [r.x + r.w + 8, yMid]
        : lb.align === 'center'
          ? [r.x + r.w / 2, r.y - 6]
          : [r.x - 8, yMid];
    const dist = Math.hypot(end[0] - p0[0], end[1] - p0[1]);
    const ctrlD = Math.min(70, dist * 0.55);
    const p1 = [p0[0] + Math.cos(lb.midAng * D2R) * ctrlD, p0[1] + Math.sin(lb.midAng * D2R) * ctrlD];

    // 引线（不作热区）
    ctx.save();
    ctx.globalAlpha *= clamp01(lb.alpha * det);
    ctx.beginPath();
    ctx.moveTo(p0[0], p0[1]);
    ctx.quadraticCurveTo(p1[0], p1[1], end[0], end[1]);
    ctx.lineCap = 'round';
    ctx.strokeStyle = emph > 0.02 ? rgba(accent, 0.32 + 0.56 * emph) : 'rgba(24,24,23,0.24)';
    ctx.lineWidth = 1 + 1.0 * emph;
    ctx.stroke();
    circle(ctx, p0[0], p0[1], 2.4 + 0.7 * emph, emph > 0.02 ? accent : 'rgba(24,24,23,0.48)');
    circle(ctx, end[0], end[1], 2.2, emph > 0.02 ? accent : 'rgba(24,24,23,0.42)');

    // 标签按钮背景（交互态柔和托底，悬停/聚焦清晰反馈）
    const radius = Math.min(12, r.h / 2);
    if (emph > 0.02) {
      setShadow(ctx, `rgba(46,34,16,${(0.11 * emph).toFixed(3)})`, 10 * emph, 3 * emph);
      fillRR(ctx, r.x, r.y, r.w, r.h, radius, SURFACE);
      clearShadow(ctx);
      strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, radius, rgba(accent, 0.25 + 0.45 * emph), 1.15);
    } else if (lb.interactive) {
      fillRR(ctx, r.x, r.y, r.w, r.h, radius, 'rgba(255,254,249,0.72)');
      strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, radius, 'rgba(24,24,23,0.08)', 1);
    } else {
      fillRR(ctx, r.x, r.y, r.w, r.h, radius, lb.isOuterContext ? rgba(VERDICT_PALETTE.protected.bg, 0.85) : 'rgba(255,254,249,0.58)');
      strokeRR(
        ctx,
        r.x + 0.5,
        r.y + 0.5,
        r.w - 1,
        r.h - 1,
        radius,
        lb.isOuterContext ? rgba(VERDICT_PALETTE.protected.rim, 0.35) : 'rgba(24,24,23,0.06)',
        1,
      );
    }

    // 内部排版：等级样例（微项用金色虚线等 Demo 描边样例，其余用色点） + 项目/组名 · 份额 · [本项份额/自身占比] · [等级短语]
    let curX = r.x + 11;
    if (lb.verdictSwatch) {
      ctx.save();
      ctx.beginPath();
      ctx.moveTo(curX - 2, yMid);
      ctx.lineTo(curX - 2 + DRILL_VERDICT_SWATCH_W, yMid);
      ctx.strokeStyle = lb.verdictSwatch.color;
      ctx.lineWidth = 2.6;
      ctx.lineCap = 'round';
      if (lb.verdictSwatch.dash) ctx.setLineDash([4.5, 3.5]);
      ctx.stroke();
      ctx.restore();
      curX += DRILL_VERDICT_SWATCH_W + 6;
    } else {
      circle(ctx, curX, yMid, 3.6, lb.palette.rim);
      curX += 10;
    }
    text(ctx, lb.displayName, curX, yMid, {
      size: 13,
      weight: 700,
      color: emph > 0.02 ? mix(INK, accent, 0.18 * emph) : INK,
      baseline: 'middle',
    });
    curX += lb.nameW;
    const sepW = lb.sepW || 10;
    const drawSep = () => {
      text(ctx, ' · ', curX, yMid, {
        size: 11.5,
        weight: 500,
        color: INK3,
        baseline: 'middle',
      });
      curX += sepW;
    };
    if (lb.gbStr) {
      drawSep();
      text(ctx, lb.gbStr, curX, yMid, {
        size: 12,
        weight: 700,
        color: INK2,
        baseline: 'middle',
      });
      curX += lb.gbW;
    }
    if (lb.ownTag) {
      drawSep();
      text(ctx, lb.ownTag, curX, yMid, {
        size: 10.5,
        weight: 600,
        color: INK3,
        baseline: 'middle',
      });
      curX += lb.ownW;
    }
    if (lb.phrase) {
      drawSep();
      text(ctx, lb.phrase, curX, yMid, {
        size: 11,
        weight: 600,
        color: lb.palette.color,
        baseline: 'middle',
      });
    }
    ctx.restore();
  }

  // 3) 长名称展开卡（完整未截断全名 + 清晰收起钮）
  if (ov.expandedCard && ov.expandedCard.alpha > 0.003) {
    const ec = ov.expandedCard;
    const r = ec.rect;
    const cr = ec.closeRect;
    const arc = S.specC.arcs.find((a) => a.drillSegment && a.drillKey === ec.drillKey);
    const targetLb = (ov.labels || []).find((x) => x.drillKey === ec.drillKey);
    ctx.save();
    ctx.globalAlpha *= clamp01(ec.alpha * det);

    if (targetLb) {
      const liveREdge = arc ? arc.r1 + 7 : targetLb.rEdgeBase;
      const p0 = P(liveREdge * Math.cos(targetLb.midAng * D2R), liveREdge * Math.sin(targetLb.midAng * D2R), 0);
      const end =
        targetLb.align === 'right'
          ? [r.x + r.w + 8, r.y + Math.min(20, r.h / 2)]
          : [r.x - 8, r.y + Math.min(20, r.h / 2)];
      const dist = Math.hypot(end[0] - p0[0], end[1] - p0[1]);
      const ctrlD = Math.min(70, dist * 0.55);
      const p1 = [p0[0] + Math.cos(targetLb.midAng * D2R) * ctrlD, p0[1] + Math.sin(targetLb.midAng * D2R) * ctrlD];
      ctx.beginPath();
      ctx.moveTo(p0[0], p0[1]);
      ctx.quadraticCurveTo(p1[0], p1[1], end[0], end[1]);
      ctx.strokeStyle = rgba(accent, 0.72);
      ctx.lineWidth = 1.8;
      ctx.lineCap = 'round';
      ctx.stroke();
      circle(ctx, p0[0], p0[1], 3, accent);
      circle(ctx, end[0], end[1], 2.5, accent);
    }

    setShadow(ctx, 'rgba(46,34,16,0.16)', 16, 5);
    fillRR(ctx, r.x, r.y, r.w, r.h, 14, SURFACE);
    clearShadow(ctx);
    strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, 14, rgba(accent, 0.5), 1.2);

    let ly = r.y + ec.padY + 9;
    for (const ln of ec.lines) {
      text(ctx, ln, r.x + ec.padX, ly, { size: 13, weight: 700, color: INK, baseline: 'middle' });
      ly += ec.lineH;
    }
    circle(ctx, r.x + ec.padX + 4, ly + 4, 3.6, ec.palette.rim);
    text(ctx, ec.metaText, r.x + ec.padX + 13, ly + 4, {
      size: 11.5,
      weight: 600,
      color: ec.palette.color,
      baseline: 'middle',
    });

    // 关闭钮 ×
    fillRR(ctx, cr.x, cr.y, cr.w, cr.h, 8, 'rgba(24,24,23,0.06)');
    text(ctx, '×', cr.x + cr.w / 2, cr.y + cr.h / 2, {
      size: 15,
      weight: 600,
      color: INK2,
      align: 'center',
      baseline: 'middle',
    });
    ctx.restore();
  }

  // 4) 右下动态图例（支持窄窗折叠与展开）
  const lg = ov.legend;
  if (lg && lg.alpha > 0.003) {
    const r = lg.rect;
    const tr = lg.toggleRect;
    ctx.save();
    ctx.globalAlpha *= clamp01(lg.alpha * det);
    if (lg.collapsed) {
      setShadow(ctx, 'rgba(46,34,16,0.10)', 10, 3);
      fillRR(ctx, r.x, r.y, r.w, r.h, r.h / 2, SURFACE);
      clearShadow(ctx);
      strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, r.h / 2, HAIR, 1);
      const pillFit = truncateText(lg.pillText, Math.max(40, r.w - lg.padX - 24), mText, 12, 600);
      text(ctx, pillFit.text, r.x + lg.padX, r.y + r.h / 2, {
        size: 12,
        weight: 600,
        color: INK2,
        baseline: 'middle',
      });
      text(ctx, '▾', r.x + r.w - 14, r.y + r.h / 2, {
        size: 12,
        weight: 700,
        color: INK3,
        align: 'center',
        baseline: 'middle',
      });
    } else {
      setShadow(ctx, 'rgba(46,34,16,0.11)', 14, 4);
      fillRR(ctx, r.x, r.y, r.w, r.h, 14, 'rgba(255,254,249,0.94)');
      clearShadow(ctx);
      strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, 14, HAIR, 1);

      const x0 = r.x + lg.padX;
      const x1 = r.x + r.w - lg.padX;
      const innerW = Math.max(80, x1 - x0);
      const headCy = r.y + lg.padY + lg.headRowH / 2;
      const headFit = truncateText(lg.expandedBucketText, Math.max(60, tr.x - x0 - 8), mText, 11.5, 700);
      text(ctx, headFit.text, x0, headCy, { size: 11.5, weight: 700, color: INK, baseline: 'middle' });

      // 折叠按钮
      fillRR(ctx, tr.x, tr.y, tr.w, tr.h, Math.min(10, tr.h / 2), 'rgba(24,24,23,0.06)');
      text(ctx, lg.toggleLabel, tr.x + tr.w / 2, tr.y + tr.h / 2, {
        size: 11,
        weight: 600,
        color: INK2,
        align: 'center',
        baseline: 'middle',
      });

      // 第一段：本类已映射 W（pct）
      let y = r.y + lg.padY + lg.headRowH + 9;
      fillRR(ctx, x0, y - 4, 8, 8, 2.2, '#262523');
      const mappedFit = truncateText(lg.mappedText, innerW - 14, mText, 11, 600);
      text(ctx, mappedFit.text, x0 + 13, y, { size: 11, weight: 600, color: INK2, baseline: 'middle' });
      y += 18;

      // 第二段（仅当存在余量 R > 0）：本类其余 R/pct · 未归入建议卡（同底纹纹样小样）
      if (lg.hasResidual && lg.residualText) {
        paintResidualSwatch(ctx, x0 - 1, y - 5, 10, 10);
        const resFit = truncateText(lg.residualText, innerW - 16, mText, 10.5, 600);
        text(ctx, resFit.text, x0 + 13, y, { size: 10.5, weight: 600, color: INK2, baseline: 'middle' });
        y += 18;
      }

      // 分隔线 + 第三段：其他分类合计
      ctx.beginPath();
      ctx.moveTo(x0, y - 5);
      ctx.lineTo(x1, y - 5);
      ctx.strokeStyle = 'rgba(24,24,23,0.08)';
      ctx.lineWidth = 1;
      ctx.stroke();

      y += 4;
      const otherHeadFit = truncateText(lg.otherHeaderText || lg.headerText, innerW, mText, 11, 700);
      text(ctx, otherHeadFit.text, x0, y, { size: 11, weight: 700, color: INK2, baseline: 'middle' });
      y += 16;

      for (const row of lg.otherBuckets) {
        circle(ctx, x0 + 4, y, 3.6, row.color);
        text(ctx, row.label, x0 + 13, y, { size: 11.5, color: INK2, baseline: 'middle' });
        text(ctx, row.fmt, x1, y, { size: 11.5, weight: 600, color: INK2, align: 'right', baseline: 'middle' });
        y += lg.rowStep;
      }

      // 分隔线 + 全局四数（P4 真实发布计数，不复用 Demo 固定 5/1）
      ctx.beginPath();
      ctx.moveTo(x0, y - 5);
      ctx.lineTo(x1, y - 5);
      ctx.strokeStyle = 'rgba(24,24,23,0.08)';
      ctx.lineWidth = 1;
      ctx.stroke();

      y += 4;
      text(ctx, lg.globalLine1, x0, y, { size: 11, weight: 600, color: INK2, baseline: 'middle' });
      y += 15;
      text(ctx, lg.globalLine2, x0, y, { size: 11, weight: 600, color: INK3, baseline: 'middle' });

      // 超预算外圈标签收进图例/列表可达入口
      if (lg.overflowCount > 0 && lg.overflowActionRect) {
        const or = lg.overflowActionRect;
        const ovRadius = Math.min(10, or.h / 2);
        fillRR(ctx, or.x, or.y, or.w, or.h, ovRadius, 'rgba(242,84,8,0.08)');
        strokeRR(ctx, or.x + 0.5, or.y + 0.5, or.w - 1, or.h - 1, ovRadius, 'rgba(242,84,8,0.22)', 1);
        const ovFit = truncateText(lg.overflowText, or.w - 14, mText, 11, 600);
        text(ctx, ovFit.text, or.x + or.w / 2, or.y + or.h / 2, {
          size: 11,
          weight: 600,
          color: VERDICT_PALETTE.suggested.color,
          align: 'center',
          baseline: 'middle',
        });
      }
    }
    ctx.restore();
  }
}

/** 绘制展开态顶部标题（与 paintVoice 同层，随 pinHeader 贴顶对齐）。 */
export function paintDrillTitle(ctx, S) {
  const t = S?.drillOverlay?.title;
  if (!t) return;
  if (t.introAlpha > 0.003 && t.introText) {
    const dy = (1 - t.introAlpha) * 6;
    text(ctx, t.introText, t.x, t.y - t.tDy + dy, {
      size: 16.5,
      weight: 600,
      color: INK2,
      align: 'center',
      alpha: t.introAlpha,
    });
  }
  if (t.pendingAlpha > 0.003 && t.pendingText) {
    const dy = (1 - t.pendingAlpha) * 6;
    text(ctx, t.pendingText, t.x, t.y - t.tDy + dy, {
      size: 16.5,
      weight: 600,
      color: INK,
      align: 'center',
      alpha: t.pendingAlpha,
    });
  }
}
