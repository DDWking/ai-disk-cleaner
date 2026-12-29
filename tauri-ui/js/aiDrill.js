// 真实端展开棒 A：只读份额投影、§3 数据降级与展开几何插值纯模块。
// - 零清单修改、零预选、零 Demo 静态数据依赖、不改动 js/demo/* 与后端计数口径；
// - 守恒不变量：0 <= weightSum <= bucketBytes（缺可靠归属或超额时拒画虚假占比）、
//   weightSum + residualBytes === bucketBytes、渲染段数 <= K <= 12、
//   每个正式对象 objectId 唯一归属一段（零重复、零漏项）。

import { RING, SEAM } from './demo/layout.js';
import { D2R, E, clamp01, lerp, mix, seg, win01 } from './demo/kit.js';
import { formatScanTotal, REAL_BUCKETS } from './flow.js';

export const DRILL_DELAY_SEC = 0.12;
export const DRILL_EXPAND_DUR_SEC = 0.68;
export const DRILL_LEAVE_DUR_SEC = 0.68;
export const DRILL_CENTER_OUT_END_SEC = 0.12;
export const DRILL_CENTER_IN_START_SEC = 0.15;
export const DRILL_CENTER_IN_END_SEC = 0.36;
export const DRILL_OV_LABEL_OUT_SEC = 0.20;

export const DRILL_POP_PEAK_PX = 14;
export const DRILL_POP_DUR_SEC = 0.50;
export const DRILL_POP_FIN_SEC = 0.09;
export const DRILL_POP_FOUT_SEC = 0.32;

export const DRILL_GAP_DEG = 1.1;
export const DRILL_MAX_SEGMENTS = 12;
export const DRILL_BATCH_SIZE = 5;
export const DRILL_MIN_ARC_PX = 32;
// 棒 E2 微项判定阈值：与 §3 独立段最小净弧长 32 CSS px 同源（1280×800 下 θmin ≈ 12.0788°）
export const DRILL_MICRO_ARC_PX = DRILL_MIN_ARC_PX;

export const ATTRIBUTION_STATUS = Object.freeze({
  TRUSTED: 'trusted',
  UNATTRIBUTED: 'unattributed',
});

export const ATTRIBUTION_REASON = Object.freeze({
  MISSING_SHARE: 'missing_share',
  INVALID_SHARE: 'invalid_share',
  ZERO_SHARE: 'zero_share',
  NO_CARDS: 'no_cards',
  OVERFLOW: 'overflow',
});

export function unattributedNoticeText(reason) {
  switch (reason) {
    case ATTRIBUTION_REASON.OVERFLOW:
      return '份额合计超出分类总量，暂不能拆分占比，已保留原分类环';
    case ATTRIBUTION_REASON.ZERO_SHARE:
      return '本类建议项份额均为 0，暂不能拆分占比，已保留原分类环';
    case ATTRIBUTION_REASON.INVALID_SHARE:
      return '份额校验未通过，暂不能拆分占比，已保留原分类环';
    case ATTRIBUTION_REASON.NO_CARDS:
      return '该分类暂无可展开的建议项';
    case ATTRIBUTION_REASON.MISSING_SHARE:
    default:
      return '缺少可信份额，暂不能拆分占比，已保留原分类环';
  }
}

export function unattributedShortStatus(reason) {
  switch (reason) {
    case ATTRIBUTION_REASON.OVERFLOW:
      return '存在目录重叠，暂不能拆占比';
    case ATTRIBUTION_REASON.ZERO_SHARE:
      return '份额全为 0，暂不能拆占比';
    case ATTRIBUTION_REASON.INVALID_SHARE:
      return '份额校验未通过，暂不能拆占比';
    case ATTRIBUTION_REASON.MISSING_SHARE:
    default:
      return '暂不能拆占比，保留原环';
  }
}

export const DRILL_RING = Object.freeze({
  in: RING.in,
  out: RING.out,
  disc: RING.disc,
  ghostIn: RING.ghostIn,
  ghostOut: RING.ghostOut,
});

