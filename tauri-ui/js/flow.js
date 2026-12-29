// 浏览器端时间轴、本地交互状态机与 Tauri 真实扫描视图覆盖层（不改动 js/demo/* 原绘制模块）：
// 1) 普通浏览器降级模式：完全沿用上一棒 replay / hold / interactive，像素与原 demo 100% 一致；
// 2) Tauri 桌面模式：首扫驱动 Logo，收到终态后复用 demo 的舒展曲线进入首页；
//    扫描中按已完成子项累计分类字节长出扇区 + 拨片绕扇区扫动 + #16 右上固定进度气泡（无按钮、短刺尾巴）+ 底部 HTML 固定停止胶囊；
//    停止后拨片停靠 + 静止气泡「我先停啦，还没扫完这份不算数」+「重新扫描」；重扫已扫完盘保留上次完整环面不灰化；
//    完成后用真实五桶/总量/副标题替换圆环，AI 气泡/配置桩保留 #16 固定气泡与 #17 AI 窗内环心百分比。

import { AI_KEY_LEN, DISK, TL } from './demo/data.js';
import { CX, PIP, RING, SEAM, TOPBAR_LEFT_PIP } from './demo/layout.js';
import { BLADE_REST, SRC_END } from './demo/state.js';
import { D2R, clamp01, lerp, mix, seg, smoothstep } from './demo/kit.js';
import { ARC_BOTTOM_RIGHT, ARC_TOP_LEFT, computeSplashFrame, LOGO_GEOMETRY } from './demo/logoSplash.js';
import {
  normalizeScanCancelled,
  normalizeScanComplete,
  normalizeScanEnhanced,
  normalizeScanError,
  normalizeScanEvidenceStatus,
  normalizeScanProgress,
} from './bridge.js';
import {
  computeWarnDetailRect,
  computeWarnRowRect,
  createHoverController,
  hitTestDockedBlade,
  isBladeInteractive,
} from './hover.js';
import { getProviderPreset, normalizeProviderId, resolveEffectiveBaseUrl } from './aiConfigStore.js';

// The demo camera lowers the ring by 8 and overshoots the final radius. The desktop
// scene keeps the scan, ring, pointer targets and bubble anchors on the same axis.
const CY = 400;
export const DESKTOP_CY = CY;

function alignStartupRing(S) {
  const progress = seg(S.t - S.t0, 0, 1);
  S.grow = (1 - Math.cos(Math.PI * progress)) / 2;
  S.rOut = lerp(LOGO_GEOMETRY.ringOuter * DEMO_DEFAULT_VALUES.logoScale, RING.out, S.grow);
  const logoScale = S.rOut / LOGO_GEOMETRY.ringOuter;
  S.rIn = lerp(31.6 * logoScale, RING.in, S.holeM);
  S.discR = lerp(25.5 * logoScale, RING.disc, S.holeM);
  S.specC.disc.r = S.discR;
  S.bladeRIn = S.specC.blade.rIn = lerp(11 * logoScale, S.rOut - 16, S.bladeM);
  S.bladeROut = S.specC.blade.rOut = lerp(101.3 * logoScale, S.rOut + 44, S.bladeM);
}

export const DEMO_DEFAULT_VALUES = Object.freeze({
  initialHold: 0.16,
  sweepDuration: 2,
  sweepGamma: 0.74,
  logoScale: 1.25,
  backdrop: 'ceramic',
  accent: '#f25408',
  brandName: '大扫货',
  splashCaption: true,
  showCursor: true,
  bladeHalf: 9,
  breath: 1,
  voice: true,
});

// 相对 t0 的关键锚点（均落在对应气泡 alpha=1、位置平滑 taps 已收敛的稳定区）
export const ANCHORS = Object.freeze({
  home: 1.35, // t=3.51s：wake 完成、标签/芯片/品牌齐、未配置提醒气泡完整展开、演示光标尚未入场(1.45)
  configModel: 9.75,
  configKey: 10.6,
  configNeutral: 9.2,
  ready: 13.25,
  confirming: 14.4,
  paused: 18.35,
  incomplete: 21.6,
  published: 23.75,
});

// 与 demo data.js CATS_C 配色及顺序完全一致（paintOverviewLabels 通过 cat id 查中文名）
export const REAL_BUCKETS = Object.freeze([
  { id: 'cache', label: '缓存与残留', color: '#8d867a' },
  { id: 'app', label: '应用与游戏', color: '#1f1e1d' },
  { id: 'sys', label: '系统', color: '#3b3936' },
  { id: 'data', label: '个人数据', color: '#5d5952' },
  { id: 'other', label: '其他', color: '#b4aea2' },
]);

// 覆盖左置另一盘芯片（与 layout.js TOPBAR_LEFT_PIP.card 对齐，含完整小圆环与文字）
export const PIP_HIT_RECT = Object.freeze({
  x: TOPBAR_LEFT_PIP.card.x,
  y: TOPBAR_LEFT_PIP.card.y,
  w: TOPBAR_LEFT_PIP.card.w,
  h: TOPBAR_LEFT_PIP.card.h,
});

const GIB = 1073741824;
const MIB = 1048576;
const KIB = 1024;
const INK = '#181817';

const inRect = (x, y, r, pad = 0) =>
  !!r && x >= r.x - pad && x <= r.x + r.w + pad && y >= r.y - pad && y <= r.y + r.h + pad;

// 顶栏贴边命中辅助：左置顶栏跟随 leftDx/topDy，旧版右置 demo 跟随 rightDx/topDy。
const inChromeRect = (x, y, r, pad = 0, chromeOffset = null, side = 'left') => {
  if (!r) return false;
  const dx = chromeOffset ? (side === 'left' ? chromeOffset.leftDx || 0 : chromeOffset.rightDx || 0) : 0;
  const dy = chromeOffset ? chromeOffset.topDy || 0 : 0;
  return inRect(x - dx, y - dy, r, pad);
};

const navSideOf = (L) => (L && L.topbarLeft ? 'left' : 'right');
const pipHitRectOf = (L) => (L && L.pipRect) || PIP_HIT_RECT;
const inNavHit = (x, y, L, n, chromeOffset = null) => {
  if (!n) return false;
  const side = navSideOf(L);
  if (L && typeof L.navHitRect === 'function') {
    return inChromeRect(x, y, L.navHitRect(n), 0, chromeOffset, side);
  }
  return inChromeRect(x, y, { x: n.x, y: n.y - 14, w: n.w, h: n.h + 24 }, 4, chromeOffset, side);
};

export function fmtInt(n) {
  return String(Math.max(0, Math.round(Number(n) || 0))).replace(/\B(?=(\d{3})+(?!\d))/g, ',');
}

