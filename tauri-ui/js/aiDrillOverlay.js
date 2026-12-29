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
import { makeProjector, paintBlock, paintRim } from './demo/ring.js';
import { DESKTOP_CY, REAL_BUCKETS, formatScanTotal } from './flow.js';
import { findRawBucketBounds } from './aiDrill.js';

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
    if (drill.phase === 'leaving') {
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

    const rawWeights = sourceDots.map((d) => Math.max(0, Number(d?.shareBytes) || 0));
    const totalW = rawWeights.reduce((acc, w) => acc + w, 0);
    const useUniform = totalW <= 0;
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
      const pBytes = Math.max(0, Number(ov.protectedBytes) || 0);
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
  const selectedIds = new Set((plan?.items || []).map((x) => x.objectId));
  const keptIds = new Set(plan?.kept || []);
  const bucketSelected = (plan?.items || []).filter((x) => x.bucket === drill.bucket).length;
  const protectedInBucket = cards.filter((c) => c.verdict === 'protected').length;
  const pendingCount = cards.filter(
    (c) => c.verdict !== 'protected' && !selectedIds.has(c.objectId) && !keptIds.has(c.objectId),
  ).length;

  // ---- 1) 顶部标题（intro 0..+820ms，pending +820ms 起）
  const tPendingStart = expandStart + DRILL_TITLE_OFFSET_SEC; // 0.12 + 0.70 = 0.82s
  const introText = `下钻 · ${bucketLabel} ${formatBytesLegendHeader(drill.bucketBytes)}`;
  const pendingText = !drill.dataReady
    ? ''
    : bucketSelected > 0
      ? `${pendingCount} 项待定 · 已选 ${bucketSelected} 项`
      : pendingCount === 0 && protectedInBucket > 0
        ? `${protectedInBucket} 项已保护 · 默认 0 项预选`
        : `${pendingCount} 项待定 · 默认 0 项预选`;

  let introAlpha = 0;
  let pendingAlpha = 0;
  if (leaving) {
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

  // ---- 3) 右下动态图例（+700ms 起，窄窗自动折叠且可点击展开/收起）
  const tLegendStart = expandStart + DRILL_LEGEND_OFFSET_SEC; // 0.12 + 0.58 = 0.70s
  const legendAlpha = leaving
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

  const minHitLogical = Math.ceil(32 / viewScale);
  const narrowDefault = viewScale < 0.72 || safeRight - (pPose.cx + 256 * sc) < 248;
  const collapsed = drill.legendUserToggled ? Boolean(drill.legendCollapsed) : narrowDefault;

  const headerText = `当前夹 · 其余 ${formatBytesLegendHeader(otherTotalBytes)}`;
  const expandedBucketText = `展开：${bucketLabel} ${formatBytesLegendHeader(drill.bucketBytes)}`;
  const globalLine1 = `建议整理 ${globalCounts.suggested} · 待核对 ${globalCounts.review}`;
  const globalLine2 = `已保护 ${globalCounts.protected} · 依据不足 ${globalCounts.insufficient}`;

  let legendRect;
  let legendToggleRect;
  let legendLayout;

  if (collapsed) {
    const pillText = `图例 · 其余 ${formatBytesLegendHeader(otherTotalBytes)}`;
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
      expandedBucketText,
      globalLine1,
      globalLine2,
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
    const rowStep = 18;
    const maxNameW = otherBuckets.reduce((acc, r) => Math.max(acc, mText(r.label, 11.5, 500)), 48);
    const maxValW = otherBuckets.reduce((acc, r) => Math.max(acc, mText(r.fmt, 11.5, 600)), 52);
    const contentW = Math.max(
      mText(headerText, 11.5, 600) + toggleW + 14,
      mText(expandedBucketText, 11, 500),
      14 + maxNameW + 16 + maxValW,
      mText(globalLine1, 11, 600),
      mText(globalLine2, 11, 600),
    );
    const maxAllowedW = Math.max(196, Math.floor(safeRight - (barRect.x + barRect.w + 10)));
    const cardW = Math.min(maxAllowedW, Math.max(216, Math.ceil(contentW + padX * 2)));
    const headRowH = Math.max(20, toggleH);
    const cardH =
      padY +
      headRowH +
      16 +
      otherBuckets.length * rowStep +
      10 +
      16 +
      16 +
      padY;
    let lx = safeRight - cardW;
    let ly = Math.min(safeBottom - cardH, 774 - cardH);
    if (ly < safeTop) ly = safeTop;
    // 确保不与圆环/外细环或底条相交：向右贴边或微调 y
    if (rectIntersectsCircle({ x: lx, y: ly, w: cardW, h: cardH }, pPose.cx, pPose.cy, ringAvoidR)) {
      const dy = Math.max(0, ly - pPose.cy);
      const minClearX = pPose.cx + Math.sqrt(Math.max(0, ringAvoidR * ringAvoidR - dy * dy)) + 8;
      if (minClearX + cardW <= safeRight + 1) {
        lx = Math.max(lx, minClearX);
      } else {
        ly = Math.min(safeBottom - cardH, Math.max(ly, pPose.cy + Math.sqrt(Math.max(0, ringAvoidR * ringAvoidR - Math.pow(Math.max(0, lx - pPose.cx), 2))) + 6));
      }
    }
    legendRect = { x: lx, y: ly, w: cardW, h: cardH };
    legendToggleRect = {
      x: lx + cardW - padX - toggleW,
      y: ly + padY + (headRowH - toggleH) / 2,
      w: toggleW,
      h: toggleH,
    };
    legendLayout = {
      collapsed: false,
      narrowDefault,
      toggleLabel,
      headerText,
      expandedBucketText,
      globalLine1,
      globalLine2,
      rect: legendRect,
      toggleRect: legendToggleRect,
      padX,
      padY,
      headRowH,
      rowStep,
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

  // ---- 4) 等级描边（brackets）与外圈引线标签（labels）
  const brackets = [];
  const labels = [];
  let expandedCard = null;
  let expandedCloseRect = null;

  const proj = drill.projection;
  const hasDrillRing = Boolean(drill.dataReady && proj && proj.status === 'ok' && (drill.m || 0) > 0.01);

  if (hasDrillRing) {
    // 4a) 为每个带明确 verdict 的展开段构建等级描边（按 drillKey 匹配，不依赖数组下标）
    const bracketAlpha = leaving ? leaveFade : E.outCubic(seg(drill.m || 0, 0.2, 0.85));
    for (const segItem of proj.segments) {
      if (!segItem.verdict || !VERDICT_PALETTE[segItem.verdict]) continue;
      const arc = arcs.find((a) => a.drillSegment && a.drillKey === segItem.key);
      if (!arc) continue;
      const pal = VERDICT_PALETTE[segItem.verdict];
      const span = Math.max(0, arc.a1 - arc.a0);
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

    // 4b) 外圈标签筛选（§3：s>=0.9 -> 6, 0.7<=s<0.9 -> 4, else 2；100 项降级只标首批段 + 聚合段，绝不标 residual）
    const maxLabels = effS >= 0.9 ? 6 : effS >= 0.7 ? 4 : 2;
    const rawCandidates = proj.segments
      .filter((segItem) => segItem.kind !== 'residual')
      .map((segItem) => {
        const arc = arcs.find((a) => a.drillSegment && a.drillKey === segItem.key);
        if (!arc) return null;
        const card = segItem.objectId ? cardsById.get(segItem.objectId) : null;
        const isOwnShare = Boolean(
          card && Number.isFinite(Number(card.bytes)) && Number(card.bytes) > segItem.bytes + 0.5,
        );
        const pal = segItem.verdict && VERDICT_PALETTE[segItem.verdict]
          ? VERDICT_PALETTE[segItem.verdict]
          : VERDICT_PALETTE.neutral;
        const phrase = verdictPhraseFor(segItem.verdict, drill.bucket);
        return {
          drillKey: segItem.key,
          objectId: segItem.objectId || null,
          groupId: segItem.groupId || null,
          memberIds: Array.isArray(segItem.memberIds) ? segItem.memberIds : [],
          segKind: segItem.kind,
          segIndex: segItem.index,
          fullName: segItem.label,
          bytes: segItem.bytes,
          origBytes: card ? Number(card.bytes) || segItem.bytes : segItem.bytes,
          isOwnShare,
          verdict: segItem.verdict || null,
          verdictPhrase: phrase,
          palette: pal,
          midAng: (arc.a0 + arc.a1) / 2,
          rEdgeBase: (arc.baseR1 != null ? arc.baseR1 : RING.out) + 7,
          interactive: Boolean(segItem.interactive),
          isOuterContext: false,
          focused: Boolean(drill.focusedKey && drill.focusedKey === segItem.key),
        };
      })
      .filter(Boolean);

    // 按 §3 优先级选出 <= maxLabels 个本桶候选
    let chosen;
    if (rawCandidates.length <= maxLabels) {
      chosen = rawCandidates.slice();
    } else {
      const scored = rawCandidates.map((c) => {
        let tier = 3;
        if (c.focused || (drill.expandedLabelKey && drill.expandedLabelKey === c.drillKey)) tier = 0;
        else if (c.verdict === 'protected') tier = 1;
        else if (c.segKind === 'tail') tier = 2; // 保证长尾聚合段在降级缩窗时也能被优先标出
        return { c, tier };
      });
      scored.sort(
        (a, b) =>
          a.tier - b.tier ||
          b.c.bytes - a.c.bytes ||
          (a.c.drillKey < b.c.drillKey ? -1 : a.c.drillKey > b.c.drillKey ? 1 : 0),
      );
      chosen = scored.slice(0, maxLabels).map((x) => x.c);
      chosen.sort((a, b) => a.segIndex - b.segIndex);
    }

    // 外桶真实保护上下文标识（仅当 s>=0.9 且尚有空余标签槽位时添加，不跨桶领飞、不可点选入本桶）
    if (chosen.length < maxLabels && effS >= 0.9 && publishMarkers?.protectedSegments?.length) {
      const outerProt = publishMarkers.protectedSegments.find((ps) => ps.bucketId !== drill.bucket);
      if (outerProt) {
        const outerBm = REAL_BUCKETS.find((b) => b.id === outerProt.bucketId);
        const outerLabel = outerProt.bucketId === 'data' ? '个人数据保护' : `${outerBm?.label || outerProt.bucketId}已保护`;
        chosen.push({
          drillKey: `drill:outer-protect:${outerProt.bucketId}`,
          objectId: null,
          groupId: null,
          memberIds: [],
          segKind: 'outerProtected',
          segIndex: 999,
          fullName: outerLabel,
          bytes: outerProt.protectedBytes,
          origBytes: outerProt.protectedBytes,
          isOwnShare: false,
          verdict: 'protected',
          verdictPhrase: `${outerProt.protectedCount} 项已保护`,
          palette: VERDICT_PALETTE.protected,
          midAng: outerProt.midAng,
          rEdgeBase: RING.ghostOut + 7,
          interactive: false,
          isOuterContext: true,
          focused: false,
        });
      }
    }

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

    const measureAndBuildText = (item, maxW) => {
      const gbStr = item.bytes > 0 ? formatBytesShort(item.bytes) : '';
      const suffixParts = [];
      if (gbStr) suffixParts.push(gbStr);
      if (item.isOwnShare) suffixParts.push('自身占比');
      if (item.verdictPhrase && !item.isOuterContext) suffixParts.push(item.verdictPhrase);
      const gbW = gbStr ? mText(gbStr, 12, 700) : 0;
      const ownW = item.isOwnShare ? mText('自身占比', 10.5, 600) : 0;
      const phraseW = item.verdictPhrase && !item.isOuterContext ? mText(item.verdictPhrase, 11, 600) : 0;
      const dotLead = 15; // 左侧圆点 + 间距
      const padH = 16; // 左右内边距
      const fixedW =
        dotLead +
        padH +
        (gbW > 0 ? 7 + gbW : 0) +
        (ownW > 0 ? 6 + ownW : 0) +
        (phraseW > 0 ? 7 + phraseW : 0);
      const availNameW = Math.max(36, maxW - fixedW);
      const nameFit = truncateText(item.fullName, availNameW, mText, 13, 700);
      const nameW = mText(nameFit.text, 13, 700);
      const totalW = Math.min(maxW, Math.max(minHitW, Math.ceil(fixedW + nameW)));
      return {
        displayName: nameFit.text,
        truncated: nameFit.truncated,
        gbStr,
        ownTag: item.isOwnShare ? '自身占比' : '',
        phrase: item.isOuterContext ? '' : item.verdictPhrase,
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
        nameW: finalMeasured.nameW,
        gbW: finalMeasured.gbW,
        ownW: finalMeasured.ownW,
        phraseW: finalMeasured.phraseW,
        verdict: item.verdict,
        palette: item.palette,
        midAng: item.midAng,
        rEdgeBase: item.rEdgeBase,
        p0: [p0x, p0y],
        align: finalAlign,
        anchorX: placed.anchorX,
        anchorY: placed.anchorY,
        hitRect: { x: placed.x, y: placed.y, w: placed.w, h: placed.h },
        interactive: item.interactive,
        isOuterContext: item.isOuterContext,
        focused: item.focused,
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
    safeBounds: { left: safeLeft, top: safeTop, right: safeRight, bottom: safeBottom },
    bladeRect,
    barRect,
    ringAvoidR,
    title,
    legend,
    brackets,
    labels,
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

/** 绘制展开态等级描边、外圈引线标签、长名展开卡与右下动态图例。 */
export function paintDrillOverlay(ctx, L, S) {
  const ov = S?.drillOverlay;
  if (!ov || !S?.poseC || !S?.specC?.arcs) return;
  const det = S.detC != null ? S.detC : 1;
  if (det <= 0.003) return;
  const P = makeProjector(S.poseC);
  const accent = S.accent || '#f25408';
  const hoverSectors = S.hoverFx?.sectors || {};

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

    // 内部排版：等级圆点 + 项目/组名 + 容量 + [自身占比] + [等级短语]
    let curX = r.x + 11;
    circle(ctx, curX, yMid, 3.6, lb.palette.rim);
    curX += 10;
    text(ctx, lb.displayName, curX, yMid, {
      size: 13,
      weight: 700,
      color: emph > 0.02 ? mix(INK, accent, 0.18 * emph) : INK,
      baseline: 'middle',
    });
    curX += lb.nameW;
    if (lb.gbStr) {
      curX += 7;
      text(ctx, lb.gbStr, curX, yMid, {
        size: 12,
        weight: 700,
        color: INK2,
        baseline: 'middle',
      });
      curX += lb.gbW;
    }
    if (lb.ownTag) {
      curX += 6;
      text(ctx, lb.ownTag, curX, yMid, {
        size: 10.5,
        weight: 600,
        color: INK3,
        baseline: 'middle',
      });
      curX += lb.ownW;
    }
    if (lb.phrase) {
      curX += 7;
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
      text(ctx, lg.pillText, r.x + lg.padX, r.y + r.h / 2, {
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
      const headCy = r.y + lg.padY + lg.headRowH / 2;
      text(ctx, lg.headerText, x0, headCy, { size: 11.5, weight: 700, color: INK2, baseline: 'middle' });

      // 折叠按钮
      fillRR(ctx, tr.x, tr.y, tr.w, tr.h, Math.min(10, tr.h / 2), 'rgba(24,24,23,0.06)');
      text(ctx, lg.toggleLabel, tr.x + tr.w / 2, tr.y + tr.h / 2, {
        size: 11,
        weight: 600,
        color: INK2,
        align: 'center',
        baseline: 'middle',
      });

      let y = r.y + lg.padY + lg.headRowH + 8;
      text(ctx, lg.expandedBucketText, x0, y, { size: 11, weight: 600, color: INK3, baseline: 'middle' });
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

      y += 5;
      text(ctx, lg.globalLine1, x0, y, { size: 11, weight: 600, color: INK2, baseline: 'middle' });
      y += 16;
      text(ctx, lg.globalLine2, x0, y, { size: 11, weight: 600, color: INK3, baseline: 'middle' });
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