export const DRILL_ITEM_INK = Object.freeze([
  '#262523',
  '#2e2c29',
  '#383633',
  '#2a2826',
  '#33312e',
]);
export const DRILL_GROUP_INK = '#494640';
export const DRILL_TAIL_INK = '#57534c';
// 棒 E2 余量中性暗底（无等级色相、清晰区隔深墨建议段与浅色外细环）与 45° 细纹底纹参数
export const DRILL_RESIDUAL_INK = '#7c7871';
export const DRILL_RESIDUAL_HATCH = Object.freeze({
  base: DRILL_RESIDUAL_INK,
  stripe: 'rgba(255,254,249,0.17)',
  swatchStripe: 'rgba(255,254,249,0.28)',
  border: 'rgba(24,24,23,0.14)',
  angleDeg: -45,
  spacingPx: 6.5,
  lineWidthPx: 1.2,
});
export const DRILL_GHOST_MIX_COLOR = '#f1ede4';
export const DRILL_GHOST_MIX_RATIO = 0.62;

/** 按真实扫描类别顺序与非零总量计算指定桶的原始（未扣概览缝）角域 [a0, a1]。 */
export function findRawBucketBounds(categories, totalBytes, bucketId) {
  const total = Number(totalBytes) || 0;
  if (!Array.isArray(categories) || total <= 0 || !bucketId) return null;
  const nonZero = categories.filter((c) => Number(c?.bytes) > 0);
  let a = SEAM;
  for (const cat of nonZero) {
    const bytes = Number(cat.bytes) || 0;
    const span = (bytes / total) * 360;
    const a0 = a;
    const a1 = a + span;
    a = a1;
    if (cat.id === bucketId) {
      return { id: cat.id, a0, a1, span, bytes };
    }
  }
  return null;
}

/** 统一加减 360° 选取距离 origA0 最近的 SEAM 起点，保证非首桶展开保序且最小旋转。 */
export function nearestSeamStart(origA0) {
  return SEAM + 360 * Math.round((origA0 - SEAM) / 360);
}

/** 计算展开/收回的缓动因子 m ∈ [0, 1]（对齐 Demo inOutCubic）。 */
export function drillEase(progress) {
  return E.inOutCubic(clamp01(progress));
}

/**
 * 计算展开瞬间的径向外弹偏移 popDrill（px）：
 * - entering：沿用 Demo 14 × win01(t, 0, 0.50, 0.09, 0.32)，以 expandStart = max(点击+120ms, 就绪) 对齐；
 * - leaving：从折返瞬间记录的 pop 值平滑衰减到 0，绝不再次起跳、绝不闪回；
 * - loading / active：0。
 */
export function computeDrillPop(phase, progress, leaveStartProgress = 0, leaveStartPop = 0) {
  if (phase === 'entering') {
    if (progress <= 0) return 0;
    const popAge = progress * DRILL_EXPAND_DUR_SEC + DRILL_DELAY_SEC;
    return DRILL_POP_PEAK_PX * win01(popAge, 0, DRILL_POP_DUR_SEC, DRILL_POP_FIN_SEC, DRILL_POP_FOUT_SEC);
  }
  if (phase === 'leaving') {
    if (leaveStartProgress <= 1e-6 || leaveStartPop <= 1e-6) return 0;
    return leaveStartPop * clamp01(progress / leaveStartProgress);
  }
  return 0;
}

function chunkIntoBatches(entries, batchSize = DRILL_BATCH_SIZE) {
  const batches = [];
  for (let i = 0; i < entries.length; i += batchSize) {
    const slice = entries.slice(i, i + batchSize);
    const bytes = slice.reduce((acc, x) => acc + x.w, 0);
    batches.push({
      batchNum: batches.length + 1,
      entries: slice,
      bytes,
    });
  }
  return batches;
}