export function normRoot(p) {
  return String(p || '')
    .trim()
    .replace(/\//g, '\\')
    .replace(/\\+$/, '')
    .toUpperCase();
}

/**
 * 字节口径格式化：
 * - >= 0.05 GiB（约 51.2 MiB）使用 GB 保留 1 位小数（对齐 demo 1 位小数风格）；
 * - 较小测试目录在 50 KiB ~ 51.2 MiB 用 MB 保留 1 位小数，更小用 KB，避免显示误导性的 0.0 GB；
 * - 0 字节显示 0.0 GB。
 */
export function formatScanTotal(bytes) {
  const b = Math.max(0, Number(bytes) || 0);
  if (b === 0) return { num: '0.0', unit: 'GB', divisor: GIB };
  if (b >= 0.05 * GIB) return { num: (b / GIB).toFixed(1), unit: 'GB', divisor: GIB };
  if (b >= 0.05 * MIB) return { num: (b / MIB).toFixed(1), unit: 'MB', divisor: MIB };
  return { num: (b / KIB).toFixed(1), unit: 'KB', divisor: KIB };
}

export function formatElapsedSec(elapsedMs) {
  const ms = Math.max(0, Number(elapsedMs) || 0);
  const sec = ms / 1000;
  if (sec < 1) return Math.max(0.01, sec).toFixed(2);
  return sec.toFixed(1);
}

function emptyCategories() {
  return REAL_BUCKETS.map((b) => ({ id: b.id, label: b.label, bytes: 0 }));
}

function normalizeCategories(raw) {
  const map = new Map();
  if (Array.isArray(raw)) {
    for (const item of raw) {
      if (!item || !item.id) continue;
      map.set(String(item.id), Math.max(0, Number(item.bytes) || 0));
    }
  }
  return REAL_BUCKETS.map((b) => ({
    id: b.id,
    label: b.label,
    bytes: map.get(b.id) || 0,
  }));
}

function truncateLabel(str, maxChars = 14) {
  const s = String(str || '').trim();
  if (s.length <= maxChars) return s;
  return `${s.slice(0, maxChars - 1)}…`;
}

export function rootDisplayLabel(root, bridgeState) {
  const nr = normRoot(root);
  const drives = bridgeState && Array.isArray(bridgeState.rawDrives) ? bridgeState.rawDrives : null;
  if (nr && drives) {
    const matched = drives.find((d) => normRoot(d.root) === nr);
    if (matched) return `${matched.letter} ${matched.label || matched.kind || '本地磁盘'}`;
  }
  if (nr) {
    const parts = String(root)
      .trim()
      .replace(/\//g, '\\')
      .replace(/\\+$/, '')
      .split('\\')
      .filter(Boolean);
    if (parts.length > 0) return truncateLabel(parts[parts.length - 1], 14);
  }
  return `${DISK.letter} ${DISK.name}`;
}

export function tailAttach(x, y, w, h, tx, ty) {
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

export function tailBasePts(x, y, w, h, ax, ay) {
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

// 与 demo aiBubble.js #16 保持一致：移动阶段（真实扫描中）进度气泡钉在右上口袋，不跟随拨片绕环
const FIXED_SCAN_ANCHOR = Object.freeze({ x: 900, y: 176 });

/** 当用户已完成 API 配置（已保存且模型非空且有密钥）时，在「开始 AI 分析」与「完成」气泡追加当前模型名小字一行；未配置保持原样。 */
function applyModelBadgeToBubble(S, L, modelBadge) {
  if (!modelBadge || !S || !S.aiBubble || !Array.isArray(S.aiBubble.lines)) return;
  const b = S.aiBubble;
  if (b._modelBadgeApplied === modelBadge) return;
  const mText = (L && L.measureText) || ((s, sz) => s.length * sz * 0.72);

  if (b.kind === 'ready') {
    const needW = Math.ceil(36 + mText(modelBadge, 11.5, 500) + 20);
    if (needW > b.w) {
      b.w = Math.min(needW, 380);
      b.x = Math.min(b.x, 1256 - b.w);
    }
    b.h = 104;
    if (b.lines.length >= 1) {
      b.lines[0].x = b.x + 36;
      b.lines[0].y = b.y + 22;
    }
    if (b.icon) {
      b.icon.x = b.x + 22;
      b.icon.y = b.y + 22;
    }
    b.lines = [
      b.lines[0],
      { s: modelBadge, x: b.x + 36, y: b.y + 42, size: 11.5, weight: 500, colorRole: 'ink3' },
    ];
    if (Array.isArray(b.buttons) && b.buttons.length > 0 && b.buttons[0].r) {
      b.buttons[0].r = { x: b.x + 14, y: b.y + 58, w: b.w - 28, h: 32 };
    }
    if (Array.isArray(b.tip)) {
      const [ax, ay] = tailAttach(b.x, b.y, b.w, b.h, b.tip[0], b.tip[1]);
      b.tailBase = tailBasePts(b.x, b.y, b.w, b.h, ax, ay);
    }
    b._modelBadgeApplied = modelBadge;
    return;
  }

  if (b.kind === 'published') {
    const needW = Math.ceil(38 + mText(modelBadge, 11.5, 500) + 18);
    if (needW > b.w) {
      b.w = Math.min(needW, 400);
      b.x = Math.min(b.x, 1256 - b.w);
    }
    b.h = 82;
    b.lines = [
      ...b.lines.slice(0, 2),
      { s: modelBadge, x: b.x + 38, y: b.y + 64, size: 11.5, weight: 500, colorRole: 'ink3' },
    ];
    if (Array.isArray(b.tip)) {
      const [ax, ay] = tailAttach(b.x, b.y, b.w, b.h, b.tip[0], b.tip[1]);
      b.tailBase = tailBasePts(b.x, b.y, b.w, b.h, ax, ay);
    }
    b._modelBadgeApplied = modelBadge;
  }
}

/** #16 固定气泡短刺尾巴：从气泡中心朝环心 (CX, CY) 射出 18px 短刺，避免拉长线穿环追拨片尖端。 */
export function fixedBubbleShortTail(x, y, w, h) {
  const cbx = x + w / 2;
  const cby = y + h / 2;
  let dx = CX - cbx;
  let dy = CY - cby;
  const dl = Math.hypot(dx, dy) || 1;
  dx /= dl;
  dy /= dl;
  const tEdge = Math.min(w / 2 / Math.abs(dx || 1e-6), h / 2 / Math.abs(dy || 1e-6));
  const ax = cbx + dx * tEdge;
  const ay = cby + dy * tEdge;
  const tailBase = tailBasePts(x, y, w, h, ax, ay);
  return { tip: [ax + dx * 18, ay + dy * 18], tailBase };
}

export function buildRealArcs(categories, totalBytes, { rIn, rOut, fillDeg, partM, divisor, showVals, mouse, allowHover }) {
  const nonZero = categories.filter((c) => c.bytes > 0);
  if (totalBytes <= 0 || nonZero.length === 0 || fillDeg <= 0.1) {
    return { arcs: [], nonZeroCount: 0 };
  }

  const baseGap = nonZero.length > 1 || fillDeg < 359.5 ? 0.9 * partM : 0;
  let a = SEAM;
  const rm = (rIn + rOut) / 2;
  const rawArcs = nonZero.map((cat) => {
    const meta = REAL_BUCKETS.find((b) => b.id === cat.id) || REAL_BUCKETS[4];
    const span = (cat.bytes / totalBytes) * fillDeg;
    const effGap = Math.min(baseGap, span * 0.25);
    const a0 = a + effGap / 2;
    const a1 = Math.max(a0 + 0.25, a + span - effGap / 2);
    a += span;

    const valStr = (cat.bytes / divisor).toFixed(1);
    const unitStr = divisor === GIB ? 'GB' : divisor === MIB ? 'MB' : 'KB';
    const chordW = 2 * rm * Math.sin((Math.min(span, 180) * D2R) / 2);
    const fitsVal = showVals && span >= 9 && chordW >= valStr.length * 8.2 + 8;

    return {
      a0,
      a1,
      r0: rIn,
      r1: rOut,
      baseR0: rIn,
      baseR1: rOut,
      color: mix(INK, meta.color, partM),
      rc: Math.min(3, Math.max(0.6, span * 0.25)) * Math.min(1, partM * 3),
      cat: meta.id,
      bucketId: meta.id,
      val: fitsVal ? valStr : '',
      fmtVal: valStr,
      unit: unitStr,
      sharePct: (cat.bytes / totalBytes) * 100,
      valA: fitsVal ? partM : 0,
      hover: 0,
      bytes: cat.bytes,
    };
  });

  // 避免相邻窄扇区的外部牵引标签重叠：先按字节降序确定优先保留标签，若两标签中心距离过近（<22px），
  // 优先尝试把较宽扇区的 labelAt 挪向远端，仍冲突则隐藏更小窄条的外部标签（扇区本身仍保留）
  const labelPos = (arc) => {
    const mid = arc.labelAt !== undefined ? arc.labelAt : (arc.a0 + arc.a1) / 2;
    const rad = mid * D2R;
    return [CX + (rOut + 30) * Math.cos(rad), CY + (rOut + 30) * Math.sin(rad)];
  };
  const order = rawArcs.map((_, i) => i).sort((i, j) => rawArcs[j].bytes - rawArcs[i].bytes);
  const placed = [];
  const angDist = (a1, a2) => {
    const d = Math.abs((((a1 - a2) % 360) + 540) % 360 - 180);
    return d;
  };
  for (const idx of order) {
    const arc = rawArcs[idx];
    const span = arc.a1 - arc.a0;
    const mid = (arc.a0 + arc.a1) / 2;
    const tryAngles = [];
    // 若中点落进停靠拨片（BLADE_REST=319°）附近，优先尝试挪到同扇区远离拨片的一侧（对齐 demo data.js other.labelAt=334）
    if (span > 16 && angDist(mid, BLADE_REST) < 13) {
      const hi = arc.a1 - Math.min(6, span * 0.18);
      const lo = arc.a0 + Math.min(6, span * 0.18);
      if (angDist(hi, BLADE_REST) >= angDist(lo, BLADE_REST)) {
        tryAngles.push(hi, lo, mid);
      } else {
        tryAngles.push(lo, hi, mid);
      }
    } else if (span > 20) {
      tryAngles.push(mid, arc.a0 + span * 0.25, arc.a0 + span * 0.75);
    } else {
      tryAngles.push(mid);
    }
    let okPos = null;
    for (const ang of tryAngles) {
      arc.labelAt = ang;
      const p = labelPos(arc);
      const collides = placed.some((q) => Math.abs(p[0] - q[0]) < 84 && Math.abs(p[1] - q[1]) < 22);
      if (!collides) {
        okPos = p;
        break;
      }
    }
    if (okPos) {
      placed.push(okPos);
    } else {
      arc.cat = null;
    }
  }

  // 扇区悬停改由 hover.js 弹簧物理统一驱动（真实扫描/fixture/快照假数据一致平滑外浮与标签联动）
  void allowHover;
  void mouse;

  return { arcs: rawArcs, nonZeroCount: nonZero.length };
}

// 证据等待与只读回读轮询命名常量（棒1拍板：轮询约 500ms–1s，总等待约 8–10 秒）
export const EVIDENCE_WAIT = Object.freeze({
  pollIntervalMs: 600,
  timeoutSec: 9.0,
});

/** 证据失败终态的活人话短句说明（禁止出现「补建索引」字样）。 */
export function evidenceFailedShortMessage(reason) {
  if (reason === 'scan_invalidated') return '这个盘变过了，重新扫描一下';
  if (reason === 'truncated') return '目录太多装不下，AI 分析暂时帮不了你';
  if (reason === 'timeout') return '目录整理超时了，AI 分析暂时帮不了你';
  return '目录还没理齐，AI 分析暂时帮不了你';
}

function makeEvidenceState(status = 'idle', scanId = 0, root = '') {
  return {
    status, // 'idle' | 'pending' | 'ready' | 'failed'
    scanId: Number(scanId) || 0,
    generation: 0,
    root: String(root || ''),
    evidenceReady: false,
    reason: null, // null | 'truncated' | 'missing_index' | 'root_identity_mismatch' | 'protection_read_failed' | 'cancelled_or_invalidated' | 'timeout'
    source: null, // null | 'event' | 'readback' | 'timeout' | 'scan_terminal'
    diagnostics: null,
    updatedAt: 0,
  };
}

/** 核对证据记录是否属于指定轮次（按 scanId + root 匹配；仅当双方 root 均非空时强校验归一化根路径）。 */
export function evidenceMatchesScan(evidence, scanId, root = '') {
  if (!evidence || typeof evidence !== 'object') return false;
  const targetId = Number(scanId) || 0;
  if (targetId <= 0 || Number(evidence.scanId) !== targetId) return false;
  const evRoot = normRoot(evidence.root);
  const targetRoot = normRoot(root);
  if (evRoot && targetRoot && evRoot !== targetRoot) return false;
  return true;
}

/** 单一证据谓词：当前/指定扫描轮次证据是否已就绪（供启动门禁、aiAnalysis 与棒3切盘落定直接复用）。 */
export function isEvidenceReadyForScan(scan, scanId = scan?.scanId, root = scan?.root) {
  const ev = scan && scan.evidence;
  return Boolean(
    ev &&
      ev.status === 'ready' &&
      ev.evidenceReady === true &&
      evidenceMatchesScan(ev, scanId, root),
  );
}

/** 单一证据谓词：当前/指定扫描轮次证据是否已明确失败（含超时/截断/缺索引/根不符/保护读取失败/失效）。 */
export function isEvidenceFailedForScan(scan, scanId = scan?.scanId, root = scan?.root) {
  const ev = scan && scan.evidence;
  return Boolean(ev && ev.status === 'failed' && evidenceMatchesScan(ev, scanId, root));
}

/** 单一证据谓词：当前/指定扫描轮次证据是否仍在等待登记。 */
export function isEvidencePendingForScan(scan, scanId = scan?.scanId, root = scan?.root) {
  const ev = scan && scan.evidence;
  if (!ev || ev.status !== 'pending') return false;
  const targetId = Number(scanId) || 0;
  if (targetId > 0 && ev.scanId > 0 && ev.scanId !== targetId) return false;
  const evRoot = normRoot(ev.root);
  const targetRoot = normRoot(root);
  if (evRoot && targetRoot && evRoot !== targetRoot) return false;
  return true;
}

/** 双门槛谓词：同轮容量完成 AND 同轮证据就绪（供棒1启动门禁与棒3切盘落定直接复用）。 */
export function isCapacityAndEvidenceReady(scan, scanId = scan?.scanId, root = scan?.root) {
  if (!scan || scan.status !== 'complete' || !scan.complete) return false;
  const targetId = Number(scanId || scan.scanId) || 0;
  if (targetId <= 0 || Number(scan.complete.scanId) !== targetId) return false;
  return isEvidenceReadyForScan(scan, targetId, root || scan.complete.root || scan.root);
}

/** 轮询资格谓词：仅当已启用真实扫描 && 容量已完成 && scanId 有效 && 证据仍为 pending 时允许只读回读轮询。 */
export function isEvidencePollEligible(scan) {
  return Boolean(
    scan &&
      scan.active &&
      scan.status === 'complete' &&
      Number(scan.scanId) > 0 &&
      scan.evidence &&
      scan.evidence.status === 'pending',
  );
}

/** 首页/切盘整理证据中谓词：容量已完成但同轮证据仍为 pending（规则 C 锁切盘、尾段 90→99% 爬升、底部停止可用）。 */
export function isScanPreparingEvidence(scan) {
  return Boolean(
    scan &&
      scan.active &&
      scan.status === 'complete' &&
      isEvidencePendingForScan(scan),
  );
}

/**
 * 解析盘卷身份（供切盘缓存键使用）：
 * - 优先取后端 GetVolumeInformationW 提供的 32 位卷序列号（volumeSerial，兼容 volumeId/volumeGuid）；
 * - 若旧 mock/环境缺失序列号，则回退为 totalBytes + label 组合以仍能感知卷容量/卷标切换。
 */
export function resolveDriveVolumeIdentity(drive) {
  if (!drive || typeof drive !== 'object') return 'unknown';
  const raw =
    drive.volumeSerial ??
    drive.volume_serial ??
    drive.volumeId ??
    drive.volume_id ??
    drive.volumeGuid ??
    drive.volume_guid ??
    null;
  if (raw != null && String(raw).trim() !== '') {
    return `serial:${String(raw).trim().toUpperCase()}`;
  }
  const total = Number(drive.totalBytes ?? drive.total_bytes ?? 0);
  const label = String(drive.label ?? '').trim();
  if (Number.isFinite(total) && total > 0) {
    return `fallback:${total}:${label}`;
  }
  return 'unknown';
}

/** 切盘缓存键：`normRoot(root)::volumeIdentity`（同盘换卷即失配触发重扫）。 */
export function buildDriveCacheKey(root, volumeIdentity = null) {
  const nr = normRoot(root);
  if (!nr) return '';
  return `${nr}::${volumeIdentity || 'unknown'}`;
}

/**
 * 切盘门禁单一入口谓词（规则 C + 决策 8）：
 * 返回 { allowed, reason }，锁定来源清晰归类为：
 * - 'startup': 启动期未就绪（startup 存在或 pipReady 未就绪）
 * - 'scanning': 磁盘扫描中（含棒 2 自动补扫扫描中）
 * - 'preparing': 整理证据中（含棒 2 自动补扫整理中）
 * - 'ai_active': AI 分析会话未结束（launching / running / pausing / paused / incomplete / saveFailed）
 * - 'settings': 设置页打开中
 * - 'unavailable': 非桌面模式或可用盘数 < 2
 */
export function evaluateDriveSwitchGate({
  tauriDesktop = false,
  hasMultipleDrives = false,
  startup = null,
  scan = null,
  aiSessionActive = false,
  settingsOpen = false,
} = {}) {
  if (!tauriDesktop || !hasMultipleDrives) {
    return { allowed: false, reason: 'unavailable' };
  }
  if (settingsOpen) {
    return { allowed: false, reason: 'settings' };
  }
  if (startup || (startup && !startup.pipReady)) {
    return { allowed: false, reason: 'startup' };
  }
  if (scan && scan.active) {
    if (isScanPreparingEvidence(scan)) {
      return { allowed: false, reason: 'preparing' };
    }
    if (scan.status === 'scanning' || scan.autoRebuild?.active) {
      return { allowed: false, reason: 'scanning' };
    }
  }
  if (aiSessionActive) {
    return { allowed: false, reason: 'ai_active' };
  }
  return { allowed: true, reason: null };
}

/**
 * 左上切盘芯片统一文案口径（决策拍板）：
 * - 标题：「切换到 {盘符} {标签}」（drive.letter 已含冒号，如「切换到 D: 新加卷」）
 * - 副行：命中有效缓存（ready 或只读终态）显示「已扫完 · {容量}」，否则显示「未扫描 · 点击扫描」
 */
export function formatPipChipLabel(drive, cacheEntry = null) {
  if (!drive) return null;
  const label = drive.label || drive.kind || '本地磁盘';
  const title = `切换到 ${drive.letter} ${label}`;
  if (cacheEntry && cacheEntry.record && Number.isFinite(cacheEntry.record.totalBytes)) {
    const fmt = formatScanTotal(cacheEntry.record.totalBytes);
    return { title, sub: `已扫完 · ${fmt.num} ${fmt.unit}` };
  }
  return { title, sub: '未扫描 · 点击扫描' };
}

function markEvidenceTimeoutOnState(scan, scanId = scan?.scanId) {
  const targetId = Number(scanId) || 0;
  if (!scan || !scan.active || scan.status !== 'complete' || targetId <= 0 || scan.scanId !== targetId) {
    return false;
  }
  if (!scan.evidence || scan.evidence.status !== 'pending') return false;
  scan.evidence = {
    ...scan.evidence,
    status: 'failed',
    scanId: scan.scanId,
    root: scan.root || scan.evidence.root,
    evidenceReady: false,
    reason: 'timeout',
    source: 'timeout',
    updatedAt: Number(scan.clock) || 0,
  };
  return true;
}

function makeAutoRebuildState() {
  return {
    roundSeq: 0, // 原始扫描/手动重扫轮次（每开启新一轮递增，自动补扫不递增）
    root: '', // 当前轮次归一化根路径
    attempted: false, // 本轮是否已尝试过自动补扫（每轮最多 1 次，防循环）
    active: false, // 当前扫描是否属于自动补扫
    triggerReason: null, // 触发自动补扫的失败原因（如 'missing_index' / 'timeout'）
    parentScanId: 0, // 触发自动补扫的原 scanId
    rebuildScanId: 0, // 自动补扫拿到的新 scanId
    count: 0, // 本会话累计触发自动补扫次数
  };
}

export function createRealScanController() {
  const scan = {
    active: false, // 仅真实 Tauri 模式启用
    status: 'idle', // 'idle' | 'scanning' | 'stopped' | 'complete' | 'error'
    scanId: 0,
    minAcceptedScanId: 0,
    maxSeenScanId: 0,
    root: '',
    volumeIdentity: '',
    childName: '',
    childBucket: 'other',
    doneChildren: 0,
    totalChildren: 0,
    visited: 0,
    bytesSoFar: 0,
    unreadable: 0,
    skipped: 0,
    mftDone: 0,
    mftTotal: 0,
    source: '',
    sourceKind: '',
    phase: 'idle', // 'idle' | 'listing' | 'mft' | 'measuring' | 'analyzing'
    elapsedMs: 0,
    errorMessage: '',
    progressCategories: emptyCategories(),
    complete: null, // 当前 root 的最近一次完整结果（若有）
    cancelled: null, // 最近一次停止时的部分已完成子项数据（不冒充完整）
    evidence: makeEvidenceState('idle', 0, ''), // 单一数据源：本轮证据登记状态（pending/ready/failed + scanId/generation/root/reason）
    autoRebuild: makeAutoRebuildState(), // 显式自动补扫防循环状态（按轮次+root 记录，手动重扫重置）
    completeAtClock: 0,
    scanStartedClock: 0,
    tailProgress: 0, // 0..0.90 容量段 + 0.90..0.99 整理证据爬升 + 1.0 ready 满格
    staleEventsDropped: 0,
    cacheByRoot: new Map(), // Map<normRoot, { root, normRoot, volumeIdentity, cacheKey, record, evidence, settledKind }>
    bladeAng: BLADE_REST,
    aiHandoffClamp: null,
    visualFillDeg: 0,
    bubbleSmooth: null,
    clock: 0,
    lastProgressAt: 0,
  };

  function getValidDriveCache(driveOrRoot, volumeIdentityOverride = null) {
    const isObj = Boolean(driveOrRoot && typeof driveOrRoot === 'object');
    const rawRoot = isObj ? driveOrRoot.root : driveOrRoot;
    const nr = normRoot(rawRoot);
    if (!nr) return null;
    const entry = scan.cacheByRoot.get(nr);
    if (!entry || !entry.record || !Array.isArray(entry.record.categories)) return null;
    const validReady =
      entry.settledKind === 'ready' &&
      entry.evidence &&
      entry.evidence.status === 'ready' &&
      entry.evidence.evidenceReady === true;
    const validFailedReadOnly =
      entry.settledKind === 'evidence_failed' &&
      entry.evidence &&
      entry.evidence.status === 'failed' &&
      entry.evidence.reason !== 'cancelled_or_invalidated' &&
      entry.evidence.reason !== 'scan_invalidated';
    if (!validReady && !validFailedReadOnly) return null;
    const expectedVol =
      volumeIdentityOverride != null && volumeIdentityOverride !== ''
        ? String(volumeIdentityOverride)
        : isObj
          ? resolveDriveVolumeIdentity(driveOrRoot)
          : null;
    if (
      expectedVol &&
      expectedVol !== 'unknown' &&
      entry.volumeIdentity &&
      entry.volumeIdentity !== 'unknown' &&
      entry.volumeIdentity !== expectedVol
    ) {
      return null;
    }
    return entry;
  }

  function getCached(driveOrRoot, volumeIdentityOverride = null) {
    const entry = getValidDriveCache(driveOrRoot, volumeIdentityOverride);
    return entry ? entry.record : null;
  }

  function commitCurrentCache(settledKind) {
    if (!scan.complete) return false;
    const root = scan.complete.root || scan.root;
    const nr = normRoot(root);
    if (!nr) return false;
    if (settledKind !== 'ready' && settledKind !== 'evidence_failed') return false;
    const volId = scan.volumeIdentity || 'unknown';
    scan.cacheByRoot.set(nr, {
      root,
      normRoot: nr,
      volumeIdentity: volId,
      cacheKey: buildDriveCacheKey(root, volId),
      record: scan.complete,
      evidence: { ...scan.evidence },
      settledKind,
    });
    return true;
  }

  function invalidateCache(root) {
    const nr = normRoot(root);
    if (!nr) return false;
    return scan.cacheByRoot.delete(nr);
  }

  function invalidateDriveOnBackendEvict(scanId = scan.scanId, root = scan.root) {
    const targetRoot = root || scan.root;
    const evicted = invalidateCache(targetRoot);
    const matchesCurrent =
      scan.active &&
      scan.status === 'complete' &&
      (!scanId || Number(scan.scanId) === Number(scanId)) &&
      (!targetRoot || normRoot(scan.root) === normRoot(targetRoot));
    if (matchesCurrent) {
      scan.evidence = {
        ...scan.evidence,
        status: 'failed',
        scanId: scan.scanId,
        root: scan.root || targetRoot,
        evidenceReady: false,
        reason: 'scan_invalidated',
        source: 'prepare_invalidated',
        updatedAt: Number(scan.clock) || 0,
      };
      scan.autoRebuild = {
        ...scan.autoRebuild,
        root: normRoot(scan.root || targetRoot),
        attempted: true,
        active: false,
      };
    }
    return evicted || matchesCurrent;
  }

  function restoreFromCache(drive) {
    const entry = getValidDriveCache(drive);
    if (!entry) return false;
    const rec = entry.record;
    scan.active = true;
    scan.status = 'complete';
    scan.scanId = Number(rec.scanId) || 0;
    if (scan.scanId > scan.maxSeenScanId) scan.maxSeenScanId = scan.scanId;
    scan.root = (drive && drive.root) || entry.root;
    scan.volumeIdentity = entry.volumeIdentity || resolveDriveVolumeIdentity(drive);
    scan.childName = '';
    scan.childBucket = 'other';
    scan.doneChildren = 0;
    scan.totalChildren = 0;
    scan.visited = Number(rec.visited) || 0;
    scan.bytesSoFar = Number(rec.totalBytes) || 0;
    scan.unreadable = Number(rec.unreadable ?? rec.skipped ?? 0) || 0;
    scan.skipped = Number(rec.skipped ?? rec.unreadable ?? 0) || 0;
    scan.mftDone = 0;
    scan.mftTotal = 0;
    scan.source = rec.source || '';
    scan.sourceKind = rec.sourceKind || '';
    scan.phase = 'complete';
    scan.elapsedMs = Number(rec.elapsedMs) || 0;
    scan.errorMessage = '';
    scan.progressCategories = Array.isArray(rec.categories) ? rec.categories : emptyCategories();
    scan.complete = rec;
    scan.cancelled = null;
    scan.evidence = { ...entry.evidence };
    scan.autoRebuild = {
      ...scan.autoRebuild,
      root: entry.normRoot,
      attempted: entry.settledKind === 'evidence_failed',
      active: false,
      triggerReason: null,
      parentScanId: 0,
      rebuildScanId: 0,
    };
    scan.completeAtClock = scan.clock;
    scan.tailProgress = 1;
    scan.visualFillDeg = 360;
    scan.bladeAng = BLADE_REST;
    scan.aiHandoffClamp = null;
    scan.bubbleSmooth = null;
    return true;
  }

  function stopPreparing() {
    if (!isScanPreparingEvidence(scan)) return false;
    const stoppedId = scan.scanId;
    const root = scan.root;
    if (stoppedId > scan.maxSeenScanId) scan.maxSeenScanId = stoppedId;
    scan.minAcceptedScanId = scan.maxSeenScanId;
    scan.cancelled = {
      scanId: stoppedId,
      root,
      doneChildren: scan.doneChildren,
      totalChildren: scan.totalChildren,
      visited: scan.visited,
      bytesSoFar: scan.bytesSoFar,
      unreadable: scan.unreadable,
      skipped: scan.skipped,
      mftDone: scan.mftDone,
      mftTotal: scan.mftTotal,
      source: scan.source,
      sourceKind: scan.sourceKind,
      elapsedMs: scan.elapsedMs,
      incomplete: true,
      categories: [],
      children: [],
    };
    scan.complete = getCached(root, scan.volumeIdentity || null);
    scan.errorMessage = '';
    scan.phase = 'stopped';
    scan.status = 'stopped';
    scan.tailProgress = 0;
    if (scan.autoRebuild.active) {
      scan.autoRebuild = { ...scan.autoRebuild, active: false };
    }
    scan.evidence = {
      ...makeEvidenceState('failed', stoppedId, root),
      generation: scan.evidence.generation,
      reason: 'cancelled_or_invalidated',
      source: 'scan_terminal',
      updatedAt: scan.clock,
    };
    scan.bubbleSmooth = null;
    return true;
  }

  function enable() {
    scan.active = true;
  }

  function canAutoRebuild(reason, root = scan.root) {
    if (!scan.active) return false;
    if (reason === 'truncated' || reason === 'scan_invalidated') return false;
    const ar = scan.autoRebuild;
    if (ar.active) return false;
    if (ar.attempted && (!ar.root || !normRoot(root) || ar.root === normRoot(root))) {
      return false;
    }
    return true;
  }

  function beginScan({
    scanId = 0,
    root = '',
    volumeIdentity = null,
    isAutoRebuild = false,
    triggerReason = null,
    parentScanId = 0,
  }) {
    scan.active = true;
    scan.status = 'scanning';
    const numericId = Number(scanId) || 0;
    if (numericId > 0) {
      scan.scanId = numericId;
      scan.minAcceptedScanId = numericId - 1;
      if (numericId > scan.maxSeenScanId) scan.maxSeenScanId = numericId;
    } else {
      // 等待后端 ack 或新 scanId 事件到来，只过滤掉 <= 当前已知最大 scanId 的旧事件
      scan.minAcceptedScanId = scan.maxSeenScanId;
      scan.scanId = 0;
    }
    const prevRootNorm = normRoot(scan.root);
    scan.root = String(root || '');
    if (volumeIdentity != null && volumeIdentity !== '') {
      scan.volumeIdentity = String(volumeIdentity);
    } else if (normRoot(scan.root) !== prevRootNorm) {
      scan.volumeIdentity = '';
    }
    if (isAutoRebuild) {
      scan.autoRebuild = {
        ...scan.autoRebuild,
        root: normRoot(scan.root) || scan.autoRebuild.root,
        attempted: true,
        active: true,
        triggerReason: triggerReason || scan.autoRebuild.triggerReason || null,
        parentScanId: Number(parentScanId) || scan.autoRebuild.parentScanId || 0,
        rebuildScanId: numericId > 0 ? numericId : 0,
        count: scan.autoRebuild.count + 1,
      };
    } else {
      scan.autoRebuild = {
        ...scan.autoRebuild,
        roundSeq: scan.autoRebuild.roundSeq + 1,
        root: normRoot(scan.root),
        attempted: false,
        active: false,
        triggerReason: null,
        parentScanId: 0,
        rebuildScanId: 0,
      };
    }
    scan.childName = '';
    scan.childBucket = 'other';
    scan.doneChildren = 0;
    scan.totalChildren = 0;
    scan.visited = 0;
    scan.bytesSoFar = 0;
    scan.unreadable = 0;
    scan.skipped = 0;
    scan.mftDone = 0;
    scan.mftTotal = 0;
    scan.source = '';
    scan.sourceKind = '';
    scan.phase = 'listing';
    scan.elapsedMs = 0;
    scan.errorMessage = '';
    scan.progressCategories = emptyCategories();
    scan.cancelled = null;
    scan.complete = getCached(scan.root, scan.volumeIdentity || null);
    scan.evidence = makeEvidenceState('pending', scan.scanId, scan.root);
    scan.completeAtClock = 0;
    scan.scanStartedClock = scan.clock;
    scan.tailProgress = 0;
    scan.visualFillDeg = scan.complete ? 360 : 0;
    scan.aiHandoffClamp = null;
    scan.bubbleSmooth = null;
  }

  function beginAutoRebuild({ root = scan.root, volumeIdentity = scan.volumeIdentity, reason = null, parentScanId = scan.scanId } = {}) {
    if (!canAutoRebuild(reason, root)) return false;
    beginScan({
      scanId: 0,
      root: root || scan.root,
      volumeIdentity: volumeIdentity || scan.volumeIdentity || null,
      isAutoRebuild: true,
      triggerReason: reason,
      parentScanId,
    });
    return true;
  }

  function finishAutoRebuild() {
    if (scan.autoRebuild.active) {
      scan.autoRebuild = { ...scan.autoRebuild, active: false };
    }
  }

  function bindAck({ scanId, root, volumeIdentity = null }) {
    const pid = Number(scanId) || 0;
    if (pid > scan.maxSeenScanId) scan.maxSeenScanId = pid;
    if (pid > 0 && (scan.scanId === 0 || pid > scan.scanId)) {
      scan.scanId = pid;
      scan.minAcceptedScanId = pid - 1;
    }
    if (volumeIdentity != null && volumeIdentity !== '') {
      scan.volumeIdentity = String(volumeIdentity);
    }
    if (root) {
      scan.root = String(root);
      if (!scan.autoRebuild.root) scan.autoRebuild.root = normRoot(scan.root);
      if (scan.status === 'scanning') {
        scan.complete = getCached(scan.root, scan.volumeIdentity || null);
      }
    }
    if (scan.autoRebuild.active && scan.scanId > 0) {
      scan.autoRebuild.rebuildScanId = scan.scanId;
    }
    if (scan.evidence.status === 'pending' && (scan.evidence.scanId === 0 || scan.evidence.scanId === scan.scanId)) {
      scan.evidence.scanId = scan.scanId;
      if (scan.root) scan.evidence.root = scan.root;
    }
  }

  function setVolumeIdentityForRoot(root, volumeIdentity) {
    if (!volumeIdentity) return;
    const nr = normRoot(root);
    if (nr && nr === normRoot(scan.root)) {
      scan.volumeIdentity = String(volumeIdentity);
    }
    const existing = nr ? scan.cacheByRoot.get(nr) : null;
    if (existing && (!existing.volumeIdentity || existing.volumeIdentity === 'unknown')) {
      existing.volumeIdentity = String(volumeIdentity);
      existing.cacheKey = buildDriveCacheKey(existing.root, existing.volumeIdentity);
    }
  }

  function rootMismatchesActive(rawRoot) {
    const incoming = normRoot(rawRoot);
    const current = normRoot(scan.root);
    return Boolean(incoming && current && incoming !== current);
  }

  function acceptScanId(pid, allowExternalStart, root) {
    if (pid <= 0) return true;
    if (scan.scanId > 0) {
      if (pid < scan.scanId) return false;
      if (pid > scan.scanId) {
        // 外部直接 invoke('start_scan') 触发的新扫描
        if (allowExternalStart) beginScan({ scanId: pid, root });
        else {
          scan.scanId = pid;
          scan.minAcceptedScanId = pid - 1;
        }
      }
    } else {
      if (pid <= scan.minAcceptedScanId) return false;
      scan.scanId = pid;
      scan.minAcceptedScanId = pid - 1;
    }
    if (pid > scan.maxSeenScanId) scan.maxSeenScanId = pid;
    return true;
  }

  function onProgress(raw) {
    const payload = normalizeScanProgress(raw);
    if (!payload) return;
    const pid = payload.scanId;
    const isExternalNew = pid > 0 && pid > scan.maxSeenScanId && scan.status !== 'scanning';
    if (!isExternalNew && rootMismatchesActive(payload.root)) {
      scan.staleEventsDropped += 1;
      return;
    }
    if (!acceptScanId(pid, isExternalNew, payload.root || '')) {
      scan.staleEventsDropped += 1;
      return;
    }
    if (scan.status !== 'scanning') {
      scan.staleEventsDropped += 1;
      return;
    }
    if (payload.root) scan.root = payload.root;
    if (payload.childName != null) scan.childName = String(payload.childName);
    if (payload.childBucket != null) scan.childBucket = String(payload.childBucket);
    if (payload.doneChildren != null) scan.doneChildren = Number(payload.doneChildren);
    if (payload.totalChildren != null) scan.totalChildren = Number(payload.totalChildren);
    if (payload.visited != null) scan.visited = Number(payload.visited);
    if (payload.bytesSoFar != null) scan.bytesSoFar = Number(payload.bytesSoFar);
    if (payload.skipped != null) {
      scan.skipped = Number(payload.skipped);
      scan.unreadable = scan.skipped;
    } else if (payload.unreadable != null) {
      scan.unreadable = Number(payload.unreadable);
      scan.skipped = scan.unreadable;
    }
    // 目录回退可能省略两个字段，不能继承上一条 Work 的分母。
    scan.mftDone = Number(payload.mftDone ?? 0);
    scan.mftTotal = Number(payload.mftTotal ?? 0);
    if (payload.source != null && payload.source !== '') scan.source = payload.source;
    if (payload.sourceKind != null && payload.sourceKind !== '') scan.sourceKind = String(payload.sourceKind);
    if (payload.phase != null && payload.phase !== '') scan.phase = payload.phase;
    if (payload.elapsedMs != null) scan.elapsedMs = Number(payload.elapsedMs);
    if (Array.isArray(payload.categories)) {
      scan.progressCategories = normalizeCategories(payload.categories);
    }
    scan.lastProgressAt = scan.clock;
  }

  function acceptTerminal(payload) {
    // 取消、失败和完成互斥；同一任务的迟到事件或错盘事件不能改写终态。
    if (!payload) return false;
    if (rootMismatchesActive(payload.root)) {
      scan.staleEventsDropped += 1;
      return false;
    }
    if (scan.status !== 'scanning' && payload.scanId <= scan.maxSeenScanId) {
      scan.staleEventsDropped += 1;
      return false;
    }
    const ok = acceptScanId(payload.scanId, false, payload.root);
    if (!ok) scan.staleEventsDropped += 1;
    return ok;
  }

  function onComplete(raw) {
    const payload = normalizeScanComplete(raw);
    if (!acceptTerminal(payload)) return;
    const pid = payload.scanId;
    const root = payload.root || scan.root;
    const categories = normalizeCategories(payload.categories);
    const totalBytes = payload.totalBytes;
    const visited = payload.visited || scan.visited;
    const skipped = Math.max(0, Number(payload.skipped ?? payload.unreadable ?? 0) || 0);
    const unreadable = skipped;
    const incomplete = Boolean(payload.incomplete || skipped > 0 || payload.truncated);

    const record = {
      scanId: pid || scan.scanId,
      root,
      totalBytes,
      visited,
      incomplete,
      unreadable,
      skipped,
      source: payload.source,
      sourceKind: payload.sourceKind,
      elapsedMs: payload.elapsedMs,
      truncated: payload.truncated,
      hiddenFileBytes: payload.hiddenFileBytes,
      indexedDirs: payload.indexedDirs,
      fallback: payload.fallback,
      categories,
      children: payload.children,
    };
    scan.root = root;
    scan.complete = record;
    scan.cancelled = null;
    scan.errorMessage = '';
    scan.visited = visited;
    scan.bytesSoFar = totalBytes;
    scan.unreadable = unreadable;
    scan.skipped = skipped;
    scan.source = record.source;
    scan.sourceKind = record.sourceKind;
    scan.elapsedMs = record.elapsedMs;
    scan.phase = 'complete';
    scan.progressCategories = categories;
    scan.status = 'complete';
    scan.completeAtClock = scan.clock;
    if (scan.evidence.scanId === 0 || scan.evidence.status === 'idle' || scan.evidence.scanId !== record.scanId) {
      scan.evidence = makeEvidenceState('pending', record.scanId, root);
    } else if (root && !scan.evidence.root) {
      scan.evidence.root = root;
    }
    if (isEvidenceReadyForScan(scan, record.scanId, root)) {
      scan.tailProgress = 1;
      scan.visualFillDeg = 360;
      commitCurrentCache('ready');
    } else if (isEvidenceFailedForScan(scan, record.scanId, root) && !canAutoRebuild(scan.evidence.reason, root)) {
      scan.tailProgress = 1;
      scan.visualFillDeg = 360;
      commitCurrentCache('evidence_failed');
    } else {
      // 容量完成但证据仍在 pending：停在容量段上限 90%（324°），进入 preparing 尾段爬升（绝不提前写入有效缓存或 100%）
      scan.tailProgress = Math.max(scan.tailProgress, STARTUP_MOTION.capacityProgressCap);
      scan.visualFillDeg = scan.tailProgress * 360;
    }
    scan.bubbleSmooth = null;
  }

  function applyEvidenceUpdate(normalized, source) {
    if (!scan.active || !normalized) return false;
    if (scan.status !== 'scanning' && scan.status !== 'complete') {
      scan.staleEventsDropped += 1;
      return false;
    }
    const pid = normalized.scanId;
    if (!Number.isFinite(pid) || pid <= 0 || scan.scanId <= 0 || pid !== scan.scanId) {
      scan.staleEventsDropped += 1;
      return false;
    }
    const incomingRoot = normRoot(normalized.root);
    const currentRoot = normRoot(scan.root);
    if (incomingRoot && currentRoot && incomingRoot !== currentRoot) {
      scan.staleEventsDropped += 1;
      return false;
    }

    const prev = scan.evidence;
    const sameRound = prev.scanId === pid;
    const incomingGen = Math.max(0, Number(normalized.generation) || 0);
    if (sameRound && prev.generation > 0) {
      if (incomingGen > 0 && incomingGen < prev.generation) {
        scan.staleEventsDropped += 1;
        return false;
      }
      if (incomingGen === 0 && prev.status !== 'pending') {
        scan.staleEventsDropped += 1;
        return false;
      }
    }

    if (normalized.status === 'pending') {
      if (sameRound && prev.status !== 'pending') return false;
      scan.evidence = {
        ...prev,
        status: 'pending',
        scanId: pid,
        generation: Math.max(sameRound ? prev.generation : 0, incomingGen),
        root: normalized.root || scan.root || prev.root,
        evidenceReady: false,
        reason: null,
        source,
        updatedAt: scan.clock,
      };
      return true;
    }

    if (normalized.status === 'ready') {
      if (sameRound && prev.status === 'failed') {
        // 已超时或同代已明确失败后，不得被旧/同代回包翻回 ready
        if (prev.reason === 'timeout' || incomingGen <= prev.generation) {
          scan.staleEventsDropped += 1;
          return false;
        }
      }
      scan.evidence = {
        status: 'ready',
        scanId: pid,
        generation: Math.max(sameRound ? prev.generation : 0, incomingGen),
        root: normalized.root || scan.root || prev.root,
        evidenceReady: true,
        reason: null,
        source,
        diagnostics: normalized.diagnostics || prev.diagnostics || null,
        updatedAt: scan.clock,
      };
      if (scan.autoRebuild.active) {
        scan.autoRebuild = { ...scan.autoRebuild, active: false };
      }
      if (scan.status === 'complete' && scan.complete && scan.complete.scanId === pid) {
        scan.tailProgress = 1;
        scan.visualFillDeg = 360;
        commitCurrentCache('ready');
      }
      return true;
    }

    // normalized.status === 'failed'
    scan.evidence = {
      status: 'failed',
      scanId: pid,
      generation: incomingGen > 0 ? incomingGen : (sameRound ? prev.generation : 0),
      root: normalized.root || scan.root || prev.root,
      evidenceReady: false,
      reason: normalized.reason || 'cancelled_or_invalidated',
      source,
      diagnostics: normalized.diagnostics || prev.diagnostics || null,
      updatedAt: scan.clock,
    };
    if (scan.status === 'complete' && scan.complete && scan.complete.scanId === pid && !canAutoRebuild(scan.evidence.reason, scan.root)) {
      scan.tailProgress = 1;
      scan.visualFillDeg = 360;
      commitCurrentCache('evidence_failed');
    }
    return true;
  }

  function onEnhanced(raw) {
    return applyEvidenceUpdate(normalizeScanEnhanced(raw), 'event');
  }

  function onEvidenceStatus(raw) {
    return applyEvidenceUpdate(normalizeScanEvidenceStatus(raw), 'readback');
  }

  function markEvidenceTimeout(scanId = scan.scanId) {
    const marked = markEvidenceTimeoutOnState(scan, scanId);
    if (marked && scan.status === 'complete' && scan.complete && !canAutoRebuild('timeout', scan.root)) {
      scan.tailProgress = 1;
      scan.visualFillDeg = 360;
      commitCurrentCache('evidence_failed');
    }
    return marked;
  }

  function onCancelled(raw) {
    const payload = normalizeScanCancelled(raw);
    if (!acceptTerminal(payload)) return;
    const pid = payload.scanId;
    const root = payload.root || scan.root;
    const categories = normalizeCategories(payload.categories);
    scan.root = root;
    if (payload.doneChildren != null) scan.doneChildren = Number(payload.doneChildren);
    if (payload.totalChildren != null) scan.totalChildren = Number(payload.totalChildren);
    if (payload.visited != null) scan.visited = Number(payload.visited);
    if (payload.bytesSoFar != null) scan.bytesSoFar = Number(payload.bytesSoFar);
    if (payload.skipped != null) {
      scan.skipped = Number(payload.skipped);
      scan.unreadable = scan.skipped;
    } else if (payload.unreadable != null) {
      scan.unreadable = Number(payload.unreadable);
      scan.skipped = scan.unreadable;
    }
    if (payload.mftDone != null) scan.mftDone = Number(payload.mftDone);
    if (payload.mftTotal != null) scan.mftTotal = Number(payload.mftTotal);
    if (payload.source != null) scan.source = payload.source;
    if (payload.sourceKind != null) scan.sourceKind = String(payload.sourceKind);
    if (payload.elapsedMs != null) scan.elapsedMs = Number(payload.elapsedMs);
    scan.cancelled = {
      scanId: pid || scan.scanId,
      root,
      doneChildren: scan.doneChildren,
      totalChildren: scan.totalChildren,
      visited: scan.visited,
      bytesSoFar: scan.bytesSoFar,
      unreadable: scan.unreadable,
      skipped: scan.skipped,
      mftDone: scan.mftDone,
      mftTotal: scan.mftTotal,
      source: scan.source,
      sourceKind: scan.sourceKind,
      elapsedMs: scan.elapsedMs,
      incomplete: true,
      categories,
      children: payload.children,
    };
    // 保留此前完整结果（若存在）；首次扫描被停时 complete 严格保持 null，绝不冒充完整
    scan.complete = getCached(root);
    scan.errorMessage = '';
    scan.phase = 'stopped';
    scan.status = 'stopped';
    if (scan.autoRebuild.active) {
      scan.autoRebuild = { ...scan.autoRebuild, active: false };
    }
    scan.evidence = {
      ...makeEvidenceState('failed', pid || scan.scanId, root),
      generation: scan.evidence.generation,
      reason: 'cancelled_or_invalidated',
      source: 'scan_terminal',
      updatedAt: scan.clock,
    };
    scan.bubbleSmooth = null;
  }

  function onError(raw) {
    const payload = normalizeScanError(raw);
    if (!acceptTerminal(payload)) return;
    const root = payload.root || scan.root;
    scan.root = root;
    scan.errorMessage = payload.message;
    scan.complete = getCached(root);
    scan.phase = 'error';
    scan.status = 'error';
    if (scan.autoRebuild.active) {
      scan.autoRebuild = { ...scan.autoRebuild, active: false };
    }
    scan.evidence = {
      ...makeEvidenceState('failed', payload.scanId || scan.scanId, root),
      generation: scan.evidence.generation,
      reason: 'cancelled_or_invalidated',
      source: 'scan_terminal',
      updatedAt: scan.clock,
    };
    scan.bubbleSmooth = null;
  }

  function update(dt) {
    if (!scan.active) return;
    const d = Math.min(Math.max(Number(dt) || 0, 0), 0.1);
    scan.clock += d;
    if (scan.status === 'scanning') {
      scan.bladeAng += 112 * d;
      const cap = STARTUP_MOTION.capacityProgressCap;
      let targetTail = 0;
      if (scan.mftTotal > 0) {
        targetTail = Math.min(cap, clamp01(scan.mftDone / scan.mftTotal) * cap);
      } else if (scan.totalChildren > 0) {
        targetTail = Math.min(cap, clamp01(scan.doneChildren / scan.totalChildren) * cap);
      } else {
        const u = Math.max(0, scan.clock - scan.scanStartedClock);
        targetTail =
          (cap - 1e-4) *
          (1 - Math.exp(-Math.pow(u / STARTUP_MOTION.indeterminateSweepTau, STARTUP_MOTION.indeterminateSweepGamma)));
      }
      scan.tailProgress = Math.max(
        scan.tailProgress,
        Math.min(cap, scan.tailProgress + (targetTail - scan.tailProgress) * (1 - Math.exp(-8 * d))),
      );
      if (!scan.complete) {
        const completedSum = scan.progressCategories.reduce((s, c) => s + c.bytes, 0);
        const targetFill = completedSum > 0 ? 360 * Math.max(0.14 * cap, scan.tailProgress) : scan.tailProgress * 360;
        scan.visualFillDeg += (targetFill - scan.visualFillDeg) * (1 - Math.exp(-8 * d));
      } else {
        scan.visualFillDeg = 360;
      }
    } else if (isScanPreparingEvidence(scan)) {
      // 整理证据等待期（棒 2 尾段映射）：90% → 99% 限速渐近爬升，永不提前到 100%
      const remaining = Math.max(0, STARTUP_MOTION.evidenceCreepCap - scan.tailProgress);
      const rate = Math.min(
        STARTUP_MOTION.evidenceCreepMaxRatePerSec,
        remaining / STARTUP_MOTION.evidenceCreepTau,
      );
      scan.tailProgress = Math.min(STARTUP_MOTION.evidenceCreepCap, Math.max(STARTUP_MOTION.capacityProgressCap, scan.tailProgress + rate * d));
      scan.visualFillDeg = scan.tailProgress * 360;
      const frontTarget = SEAM + scan.visualFillDeg;
      const unwrapped = frontTarget + 360 * Math.round((scan.bladeAng - frontTarget) / 360);
      scan.bladeAng += (unwrapped - scan.bladeAng) * (1 - Math.exp(-8 * d));
    } else if (scan.status === 'stopped' || scan.status === 'error') {
      return;
    } else {
      const clamp = scan.aiHandoffClamp;
      const target = BLADE_REST + 360 * Math.round((scan.bladeAng - BLADE_REST) / 360);
      const diff = target - scan.bladeAng;
      if (Math.abs(diff) <= 1e-3) {
        scan.bladeAng = target;
        if (clamp) scan.aiHandoffClamp = null;
      } else {
        const effDt = clamp ? Math.min(d, clamp.maxDt) : d;
        const maxDegPerSec = clamp ? clamp.maxDegPerSec : 216;
        const rawStep = diff * (1 - Math.exp(-9 * effDt));
        const maxStep = maxDegPerSec * effDt;
        const step = Math.abs(rawStep) > maxStep ? Math.sign(rawStep) * maxStep : rawStep;
        scan.bladeAng += step;
        if (Math.abs(target - scan.bladeAng) <= 1e-3) {
          scan.bladeAng = target;
          if (clamp) scan.aiHandoffClamp = null;
        }
      }
    }
  }

  /** 将真实扫描数据与视觉语言注入到 demo 计算好的帧状态 S 中（不改 demo 绘制函数数值逻辑）。 */
  function applyOverridesBase(S, L, { bridgeState, mouse, flowStage, chromeOffset = null, modelBadge = null }) {
    if (!scan.active || S.t < S.t0) return S;

    if (flowStage === 'morph') alignStartupRing(S);
    S.poseC.cy = CY;
    if (flowStage === 'morph' || flowStage === 'home') S.poseC.s = S.breath = 1;
    const rIn = S.rIn;
    const rOut = S.rOut;
    const partM = S.partM;
    const hasOtherReal = Boolean(
      bridgeState && bridgeState.mapping && bridgeState.mapping.otherIsReal && bridgeState.rawDrives && bridgeState.rawDrives.length >= 2,
    );

    // 1) 通用净化：Tauri 真实模式下绝不显示 demo 762 顶字幕、示例候选条、假光标与假已释放槽位
    S.voices = [];
    S.cursor = { x: 0, y: 0, alpha: 0, press: 0 };
    S.ripples = [];
    S.channelA = 0;
    S.protectA = 0;
    S.legendA = 0;
    S.confirm.alpha = 0;
    S.recycle.alpha = 0;
    S.flyers = [];
    if (S.photoArc) S.photoArc.alpha = 0;
    if (Array.isArray(S.items)) {
      for (const it of S.items) {
        it.tagA = 0;
        it.labelA = 0;
        it.incP = 0;
        it.keepP = 0;
        it.pulse = 0;
      }
    }
    if (S.rescan) {
      S.rescan.a = 0;
      S.rescan.bandA = 0;
      S.rescan.cardScanA = 0;
      S.rescan.cardStopA = 0;
      S.rescan.cardDoneA = 0;
      S.rescan.line1 = null;
      S.rescan.line2 = null;
    }
    S.warnDetail = null;
    // 真实鼠标对导航和盘芯片的 hover 反馈（同步左置顶栏与非 16:10 贴边偏移）
    S.navHoverIdx = -1;
    if (mouse && mouse.inside && L.nav) {
      for (const n of L.nav) {
        if (inNavHit(mouse.x, mouse.y, L, n, chromeOffset)) {
          S.navHoverIdx = n.i;
        }
      }
    }
    S.pipHover = Boolean(
      hasOtherReal && mouse && mouse.inside && inChromeRect(mouse.x, mouse.y, pipHitRectOf(L), 0, chromeOffset, navSideOf(L)),
    );

    const rootTitle = rootDisplayLabel(scan.root || (bridgeState?.mapping?.primary?.root ?? ''), bridgeState);
    const inAiStubFlow =
      scan.status === 'complete' &&
      flowStage !== 'home' &&
      flowStage !== 'morph' &&
      flowStage !== 'replay' &&
      flowStage !== 'hold';

    // 2) 按扫描状态构造圆环扇区、环心读数、拨片姿态与气泡
    if (scan.status === 'scanning') {
      // 扫描中：禁用 AI 配置条与 canvas 底部胶囊（由真实 HTML 覆盖层 #scan-stop-bar 承载底部停止按钮）
      S.fixedAction = null;
      if (S.ai) {
        S.ai.setupA = 0;
        S.ai.progress = 0;
        S.ai.publishA = 0;
      }
      S.spiritDocked = true;
      S.spirit = null;

      // 拨片绕扇区扫动 + 余光
      S.bladeAng = scan.bladeAng;
      S.scanTrail = 1.0;
      S.bladeLean = 3.5;
      S.bladeGlow = 0.55 + 0.35 * Math.sin(scan.clock * 5.2);
      S.specC.blade.ang = S.bladeAng;
      S.specC.blade.alpha = 1;
      S.specC.blade.glow = S.bladeGlow;
      S.specC.blade.lean = S.bladeLean;

      const liveFmt = formatScanTotal(scan.bytesSoFar);
      const isMftPhase = scan.mftTotal > 0 && (scan.phase === 'mft' || scan.doneChildren === 0);
      const isAnalyzingPhase = scan.phase === 'analyzing';
      const sourceText = scan.source || (isMftPhase ? 'NTFS 快速扫描' : '目录扫描');
      const centerTopLine = isMftPhase
        ? `正在读文件表 · ${fmtInt(scan.mftDone)}/${fmtInt(scan.mftTotal)}`
        : isAnalyzingPhase
          ? `正在整理结果 · 已访问 ${fmtInt(scan.visited)} 项`
          : `正在扫描 · 已访问 ${fmtInt(scan.visited)} 项`;

      if (scan.complete) {
        // 重扫已扫完的盘：扫描中保留上次完整环面原色（不灰化）直到新结果完成再替换
        const prevFmt = formatScanTotal(scan.complete.totalBytes);
        const built = buildRealArcs(scan.complete.categories, scan.complete.totalBytes, {
          rIn,
          rOut,
          fillDeg: 360,
          partM,
          divisor: prevFmt.divisor,
          showVals: true,
          mouse,
          allowHover: false,
        });
        S.specC.arcs = built.arcs;
        S.specC.track = built.arcs.length > 0 ? null : { a0: SEAM, a1: SEAM + 360, r0: rIn, r1: rOut, alpha: 1 };
        S.ovLabelC = built.arcs.length > 0 ? partM : 0;
        S.center = [
          {
            A: centerTopLine,
            B: prevFmt.num,
            U: prevFmt.unit,
            C: `当前 ${rootTitle} · 扫完更新`,
            D: '',
            alpha: 1,
            dy: 0,
          },
        ];
      } else {
        // 首次扫描：按已完成子项的累计分类字节比例长出扇区，绝不显示 762 或假百分比；MFT 映射到 0–90% 容量段
        const completedSum = scan.progressCategories.reduce((s, c) => s + c.bytes, 0);
        const fillDeg = Math.max(0, Math.min(360 * STARTUP_MOTION.capacityProgressCap, scan.visualFillDeg));
        const built = buildRealArcs(scan.progressCategories, completedSum, {
          rIn,
          rOut,
          fillDeg,
          partM,
          divisor: liveFmt.divisor,
          showVals: fillDeg >= 48,
          mouse,
          allowHover: false,
        });
        S.specC.arcs = built.arcs;
        S.specC.track =
          fillDeg < 359.5
            ? { a0: SEAM + fillDeg, a1: SEAM + 360, r0: rIn, r1: rOut, alpha: 1 }
            : null;
        S.ovLabelC = built.arcs.length > 0 ? partM : 0;
        const mftPct =
          isMftPhase && scan.mftTotal > 0
            ? Math.min(
                Math.round(STARTUP_MOTION.capacityProgressCap * 100),
                Math.max(0, Math.floor((scan.mftDone / scan.mftTotal) * STARTUP_MOTION.capacityProgressCap * 100 + 1e-9)),
              )
            : null;
        const showMftPct = isMftPhase && scan.bytesSoFar === 0 && mftPct !== null;
        S.center = [
          {
            A: centerTopLine,
            B: showMftPct ? `${mftPct}%` : liveFmt.num,
            U: showMftPct ? '' : liveFmt.unit,
            C: `当前 ${rootTitle} · ${sourceText}`,
            D: '',
            alpha: 1,
            dy: 0,
          },
        ];
      }

      // #16 固定进度气泡：自动补扫优先用活人话短句；常规扫描按 MFT/目录阶段展示进度（无按钮、钉在右上锚点）
      const childLabel = scan.childName ? truncateLabel(scan.childName, 16) : rootTitle;
      let line1Text;
      let line2Text;
      if (scan.autoRebuild.active) {
        line1Text = '容量出来啦，目录还没理齐，我再理一遍';
        line2Text = isMftPhase
          ? `已读取 ${fmtInt(scan.mftDone)}/${fmtInt(scan.mftTotal)} · ${sourceText}`
          : `已访问 ${fmtInt(scan.visited)} 项 · ${sourceText}`;
      } else if (isMftPhase) {
        line1Text = `正在读文件表 · ${fmtInt(scan.mftDone)}/${fmtInt(scan.mftTotal)}`;
        line2Text = `${sourceText} · 正在索引卷`;
      } else if (isAnalyzingPhase) {
        line1Text = `正在整理结果 · 已访问 ${fmtInt(scan.visited)} 项`;
        line2Text = `${sourceText} · 已统计 ${liveFmt.num} ${liveFmt.unit}`;
      } else {
        line1Text = `我在扫 ${childLabel} · 已访问 ${fmtInt(scan.visited)} 项`;
        line2Text = `${sourceText} · 已统计 ${liveFmt.num} ${liveFmt.unit}`;
      }
      const mText = L.measureText || ((s, sz) => s.length * sz * 0.72);
      const bw = Math.max(220, Math.ceil(38 + Math.max(mText(line1Text, 13, 600), mText(line2Text, 11.5, 500)) + 20));
      const bh = 64;
      const bx = Math.max(24, Math.min(FIXED_SCAN_ANCHOR.x, 1256 - bw));
      const by = FIXED_SCAN_ANCHOR.y;
      const { tip, tailBase } = fixedBubbleShortTail(bx, by, bw, bh);

      S.aiBubble = {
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
          { s: line1Text, x: bx + 34, y: by + 22, size: 13, weight: 600, colorRole: 'ink' },
          { s: line2Text, x: bx + 34, y: by + 44, size: 11.5, weight: 500, colorRole: 'ink2' },
        ],
        buttons: [],
        tip,
        tailBase,
        hoverKey: null,
      };
      return S;
    }

    if (scan.status === 'stopped') {
      S.fixedAction = null;
      if (S.ai) {
        S.ai.setupA = 0;
        S.ai.progress = 0;
        S.ai.publishA = 0;
      }
      S.spiritDocked = true;
      S.spirit = null;
      S.bladeAng = scan.bladeAng;
      S.scanTrail = 0;
      S.bladeLean = 0;
      S.bladeGlow = 0.38 + 0.24 * Math.sin(scan.clock * 5.2);
      S.specC.blade.ang = S.bladeAng;
      S.specC.blade.alpha = 1;
      S.specC.blade.glow = S.bladeGlow;
      S.specC.blade.lean = 0;

      if (scan.complete) {
        const prevFmt = formatScanTotal(scan.complete.totalBytes);
        const built = buildRealArcs(scan.complete.categories, scan.complete.totalBytes, {
          rIn,
          rOut,
          fillDeg: 360,
          partM,
          divisor: prevFmt.divisor,
          showVals: true,
          mouse,
          allowHover: true,
        });
        S.specC.arcs = built.arcs;
        S.specC.track = built.arcs.length > 0 ? null : { a0: SEAM, a1: SEAM + 360, r0: rIn, r1: rOut, alpha: 1 };
        S.ovLabelC = built.arcs.length > 0 ? partM : 0;
        S.center = [
          {
            A: '当前磁盘',
            B: prevFmt.num,
            U: prevFmt.unit,
            C: `当前 ${rootTitle} · ${built.nonZeroCount} 类`,
            D: '已停止 · 保留上次结果',
            alpha: 1,
            dy: 0,
          },
        ];
      } else {
        // 首次扫描被停：不冒充完整，绝不显 762
        S.specC.arcs = [];
        S.specC.track = { a0: SEAM, a1: SEAM + 360, r0: rIn, r1: rOut, alpha: 1 };
        S.ovLabelC = 0;
        S.center = [
          {
            A: '扫描已停止',
            B: '--',
            U: '',
            C: `当前 ${rootTitle} · 未扫完`,
            D: `已访问 ${fmtInt(scan.visited)} 项`,
            alpha: 1,
            dy: 0,
          },
        ];
      }

      // 静止气泡：我先停啦，还没扫完这份不算数 + 「重新扫描」按钮（可点）
      const stopMsg = '我先停啦，还没扫完这份不算数';
      const mText = L.measureText || ((s, sz) => s.length * sz * 0.72);
      const bw = Math.max(256, Math.ceil(38 + mText(stopMsg, 13, 600) + 18));
      const bh = 88;
      const bx = Math.min(862, 1246 - bw);
      const by = 188;
      const tipR = S.bladeROut - 3;
      const tipx = CX + tipR * S.breath * Math.cos(S.bladeAng * D2R);
      const tipy = CY + tipR * S.breath * Math.sin(S.bladeAng * D2R);
      const [ax, ay] = tailAttach(bx, by, bw, bh, tipx, tipy);
      const tailBase = tailBasePts(bx, by, bw, bh, ax, ay);
      const btnR = { x: bx + 14, y: by + 42, w: bw - 28, h: 32 };
      const btnHov = Boolean(mouse && mouse.inside && inRect(mouse.x, mouse.y, btnR, 3));

      S.aiBubble = {
        kind: 'rescanStopped',
        x: bx,
        y: by,
        w: bw,
        h: bh,
        r: 16,
        alpha: 1,
        pop: 1,
        tone: 'accentSoft',
        pulse: 0.25,
        icon: { type: 'stop', x: bx + 22, y: by + 23, s: 13, colorRole: 'ink2' },
        lockIcon: null,
        lines: [{ s: stopMsg, x: bx + 36, y: by + 23, size: 13, weight: 600, colorRole: 'ink' }],
        buttons: [
          {
            key: 'rescan',
            label: '重新扫描',
            style: 'primaryBtn',
            icon: 'refresh',
            disabled: false,
            size: 13,
            radius: 10,
            r: btnR,
            hov: btnHov,
            press: 0,
          },
        ],
        tip: [tipx, tipy],
        tailBase,
        hoverKey: btnHov ? 'rescan' : null,
      };
      return S;
    }

    if (scan.status === 'error') {
      S.fixedAction = null;
      if (S.ai) {
        S.ai.setupA = 0;
        S.ai.progress = 0;
        S.ai.publishA = 0;
      }
      S.spiritDocked = true;
      S.spirit = null;
      S.bladeAng = scan.bladeAng;
      S.scanTrail = 0;
      S.bladeLean = 0;
      S.bladeGlow = 0.25;
      S.specC.blade.ang = S.bladeAng;
      S.specC.blade.alpha = 1;
      S.specC.blade.glow = S.bladeGlow;
      S.specC.blade.lean = 0;

      if (scan.complete) {
        const prevFmt = formatScanTotal(scan.complete.totalBytes);
        const built = buildRealArcs(scan.complete.categories, scan.complete.totalBytes, {
          rIn,
          rOut,
          fillDeg: 360,
          partM,
          divisor: prevFmt.divisor,
          showVals: true,
          mouse,
          allowHover: true,
        });
        S.specC.arcs = built.arcs;
        S.specC.track = built.arcs.length > 0 ? null : { a0: SEAM, a1: SEAM + 360, r0: rIn, r1: rOut, alpha: 1 };
        S.ovLabelC = built.arcs.length > 0 ? partM : 0;
        S.center = [
          {
            A: '当前磁盘',
            B: prevFmt.num,
            U: prevFmt.unit,
            C: `当前 ${rootTitle} · ${built.nonZeroCount} 类`,
            D: '本次扫描失败 · 保留上次结果',
            alpha: 1,
            dy: 0,
          },
        ];
      } else {
        S.specC.arcs = [];
        S.specC.track = { a0: SEAM, a1: SEAM + 360, r0: rIn, r1: rOut, alpha: 1 };
        S.ovLabelC = 0;
        S.center = [
          {
            A: '扫描失败',
            B: '--',
            U: '',
            C: `当前 ${rootTitle}`,
            D: '',
            alpha: 1,
            dy: 0,
          },
        ];
      }

      const errTitle = '扫描没能顺利完成';
      const errSub = truncateLabel(scan.errorMessage || '请确认目录权限后重试', 26);
      const mText = L.measureText || ((s, sz) => s.length * sz * 0.72);
      const bw = Math.max(256, Math.ceil(38 + Math.max(mText(errTitle, 13, 600), mText(errSub, 11.5, 400)) + 20));
      const bh = 104;
      const bx = Math.min(862, 1246 - bw);
      const by = 184;
      const tipR = S.bladeROut - 3;
      const tipx = CX + tipR * S.breath * Math.cos(S.bladeAng * D2R);
      const tipy = CY + tipR * S.breath * Math.sin(S.bladeAng * D2R);
      const [ax, ay] = tailAttach(bx, by, bw, bh, tipx, tipy);
      const tailBase = tailBasePts(bx, by, bw, bh, ax, ay);
      const btnR = { x: bx + 14, y: by + 58, w: bw - 28, h: 32 };
      const btnHov = Boolean(mouse && mouse.inside && inRect(mouse.x, mouse.y, btnR, 3));

      S.aiBubble = {
        kind: 'scanError',
        x: bx,
        y: by,
        w: bw,
        h: bh,
        r: 16,
        alpha: 1,
        pop: 1,
        tone: 'warn',
        pulse: 0,
        icon: { type: 'bang', x: bx + 22, y: by + 23, s: 14, colorRole: 'warn' },
        lockIcon: null,
        lines: [
          { s: errTitle, x: bx + 36, y: by + 22, size: 13, weight: 600, colorRole: 'ink' },
          { s: errSub, x: bx + 36, y: by + 42, size: 11.5, weight: 400, colorRole: 'ink3' },
        ],
        buttons: [
          {
            key: 'rescan',
            label: '重新扫描',
            style: 'primaryBtn',
            icon: 'refresh',
            disabled: false,
            size: 13,
            radius: 10,
            r: btnR,
            hov: btnHov,
            press: 0,
          },
        ],
        tip: [tipx, tipy],
        tailBase,
        hoverKey: btnHov ? 'rescan' : null,
      };
      return S;
    }

    if (scan.status === 'complete' && scan.complete) {
      const rec = scan.complete;
      const fmt = formatScanTotal(rec.totalBytes);

      // 首页/切盘整理证据中（容量已完成、同轮证据仍在 pending）：
      // 按棒 2 尾段映射在 90%–99% 限速爬升，不落定最终完成气泡、不显示外圈标签、保持底部停止与切盘锁定。
      if (!inAiStubFlow && flowStage !== 'morph' && isScanPreparingEvidence(scan)) {
        S.fixedAction = null;
        if (S.ai) {
          S.ai.setupA = 0;
          S.ai.progress = 0;
          S.ai.publishA = 0;
        }
        S.spiritDocked = true;
        S.spirit = null;

        const tailP = Math.min(
          STARTUP_MOTION.evidenceCreepCap,
          Math.max(STARTUP_MOTION.capacityProgressCap, scan.tailProgress || STARTUP_MOTION.capacityProgressCap),
        );
        const fillDeg = Math.min(356.4, Math.max(324, tailP * 360));
        const builtPrep = buildRealArcs(rec.categories, rec.totalBytes, {
          rIn,
          rOut,
          fillDeg,
          partM: 1,
          divisor: fmt.divisor,
          showVals: false,
          mouse,
          allowHover: false,
        });
        const pulse = 0.5 + 0.5 * Math.sin(scan.clock * 4.8);
        S.specC.arcs = builtPrep.arcs;
        S.specC.track = { a0: SEAM + fillDeg, a1: SEAM + 360, r0: rIn, r1: rOut, alpha: 1 };
        S.ovLabelC = 0;
        S.bladeAng = SEAM + fillDeg;
        S.scanTrail = 0.25 * pulse;
        S.bladeLean = 0;
        S.bladeGlow = 0.38 + 0.25 * pulse;
        S.specC.blade.ang = S.bladeAng;
        S.specC.blade.alpha = 1;
        S.specC.blade.glow = S.bladeGlow;
        S.specC.blade.lean = 0;
        if (S.specC.disc) {
          S.specC.disc.warm = 0.32 * pulse;
          S.specC.disc.warmColor = S.accent || '#f25408';
        }

        const isDetMft = rec.sourceKind === 'Mft' || scan.mftTotal > 0;
        const prepPct = Math.min(99, Math.max(90, Math.floor(tailP * 100 + 1e-9)));
        S.center = [
          {
            A: scan.autoRebuild.active ? '正在核对目录清单' : '正在整理扫描证据',
            B: isDetMft ? `${prepPct}%` : fmt.num,
            U: isDetMft ? '' : fmt.unit,
            C: `当前 ${rootTitle} · 等待索引就绪`,
            D: `已访问 ${fmtInt(rec.visited)} 项`,
            alpha: 1,
            dy: 0,
          },
        ];

        const line1Text = scan.autoRebuild.active ? '正在核对目录清单' : '正在整理扫描证据';
        const line2Text = `${rootTitle} · 容量已就绪，等待索引完成`;
        const mText = L.measureText || ((s, sz) => s.length * sz * 0.72);
        const bw = Math.max(236, Math.ceil(38 + Math.max(mText(line1Text, 13, 600), mText(line2Text, 11.5, 500)) + 20));
        const bh = 64;
        const bx = Math.max(24, Math.min(FIXED_SCAN_ANCHOR.x, 1256 - bw));
        const by = FIXED_SCAN_ANCHOR.y;
        const { tip, tailBase } = fixedBubbleShortTail(bx, by, bw, bh);

        S.aiBubble = {
          kind: 'preparingEvidence',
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
            { s: line1Text, x: bx + 34, y: by + 22, size: 13, weight: 600, colorRole: 'ink' },
            { s: line2Text, x: bx + 34, y: by + 44, size: 11.5, weight: 500, colorRole: 'ink2' },
          ],
          buttons: [],
          tip,
          tailBase,
          hoverKey: null,
        };
        return S;
      }

      const built = buildRealArcs(rec.categories, rec.totalBytes, {
        rIn,
        rOut,
        fillDeg: 360,
        partM,
        divisor: fmt.divisor,
        showVals: true,
        mouse,
        allowHover: !inAiStubFlow && flowStage !== 'morph',
      });
      S.specC.arcs = built.arcs;
      S.specC.track = built.arcs.length > 0 ? null : { a0: SEAM, a1: SEAM + 360, r0: rIn, r1: rOut, alpha: 1 };
      S.ovLabelC = built.arcs.length > 0 ? partM : 0;

      if (!inAiStubFlow && flowStage !== 'morph') {
        S.bladeAng = scan.bladeAng;
        S.scanTrail = 0;
        S.bladeLean = 0;
        S.specC.blade.ang = S.bladeAng;
      }

      const catLabelCount = built.nonZeroCount;
      const realWhere = `当前 ${rootTitle} · ${catLabelCount} 类`;
      if (inAiStubFlow && Array.isArray(S.center) && S.center.length > 0) {
        // 保留新版 state.js #17 在 AI 分析窗内的环心百分比与 #11 互斥淡入淡出，
        // 仅把非百分比段（762 GB）替换为真实扫盘总量、把子标题替换为真实盘与类目数；
        // AI 窗口外（含发布切回后）只展示真实总量，绝不误显 %，且全程不泄露 762 常数。
        S.center = S.center.map((seg) => {
          const isPctSeg = typeof seg.B === 'string' && seg.B.endsWith('%');
          if (isPctSeg) {
            return { ...seg, C: realWhere };
          }
          return {
            ...seg,
            A: seg.A || '当前磁盘',
            B: fmt.num,
            U: fmt.unit,
            C: realWhere,
            D: '',
          };
        });
      } else {
        S.center = [
          {
            A: '当前磁盘',
            B: fmt.num,
            U: fmt.unit,
            C: realWhere,
            D: '',
            alpha: 1,
            dy: 0,
          },
        ];
      }

      // 若存在读不到项或统计不完整，左上展示琥珀色状态提示（与终态气泡附行口径统一，绝不两套矛盾文案）
      const recSkipped = Math.max(0, Number(rec.skipped ?? rec.unreadable ?? 0) || 0);
      const recVisited = Math.max(0, Number(rec.visited ?? 0) || 0);
      const isIncomplete = Boolean(rec.incomplete || recSkipped > 0);
      if (isIncomplete && S.rescan) {
        S.rescan.a = S.ovA;
        S.rescan.line1 = {
          s:
            recSkipped > 0
              ? `统计不完整 · ${fmtInt(recSkipped)} 项读不到，数字可能偏小`
              : `统计不完整 · 已访问 ${fmtInt(recVisited)} 项，数字可能不全`,
          color: '#9a6409',
          alpha: 1,
          kind: 'warn',
        };
        if (recSkipped > 0 && flowStage !== 'morph' && flowStage !== 'config') {
          S.warnDetail = {
            available: true,
            open: false,
            p: 0,
            overshoot: 0,
            closeFx: null,
            skipped: recSkipped,
            visited: recVisited,
            total: recVisited + recSkipped,
            root: rec.root,
            source: rec.source,
          };
        }
      }

      // 完成态首页气泡：
      // - 证据失败终态（只读容量终态）：保留五类彩环与总量数字，锁死「开始 AI 分析」（点击零请求），手动动作只留「重新扫描」；
      // - 正常完成态：展示真实扫描来源与耗时，已配置好 API 时追加模型名并给出「开始 AI 分析」，未配置保持「去配置 AI」。
      if (!inAiStubFlow && isEvidenceFailedForScan(scan)) {
        const failReason = scan.evidence?.reason || 'cancelled_or_invalidated';
        const failTitle = evidenceFailedShortMessage(failReason);
        const failSub = isIncomplete
          ? recSkipped > 0
            ? `已访问 ${fmtInt(recVisited)} 项 · ${fmtInt(recSkipped)} 项读不到，数字可能不全`
            : `已访问 ${fmtInt(recVisited)} 项 · 统计不完整，数字可能不全`
          : `容量数字已保留 · 已访问 ${fmtInt(recVisited)} 项`;
        const mText = L.measureText || ((s, sz) => s.length * sz * 0.72);
        const maxLineW = Math.max(mText(failTitle, 13, 600), mText(failSub, 11.5, 400));
        const bw = Math.max(296, Math.ceil(38 + maxLineW + 20));
        const bh = 104;
        const bx = Math.min(862, 1246 - bw);
        const by = 184;
        const tipR = S.bladeROut - 3;
        const tipx = CX + tipR * S.breath * Math.cos(S.bladeAng * D2R);
        const tipy = CY + tipR * S.breath * Math.sin(S.bladeAng * D2R);
        const [ax, ay] = tailAttach(bx, by, bw, bh, tipx, tipy);
        const tailBase = tailBasePts(bx, by, bw, bh, ax, ay);
        const gap = 8;
        const btnY = by + 58;
        const btnW = Math.floor((bw - 28 - gap) / 2);
        const rescanR = { x: bx + 14, y: btnY, w: btnW, h: 32 };
        const lockedAiR = { x: bx + 14 + btnW + gap, y: btnY, w: bw - 28 - btnW - gap, h: 32 };
        const rescanHov = Boolean(mouse && mouse.inside && inRect(mouse.x, mouse.y, rescanR, 3));

        S.aiBubble = {
          kind: 'evidenceFailed',
          evidenceReason: failReason,
          x: bx,
          y: by,
          w: bw,
          h: bh,
          r: 16,
          alpha: 1,
          pop: 1,
          tone: 'warn',
          pulse: 0,
          icon: { type: 'bang', x: bx + 22, y: by + 23, s: 14, colorRole: 'warn' },
          lockIcon: null,
          lines: [
            { s: failTitle, x: bx + 36, y: by + 22, size: 13, weight: 600, colorRole: 'ink' },
            { s: failSub, x: bx + 36, y: by + 42, size: 11.5, weight: 400, colorRole: 'ink3' },
          ],
          buttons: [
            {
              key: 'rescan',
              label: '重新扫描',
              style: 'primaryBtn',
              icon: 'refresh',
              disabled: false,
              size: 12.5,
              radius: 10,
              r: rescanR,
              hov: rescanHov,
              press: 0,
            },
            {
              key: 'start',
              label: '开始 AI 分析',
              style: 'disabled',
              icon: 'lock',
              disabled: true,
              size: 12.5,
              radius: 10,
              r: lockedAiR,
              hov: false,
              press: 0,
            },
          ],
          tip: [tipx, tipy],
          tailBase,
          hoverKey: rescanHov ? 'rescan' : null,
        };
      } else if (!inAiStubFlow) {
        const doneSource = rec.source || '目录扫描';
        const doneLine1 = `扫完啦 · ${doneSource} · 用了 ${formatElapsedSec(rec.elapsedMs)} 秒`;
        const doneLine2 = `已访问 ${fmtInt(rec.visited)} 项${
          rec.incomplete && rec.unreadable > 0 ? ` · ${fmtInt(rec.unreadable)} 项跳过` : ''
        }`;
        const hasBadge = Boolean(modelBadge);
        const mText = L.measureText || ((s, sz) => s.length * sz * 0.72);
        const maxLineW = Math.max(
          mText(doneLine1, 13, 600),
          mText(doneLine2, 11.5, 400),
          hasBadge ? mText(modelBadge, 11.5, 600) : 0,
        );
        const bw = Math.max(276, Math.ceil(38 + maxLineW + 20));
        const bh = hasBadge ? 122 : 104;
        const bx = Math.min(862, 1246 - bw);
        const by = hasBadge ? 160 : 184;
        const tipR = S.bladeROut - 3;
        const tipx = CX + tipR * S.breath * Math.cos(S.bladeAng * D2R);
        const tipy = CY + tipR * S.breath * Math.sin(S.bladeAng * D2R);
        const [ax, ay] = tailAttach(bx, by, bw, bh, tipx, tipy);
        const tailBase = tailBasePts(bx, by, bw, bh, ax, ay);
        const gap = 8;
        const btnY = hasBadge ? by + 76 : by + 58;
        const btnW = Math.floor((bw - 28 - gap) / 2);
        const rescanR = { x: bx + 14, y: btnY, w: btnW, h: 32 };
        const rightR = { x: bx + 14 + btnW + gap, y: btnY, w: bw - 28 - btnW - gap, h: 32 };
        const rescanHov = Boolean(mouse && mouse.inside && inRect(mouse.x, mouse.y, rescanR, 3));
        const rightKey = hasBadge ? 'start' : 'go';
        const rightLabel = hasBadge ? '开始 AI 分析' : '去配置 AI';
        const rightHov = Boolean(mouse && mouse.inside && inRect(mouse.x, mouse.y, rightR, 3));

        const lines = [
          { s: doneLine1, x: bx + 36, y: by + 22, size: 13, weight: 600, colorRole: 'ink' },
          { s: doneLine2, x: bx + 36, y: by + 42, size: 11.5, weight: 400, colorRole: 'ink3' },
        ];
        if (hasBadge) {
          lines.push({ s: modelBadge, x: bx + 36, y: by + 61, size: 11.5, weight: 600, colorRole: 'ink2' });
        }

        S.aiBubble = {
          kind: 'scanComplete',
          x: bx,
          y: by,
          w: bw,
          h: bh,
          r: 16,
          alpha: 1,
          pop: 1,
          tone: 'accentSoft',
          pulse: 0,
          icon: { type: 'check', x: bx + 22, y: by + 23, s: 14, colorRole: 'ok' },
          lockIcon: null,
          lines,
          buttons: [
            {
              key: 'rescan',
              label: '重新扫描',
              style: 'outlineBtn',
              icon: null,
              disabled: false,
              size: 12.5,
              radius: 10,
              r: rescanR,
              hov: rescanHov,
              press: 0,
            },
            {
              key: rightKey,
              label: rightLabel,
              style: 'primaryBtn',
              icon: null,
              disabled: false,
              size: 12.5,
              radius: 10,
              r: rightR,
              hov: rightHov,
              press: 0,
            },
          ],
          tip: [tipx, tipy],
          tailBase,
          hoverKey: rescanHov ? 'rescan' : rightHov ? rightKey : null,
        };
      }

      // 净化 AI 本地桩气泡里的 762 示例数，确保完成态全程不出现 762 常数
      if (S.aiBubble && Array.isArray(S.aiBubble.lines)) {
        const realSummary = `${fmt.num} ${fmt.unit}`;
        const realScope = `范围锁定：${rootTitle} ${realSummary} · ${catLabelCount} 类`;
        const mText = L.measureText || ((s, sz) => s.length * sz * 0.72);
        let maxNeedW = S.aiBubble.w;
        for (const ln of S.aiBubble.lines) {
          if (typeof ln.s !== 'string') continue;
          let changed = false;
          if (ln.s.includes('范围锁定：')) {
            ln.s = realScope;
            changed = true;
          } else if (ln.s.includes('762 GB')) {
            const p = S.ai ? clamp01(S.ai.progress || 0) : 0;
            const curNum = ((rec.totalBytes * p) / fmt.divisor).toFixed(1);
            ln.s = ln.s
              .replace(/\d+(?:\.\d+)?\s*\/\s*762 GB/g, `${curNum} / ${realSummary}`)
              .replace(/762 GB/g, realSummary);
            changed = true;
          }
          if (changed) {
            const padLeft = Math.max(18, (ln.x || S.aiBubble.x + 32) - S.aiBubble.x);
            maxNeedW = Math.max(maxNeedW, Math.ceil(padLeft + mText(ln.s, ln.size || 12, ln.weight || 500) + 18));
          }
        }
        if (maxNeedW > S.aiBubble.w) {
          S.aiBubble.w = Math.min(maxNeedW, 1256 - S.aiBubble.x);
        }
      }
      return S;
    }

    // status === 'idle'（刚离开开场扫圈、等待 start_scan 首事件）：绝不闪出 762
    S.fixedAction = null;
    S.aiBubble = null;
    S.specC.arcs = [];
    S.specC.track = { a0: SEAM, a1: SEAM + 360, r0: rIn, r1: rOut, alpha: 1 };
    S.ovLabelC = 0;
    S.center = [
      {
        A: '准备扫描',
        B: '--',
        U: '',
        C: rootTitle,
        D: '',
        alpha: 1,
        dy: 0,
      },
    ];
    return S;
  }

  /**
   * 启动交接 morph 专用包络（仅 flowStage === 'morph' 生效）：
   * 在 demo computeState 的同几何舒展基础上，将真实扇区/环心/气泡与扇区空隙按 demo 的 partM/holeM 窗口平滑长入，
   * 避免真实数据以 alpha=1 在 open=0 直接弹出；morph 结束后与首页 applyOverrides 完全对齐。
   */
  function applyOverrides(S, L, opts) {
    const out = applyOverridesBase(S, L, opts) || S;
    if (opts?.flowStage !== 'morph' || !opts?.startup) return out;

    const morphElapsed = Math.max(0, S.t - S.t0);
    const partM = S.partM;

    // 同几何扇区过渡（对齐 demo computeState 的 SRC 起点与 partM 曲线）：
    // partM=0 为 Logo 满圈黑环区间 [SEAM, SRC_END] 的连续不透明黑色切片，随 partM 平滑过渡为真实扇区跨度与颜色（alpha 恒为 1），
    // partM=1 时 a0/a1/color 与首页 buildRealArcs(partM=1) 完全一致。
    const morphRealArcs = (categories, totalBytes) => {
      const nonZero = (categories || []).filter((c) => c.bytes > 0);
      let cum = 0;
      let aReal = SEAM;
      const arcs = out.specC.arcs || [];
      for (let i = 0; i < nonZero.length; i++) {
        const cat = nonZero[i];
        const frac = totalBytes > 0 ? cat.bytes / totalBytes : 0;
        const srcA0 = SEAM + (SRC_END - SEAM) * cum;
        const srcA1 = SEAM + (SRC_END - SEAM) * (cum + frac);
        const rawSpan = frac * 360;
        const targetA0 = aReal;
        const targetA1 = aReal + rawSpan;
        aReal += rawSpan;
        cum += frac;
        const effGap = Math.min(0.9 * partM, rawSpan * 0.25);
        const arc = arcs[i];
        if (!arc) continue;
        arc.a0 = lerp(srcA0, targetA0, partM) + effGap / 2;
        arc.a1 = Math.max(arc.a0 + 0.25, lerp(srcA1, targetA1, partM) - effGap / 2);
      }
    };

    if (out.specC && out.specC.track) out.specC.track.alpha *= partM;

    if (scan.status === 'complete' && scan.complete) {
      morphRealArcs(scan.complete.categories, scan.complete.totalBytes);
      // 正常完成保持 demo BLADE_REST；证据失败/超时中途退出时平滑插值回 BLADE_REST 避免拨片跳角
      if (opts.startup.exitIsPartial && Number.isFinite(opts.startup.exitBladeMidDeg)) {
        out.bladeAng = lerp(opts.startup.exitBladeMidDeg, BLADE_REST, smoothstep(seg(morphElapsed, 0, 0.5)));
      } else {
        out.bladeAng = BLADE_REST;
      }
      if (out.specC?.blade) out.specC.blade.ang = out.bladeAng;
    } else if (scan.status === 'stopped' || scan.status === 'error') {
      if (scan.complete) morphRealArcs(scan.complete.categories, scan.complete.totalBytes);
      const fromAng = Number.isFinite(opts.startup.exitBladeMidDeg) ? opts.startup.exitBladeMidDeg : scan.bladeAng;
      out.bladeAng = lerp(fromAng, scan.bladeAng, smoothstep(seg(morphElapsed, 0, 0.5)));
      if (out.specC?.blade) {
        out.specC.blade.ang = out.bladeAng;
        out.specC.blade.glow *= 1 - smoothstep(seg(morphElapsed, 0, 0.5));
      }
    }

    // 环心真实读数：沿用 demo state.js #11 首段读数淡入曲线 seg(t, t0+0.23, t0+0.44) 与 dy 上浮
    const aIn = seg(S.t, S.t0 + 0.23, S.t0 + 0.44);
    out.center = (out.center || [])
      .map((s) => ({ ...s, alpha: aIn, dy: (1 - aIn) * 6 }))
      .filter((s) => s.alpha > 0.003);

    // 外部标签：沿用 demo labelsIn 窗口（t0+0.62 .. t0+0.97，E.outCubic），到首页时已收敛为 1
    const lblU = seg(S.t, S.t0 + (TL.labelsIn ?? 0.62), S.t0 + (TL.labelsIn ?? 0.62) + 0.35);
    out.ovLabelC = 1 - Math.pow(1 - lblU, 3);

    // 完成气泡文案只在进入首页后出现：morph 展开过程中不提前弹出完成气泡，避免与展开过渡矛盾
    out.aiBubble = null;
    out.warnDetail = null;

    return out;
  }

  function getSnapshot() {
    return {
      active: scan.active,
      status: scan.status,
      scanId: scan.scanId,
      root: scan.root,
      childName: scan.childName,
      doneChildren: scan.doneChildren,
      totalChildren: scan.totalChildren,
      visited: scan.visited,
      bytesSoFar: scan.bytesSoFar,
      unreadable: scan.unreadable,
      skipped: scan.skipped,
      mftDone: scan.mftDone,
      mftTotal: scan.mftTotal,
      source: scan.source,
      sourceKind: scan.sourceKind,
      phase: scan.phase,
      elapsedMs: scan.elapsedMs,
      errorMessage: scan.errorMessage,
      progressCategories: scan.progressCategories,
      complete: scan.complete,
      cancelled: scan.cancelled,
      evidence: { ...scan.evidence },
      evidenceReady: isEvidenceReadyForScan(scan),
      evidenceFailed: isEvidenceFailedForScan(scan),
      preparing: isScanPreparingEvidence(scan),
      tailProgress: Number((scan.tailProgress || 0).toFixed(4)),
      staleEventsDropped: scan.staleEventsDropped,
      volumeIdentity: scan.volumeIdentity || '',
      autoRebuild: { ...scan.autoRebuild },
      cachedRoots: Array.from(scan.cacheByRoot.keys()),
      cachedDrives: Array.from(scan.cacheByRoot.values()).map((c) => ({
        root: c.root,
        volumeIdentity: c.volumeIdentity,
        cacheKey: c.cacheKey,
        settledKind: c.settledKind,
        evidenceStatus: c.evidence?.status || null,
        evidenceReason: c.evidence?.reason || null,
        totalBytes: c.record?.totalBytes ?? 0,
      })),
    };
  }

  function noteExternalScanId(pid) {
    const n = Number(pid) || 0;
    if (n > scan.maxSeenScanId) scan.maxSeenScanId = n;
  }

  return {
    state: scan,
    enable,
    getValidDriveCache,
    getCached,
    commitCurrentCache,
    invalidateCache,
    restoreFromCache,
    stopPreparing,
    setVolumeIdentityForRoot,
    noteExternalScanId,
    canAutoRebuild,
    beginScan,
    beginAutoRebuild,
    finishAutoRebuild,
    bindAck,
    onProgress,
    onComplete,
    onEnhanced,
    onEvidenceStatus,
    markEvidenceTimeout,
    invalidateDriveOnBackendEvict,
    onCancelled,
    onError,
    isEvidenceReady: (id = scan.scanId, root = scan.root) => isEvidenceReadyForScan(scan, id, root),
    isEvidenceFailed: (id = scan.scanId, root = scan.root) => isEvidenceFailedForScan(scan, id, root),
    isEvidencePending: (id = scan.scanId, root = scan.root) => isEvidencePendingForScan(scan, id, root),
    isCapacityAndEvidenceReady: (id = scan.scanId, root = scan.root) => isCapacityAndEvidenceReady(scan, id, root),
    isPreparingEvidence: () => isScanPreparingEvidence(scan),
    update,
    applyOverrides,
    getSnapshot,
  };
}

// 启动动画常量与单一进度数据源：
// - LOGO 几何/曲线参数全部取 demo document.json / logoSplash.js 原值；
// - 启动扫圈阶段唯一归一化进度变量 progress ∈ [0, 1]（由拨片首圈转角 headDeg 经 progressFromTurnDeg 严格映射）
//   同时驱动黑环终点角 revealFrontDeg 与圆心百分比文本 percent，杜绝弧线与数字两套时间轴各算各的；
// - 决策6（进度尾段）：总进度 = 容量段 0–90% + 整理证据段 90–100%。
//   * 确定性 MFT 扫描将真实记录比例 mftDone/mftTotal 线性映射到 0–0.90（mftActiveProgressCap = capacityProgressCap = 0.90）；
//   * 无总量回退模式扫描期与整理证据期全程不显示假 %（badgeAlpha = 0），弧线同样受 0–0.90 容量段与 0.90–0.99 证据限速爬升约束；
//   * 容量完成后若证据 pending，headDeg 从 90% 对应角限速渐近爬向 99%（evidenceCreepCap = 0.99，永不 >= 100%）；
//   * 同轮证据 ready 后用 catchup 短时间内补满到 360°/100% 同帧进 morph；快照秒回且已 ready 仍保 ≥1.0s / fastAnimTarget 预算。
const SPLASH_REVEAL_START = ARC_BOTTOM_RIGHT.startOutDeg;
const SPLASH_REVEAL_END = ARC_TOP_LEFT.endOutDeg;
const SPLASH_START_TURN = SPLASH_REVEAL_START - LOGO_GEOMETRY.bladeStartDeg; // ≈ 36.053°

export const STARTUP_MOTION = Object.freeze({
  initialHold: 0.16, // demo initialHold（虚拟秒）
  sweepDuration: 2.0, // demo sweepDuration（虚拟秒）
  sweepGamma: 0.74, // demo sweepGamma
  t0: 0.16 + 2.0, // 2.16：demo 虚拟满圈时间 initialHold + sweepDuration
  logoScale: 1.25, // demo logoScale（启动幕 Logo 比例，外环半径 84*1.25 = 105）
  minAnimDuration: 1.0, // 动画段最短真实时长（秒），未满 1.0s 绝不 morph
  fastAnimTarget: 1.15, // 快照/秒回目标动画段总时长（秒），落在要求的 1.0~1.3s 区间
  fastAvgRateCap: 2.4, // 快速补完预算参考平均虚拟速率（虚拟秒/真实秒）
  slowAvgRateRef: 1.2, // 扫描较久后完成时的参考平均虚拟速率（虚拟秒/真实秒）
  minAnimCatchupBudget: 0.35, // 非秒回补完最短预算（秒）
  maxAnimCatchupBudget: 2.0, // 补完预算上限（秒）= 一个名义 sweepDuration
  minCatchupDuration: 0.10, // 补完曲线最短时长保护（秒）
  nominalRate: 1.0, // 无总量时名义虚拟时钟速率（1 虚拟秒 / 真实秒）
  maxTrackRate: 4.0, // 保留兼容字段
  trackTauVirtual: 0.2, // 保留兼容字段
  capacityProgressCap: 0.90, // 决策6：容量段占总进度上限（0..100% 容量进度 → 0..90% 总进度）
  mftActiveProgressCap: 0.90, // 确定性 MFT 容量段上限（与 capacityProgressCap 统一，容量满时总进度=90%）
  evidenceCreepCap: 0.99, // 决策6：整理证据等待期渐近爬升上限（永不 >= 1.00，确保 100% 只在 ready 落定时出现）
  evidenceCreepTau: 3.2, // 90%→99% 指数限速爬升时间常数（秒）
  evidenceCreepMaxRatePerSec: 0.032, // 整理证据段最大爬升速率（总进度/秒，约 3.2%/s）
  evidenceReadyCatchupMin: 0.14, // 同轮 ready 后 90–99%→100% 补满最短时长（秒）
  evidenceReadyCatchupMax: 0.36, // 同轮 ready 后 90–99%→100% 补满最长时长（秒）
  indeterminateSweepTau: 1.25, // 无分母扫描弧线渐近逼近 90% 的时间常数（秒）
  indeterminateSweepGamma: 1.35, // 无分母扫描弧线起步平滑指数（C¹ 零初速起步）
  mftTrackTau: 0.08, // 确定性 MFT 弧线线性跟随时间常数（秒）
  mftMaxOmegaDeg: 420, // 确定性 MFT 拨片最大角速度（度/秒），防止瞬间跳变
  mftMinCloseOmegaDeg: 15, // 逼近目标比例末段最小收口角速度（度/秒），消除指数渐近尾巴确保精确落点
  mftCatchupDegPerSec: 260, // 确定性 MFT 提前完成时的参考补完角速度（度/秒）
  badgeCatchupFadeSec: 0.16, // 无总量切入 ready 补完时的短淡入包络（秒），避免单帧硬弹出
  rateSmoothTau: 0.055, // 扫描期速率平滑时间常数（秒），速度连续无瞬跳
  orbitCruiseDegPerVt: 360 / 2.0, // 保留兼容字段
  orbitRampVirtual: 0.35, // 保留兼容字段
  orbitBadgeFadeVt: 0.25, // 保留兼容字段
  lapMinDuration: 0.2, // 保留兼容字段
  lapMaxDuration: 2.0, // 保留兼容字段
  lapAvgSpeedRatio: 0.75, // 保留兼容字段
  morph: 1.1, // 交接 morph 时长（秒），直接驱动 demo computeState(t0 + elapsed, t0, ...)
});

function progressFromTurnDeg(turnDeg) {
  if (turnDeg <= SPLASH_START_TURN) return 0;
  if (turnDeg >= 360 - 1e-9) return 1;
  return clamp01((turnDeg - SPLASH_START_TURN) / (360 - SPLASH_START_TURN));
}

function turnDegFromProgress(progress) {
  const p = clamp01(progress);
  if (p <= 0) return 0;
  return SPLASH_START_TURN + p * (360 - SPLASH_START_TURN);
}

// 与 demo logoSplash.js 一致的百分比取整规则（+1e-9 避免 IEEE-754 0.29*100=28.999999999999996 掉 1%；100 仅在满比例时显示）
function percentFromProgress(progress) {
  const p = clamp01(progress);
  return p >= 1 - 1e-9 ? 100 : Math.min(99, Math.floor(p * 100 + 1e-9));
}

function startupPercentLabel(progress) {
  return `${percentFromProgress(progress)}%`;
}

// ∫_0^u smoothstep(x) dx = u³ - u⁴/2（u ∈ [0,1]），是分段 smoothstep 速率曲线的精确原函数。
function intSmoothstep(u) {
  const x = clamp01(u);
  return x * x * x - 0.5 * x * x * x * x;
}

/**
 * 构造 C² 平滑速率计划：
 *   [0, a]        : v 从 v0 经 smoothstep 渐变到 vc（τ=0 处速度精确等于当前速度 v0、加速度为 0，无速度突跳）
 *   [a, T-b]      : 匀速 vc
 *   [T-b, T]      : v 从 vc 经 smoothstep 渐变到 0（τ=T 处速度与加速度均为 0，平滑停稳）
 * 并由 ∫v dt = dX 精确反解 vc（三段 smoothstep 积分各有精确解析式，任意 dt 步长下位置无累积误差且精确到达终点）。
 */
function makeSmoothRatePlan(dX, duration, v0) {
  const T = Math.max(1e-3, duration);
  const startV = Math.max(0, v0 || 0);
  const dist = Math.max(0, dX);
  const a = Math.min(0.2, T * 0.25, (dist / Math.max(startV, 1e-3)) * 0.5);
  const b = Math.min(0.38, T * 0.42);
  const denom = Math.max(1e-4, T - (a + b) / 2);
  const vc = Math.max(0, (dist - (a / 2) * startV) / denom);
  return { T, a, b, v0: startV, vc, dX: dist };
}

function evalSmoothRatePlan(p, tau) {
  if (tau <= 0) return { frac: 0, v: p.v0 };
  if (tau >= p.T) return { frac: 1, v: 0 };
  const { T, a, b, v0, vc, dX } = p;
  const seg3Start = T - b;
  const norm = dX > 1e-12 ? dX : 1;
  if (a > 1e-9 && tau < a) {
    const d = v0 * tau + (vc - v0) * a * intSmoothstep(tau / a);
    return { frac: d / norm, v: v0 + (vc - v0) * smoothstep(tau / a) };
  }
  if (tau < seg3Start || b <= 1e-9) {
    const d = (a * (v0 + vc)) / 2 + (tau - a) * vc;
    return { frac: d / norm, v: vc };
  }
  const d12 = (a * (v0 + vc)) / 2 + (seg3Start - a) * vc;
  const dt = tau - seg3Start;
  const d = d12 + vc * (dt - b * intSmoothstep(dt / b));
  return { frac: d / norm, v: vc * (1 - smoothstep(dt / b)) };
}

// 满圈后（vt > t0）拨片绕行的解析转角：对 cruise*smoothstep(e/ramp) 积分，e=ramp 处与匀速段严格相接（C¹ 连续）。
function orbitAngleFromExtraVt(extraVt) {
  const e = Math.max(0, extraVt);
  const c = STARTUP_MOTION.orbitCruiseDegPerVt;
  const r = STARTUP_MOTION.orbitRampVirtual;
  if (e <= 0) return 0;
  if (e <= r) return c * r * intSmoothstep(e / r);
  return 0.5 * c * r + c * (e - r);
}

function orbitOmegaAtVt(vt, t0, clockRate) {
  if (vt <= t0) return 0;
  return STARTUP_MOTION.orbitCruiseDegPerVt * smoothstep((vt - t0) / STARTUP_MOTION.orbitRampVirtual) * clockRate;
}

export function createFlow({ onAnalyze, onConfirmOk, onCancelConfirm, onBubbleAction, onConfigure, onAutoRebuild, onEvidenceLocked } = {}) {
  const values = { ...DEMO_DEFAULT_VALUES };
  const t0 = values.initialHold + values.sweepDuration; // 2.16
  const endRel = ANCHORS.published;
  const hover = createHoverController();

  const state = {
    mode: 'replay', // 'replay' | 'hold' | 'interactive'
    stage: 'replay',
    startup: null,
    t: 0,
    speed: 1,
    configFocus: 'model',
    runUntilRel: null,
    advance: null,
    mouse: { x: -1, y: -1, inside: false },
    lastClickTarget: null,
    holdShowCursor: true,
    splashCaption: true,
    localConfig: {
      provider: 'deepseek',
      model: 'deepseek-chat',
      baseUrl: 'https://api.deepseek.com/v1',
      key: '',
      hasApiKey: false,
      savedKeyLen: 0,
      test: '未测试',
      saved: false,
    },
    testSeq: 0,
    warnDetailOpen: false,
    bubbleFocusSeq: 0,
    bubbleFocusAge: 1,
  };

  const BUBBLE_FOCUS_DUR = 0.48;

  function closeWarnDetail() {
    state.warnDetailOpen = false;
  }

  function triggerBubbleFocus() {
    state.bubbleFocusSeq += 1;
    state.bubbleFocusAge = 0;
  }

  function inWarnChromeRect(x, y, r, pad, L, chromeOffset) {
    if (L && L.topbarLeft) return inChromeRect(x, y, r, pad, chromeOffset, 'left');
    return inRect(x, y, r, pad);
  }

  function activateDockedBlade(S, hooks) {
    state.lastClickTarget = 'blade';
    state.warnDetailOpen = false;
    if (hooks && (hooks.scanStatus === 'stopped' || hooks.scanStatus === 'error')) {
      hooks.onRescan?.();
      return true;
    }
    const bub = S && S.aiBubble && S.aiBubble.alpha > 0.5 ? S.aiBubble : null;
    if (bub && bub.kind === 'evidenceFailed') {
      triggerBubbleFocus();
      onEvidenceLocked?.(bub.evidenceReason || null);
      return true;
    }
    // 确认冒泡阶段：仅明确按钮（及其键盘激活）算授权，点击橙色拨片不得静默触发付费启动。
    if (bub && bub.kind === 'confirming') {
      triggerBubbleFocus();
      return true;
    }
    // 分析中主按钮禁用，拨片不得回落到次按钮「重新扫描」。
    if (bub?.buttons?.some((b) => b.key === 'start' && b.disabled)) return true;
    if (bub && Array.isArray(bub.buttons) && bub.buttons.length > 0) {
      const enabled = bub.buttons.filter((b) => b && !b.disabled);
      const primary =
        enabled.find((b) => b.style === 'primaryBtn' || b.style === 'primaryPill') ||
        enabled.find((b) => b.style === 'ink') ||
        enabled[0] ||
        null;
      if (primary) {
        if (hooks && hooks.scanStatus === 'complete' && bub.kind === 'scanComplete' && primary.key === 'rescan') {
          hooks.onRescan?.();
          return true;
        }
        if (state.mode !== 'interactive') {
          if (primary.key === 'go') enterHomeInteractive();
          else if (primary.key === 'start') setStageAnchor('ready', ANCHORS.ready);
          else if (primary.key === 'confirmOk' || primary.key === 'cancelConfirm') setStageAnchor('confirming', ANCHORS.confirming);
          else if (primary.key === 'resume' || primary.key === 'cancel') setStageAnchor('paused', ANCHORS.paused);
          else if (primary.key === 'retry') setStageAnchor('incomplete', ANCHORS.incomplete);
        }
        handleAction(primary.key);
        return true;
      }
    }
    triggerBubbleFocus();
    return true;
  }

  const abs = (rel) => t0 + rel;
  const rel = () => state.t - t0;

  function configAnchorRel() {
    if (state.configFocus === 'key') return ANCHORS.configKey;
    if (state.configFocus === 'none') return ANCHORS.configNeutral;
    return ANCHORS.configModel;
  }

  function setStageAnchor(stage, relT) {
    state.startup = null;
    state.mode = 'interactive';
    state.stage = stage;
    state.advance = null;
    state.runUntilRel = null;
    state.warnDetailOpen = false;
    state.t = abs(relT);
  }

  function playSegment(fromRel, toRel, nextStage, onDone = null) {
    state.mode = 'interactive';
    state.stage = 'advancing';
    state.t = abs(fromRel);
    state.runUntilRel = null;
    state.warnDetailOpen = false;
    state.advance = {
      toAbs: abs(toRel),
      onDone:
        onDone ||
        (() => {
          state.stage = nextStage;
          if (nextStage === 'config') state.t = abs(configAnchorRel());
        }),
    };
  }

  function startReplay() {
    state.startup = null;
    state.mode = 'replay';
    state.stage = 'replay';
    state.t = 0;
    state.advance = null;
    state.runUntilRel = null;
    state.holdShowCursor = true;
  }

  let lastStartupScan = null;

  function curveOpts() {
    return {
      initialHold: values.initialHold,
      sweepDuration: values.sweepDuration,
      sweepGamma: values.sweepGamma,
    };
  }

  function createStartupState({ isAutoRebuild = false, autoRebuildReason = null } = {}) {
    return {
      phase: 'sweep', // 'sweep'（0–90% 扫描/补到90% 或 ready 后补满 100%）| 'preparing'（90–99% 限速等待同轮证据）| 'morph'
      age: 0, // 本轮动画段真实已播放时长（秒）
      vt: 0, // 虚拟时间（秒，单调不减）
      clockRate: STARTUP_MOTION.nominalRate, // 虚拟时钟速率（虚拟秒/真实秒，平滑插值）
      headDeg: 0, // 拨片连续旋转角（0→CAP_END_DEG 为容量段，CAP_END_DEG→CREEP_CAP_DEG 为整理段，ready 才补至 360°）
      orbitOmega: 0, // 拨片当前角速度（度/真实秒）
      indeterminate: true,
      sawMft: false,
      work: 0, // 单调不减的真实 MFT 记录比例 mftDone/mftTotal
      mftDone: 0,
      mftTotal: 0,
      visited: 0,
      label: '已访问 0 项',
      terminal: null,
      endedAt: 0,
      evidenceGate: 'idle', // 'idle' | 'preparing' | 'ready' | 'failed'
      evidenceReason: null,
      evidenceWaitStartAge: null,
      evidenceWaitElapsed: 0,
      evidenceTimedOut: false,
      isAutoRebuild: Boolean(isAutoRebuild),
      autoRebuildReason: autoRebuildReason || null,
      completeAtAge: null,
      percentAtComplete: 0,
      badgeAlphaAtComplete: 0,
      badgeAlphaAtReady: 0,
      catchup: null,
      openAt: null,
      open: 0,
      pipReady: false,
      exitFrame: null,
      exitBladeMidDeg: null,
      exitIsPartial: false,
      captionDoneMix: 0,
    };
  }

  function startTauriIntro() {
    state.mode = 'interactive';
    state.stage = 'splash';
    state.t = 0;
    state.splashCaption = true;
    state.holdShowCursor = false;
    state.runUntilRel = null;
    state.advance = null;
    state.startup = createStartupState({ isAutoRebuild: false, autoRebuildReason: null });
  }

  function resetStartupForAutoRebuild(reason = null) {
    if (!state.startup) return false;
    const pipReady = Boolean(state.startup.pipReady);
    state.stage = 'splash';
    state.t = 0;
    state.startup = createStartupState({ isAutoRebuild: true, autoRebuildReason: reason });
    state.startup.pipReady = pipReady;
    return true;
  }

  // 单一数据源构造扫圈帧：唯一归一化进度 progress = progressFromTurnDeg(s.headDeg)
  // 同时驱动弧线终点角 revealFrontDeg 与圆心百分比文本 percent，任何可见时刻 percent === percentFromProgress(progress)。
  function buildStartupFrame(s) {
    const M = STARTUP_MOTION;
    const progress = progressFromTurnDeg(s.headDeg);
    const revealFrontDeg = SPLASH_REVEAL_START + progress * (SPLASH_REVEAL_END - SPLASH_REVEAL_START);
    const percent = percentFromProgress(progress);
    const clampedTurnDeg = Math.min(360, Math.max(0, s.headDeg));
    const turnFrac = clampedTurnDeg / 360;
    const progressBadge = progress <= 0 ? 0 : smoothstep(clamp01(progress / 0.08));

    let badgeAlpha = 0;
    if (!s.terminal) {
      // 无总量扫描中不显示假 %；确定性 MFT 扫描中显示与弧线同一数据源的实时 %
      badgeAlpha = s.indeterminate ? 0 : progressBadge;
    } else if (s.terminal === 'complete') {
      if (s.evidenceGate !== 'ready') {
        // 容量已完成但证据仍 pending（含 0–90% 收尾与 90–99% 爬升）：无分母继续零假 %，MFT 照常显示 90–99%
        badgeAlpha = s.indeterminate ? 0 : progressBadge;
      } else if (s.catchup?.ready) {
        const fadeDur = Math.min(M.badgeCatchupFadeSec, Math.max(0.06, s.catchup.duration * 0.5));
        const mixIn = smoothstep(clamp01((s.age - s.catchup.startAge) / fadeDur));
        badgeAlpha = lerp(Math.min(s.badgeAlphaAtReady, progressBadge), progressBadge, mixIn);
      } else {
        badgeAlpha = progressBadge;
      }
    } else {
      // stopped / error 退出保留当前状态（无总量不冒假 %）
      badgeAlpha = s.indeterminate ? 0 : progressBadge;
    }

    const bladeAnglesDeg = [
      LOGO_GEOMETRY.bladeStartDeg + s.headDeg,
      LOGO_GEOMETRY.bladeEndDeg + s.headDeg,
    ];

    return {
      turnFrac,
      turnDeg: clampedTurnDeg,
      progress,
      revealFrontDeg,
      percent,
      badgeAlpha,
      bladeAnglesDeg,
    };
  }

  // 容量完成但证据仍在 pending：若弧线尚未到达容量段上限 90%（CAP_END_DEG），平滑补至 90% 后转入 preparing 限速爬向 99%。
  function prepareCapacityCapCatchup(s) {
    const M = STARTUP_MOTION;
    const capDeg = turnDegFromProgress(M.capacityProgressCap);
    s.completeAtAge = s.age;
    const preProgress = progressFromTurnDeg(s.headDeg);
    const preProgressBadge = preProgress <= 0 ? 0 : smoothstep(clamp01(preProgress / 0.08));
    s.badgeAlphaAtComplete = s.indeterminate ? 0 : preProgressBadge;
    s.percentAtComplete = percentFromProgress(preProgress);

    if (s.headDeg >= capDeg - 1e-4) {
      s.headDeg = Math.max(s.headDeg, capDeg);
      s.catchup = null;
      s.phase = 'preparing';
      return;
    }

    const dAng = Math.max(0, capDeg - s.headDeg);
    const remVEquiv = (dAng / 360) * M.sweepDuration;
    const duration = Math.min(
      0.95,
      Math.max(
        M.minCatchupDuration,
        dAng / M.mftCatchupDegPerSec,
        remVEquiv / M.fastAvgRateCap,
        M.fastAnimTarget * M.capacityProgressCap - s.age,
      ),
    );
    s.phase = 'sweep';
    s.catchup = {
      mode: 'cap',
      ready: false,
      startAge: s.age,
      duration,
      fromDeg: s.headDeg,
      targetDeg: capDeg,
      dAng,
      ratePlan: makeSmoothRatePlan(dAng, duration, s.orbitOmega),
    };
  }

  // 同轮证据已 ready：从当前角（0–99%）平滑补满到 360°/100% 再进 morph；快照秒回且已 ready 保持 minAnimDuration=1.0s / fastAnimTarget 预算。
  function prepareReadyCatchup(s) {
    const M = STARTUP_MOTION;
    if (s.completeAtAge == null) s.completeAtAge = s.age;
    const preProgress = progressFromTurnDeg(s.headDeg);
    const preProgressBadge = preProgress <= 0 ? 0 : smoothstep(clamp01(preProgress / 0.08));
    s.badgeAlphaAtReady = s.indeterminate ? 0 : preProgressBadge;
    s.phase = 'sweep';

    if (s.headDeg >= 360 - 1e-9 && s.age >= M.minAnimDuration - 1e-9 && s.badgeAlphaAtReady >= 0.99) {
      s.headDeg = 360;
      s.catchup = null;
      return;
    }

    // 快照秒回（0.05s）且证据在扫圈起步前已 ready：沿 demo 原始 sweep 曲线在 fastAnimTarget 预算内完整播完
    if (s.indeterminate && s.headDeg <= 1e-4 && s.vt < t0 - 1e-4) {
      const remV = Math.max(0, t0 - s.vt);
      let remBudget;
      if (s.age < M.fastAnimTarget) {
        remBudget = Math.max(M.fastAnimTarget - s.age, remV / M.fastAvgRateCap, M.minAnimDuration - s.age);
      } else {
        remBudget = Math.min(
          M.maxAnimCatchupBudget,
          Math.max(M.minAnimCatchupBudget, remV / M.slowAvgRateRef),
        );
      }
      const duration = Math.max(M.minCatchupDuration, remBudget, M.minAnimDuration - s.age);
      s.catchup = {
        mode: 'sweep',
        ready: true,
        startAge: s.age,
        duration,
        fromVt: s.vt,
        ratePlan: makeSmoothRatePlan(remV, duration, s.clockRate),
      };
      return;
    }

    const dAng = Math.max(0, 360 - s.headDeg);
    let remBudget;
    if (s.age < M.fastAnimTarget) {
      const remVEquiv = (dAng / 360) * M.sweepDuration;
      remBudget = Math.max(
        M.fastAnimTarget - s.age,
        remVEquiv / M.fastAvgRateCap,
        M.minAnimDuration - s.age,
      );
    } else {
      remBudget = Math.min(
        M.evidenceReadyCatchupMax,
        Math.max(M.evidenceReadyCatchupMin, dAng / M.mftCatchupDegPerSec),
      );
    }
    const duration = Math.max(M.minCatchupDuration, remBudget, M.minAnimDuration - s.age);
    s.catchup = {
      mode: 'angle',
      ready: true,
      startAge: s.age,
      duration,
      fromDeg: s.headDeg,
      targetDeg: 360,
      dAng,
      ratePlan: makeSmoothRatePlan(dAng, duration, s.orbitOmega),
    };
  }

  function enterStartupMorph(s, partial) {
    s.phase = 'morph';
    state.stage = 'morph';
    s.openAt = s.age;
    s.open = 0; // 首帧交接必须先画 open=0，下一帧再推进
    state.t = t0;
    s.clockRate = 0;
    if (partial) {
      s.exitFrame = buildStartupFrame(s);
      s.exitBladeMidDeg = (s.exitFrame.bladeAnglesDeg[0] + s.exitFrame.bladeAnglesDeg[1]) * 0.5;
      s.exitIsPartial = true;
    } else {
      s.vt = Math.max(s.vt, t0);
      s.exitFrame = null;
      s.exitIsPartial = false;
    }
  }

  function finishStartupToHome() {
    state.startup = null;
    state.mode = 'interactive';
    state.stage = 'home';
    state.advance = null;
    state.runUntilRel = null;
    state.holdShowCursor = false;
    // state.t 保持 t0+1.10（demo wake 曲线已收敛点），不跳变到锚点，避免呼吸相位跳帧
  }

  function handleStartupEvidenceFailure(s, liveScan, reason, timedOut = false) {
    const canRebuild =
      reason !== 'truncated' &&
      !liveScan?.autoRebuild?.attempted &&
      typeof onAutoRebuild === 'function';
    if (canRebuild) {
      const started = onAutoRebuild({
        root: liveScan.root,
        reason,
        parentScanId: liveScan.scanId,
      });
      if (started) return;
    }
    if (liveScan?.autoRebuild?.active) {
      liveScan.autoRebuild = { ...liveScan.autoRebuild, active: false };
    }
    s.evidenceGate = 'failed';
    s.evidenceReason = reason;
    s.evidenceTimedOut = Boolean(timedOut);
    enterStartupMorph(s, true);
  }

  // 同步真实扫描状态与阶段迁移；不推进时钟（时钟推进只在 update(dt) 中发生，保证重复调用幂等）。
  function syncStartup(scan) {
    if (scan) lastStartupScan = scan;
    const s = state.startup;
    if (!s) return;
    const liveScan = scan || lastStartupScan;
    const M = STARTUP_MOTION;

    // 停止/错误出口不受证据门禁约束，始终立即退出启动幕进入首页可重试态。
    if (liveScan && s.phase !== 'morph' && (liveScan.status === 'stopped' || liveScan.status === 'error')) {
      s.terminal = liveScan.status;
      s.endedAt = s.age;
      s.evidenceGate = 'failed';
      s.evidenceReason = liveScan.evidence?.reason || 'cancelled_or_invalidated';
      enterStartupMorph(s, true);
      return;
    }

    if (liveScan && !s.terminal) {
      s.visited = Number(liveScan.visited) || 0;
      if (liveScan.mftTotal > 0 && liveScan.mftDone >= 0) {
        s.sawMft = true;
        s.work = Math.max(s.work, clamp01(liveScan.mftDone / liveScan.mftTotal));
        s.mftTotal = Number(liveScan.mftTotal) || s.mftTotal;
        s.mftDone = Math.max(s.mftDone, Number(liveScan.mftDone) || 0);
      }
      s.indeterminate = !s.sawMft;
      s.label = s.indeterminate ? `已访问 ${fmtInt(s.visited)} 项` : startupPercentLabel(progressFromTurnDeg(s.headDeg));

      if (liveScan.status === 'complete') {
        s.terminal = 'complete';
        s.endedAt = s.age;
        if (isEvidenceReadyForScan(liveScan)) {
          s.evidenceGate = 'ready';
          s.evidenceReason = null;
          prepareReadyCatchup(s);
        } else if (isEvidenceFailedForScan(liveScan)) {
          const reason = liveScan.evidence?.reason || 'cancelled_or_invalidated';
          handleStartupEvidenceFailure(s, liveScan, reason, reason === 'timeout');
          return;
        } else {
          s.evidenceGate = 'preparing';
          s.evidenceWaitStartAge = s.age;
          s.evidenceWaitElapsed = 0;
          prepareCapacityCapCatchup(s);
        }
      }
    }

    if (s.phase === 'morph') {
      const morphElapsed = Math.max(0, s.age - (s.openAt ?? s.age));
      s.open = clamp01(morphElapsed / M.morph);
      // 原生 demo morph 时间：直接传给 computeState(t, t0, ...) 与 logoScale→S.rOut/84 叠环淡出
      state.t = t0 + Math.min(M.morph, morphElapsed);
      if (s.open >= 1) finishStartupToHome();
      return;
    }

    if (s.terminal === 'complete') {
      // 双门槛核验：未拿到同轮 evidence ready 前绝不进入 morph；拿到同轮 failed 或等待超时后按失败分流处理。
      const evidenceReady = isEvidenceReadyForScan(liveScan);
      const evidenceFailed = isEvidenceFailedForScan(liveScan);
      if (evidenceReady) {
        s.evidenceGate = 'ready';
        s.evidenceReason = null;
        if (!(s.catchup && s.catchup.ready) && s.headDeg < 360 - 1e-9) {
          prepareReadyCatchup(s);
        } else if (s.phase === 'preparing') {
          prepareReadyCatchup(s);
        }
      } else if (evidenceFailed) {
        const reason = liveScan.evidence?.reason || 'cancelled_or_invalidated';
        handleStartupEvidenceFailure(s, liveScan, reason, reason === 'timeout');
        return;
      } else {
        if (s.evidenceWaitStartAge == null) s.evidenceWaitStartAge = s.age;
        s.evidenceWaitElapsed = Math.max(0, s.age - s.evidenceWaitStartAge);
        s.evidenceGate = 'preparing';
        if (s.evidenceWaitElapsed >= EVIDENCE_WAIT.timeoutSec) {
          markEvidenceTimeoutOnState(liveScan, liveScan?.scanId);
          handleStartupEvidenceFailure(s, liveScan, 'timeout', true);
          return;
        }
      }

      if (!evidenceReady) {
        // 仍处于证据 pending：完成 0–90% 补圈后进入 preparing 限速爬向 99%，永不提前 100% / morph
        if (s.phase !== 'preparing' && s.catchup?.mode === 'cap') {
          const capDone =
            s.headDeg >= s.catchup.targetDeg - 1e-4 &&
            s.age - s.catchup.startAge >= s.catchup.duration - 1e-9;
          if (capDone) {
            s.headDeg = Math.max(s.headDeg, s.catchup.targetDeg);
            s.catchup = null;
            s.orbitOmega = 0;
            s.phase = 'preparing';
          }
        }
        return;
      }

      // 同轮 evidenceReady：检查 ready 补满 360°/100% 动画是否完成
      let animReady = false;
      if (!s.catchup) {
        animReady = s.headDeg >= 360 - 1e-9;
        if (animReady) {
          s.headDeg = 360;
          s.vt = Math.max(s.vt, t0);
        }
      } else if (s.catchup.mode === 'sweep') {
        animReady = s.vt >= t0 - 1e-9 && s.age - s.catchup.startAge >= s.catchup.duration - 1e-9;
        if (animReady) {
          s.vt = t0;
          s.headDeg = 360;
        }
      } else if (s.catchup.mode === 'angle') {
        animReady = s.headDeg >= 360 - 1e-9 && s.age - s.catchup.startAge >= s.catchup.duration - 1e-9;
        if (animReady) {
          s.headDeg = 360;
          s.vt = Math.max(s.vt, t0);
        }
      }
      if (animReady && s.age >= M.minAnimDuration - 1e-9) {
        enterStartupMorph(s, false);
      }
    }
  }

  function getStartupView() {
    const s = state.startup;
    if (!s) return null;
    const waitingEvidence = s.phase === 'preparing';
    let line1;
    let line2;
    if (s.isAutoRebuild) {
      if (waitingEvidence) {
        line1 = '正在核对目录清单';
        line2 = '核对完就进首页啦';
      } else {
        line1 = '容量出来啦，目录还没理齐，我再理一遍';
        line2 = s.indeterminate
          ? `已访问 ${fmtInt(s.visited)} 项`
          : `已读取 ${fmtInt(s.mftDone)} / ${fmtInt(s.mftTotal)} 项`;
      }
    } else {
      line1 = waitingEvidence
        ? '正在整理扫描证据'
        : s.indeterminate
          ? `正在扫描 ${DISK.letter}`
          : `正在扫描 ${DISK.letter} · MFT 索引`;
      line2 = waitingEvidence
        ? '核对索引完成后进入首页'
        : s.indeterminate
          ? `已访问 ${fmtInt(s.visited)} 项`
          : `已读取 ${fmtInt(s.mftDone)} / ${fmtInt(s.mftTotal)} 项`;
    }
    const captionAlpha =
      s.phase === 'morph'
        ? 1 - smoothstep(clamp01((s.age - (s.openAt ?? s.age)) / 0.24))
        : smoothstep(clamp01(Math.max(s.age, s.vt) / 0.3));
    return {
      phase: s.phase,
      clockTime: Math.min(s.vt, t0),
      vt: s.vt,
      morphTime: state.t,
      open: s.open,
      frame: buildStartupFrame(s),
      exitFrame: s.exitFrame,
      caption: {
        alpha: captionAlpha,
        // 完成事件后、动画补完前绝不切换为与扫圈进度矛盾的「扫描完成」，完成气泡文案只在进首页后出现
        doneMix: 0,
        line1,
        line2,
        doneLine1: '',
        doneLine2: '',
      },
    };
  }

  function seekAbs(tAbs, { showCursor = true } = {}) {
    state.startup = null;
    state.mode = 'hold';
    state.stage = 'hold';
    state.t = Math.max(0, Number(tAbs) || 0);
    state.advance = null;
    state.runUntilRel = null;
    state.holdShowCursor = showCursor;
  }

  function seekRel(tRel, opts) {
    seekAbs(abs(tRel), opts);
  }

  const configListeners = {
    onFocusField: null,
    onBlurFields: null,
    onConfigChanged: null,
    onSaveConfig: null,
    onTestConfig: null,
  };

  function setConfigListeners(listeners = {}) {
    configListeners.onFocusField = typeof listeners.onFocusField === 'function' ? listeners.onFocusField : null;
    configListeners.onBlurFields = typeof listeners.onBlurFields === 'function' ? listeners.onBlurFields : null;
    configListeners.onConfigChanged = typeof listeners.onConfigChanged === 'function' ? listeners.onConfigChanged : null;
    configListeners.onSaveConfig = typeof listeners.onSaveConfig === 'function' ? listeners.onSaveConfig : null;
    configListeners.onTestConfig = typeof listeners.onTestConfig === 'function' ? listeners.onTestConfig : null;
  }

  /** 将统一持久化配置源（设置页保存 / 启动恢复 / 后端事件）同步进快速配置栏，保证两处零分叉。 */
  function syncFromPersistedConfig(canonical) {
    if (!canonical || typeof canonical !== 'object') return;
    const prov = normalizeProviderId(canonical.provider);
    state.localConfig.provider = prov;
    state.localConfig.model = String(canonical.model ?? '');
    state.localConfig.baseUrl = resolveEffectiveBaseUrl(prov, canonical.baseUrl);
    state.localConfig.hasApiKey = Boolean(canonical.hasApiKey);
    state.localConfig.savedKeyLen = Math.max(0, Number(canonical.apiKeyLen || 0));
    state.localConfig.saved = Boolean(canonical.saved);
    state.localConfig.key = '';
    state.localConfig.test = '未测试';
    configListeners.onConfigChanged?.();
  }

  function setModelValue(value) {
    const next = String(value ?? '');
    if (state.localConfig.model === next) return;
    state.localConfig.model = next;
    state.localConfig.test = '未测试';
    state.localConfig.saved = false;
  }

  function setKeyValue(value) {
    const next = String(value ?? '');
    if (state.localConfig.key === next) return;
    state.localConfig.key = next;
    state.localConfig.test = '未测试';
    state.localConfig.saved = false;
  }

  function setConfigFocus(focus) {
    state.configFocus = focus === 'key' ? 'key' : focus === 'model' ? 'model' : 'none';
  }

  function enterHomeInteractive() {
    configListeners.onBlurFields?.();
    setStageAnchor('home', ANCHORS.home);
  }

  function enterConfig(focus = 'model') {
    state.configFocus = focus === 'key' ? 'key' : focus === 'none' ? 'none' : 'model';
    // 锚定在 configNeutral (9.2)：外壳与字段 100% 展开且画布不画假光标/假焦点框，焦点完全交给原生 HTML <input>
    setStageAnchor('config', ANCHORS.configNeutral);
    if (state.configFocus === 'model' || state.configFocus === 'key') {
      configListeners.onFocusField?.(state.configFocus);
    }
  }

  function runQuickConfigTest() {
    const token = ++state.testSeq;
    state.localConfig.test = '测试中…';
    if (configListeners.onTestConfig) {
      Promise.resolve(
        configListeners.onTestConfig({
          provider: state.localConfig.provider,
          model: state.localConfig.model,
          baseUrl: state.localConfig.baseUrl,
          apiKey: state.localConfig.key,
          keepExistingKey: Boolean(state.localConfig.hasApiKey),
        }),
      )
        .then((res) => {
          if (token !== state.testSeq || !res) return;
          if (res.ok) {
            state.localConfig.test = '连接成功';
          } else {
            const msg = String(res.message || '连接失败');
            state.localConfig.test = msg.length > 14 ? `${msg.slice(0, 13)}…` : msg;
          }
          configListeners.onConfigChanged?.();
        })
        .catch(() => {
          if (token === state.testSeq) {
            state.localConfig.test = '测试失败';
            configListeners.onConfigChanged?.();
          }
        });
      return;
    }
    setTimeout(() => {
      if (token === state.testSeq) state.localConfig.test = '连接成功';
    }, 550);
  }

  function playConfigCollapse(targetStage) {
    configListeners.onBlurFields?.();
    state.configFocus = 'none';
    if (targetStage === 'ready') {
      // 字段先淡出（12.15..12.29）→ 外壳 morph 收回成拨片（12.22..12.745）→ 拨片沿 demo 轨迹飞回环上落位（12.43..12.85）→ 才冒「开始 AI 分析」气泡（12.85..13.25）
      playSegment(TL.aiSaveClick, ANCHORS.ready, 'ready');
    } else {
      // 未保存点 X 关闭：同样完整播放字段淡出 → 外壳收回成拨片 → 飞回环上停靠位落位（12.15..12.85），落位后再切回首页气泡
      playSegment(TL.aiSaveClick, TL.aiMorphOut[1], 'home', () => {
        state.stage = 'home';
        state.t = abs(ANCHORS.home);
      });
    }
  }

  function handleAction(key) {
    // 展开/收回等连续过渡段播完前拒绝跳锚打断，确保动画连续播完不跳过
    if (state.advance) return;
    if (key === 'confirmOk' && onConfirmOk) return onConfirmOk();
    if (key === 'cancelConfirm' && onCancelConfirm) return onCancelConfirm();
    if (onBubbleAction && ['resume', 'retry', 'cancel', 'sync'].includes(key)) {
      if (onBubbleAction(key)) return;
    }
    if (onAnalyze && ['confirmOk', 'cancelConfirm', 'pause', 'resume', 'cancel', 'retry', 'reidentify', 'sync'].includes(key)) return;

    switch (key) {
      case 'go':
      case 'goConfig':
        onConfigure?.();
        state.configFocus = 'model';
        playSegment(TL.aiClick1, ANCHORS.configNeutral, 'config', () => {
          state.stage = 'config';
          state.t = abs(ANCHORS.configNeutral);
          configListeners.onFocusField?.('model');
        });
        return;
      case 'modelField':
        if (state.stage !== 'config') return;
        state.configFocus = 'model';
        state.t = abs(ANCHORS.configNeutral);
        configListeners.onFocusField?.('model');
        return;
      case 'keyField':
        if (state.stage !== 'config') return;
        state.configFocus = 'key';
        state.t = abs(ANCHORS.configNeutral);
        configListeners.onFocusField?.('key');
        return;
      case 'providerDeepseek': {
        const prev = getProviderPreset(state.localConfig.provider);
        state.localConfig.provider = 'deepseek';
        state.localConfig.baseUrl = getProviderPreset('deepseek').defaultBaseUrl;
        if (!state.localConfig.model || state.localConfig.model === prev.defaultModel || state.localConfig.model === 'gemini-2.5-pro') {
          state.localConfig.model = 'deepseek-chat';
        }
        state.localConfig.test = '未测试';
        configListeners.onConfigChanged?.();
        return;
      }
      case 'providerGemini': {
        const prev = getProviderPreset(state.localConfig.provider);
        state.localConfig.provider = 'gemini';
        state.localConfig.baseUrl = getProviderPreset('gemini').defaultBaseUrl;
        if (!state.localConfig.model || state.localConfig.model === prev.defaultModel || state.localConfig.model === 'deepseek-chat') {
          state.localConfig.model = 'gemini-2.5-pro';
        }
        state.localConfig.test = '未测试';
        configListeners.onConfigChanged?.();
        return;
      }
      case 'providerCustom':
        state.localConfig.provider = 'custom';
        if (
          state.localConfig.baseUrl === getProviderPreset('deepseek').defaultBaseUrl ||
          state.localConfig.baseUrl === getProviderPreset('gemini').defaultBaseUrl
        ) {
          state.localConfig.baseUrl = '';
        }
        state.localConfig.test = '未测试';
        configListeners.onConfigChanged?.();
        return;
      case 'test':
        runQuickConfigTest();
        return;
      case 'save':
        state.localConfig.saved = true;
        if (state.localConfig.key.trim().length > 0) {
          state.localConfig.hasApiKey = true;
          state.localConfig.savedKeyLen = state.localConfig.key.trim().length;
        }
        if (configListeners.onSaveConfig) {
          Promise.resolve(
            configListeners.onSaveConfig({
              provider: state.localConfig.provider,
              model: state.localConfig.model,
              baseUrl: state.localConfig.baseUrl,
              apiKey: state.localConfig.key,
              keepExistingKey: Boolean(state.localConfig.hasApiKey),
            }),
          ).catch(() => {});
        }
        playConfigCollapse('ready');
        return;
      case 'closeConfig':
        if (state.stage !== 'config') return;
        playConfigCollapse(state.localConfig.saved ? 'ready' : 'home');
        return;
      case 'start':
        if (onAnalyze) return onAnalyze();
        playSegment(TL.aiClick2, ANCHORS.confirming, 'confirming');
        return;
      case 'cancelConfirm':
        setStageAnchor('ready', ANCHORS.ready);
        return;
      case 'confirmOk':
        state.mode = 'interactive';
        state.stage = 'running';
        state.advance = null;
        state.t = abs(TL.aiConfirmClick);
        state.runUntilRel = TL.aiPauseClick;
        return;
      case 'pause':
        playSegment(TL.aiPauseClick, ANCHORS.paused, 'paused');
        return;
      case 'resume':
        state.mode = 'interactive';
        state.stage = 'running';
        state.advance = null;
        state.t = abs(TL.aiResumeClick);
        state.runUntilRel = ANCHORS.incomplete;
        return;
      case 'cancel':
        setStageAnchor('ready', ANCHORS.ready);
        return;
      case 'retry':
      case 'reidentify':
        playSegment(TL.aiRetryClick, ANCHORS.published, 'published');
        return;
      case 'navOverview':
        if (state.mode === 'interactive') {
          if (state.stage === 'config') playConfigCollapse(state.localConfig.saved ? 'ready' : 'home');
          else enterHomeInteractive();
        }
        return;
      default:
        return;
    }
  }

  function update(dtReal) {
    if (state.startup) {
      hover.clearTargets(true);
      const s = state.startup;
      const dt = Math.max(0, Number(dtReal) || 0);
      const M = STARTUP_MOTION;
      s.age += dt;
      // 启动扫圈与补完阶段保持扫描中文案，绝不提前切「扫描完成」
      s.captionDoneMix = 0;

      if (s.phase === 'sweep') {
        if (!s.terminal) {
          if (!s.indeterminate) {
            // 确定性 MFT：真实记录比例 mftDone/mftTotal 线性映射到容量段 0–90%（mftActiveProgressCap = 0.90），
            // 容量满时总进度只到 90%，绝不提前 100%。
            const cappedProgress = Math.min(M.mftActiveProgressCap, s.work * M.capacityProgressCap);
            const targetDeg = Math.max(s.headDeg, turnDegFromProgress(cappedProgress));
            const gap = targetDeg - s.headDeg;
            const desiredOmega =
              gap > 1e-6
                ? Math.min(M.mftMaxOmegaDeg, Math.max(M.mftMinCloseOmegaDeg, gap / M.mftTrackTau))
                : 0;
            s.orbitOmega += (desiredOmega - s.orbitOmega) * (1 - Math.exp(-dt / M.rateSmoothTau));
            s.headDeg = Math.max(s.headDeg, Math.min(targetDeg, s.headDeg + s.orbitOmega * dt));
            if (targetDeg - s.headDeg <= 1e-6) {
              s.headDeg = targetDeg;
              s.orbitOmega *= Math.exp(-dt / M.rateSmoothTau);
            }
            s.vt = Math.max(s.vt, Math.min(t0, values.initialHold + progressFromTurnDeg(s.headDeg) * values.sweepDuration));
            s.label = startupPercentLabel(progressFromTurnDeg(s.headDeg));
          } else {
            // 无总量：弧线平滑推进并渐近逼近容量段 90% 上限（永不超 90%），中心绝不显示假 %。
            const prevHead = s.headDeg;
            const capTurnDeg = turnDegFromProgress(M.capacityProgressCap);
            s.clockRate += (M.nominalRate - s.clockRate) * (1 - Math.exp(-dt / M.rateSmoothTau));
            s.vt += s.clockRate * dt;
            const u = Math.max(0, s.vt - values.initialHold);
            const asymDeg =
              u <= 0
                ? 0
                : capTurnDeg * (1 - Math.exp(-Math.pow(u / M.indeterminateSweepTau, M.indeterminateSweepGamma)));
            s.headDeg = Math.min(capTurnDeg - 1e-4, Math.max(prevHead, asymDeg));
            s.orbitOmega = dt > 1e-6 ? (s.headDeg - prevHead) / dt : s.orbitOmega;
          }
        } else if (s.terminal === 'complete' && s.catchup?.mode === 'cap') {
          const r = evalSmoothRatePlan(s.catchup.ratePlan, s.age - s.catchup.startAge);
          s.headDeg = Math.min(s.catchup.targetDeg, s.catchup.fromDeg + s.catchup.dAng * r.frac);
          s.orbitOmega = r.v;
          s.vt = Math.max(s.vt, Math.min(t0, values.initialHold + progressFromTurnDeg(s.headDeg) * values.sweepDuration));
          if (!s.indeterminate) s.label = startupPercentLabel(progressFromTurnDeg(s.headDeg));
        } else if (s.terminal === 'complete' && s.catchup?.mode === 'angle') {
          const r = evalSmoothRatePlan(s.catchup.ratePlan, s.age - s.catchup.startAge);
          s.headDeg = Math.min(360, s.catchup.fromDeg + s.catchup.dAng * r.frac);
          s.orbitOmega = r.v;
          s.vt = Math.max(s.vt, Math.min(t0, values.initialHold + progressFromTurnDeg(s.headDeg) * values.sweepDuration));
          s.label = startupPercentLabel(progressFromTurnDeg(s.headDeg));
        } else if (s.terminal === 'complete' && s.catchup?.mode === 'sweep') {
          const prevHead = s.headDeg;
          const r = evalSmoothRatePlan(s.catchup.ratePlan, s.age - s.catchup.startAge);
          s.vt = Math.min(t0, s.catchup.fromVt + (t0 - s.catchup.fromVt) * r.frac);
          s.clockRate = r.v;
          s.headDeg = Math.max(prevHead, computeSplashFrame(s.vt, curveOpts()).turnDeg);
          s.orbitOmega = dt > 1e-6 ? (s.headDeg - prevHead) / dt : 0;
        } else if (s.terminal === 'complete') {
          s.clockRate += (0 - s.clockRate) * (1 - Math.exp(-dt / M.rateSmoothTau));
          s.orbitOmega += (0 - s.orbitOmega) * (1 - Math.exp(-dt / M.rateSmoothTau));
        }
      } else if (s.phase === 'preparing') {
        // 整理证据等待期：headDeg 从 90% 对应角限速渐近爬向 99%（evidenceCreepCap），永不到达 360°/100%。
        const creepMaxDeg = turnDegFromProgress(M.evidenceCreepCap);
        const maxStepDeg = M.evidenceCreepMaxRatePerSec * (360 - SPLASH_START_TURN);
        const remaining = Math.max(0, creepMaxDeg - s.headDeg);
        const desiredOmega = remaining > 1e-4 ? Math.min(maxStepDeg, remaining / M.evidenceCreepTau) : 0;
        s.clockRate += (0 - s.clockRate) * (1 - Math.exp(-dt / M.rateSmoothTau));
        s.orbitOmega += (desiredOmega - s.orbitOmega) * (1 - Math.exp(-dt / M.rateSmoothTau));
        s.headDeg = Math.min(creepMaxDeg, Math.max(s.headDeg, s.headDeg + s.orbitOmega * dt));
        s.vt = Math.max(s.vt, Math.min(t0, values.initialHold + progressFromTurnDeg(s.headDeg) * values.sweepDuration));
        if (!s.indeterminate) s.label = startupPercentLabel(progressFromTurnDeg(s.headDeg));
      }
      if (lastStartupScan) syncStartup(lastStartupScan);
      return;
    }
    const dt = Math.min(Math.max(Number(dtReal) || 0, 0), 0.1) * state.speed;
    if (state.mode === 'replay') {
      state.t = Math.min(abs(endRel), state.t + dt);
      if (state.t >= abs(endRel)) {
        state.mode = 'hold';
        state.stage = 'replay-end';
        state.holdShowCursor = true;
      }
      return;
    }
    if (state.mode !== 'interactive') return;

    if (state.bubbleFocusAge < BUBBLE_FOCUS_DUR) {
      state.bubbleFocusAge = Math.min(BUBBLE_FOCUS_DUR, state.bubbleFocusAge + dt);
    }
    hover.update(dt);

    if (state.advance) {
      state.t = Math.min(state.advance.toAbs, state.t + dt);
      if (state.t >= state.advance.toAbs - 1e-6) {
        state.t = state.advance.toAbs;
        const done = state.advance.onDone;
        state.advance = null;
        if (done) done();
      }
      return;
    }

    if (state.stage === 'running') {
      state.t += dt;
      const limitRel = state.runUntilRel != null ? state.runUntilRel : TL.aiPauseClick;
      if (rel() >= limitRel) {
        if (state.runUntilRel != null && state.runUntilRel > TL.aiPauseClick + 0.1) {
          state.t = abs(state.runUntilRel);
          state.runUntilRel = null;
          state.stage = 'incomplete';
        } else {
          state.advance = {
            toAbs: abs(ANCHORS.paused),
            onDone: () => {
              state.stage = 'paused';
              state.t = abs(ANCHORS.paused);
            },
          };
        }
      }
    }
  }

  function applyViewOverrides(S, L, chromeOffset = null, { modelBadge = null, settingsOpen = false } = {}) {
    const isInteractive = state.mode === 'interactive';
    S.settingsOpen = Boolean(settingsOpen);
    if (isInteractive) {
      S.cursor = { x: 0, y: 0, alpha: 0, press: 0 };
      S.ripples = [];
      const { x, y, inside } = state.mouse;
      S.navHoverIdx = -1;
      if (inside && !settingsOpen && L.nav) {
        for (const n of L.nav) {
          if (inNavHit(x, y, L, n, chromeOffset)) {
            S.navHoverIdx = n.i;
          }
        }
      }
      S.pipHover = !settingsOpen && inside && L.pipRect ? inChromeRect(x, y, L.pipRect, 0, chromeOffset, navSideOf(L)) : false;
      if (S.aiBubble && modelBadge) {
        applyModelBadgeToBubble(S, L, modelBadge);
      }
      if (S.aiBubble) {
        let hk = null;
        for (const b of S.aiBubble.buttons) {
          b.hov = !settingsOpen && !b.disabled && inside && inRect(x, y, b.r, 3);
          if (b.hov) hk = b.key;
        }
        S.aiBubble.hoverKey = hk;
      }
      if (S.fixedAction) {
        S.fixedAction.hov = !settingsOpen && inside && inRect(x, y, S.fixedAction.btn, 2);
      }
      if (
        S.ai &&
        (state.stage === 'config' || state.stage === 'advancing') &&
        state.t >= abs(TL.aiClick1) &&
        state.t <= abs(ANCHORS.ready)
      ) {
        S.ai.model = state.localConfig.model;
        S.ai.keyLen = state.localConfig.key.length;
        S.ai.test = state.localConfig.test;
        S.ai.provider = state.localConfig.provider;
      }
    }
    return S;
  }

  function getValues() {
    values.showCursor = state.mode === 'interactive' ? false : state.holdShowCursor;
    values.splashCaption = state.startup ? true : state.splashCaption;
    values.startup = state.startup ? getStartupView() : null;
    values.logoScale = DEMO_DEFAULT_VALUES.logoScale; // 1.25，与 demo document.json 一致
    values.nativeConfigInputs = state.mode === 'interactive';
    return values;
  }

  function handleClick(x, y, L, S, hooks = null) {
    if (state.startup) return false;
    state.mouse = { x, y, inside: true };
    state.lastClickTarget = null;
    const chromeOffset = hooks ? hooks.chromeOffset || null : null;
    const scanStatus = hooks ? hooks.scanStatus || null : null;

    // 0) 统计不完整详情展开卡：点关闭钮收起，点卡内拦截穿透
    const wdAvailable = Boolean(S && S.warnDetail && S.warnDetail.available);
    if (wdAvailable && (state.warnDetailOpen || (S.warnDetail.p || 0) > 0.2)) {
      const dr = computeWarnDetailRect(L);
      if (inWarnChromeRect(x, y, dr.close, 4, L, chromeOffset)) {
        state.warnDetailOpen = false;
        state.lastClickTarget = 'warnDetail:close';
        return true;
      }
      if (inWarnChromeRect(x, y, dr, 0, L, chromeOffset)) {
        state.lastClickTarget = 'warnDetail:body';
        return true;
      }
    }

    // 第一行左上角设置齿轮按钮（非启动期任意阶段均可打开设置页）
    if (
      L &&
      L.settingsBtn &&
      hooks &&
      hooks.onOpenSettings &&
      !hooks.isDriveSwitching &&
      inChromeRect(x, y, L.settingsBtn, 2, chromeOffset, navSideOf(L))
    ) {
      state.warnDetailOpen = false;
      state.lastClickTarget = 'settingsBtn';
      hooks.onOpenSettings();
      return true;
    }

    // 真实 Tauri 模式下：点击另一盘芯片 → 仅当统一切盘门禁放行时触发切换；锁定时零反应（handled: false，零副作用）
    if (hooks && hooks.tauriLive && inChromeRect(x, y, pipHitRectOf(L), 0, chromeOffset, navSideOf(L))) {
      if (!hooks.canSwitchDrive) {
        return false;
      }
      state.warnDetailOpen = false;
      state.lastClickTarget = 'pip';
      hooks.onSwitchDrive();
      return true;
    }

    // 切盘双环飞行动画期间，拦截其他无关点击，防止中途触发配置栏或误点旧气泡
    if (hooks && hooks.isDriveSwitching) {
      return false;
    }

    // 真实 Tauri 扫描中或整理证据中（preparing）：仅允许点底部 HTML 停止按钮，禁止误触 AI 配置栏或切盘
    if (hooks && (hooks.scanStatus === 'scanning' || hooks.isPreparingEvidence)) {
      return false;
    }

    // 真实 Tauri 停止后或失败后：点气泡「重新扫描」或点停靠拨片（等价触发主按钮）
    if (
      hooks &&
      (hooks.scanStatus === 'stopped' || hooks.scanStatus === 'error') &&
      S.aiBubble &&
      (S.aiBubble.kind === 'rescanStopped' || S.aiBubble.kind === 'scanError')
    ) {
      const btn = S.aiBubble.buttons.find((b) => b.key === 'rescan' && inRect(x, y, b.r, 4));
      const bodyHit = inRect(x, y, { x: S.aiBubble.x, y: S.aiBubble.y, w: S.aiBubble.w, h: S.aiBubble.h });
      if (btn || bodyHit) {
        state.warnDetailOpen = false;
        hooks.onRescan();
        return true;
      }
      if (
        !state.advance &&
        isBladeInteractive(S, { stage: state.stage, advancing: false, startup: false, scanStatus }) &&
        hitTestDockedBlade(x, y, S)
      ) {
        return activateDockedBlade(S, hooks);
      }
      return false;
    }

    // 左侧「统计不完整」警告行：仅当存在读不到项（warnDetail.available）时可点展开/再点收起
    if (wdAvailable && !state.advance && state.stage !== 'config') {
      const wr = computeWarnRowRect(L, S);
      if (wr && inWarnChromeRect(x, y, wr, 2, L, chromeOffset)) {
        state.warnDetailOpen = !state.warnDetailOpen;
        state.lastClickTarget = 'warnLine';
        return true;
      }
    }

    // Use exactly the hover geometry, including projected labels and chrome exclusions.
    if (S.analysisDrill && hooks?.onSector) {
      setMouse(x, y, true);
      syncHoverTargets(L, S, hooks);
      const bucket = hover.sectorTarget();
      if (bucket) return hooks.onSector(bucket);
    }
    // 真实 Tauri 证据失败只读容量终态气泡：仅「重新扫描」可开启新一轮；点锁死的「开始 AI 分析」零请求，仅轻提示。
    if (hooks && hooks.scanStatus === 'complete' && S.aiBubble && S.aiBubble.kind === 'evidenceFailed') {
      const rescanBtn = S.aiBubble.buttons.find((b) => b.key === 'rescan' && !b.disabled && inRect(x, y, b.r, 3));
      if (rescanBtn) {
        state.warnDetailOpen = false;
        state.lastClickTarget = 'evidenceFailed:rescan';
        hooks.onRescan();
        return true;
      }
      const lockedStartBtn = S.aiBubble.buttons.find((b) => b.key === 'start' && b.disabled && inRect(x, y, b.r, 3));
      if (lockedStartBtn) {
        state.lastClickTarget = 'evidenceFailed:lockedAi';
        triggerBubbleFocus();
        onEvidenceLocked?.(S.aiBubble.evidenceReason || null);
        return true;
      }
    }

    // 真实 Tauri 完成态气泡：支持点「重新扫描」重扫或点「去配置 AI」打开配置栏
    if (hooks && hooks.scanStatus === 'complete' && S.aiBubble && S.aiBubble.kind === 'scanComplete') {
      const rescanBtn = S.aiBubble.buttons.find((b) => b.key === 'rescan' && inRect(x, y, b.r, 3));
      if (rescanBtn) {
        state.warnDetailOpen = false;
        hooks.onRescan();
        return true;
      }
      const goBtn = S.aiBubble.buttons.find((b) => b.key === 'go' && inRect(x, y, b.r, 3));
      if (goBtn) {
        state.warnDetailOpen = false;
        handleAction('go');
        return true;
      }
      const startBtn = S.aiBubble.buttons.find((b) => b.key === 'start' && !b.disabled && inRect(x, y, b.r, 3));
      if (startBtn) {
        state.warnDetailOpen = false;
        if (!onAnalyze) setStageAnchor('ready', ANCHORS.ready);
        handleAction('start');
        return true;
      }
    }

    if (state.mode !== 'interactive') {
      const b =
        S.aiBubble && S.aiBubble.alpha > 0.8
          ? S.aiBubble.buttons.find((btn) => !btn.disabled && inRect(x, y, btn.r, 3))
          : null;
      const bubbleBodyHit =
        S.aiBubble &&
        S.aiBubble.alpha > 0.8 &&
        inRect(x, y, { x: S.aiBubble.x, y: S.aiBubble.y, w: S.aiBubble.w, h: S.aiBubble.h });
      if (b) {
        if (b.key === 'go') enterHomeInteractive();
        else if (b.key === 'start') setStageAnchor('ready', ANCHORS.ready);
        else if (b.key === 'confirmOk' || b.key === 'cancelConfirm') setStageAnchor('confirming', ANCHORS.confirming);
        else if (b.key === 'resume' || b.key === 'cancel') setStageAnchor('paused', ANCHORS.paused);
        else if (b.key === 'retry') setStageAnchor('incomplete', ANCHORS.incomplete);
        handleAction(b.key);
        return true;
      }
      if (bubbleBodyHit && (S.aiBubble.kind === 'unconfigured' || S.aiBubble.kind === 'ready')) {
        handleAction(S.aiBubble.kind === 'unconfigured' ? 'go' : 'start');
        return true;
      }
      if (
        isBladeInteractive(S, { stage: state.stage, advancing: false, startup: false, scanStatus }) &&
        hitTestDockedBlade(x, y, S)
      ) {
        return activateDockedBlade(S, hooks);
      }
      enterHomeInteractive();
      return false;
    }

    if (state.advance) return false;

    if (state.stage === 'config') {
      const C = L.aiSetup;
      if (inRect(x, y, C.model, 2)) return (state.lastClickTarget = 'cfg:model'), handleAction('modelField'), true;
      if (inRect(x, y, C.key, 2)) return (state.lastClickTarget = 'cfg:key'), handleAction('keyField'), true;
      if (inRect(x, y, C.test, 2)) return (state.lastClickTarget = 'cfg:test'), handleAction('test'), true;
      if (inRect(x, y, C.save, 2)) return (state.lastClickTarget = 'cfg:save'), handleAction('save'), true;
      if (inRect(x, y, C.close, 4)) return (state.lastClickTarget = 'cfg:close'), handleAction('closeConfig'), true;
      if (inRect(x, y, C.provider.deepseek, 2)) return (state.lastClickTarget = 'cfg:deepseek'), handleAction('providerDeepseek'), true;
      if (inRect(x, y, C.provider.gemini, 2)) return (state.lastClickTarget = 'cfg:gemini'), handleAction('providerGemini'), true;
      if (inRect(x, y, C.provider.custom, 2)) return (state.lastClickTarget = 'cfg:custom'), handleAction('providerCustom'), true;
      if (L.nav) {
        for (const n of L.nav) {
          if (inNavHit(x, y, L, n, chromeOffset)) {
            state.lastClickTarget = `nav:${n.i}`;
            if (n.i === 0) handleAction('navOverview');
            return true;
          }
        }
      }
      return false;
    }

    if (S.aiBubble && S.aiBubble.alpha > 0.8) {
      for (const btn of S.aiBubble.buttons) {
        if (!btn.disabled && inRect(x, y, btn.r, 3)) {
          state.warnDetailOpen = false;
          handleAction(btn.key);
          return true;
        }
      }
      const bodyHit = inRect(x, y, { x: S.aiBubble.x, y: S.aiBubble.y, w: S.aiBubble.w, h: S.aiBubble.h });
      if (bodyHit) {
        if (['confirming', 'running', 'paused', 'incomplete', 'saveFailed'].includes(S.aiBubble.kind)) return true;
        if (S.aiBubble.kind === 'unconfigured') return (state.warnDetailOpen = false), handleAction('go'), true;
        if (S.aiBubble.kind === 'ready') return (state.warnDetailOpen = false), handleAction('start'), true;
      }
    }

    // 停靠在圆环上的橙色三角拨片：点击聚焦/触发其指向气泡的主按钮，无主按钮时重播一次气泡展开脉冲
    if (
      isBladeInteractive(S, { stage: state.stage, advancing: false, startup: false, scanStatus }) &&
      hitTestDockedBlade(x, y, S)
    ) {
      return activateDockedBlade(S, hooks);
    }

    if (S.fixedAction) {
      const fa = S.fixedAction;
      if (inRect(x, y, fa.btn, 2) || inRect(x, y, { x: fa.x, y: fa.y, w: fa.w, h: fa.h })) {
        handleAction('pause');
        return true;
      }
    }

    if (L.nav) {
      for (const n of L.nav) {
        if (inNavHit(x, y, L, n, chromeOffset)) {
          state.lastClickTarget = `nav:${n.i}`;
          if (n.i === 0) handleAction('navOverview');
          return true;
        }
      }
    }
    return false;
  }

  function handleKeyDown(ev, hooks = null) {
    if (ev.isComposing) return;
    // 原生 HTML <input>/<textarea> 拥有焦点时完全交给浏览器原生键盘/退格/粘贴/IME 处理，禁止画布拦截自绘输入
    const tag = ev.target && ev.target.tagName ? String(ev.target.tagName).toUpperCase() : '';
    if (tag === 'INPUT' || tag === 'TEXTAREA') return;
    if (ev.ctrlKey || ev.metaKey || ev.altKey) return;
    if (state.startup) return;
    if (ev.key === 'Escape' && state.warnDetailOpen) {
      ev.preventDefault();
      state.warnDetailOpen = false;
      state.lastClickTarget = 'warnDetail:esc';
      return;
    }
    if (state.mode === 'interactive' && state.stage === 'config') {
      if (!state.advance && ev.key === 'Escape') {
        ev.preventDefault();
        handleAction('closeConfig');
      }
      return;
    }
    if (state.advance) return;
    if (hooks && hooks.tauriLive) {
      if ((ev.key === 's' || ev.key === 'S') && hooks.onRescan) {
        state.warnDetailOpen = false;
        hooks.onRescan();
      } else if (ev.key === 'Escape' && hooks.scanStatus === 'scanning' && hooks.onStopScan) {
        hooks.onStopScan();
      } else if (ev.key === 'Escape' && state.mode === 'interactive') {
        enterHomeInteractive();
      }
      return;
    }
    if (ev.key === 'r' || ev.key === 'R') startReplay();
    else if (ev.key === 'h' || ev.key === 'H') enterHomeInteractive();
    else if (ev.key === 'Escape' && state.mode === 'interactive') enterHomeInteractive();
  }

  function applyHoverFx(S, L, { chromeOffset = null, scanStatus = null, pipAvailable = true, settingsOpen = false } = {}) {
    if (state.mode !== 'interactive' || state.startup) {
      state.warnDetailOpen = false;
      hover.clearTargets(Boolean(state.startup));
      return S;
    }
    if (!S.warnDetail || !S.warnDetail.available || state.stage === 'config' || state.advance || scanStatus === 'scanning' || settingsOpen) {
      state.warnDetailOpen = false;
    } else {
      S.warnDetail.open = Boolean(state.warnDetailOpen);
    }
    hover.applyToState(S, L, {
      mouse: state.mouse,
      chromeOffset,
      interactive: true,
      stage: state.stage,
      advancing: Boolean(state.advance),
      startup: false,
      scanStatus,
      pipAvailable,
      warnDetailOpen: state.warnDetailOpen,
      settingsOpen: Boolean(settingsOpen),
    });
    if (state.bubbleFocusAge < BUBBLE_FOCUS_DUR && S.aiBubble) {
      const u = clamp01(state.bubbleFocusAge / BUBBLE_FOCUS_DUR);
      const popBounce = 1 - 0.14 * Math.exp(-7.5 * u) * Math.cos(Math.PI * 2.1 * u);
      const pulseBoost = Math.sin(Math.PI * u) * 0.85;
      S.aiBubble.alpha = Math.max(S.aiBubble.alpha || 0, 1);
      S.aiBubble.pop = (S.aiBubble.pop || 1) * popBounce;
      S.aiBubble.pulse = Math.max(S.aiBubble.pulse || 0, pulseBoost);
    }
    return S;
  }

  function syncHoverTargets(L, S, hooks = null) {
    if (state.mode !== 'interactive' || state.startup || !L || !S) {
      hover.clearTargets(Boolean(state.startup));
      return;
    }
    hover.evaluateTargets(S, L, {
      mouse: state.mouse,
      chromeOffset: hooks ? hooks.chromeOffset || null : null,
      interactive: true,
      stage: state.stage,
      advancing: Boolean(state.advance),
      startup: false,
      scanStatus: hooks ? hooks.scanStatus || null : null,
      pipAvailable: hooks && hooks.tauriLive ? Boolean(hooks.canSwitchDrive) : true,
      warnDetailOpen: state.warnDetailOpen,
      settingsOpen: Boolean(hooks && hooks.settingsOpen),
    });
  }

  function cursorStyleAt(x, y, L, S, hooks = null) {
    if (state.startup) return 'default';
    if (S?.analysisDrill && hover.sectorTarget()) return 'pointer';
    const chromeOffset = hooks ? hooks.chromeOffset || null : null;
    const scanStatus = hooks ? hooks.scanStatus || null : null;
    const wdAvailable = Boolean(S && S.warnDetail && S.warnDetail.available);
    if (wdAvailable && (state.warnDetailOpen || (S.warnDetail.p || 0) > 0.2)) {
      const dr = computeWarnDetailRect(L);
      if (inWarnChromeRect(x, y, dr.close, 4, L, chromeOffset)) return 'pointer';
      if (inWarnChromeRect(x, y, dr, 0, L, chromeOffset)) return 'default';
    }
    if (L && L.settingsBtn && !(hooks && hooks.isDriveSwitching) && inChromeRect(x, y, L.settingsBtn, 2, chromeOffset, navSideOf(L))) {
      return 'pointer';
    }
    if (hooks && hooks.canSwitchDrive && inChromeRect(x, y, pipHitRectOf(L), 0, chromeOffset, navSideOf(L))) return 'pointer';
    if (hooks && hooks.isDriveSwitching) return 'default';
    if (hooks && (hooks.scanStatus === 'scanning' || hooks.isPreparingEvidence)) return 'default';
    if (hooks && (hooks.scanStatus === 'stopped' || hooks.scanStatus === 'error')) {
      if (S.aiBubble && S.aiBubble.alpha > 0.8 && inRect(x, y, { x: S.aiBubble.x, y: S.aiBubble.y, w: S.aiBubble.w, h: S.aiBubble.h })) {
        return 'pointer';
      }
      if (
        !state.advance &&
        isBladeInteractive(S, { stage: state.stage, advancing: false, startup: false, scanStatus }) &&
        hitTestDockedBlade(x, y, S)
      ) {
        return 'pointer';
      }
      return 'default';
    }
    if (state.advance) return 'default';
    if (state.mode === 'interactive' && state.stage === 'config') {
      const C = L.aiSetup;
      if (inRect(x, y, C.model, 2) || inRect(x, y, C.key, 2)) return 'text';
      if (
        inRect(x, y, C.test, 2) ||
        inRect(x, y, C.save, 2) ||
        inRect(x, y, C.close, 4) ||
        inRect(x, y, C.provider.deepseek, 2) ||
        inRect(x, y, C.provider.gemini, 2) ||
        inRect(x, y, C.provider.custom, 2)
      ) {
        return 'pointer';
      }
      if (L.nav && L.nav.some((n) => inNavHit(x, y, L, n, chromeOffset))) return 'pointer';
      return 'default';
    }
    if (wdAvailable) {
      const wr = computeWarnRowRect(L, S);
      if (wr && inWarnChromeRect(x, y, wr, 2, L, chromeOffset)) return 'pointer';
    }
    if (S.aiBubble && S.aiBubble.alpha > 0.8) {
      for (const b of S.aiBubble.buttons) if (!b.disabled && inRect(x, y, b.r, 3)) return 'pointer';
      if (
        (S.aiBubble.kind === 'unconfigured' || S.aiBubble.kind === 'ready') &&
        inRect(x, y, { x: S.aiBubble.x, y: S.aiBubble.y, w: S.aiBubble.w, h: S.aiBubble.h })
      ) {
        return 'pointer';
      }
    }
    if (
      isBladeInteractive(S, { stage: state.stage, advancing: false, startup: false, scanStatus }) &&
      hitTestDockedBlade(x, y, S)
    ) {
      return 'pointer';
    }
    if (S.fixedAction && inRect(x, y, { x: S.fixedAction.x, y: S.fixedAction.y, w: S.fixedAction.w, h: S.fixedAction.h })) {
      return 'pointer';
    }
    if (L.nav && L.nav.some((n) => inNavHit(x, y, L, n, chromeOffset))) return 'pointer';
    return 'default';
  }

  function setMouse(x, y, inside) {
    state.mouse = { x, y, inside };
    if (!inside) hover.clearTargets(false);
  }

  return {
    t0,
    state,
    localConfig: state.localConfig,
    hover,
    update,
    getValues,
    applyViewOverrides,
    applyHoverFx,
    syncHoverTargets,
    handleClick,
    handleKeyDown,
    cursorStyleAt,
    setMouse,
    setConfigListeners,
    syncFromPersistedConfig,
    setModelValue,
    setKeyValue,
    setConfigFocus,
    startReplay,
    startTauriIntro,
    resetStartupForAutoRebuild,
    syncStartup,
    seekAbs,
    seekRel,
    enterHomeInteractive,
    enterConfig,
    handleAction,
    closeWarnDetail,
  };
}