function makeUnattributedProjection({
  status = 'unattributed',
  reason = ATTRIBUTION_REASON.MISSING_SHARE,
  bucketBytes,
  weightSum = 0,
  residualBytes = 0,
  thetaMinDeg,
  maxSegments,
  deduped = [],
  batches = [],
}) {
  return {
    status,
    attributionStatus: ATTRIBUTION_STATUS.UNATTRIBUTED,
    attributionReason: reason,
    bucketBytes,
    weightSum,
    residualBytes,
    thetaMinDeg,
    maxSegments,
    itemCount: deduped.length,
    positiveCount: deduped.filter((x) => x.w > 0).length,
    batchCount: batches.length,
    zeroShareIds: deduped.filter((x) => x.w <= 0).map((x) => x.objectId),
    segments: [],
    batches,
  };
}

/**
 * 棒 A / §3 + E1 只读份额投影与降级分段算法：
 * - 以扫描桶总量 T 为唯一总量基线（不用卡片字节和替代 T）；
 * - 严格门禁：仅当后端桶级与项级显式声明 attributionStatus === 'trusted'、全部入卡项具备非负有限 shareBytes、
 *   无重复 ID 冲突且 0 < ΣshareBytes <= T（并与后端权威总量/余量一致）时才按 shareBytes 成段；
 * - 禁止任何用原始 bytes 回退画比例的分支；旧缓存缺 attributionStatus 一律按 unattributed（missing_share）安全回退；
 * - 按净弧长 >= 32 CSS px 门槛 θmin 与上限 K = min(12, floor(360 / θmin)) 选头部，
 *   排布保持输入稳定桶序；长尾/等大按每批 5 项均分到可用槽并合并仍不足门槛的相邻组；
 * - 保证 weightSum + residualBytes === T、segments.length <= K <= 12、每正份额 ID 唯一归属。
 */
export function computeDrillProjection(
  rawItems,
  bucketBytes,
  { viewScale = 1, poseScale = 1, attribution = null } = {},
) {
  const T = Math.max(0, Number(bucketBytes) || 0);
  const s = Math.max(0.25, (Number(viewScale) || 1) * (Number(poseScale) || 1));
  const rm = (RING.in + RING.out) / 2;
  const thetaMinDeg = DRILL_GAP_DEG + (180 * DRILL_MIN_ARC_PX) / (Math.PI * rm * s);
  const rawCap = Math.max(1, Math.min(DRILL_MAX_SEGMENTS, Math.floor(360 / thetaMinDeg)));

  if (!Array.isArray(rawItems) || rawItems.length === 0) {
    return makeUnattributedProjection({
      status: 'empty',
      reason: attribution?.reason || ATTRIBUTION_REASON.NO_CARDS,
      bucketBytes: T,
      weightSum: 0,
      residualBytes: T,
      thetaMinDeg,
      maxSegments: rawCap,
    });
  }

  // 去重并保留稳定输入顺序；严格只消费后端 shareBytes，绝不回退原始 bytes
  const seen = new Map();
  const deduped = [];
  let itemFailureReason = null;
  const noteFailure = (r) => {
    if (!itemFailureReason) itemFailureReason = r;
  };

  for (const item of rawItems) {
    if (!item || !item.objectId) {
      noteFailure(ATTRIBUTION_REASON.MISSING_SHARE);
      continue;
    }
    const id = String(item.objectId);
    const prev = seen.get(id);
    if (prev) {
      if (
        prev.item.attributionStatus !== item.attributionStatus ||
        prev.item.shareBytes !== item.shareBytes
      ) {
        noteFailure(ATTRIBUTION_REASON.INVALID_SHARE);
      }
      continue;
    }
    const itemStatus = item.attributionStatus;
    if (itemStatus !== ATTRIBUTION_STATUS.TRUSTED) {
      noteFailure(
        itemStatus === ATTRIBUTION_STATUS.UNATTRIBUTED
          ? item.attributionReason || ATTRIBUTION_REASON.INVALID_SHARE
          : ATTRIBUTION_REASON.MISSING_SHARE,
      );
    }
    let w = 0;
    if (item.shareBytes === null || item.shareBytes === undefined) {
      noteFailure(ATTRIBUTION_REASON.MISSING_SHARE);
    } else {
      const rawW = Number(item.shareBytes);
      if (!Number.isFinite(rawW) || rawW < 0) {
        noteFailure(ATTRIBUTION_REASON.INVALID_SHARE);
      } else {
        w = rawW;
      }
    }
    const entry = {
      item,
      objectId: id,
      origIndex: deduped.length,
      w,
    };
    seen.set(id, entry);
    deduped.push(entry);
  }

  if (deduped.length === 0) {
    return makeUnattributedProjection({
      status: 'empty',
      reason: attribution?.reason || ATTRIBUTION_REASON.NO_CARDS,
      bucketBytes: T,
      weightSum: 0,
      residualBytes: T,
      thetaMinDeg,
      maxSegments: rawCap,
    });
  }

  const allBatches = chunkIntoBatches(deduped, DRILL_BATCH_SIZE);

  // 1) 后端桶级权威结论门禁（批次/分页共享同一桶级结论）
  if (attribution && attribution.status !== ATTRIBUTION_STATUS.TRUSTED) {
    return makeUnattributedProjection({
      status: 'unattributed',
      reason: attribution.reason || ATTRIBUTION_REASON.MISSING_SHARE,
      bucketBytes: T,
      weightSum: 0,
      residualBytes: 0,
      thetaMinDeg,
      maxSegments: rawCap,
      deduped,
      batches: allBatches,
    });
  }

  // 2) 项级门禁（缺 attributionStatus / unattributed / 缺 shareBytes / 非法负值 / 重复 ID 冲突）
  if (itemFailureReason) {
    return makeUnattributedProjection({
      status: 'unattributed',
      reason: itemFailureReason,
      bucketBytes: T,
      weightSum: 0,
      residualBytes: 0,
      thetaMinDeg,
      maxSegments: rawCap,
      deduped,
      batches: allBatches,
    });
  }

  // 3) 桶总量口径一致性校验（若后端显式下发 bucketBytes）
  if (
    attribution?.bucketBytes != null &&
    (!Number.isFinite(Number(attribution.bucketBytes)) || Math.abs(Number(attribution.bucketBytes) - T) > 0.5)
  ) {
    return makeUnattributedProjection({
      status: 'unattributed',
      reason: ATTRIBUTION_REASON.INVALID_SHARE,
      bucketBytes: T,
      weightSum: 0,
      residualBytes: 0,
      thetaMinDeg,
      maxSegments: rawCap,
      deduped,
      batches: allBatches,
    });
  }

  const weightSum = deduped.reduce((acc, x) => acc + x.w, 0);

  // 4) 超额校验：Σshare > T（含 T===0 且 Σshare>0），绝不画虚假占比，不从字符串猜父子
  if (weightSum > T + 0.5 || (T <= 0 && weightSum > 0)) {
    return makeUnattributedProjection({
      status: 'unattributed',
      reason: ATTRIBUTION_REASON.OVERFLOW,
      bucketBytes: T,
      weightSum,
      residualBytes: 0,
      thetaMinDeg,
      maxSegments: rawCap,
      deduped,
      batches: allBatches,
    });
  }

  // 5) 有卡但份额全为 0 -> unattributed(zero_share)
  if (weightSum <= 0 || T <= 0) {
    return makeUnattributedProjection({
      status: 'unattributed',
      reason: ATTRIBUTION_REASON.ZERO_SHARE,
      bucketBytes: T,
      weightSum: 0,
      residualBytes: 0,
      thetaMinDeg,
      maxSegments: rawCap,
      deduped,
      batches: allBatches,
    });
  }

  const clampedWeightSum = Math.min(T, weightSum);
  const residualBytes = Math.max(0, T - clampedWeightSum);

  // 6) 若后端同时提供权威 shareSumBytes / residualBytes，校验精确一致
  if (
    (attribution?.shareSumBytes != null &&
      (!Number.isFinite(Number(attribution.shareSumBytes)) ||
        Math.abs(Number(attribution.shareSumBytes) - clampedWeightSum) > 0.5)) ||
    (attribution?.residualBytes != null &&
      (!Number.isFinite(Number(attribution.residualBytes)) ||
        Math.abs(Number(attribution.residualBytes) - residualBytes) > 0.5))
  ) {
    return makeUnattributedProjection({
      status: 'unattributed',
      reason: ATTRIBUTION_REASON.INVALID_SHARE,
      bucketBytes: T,
      weightSum: 0,
      residualBytes: 0,
      thetaMinDeg,
      maxSegments: rawCap,
      deduped,
      batches: allBatches,
    });
  }
  const hasResidual = residualBytes > 0.5;
  const effectiveResidual = hasResidual ? residualBytes : 0;
  const effectiveTotal = hasResidual ? clampedWeightSum + effectiveResidual : clampedWeightSum;
  const maxSegments = Math.max(hasResidual ? 2 : 1, rawCap);
  const degOf = (b) => (effectiveTotal > 0 ? (360 * b) / effectiveTotal : 0);

  const positive = deduped.filter((x) => x.w > 0);
  const zeroShareIds = deduped.filter((x) => x.w <= 0).map((x) => x.objectId);

  // 头部按 w 降序、同量按稳定 objectId 升序初筛
  const ranked = [...positive].sort(
    (a, b) =>
      b.w - a.w ||
      (a.objectId < b.objectId ? -1 : a.objectId > b.objectId ? 1 : a.origIndex - b.origIndex),
  );
  const availItemSlots = Math.max(1, maxSegments - (hasResidual ? 1 : 0));
  const eligible = ranked.filter((x) => degOf(x.w) >= thetaMinDeg);
  const head = eligible.slice(0, availItemSlots);
  const headSet = new Set(head.map((x) => x.objectId));
  let rest = positive.filter((x) => !headSet.has(x.objectId));

  // 若存在余项且头部占满槽位，把最小头项退回尾部留出聚合槽
  if (rest.length > 0 && head.length >= availItemSlots && availItemSlots >= 2) {
    const popped = head.pop();
    headSet.delete(popped.objectId);
    rest = positive.filter((x) => !headSet.has(x.objectId));
  }

  // 棒 E2：唯一未达独立弧长门槛的成员绝不降级成「其余 1 项」，保留实名/ID/判定并标记 isMicro（不扩角）
  let singleMicro = null;
  if (rest.length === 1) {
    singleMicro = rest[0];
    rest = [];
  }

  // 独立段（含唯一微项）排布恢复稳定桶序（对齐金标与 §3「排布可按稳定桶序」）
  const standalone = singleMicro ? [...head, singleMicro] : head.slice();
  standalone.sort((a, b) => a.origIndex - b.origIndex);

  const rawSegments = standalone.map((entry) => {
    const isMicro = Boolean(singleMicro && entry.objectId === singleMicro.objectId);
    return {
      kind: 'item',
      key: `drill:item:${entry.objectId}`,
      objectId: entry.objectId,
      groupId: null,
      memberIds: [entry.objectId],
      batchRange: null,
      label: entry.item.displayName || entry.objectId,
      verdict: entry.item.verdict || null,
      bytes: entry.w,
      interactive: true,
      labelInteractive: true,
      isMicro,
      tailViaList: false,
    };
  });

  if (rest.length > 0) {
    if (head.length < 2 && rest.length >= DRILL_BATCH_SIZE) {
      // §3 等大/长尾分组：按稳定顺序每 5 项一批，均分到 min(可用槽数, 批数) 组
      const restBatches = chunkIntoBatches(rest, DRILL_BATCH_SIZE);
      const availGroupSlots = Math.max(1, availItemSlots - head.length);
      const numGroups = Math.min(availGroupSlots, restBatches.length);
      const rawGroups = [];
      for (let j = 0; j < numGroups; j++) {
        const b0 = Math.floor((j * restBatches.length) / numGroups);
        const b1 = Math.floor(((j + 1) * restBatches.length) / numGroups);
        if (b1 <= b0) continue;
        const groupEntries = [];
        let groupBytes = 0;
        for (let bi = b0; bi < b1; bi++) {
          groupEntries.push(...restBatches[bi].entries);
          groupBytes += restBatches[bi].bytes;
        }
        rawGroups.push({
          batchStart: b0 + 1,
          batchEnd: b1,
          entries: groupEntries,
          bytes: groupBytes,
        });
      }

      // 仍不足门槛的相邻组合并
      const merged = [];
      for (const g of rawGroups) {
        if (merged.length > 0 && degOf(merged[merged.length - 1].bytes) < thetaMinDeg) {
          const prev = merged[merged.length - 1];
          prev.batchEnd = g.batchEnd;
          prev.entries.push(...g.entries);
          prev.bytes += g.bytes;
        } else {
          merged.push({ ...g, entries: [...g.entries] });
        }
      }
      if (merged.length > 1 && degOf(merged[merged.length - 1].bytes) < thetaMinDeg) {
        const last = merged.pop();
        const prev = merged[merged.length - 1];
        prev.batchEnd = last.batchEnd;
        prev.entries.push(...last.entries);
        prev.bytes += last.bytes;
      }

      if (merged.length === 1 && degOf(merged[0].bytes) < thetaMinDeg) {
        // 微尾入口（例如 1 巨项 + 99 极小项）：不放大、不强行分 99 份，退回单条微尾段（弧本体不可抢邻段，外置标签可点）
        const g = merged[0];
        rawSegments.push({
          kind: 'tail',
          key: 'drill:tail',
          objectId: null,
          groupId: 'tail',
          memberIds: g.entries.map((x) => x.objectId),
          batchRange: [g.batchStart, g.batchEnd],
          label: `其余 ${g.entries.length} 项`,
          verdict: null,
          bytes: g.bytes,
          interactive: false,
          labelInteractive: true,
          isMicro: true,
          tailViaList: true,
        });
      } else {
        merged.forEach((g, idx) => {
          const rangeText =
            g.batchStart === g.batchEnd ? `第 ${g.batchStart} 批` : `第 ${g.batchStart}–${g.batchEnd} 批`;
          const gDeg = degOf(g.bytes);
          rawSegments.push({
            kind: 'group',
            key: `drill:group:${idx}`,
            objectId: null,
            groupId: `group:${idx}`,
            memberIds: g.entries.map((x) => x.objectId),
            batchRange: [g.batchStart, g.batchEnd],
            label: `${rangeText} · ${g.entries.length} 项`,
            verdict: null,
            bytes: g.bytes,
            interactive: gDeg >= thetaMinDeg,
            labelInteractive: true,
            isMicro: gDeg < thetaMinDeg,
            tailViaList: gDeg < thetaMinDeg,
          });
        });
      }
    } else {
      // 标准头部 + 多成员尾项聚合段（rest.length >= 2，外置标签可点，微弧本体不抢邻段）
      const tailBytes = rest.reduce((acc, x) => acc + x.w, 0);
      const tailDeg = degOf(tailBytes);
      rawSegments.push({
        kind: 'tail',
        key: 'drill:tail',
        objectId: null,
        groupId: 'tail',
        memberIds: rest.map((x) => x.objectId),
        batchRange: null,
        label: `其余 ${rest.length} 项`,
        verdict: null,
        bytes: tailBytes,
        interactive: tailDeg >= thetaMinDeg,
        labelInteractive: true,
        isMicro: tailDeg < thetaMinDeg,
        tailViaList: tailDeg < thetaMinDeg,
      });
    }
  }

  if (hasResidual) {
    rawSegments.push({
      kind: 'residual',
      key: 'drill:residual',
      objectId: null,
      groupId: null,
      memberIds: [],
      batchRange: null,
      label: '本类其余',
      verdict: null,
      bytes: effectiveResidual,
      interactive: false,
      labelInteractive: false,
      isMicro: false,
      tailViaList: false,
    });
  }

  // 归一化累计边界 [p0, p1]，确保总和严格封闭 [0, 1]
  let cum = 0;
  const segments = rawSegments.map((sItem, index) => {
    const p0 = cum / effectiveTotal;
    cum += sItem.bytes;
    const p1 = index === rawSegments.length - 1 ? 1 : cum / effectiveTotal;
    return { ...sItem, index, p0, p1 };
  });

  return {
    status: 'ok',
    attributionStatus: ATTRIBUTION_STATUS.TRUSTED,
    attributionReason: null,
    bucketBytes: T,
    weightSum: clampedWeightSum,
    residualBytes: effectiveResidual,
    thetaMinDeg,
    maxSegments,
    itemCount: deduped.length,
    positiveCount: positive.length,
    batchCount: allBatches.length,
    zeroShareIds,
    segments,
    batches: allBatches,
  };
}

/**
 * 格式化环心展开读数：
 * - 大于等于 100 单位时按整数四舍五入（对齐金标 762 → 723 → 454 → 184 → 145 GB）；
 * - 小于 100 单位保留 1 位小数（对齐真实小盘/测试夹具 0.6 GB / 100.0 MB）。
 */
export function formatDrillCenterBytes(bytes, referenceDivisor = null, referenceUnit = null) {
  const b = Math.max(0, Number(bytes) || 0);
  if (referenceDivisor && referenceUnit && b >= 0.05 * referenceDivisor) {
    const val = b / referenceDivisor;
    return {
      num: val >= 99.95 ? String(Math.round(val)) : val.toFixed(1),
      unit: referenceUnit,
    };
  }
  const fmt = formatScanTotal(b);
  const val = b / fmt.divisor;
  return {
    num: val >= 99.95 ? String(Math.round(val)) : fmt.num,
    unit: fmt.unit,
  };
}

/**
 * 构造展开帧的圆环弧段列表（外细环 ghost 在前，展开项目/组段在后以便上层叠加渲染）。
 * 当 m <= 0 或投影非 'ok' 时返回 null（由调用方保留原概览环，不画部分环或伪段）。
 */
export function buildDrillRenderArcs({
  origArcs,
  rawBounds,
  projection,
  bucket,
  m,
  popDrill = 0,
  rIn = RING.in,
  rOut = RING.out,
  effectiveScale = 1,
  measureText = null,
  focusedKey = null,
}) {
  if (
    !(m > 0) ||
    !rawBounds ||
    !projection ||
    projection.status !== 'ok' ||
    projection.attributionStatus !== ATTRIBUTION_STATUS.TRUSTED ||
    !projection.segments.length
  ) {
    return null;
  }

  const ratioIn = RING.ghostIn / RING.in;
  const ratioOut = RING.ghostOut / RING.out;
  const ghostTargetIn = rIn === RING.in ? RING.ghostIn : rIn * ratioIn;
  const ghostTargetOut = rOut === RING.out ? RING.ghostOut : rOut * ratioOut;
  const ghostR0 = lerp(rIn, ghostTargetIn, m);
  const ghostR1 = lerp(rOut, ghostTargetOut, m);

  const origBucketArc = Array.isArray(origArcs) ? origArcs.find((a) => a.bucketId === bucket) : null;
  const meta = REAL_BUCKETS.find((b) => b.id === bucket) || REAL_BUCKETS[4];
  const bucketColor = origBucketArc?.color || meta.color;

  // 1) 其余非展开桶退居外细环（维持原始角域，原展开桶方位留空）
  const ghostArcs = [];
  if (Array.isArray(origArcs)) {
    for (const arc of origArcs) {
      if (arc.bucketId === bucket) continue;
      ghostArcs.push({
        ...arc,
        r0: ghostR0,
        r1: ghostR1,
        baseR0: ghostR0,
        baseR1: ghostR1,
        color: mix(arc.color, DRILL_GHOST_MIX_COLOR, DRILL_GHOST_MIX_RATIO * m),
        rc: lerp(arc.rc ?? 3, 2, m),
        valA: (arc.valA ?? 1) * (1 - seg(m, 0, 0.5)),
        ghost: m > 0.02,
        cat: m > 0.02 ? null : arc.cat,
        hover: 0,
        drillGhost: true,
        drillSegment: false,
      });
    }
  }

  // 2) 展开桶的项目/组/尾项/余量段（非首桶统一 ±360° 选最近 SEAM 起点保序）
  const targetStart = nearestSeamStart(rawBounds.a0);
  const curStart = lerp(rawBounds.a0, targetStart, m);
  const curTotalSpan = lerp(rawBounds.span, 360, m);
  const segCount = projection.segments.length;
  const baseG = segCount > 1 ? DRILL_GAP_DEG * Math.min(1, m * 1.5) : 0;
  const rm = (rIn + rOut) / 2;
  const fmt = formatScanTotal(projection.bucketBytes);
  const minPadLogical = 8 / Math.max(0.25, effectiveScale);

  const itemArcs = projection.segments.map((segItem) => {
    const rawA0 = curStart + curTotalSpan * segItem.p0;
    const rawA1 = curStart + curTotalSpan * segItem.p1;
    const rawSpan = rawA1 - rawA0;
    const effGap = segCount > 1 ? Math.min(baseG, rawSpan * 0.25) : 0;
    const a0 = rawA0 + effGap / 2;
    const a1 = Math.max(a0 + 1e-6, rawA1 - effGap / 2);
    const span = a1 - a0;
    const segR0 = rIn + popDrill;
    const segR1 = rOut + popDrill;

    const segInk =
      segItem.kind === 'residual'
        ? DRILL_RESIDUAL_INK
        : segItem.kind === 'tail'
          ? DRILL_TAIL_INK
          : segItem.kind === 'group'
            ? DRILL_GROUP_INK
            : DRILL_ITEM_INK[segItem.index % DRILL_ITEM_INK.length];
    const color = mix(bucketColor, segInk, m);
    const rc =
      segCount === 1 && m >= 0.999
        ? 0
        : Math.min(3, Math.max(0.4, rawSpan * 0.25)) * Math.min(1, m * 1.6);

    const valStr = (segItem.bytes / fmt.divisor).toFixed(1);
    const chordW = 2 * rm * Math.sin((Math.min(span, 180) * D2R) / 2);
    const measuredW = measureText ? measureText(valStr, 12.5, 600) : valStr.length * 8.2;
    const fitsVal = segItem.kind !== 'residual' && span >= 6 && chordW >= measuredW + minPadLogical;

    return {
      a0,
      a1,
      r0: segR0,
      r1: segR1,
      baseR0: segR0,
      baseR1: segR1,
      color,
      rc,
      alpha: 1,
      hover: 0,
      val: fitsVal ? valStr : '',
      valA: fitsVal ? Math.min(1, m * 2) : 0,
      fmtVal: valStr,
      unit: fmt.unit,
      bytes: segItem.bytes,
      sharePct: projection.bucketBytes > 0 ? (segItem.bytes / projection.bucketBytes) * 100 : 0,
      bucketId: bucket,
      cat: null,
      ghost: false,
      drillGhost: false,
      drillSegment: true,
      drillKey: segItem.key,
      segKind: segItem.kind,
      objectId: segItem.objectId,
      groupId: segItem.groupId,
      memberIds: segItem.memberIds,
      batchRange: segItem.batchRange,
      displayName: segItem.label,
      verdict: segItem.verdict,
      interactive: Boolean(segItem.interactive),
      labelInteractive: Boolean(segItem.labelInteractive ?? segItem.interactive),
      isMicro: Boolean(segItem.isMicro),
      rawSpanDeg: rawSpan,
      focused: Boolean(focusedKey && focusedKey === segItem.key),
      // 为棒 B / E2 外圈标签、等级弧与微项标点提供标准挂点
      midAng: (a0 + a1) / 2,
      anchorR: segR1 + 7,
    };
  });

  return [...ghostArcs, ...itemArcs];
}
