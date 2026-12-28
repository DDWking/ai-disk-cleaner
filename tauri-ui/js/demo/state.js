// Timeline → state. Pure function of absolute project time: the same `t` always yields the
// same frame, forwards, backwards or skipped.
//
// 圆环口径 = 「当前文件夹」各类别的逻辑构成；盘面正面平放；AI 灵体 = 橙色拨片，纯靠姿态。

import {
  CANDIDATES,
  CATS_C,
  CATS_D,
  DEMO_CHECK,
  DISK,
  DRILL_ITEMS,
  DRILL_TOTAL,
  FILE_ROWS,
  FOLDER_D_TOTAL,
  FOLDER_TOTAL,
  FREED,
  OTHER_DISK,
  RESCAN_C,
  RESCAN_ITEMS,
  RESCAN_SKIPPED,
  RESCAN_TOTAL,
  RECYCLE_ROWS,
  SEARCH_QUERY,
  SELECTED,
  TL,
  VOICES,
  AI_KEY_LEN,
  AI_MODEL_TEXT,
} from './data.js';
import { CX, CY, ITEM_ANCHOR, PAGE, PIP, RECYCLE, RING, SEAM } from './layout.js';
import { D2R, E, clamp01, invInOutSine, lerp, mix, rgb, seg, spring, tw, win01 } from './kit.js';
import { makeProjector, mixPose } from './ring.js';
import { computeAiBubble } from './aiBubble.js';

export const INK = '#181817';
const INK2 = '#5b574f';
const TAU = Math.PI * 2;

/**
 * #10 会动的按钮固定在底部时的精确窗口（与 aiBubble.js 中 running / rescanRunning 窗口完全一致）。
 * 暂停/停止瞬间固定按钮立即消失，只留气泡里的继续/取消或重扫入口，绝不同时出现两套操作。
 */
function fixedActionKindAt(t, t0) {
  const o = (x) => t0 + x;
  if (
    (t >= o(TL.aiConfirmClick) + 0.06 && t < o(TL.aiPauseClick)) ||
    (t >= o(TL.aiResumeClick) && t < o(TL.aiStall))
  ) return 'aiPause';
  if (
    (t >= o(TL.scan1[0]) && t < o(TL.scanStopClick)) ||
    (t >= o(TL.scan2[0]) && t < o(TL.scanDone))
  ) return 'rescanStop';
  return null;
}
/** Logo 完成帧里橙色叶片的中线角度（303.5°–334.5°），也是它「待机」的位置 */
export const BLADE_REST = 319;

// ------------------------------------------------------------------ static angle tables

/** 当前文件夹的类别构成：整圈 360° 全部是类别，没有「剩余空间」这一段。 */
function folderLayout(cats, total) {
  let a = SEAM;
  const arcs = cats.map((c) => {
    const a0 = a;
    a += (c.gb / total) * 360;
    return { id: c.id, name: c.name, color: c.color, gb: c.gb, a0, a1: a, labelAt: c.labelAt };
  });
  return { arcs, endA: a };
}

export const OV_C = folderLayout(CATS_C, FOLDER_TOTAL);
export const RESCAN_OV = folderLayout(RESCAN_C, RESCAN_TOTAL);
export const FIN_C = folderLayout(
  CATS_C.map((c) => (c.drill ? { ...c, gb: CANDIDATES[4].gb } : c)),
  FOLDER_TOTAL,
);
export const OV_D = folderLayout(CATS_D, FOLDER_D_TOTAL);

function subLayout(gbs, total, a0, a1) {
  let a = a0;
  return gbs.map((g) => {
    const s = a;
    a += (g / total) * (a1 - a0);
    return [s, a];
  });
}
export const SUB_GB = DRILL_ITEMS.map((i) => CANDIDATES[i].gb);
export const SUB_OV = subLayout(SUB_GB, DRILL_TOTAL, OV_C.arcs[0].a0, OV_C.arcs[0].a1);
export const SUB_DR = subLayout(SUB_GB, DRILL_TOTAL, SEAM, SEAM + 360);
/** 「照片与视频」在「个人数据」弧上的那一段 */
export const PHOTO = (() => {
  const d = OV_C.arcs.find((c) => c.id === 'data');
  const off = (CANDIDATES[5].gb / FOLDER_TOTAL) * 360;
  return { off, mid: d.a0 + off / 2 };
})();
export const ITEM_MID = [0, 1, 2, 3, 4].map((i) => (SUB_DR[i][0] + SUB_DR[i][1]) / 2).concat([PHOTO.mid]);

/** Logo 完成帧的两段黑环，是所有弧段形变的起点 */
export const SRC_END = 659.4;
export const SRC = (() => {
  const out = { cache: [SEAM, 495] };
  const rest = CATS_C.filter((c) => !c.drill);
  const restGB = rest.reduce((s, c) => s + c.gb, 0);
  let a = 495;
  rest.forEach((c, i) => {
    const a0 = a;
    a = i === rest.length - 1 ? SRC_END : a + ((SRC_END - 495) * c.gb) / restGB;
    out[c.id] = [a0, a];
  });
  return out;
})();

/** 回收站小圆环上的 4 个槽位（度） */
export const SLOTS = (() => {
  const gap = 4;
  const span = 360 - gap * SELECTED.length;
  let a = -90 + gap / 2;
  let cum = 0;
  return SELECTED.map((i) => {
    const s = a + (cum / FREED) * span;
    cum += CANDIDATES[i].gb;
    const e = s + (CANDIDATES[i].gb / FREED) * span;
    a += gap;
    return [s, e];
  });
})();

const ITEM_INK = ['#262523', '#2e2c29', '#383633', '#2a2826', '#33312e'];

export function lumOf(col) {
  let c;
  if (col[0] === '#') c = rgb(col);
  else {
    const m = /rgba?\(([^)]+)\)/.exec(col);
    c = m ? m[1].split(',').slice(0, 3).map((v) => parseFloat(v)) : [24, 24, 23];
  }
  return (0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]) / 255;
}

const fracOf = (deg) => ((((deg - BLADE_REST) % 360) + 360) % 360) / 360;

function track(t, keys, dur = 0.24) {
  let v = keys[0][1];
  for (let i = 1; i < keys.length; i++) {
    const [tk, vk] = keys[i];
    if (t < tk) break;
    const u = E.inOutCubic(seg(t, tk, tk + dur));
    v = v.map((x, j) => lerp(x, vk[j], u));
  }
  return v;
}

/** 灵体讲解某一项时，身体朝标签那一侧倾（+1 / -1 由几何决定） */
const LEAN_SIGN = ITEM_MID.map((mid, i) => {
  const a = ITEM_ANCHOR[i];
  const at = (deg) => [CX + 250 * Math.cos((mid + deg) * D2R), CY + 250 * Math.sin((mid + deg) * D2R)];
  const d = (p) => Math.hypot(p[0] - a.x, p[1] - (a.y + 40));
  return d(at(14)) < d(at(-14)) ? 1 : -1;
});

const BATCH = CATS_C.map((c, q) => ({ q, id: c.id, name: c.name, gb: c.gb, w: c.gb / FOLDER_TOTAL }));
function aiProgressAt(t, o) {
  const SEGS = [
    { q: 0, from: 0, to: 1, a: TL.batch1[0], b: TL.batch1[1] },
    { q: 1, from: 0, to: 1, a: TL.batch2[0], b: TL.batch2[1] },
    { q: 2, from: 0, to: 0.45, a: TL.batch3a[0], b: TL.batch3a[1] },
    { q: 2, from: 0.45, to: 1, a: TL.batch3b[0], b: TL.batch3b[1] },
    { q: 3, from: 0, to: 0.88, a: TL.batch4[0], b: TL.batch4[1] },
    { q: 4, from: 0, to: 1, a: TL.batch5[0], b: TL.batch5[1] },
    { q: 3, from: 0.88, to: 1, a: TL.aiRetryFill[0], b: TL.aiRetryFill[1] },
  ];
  const sectorP = [0, 0, 0, 0, 0];
  let batchIdx = -1;
  for (const s of SEGS) {
    if (t < o(s.a)) continue;
    sectorP[s.q] = lerp(s.from, s.to, E.inOutSine(seg(t, o(s.a), o(s.b))));
    batchIdx = s.q;
  }
  const progress = BATCH.reduce((sum, b) => sum + sectorP[b.q] * b.w, 0);
  return { sectorP, progress, batchIdx };
}

/** #17：AI 分析窗内拨片不加待机摇摆，角度与环心百分比严格同源（暂停冻结、恢复续走）。 */
function bladeIdleK(t, o) {
  return t >= o(TL.aiStart) && t < o(TL.aiDone) ? 0 : 1;
}

function bladeAngle(t, o, ai) {
  if (t < o(TL.aiStart)) return BLADE_REST;
  // #17：整个 AI 分析过程拨片恰好转一圈对应 0%→100%，与环心百分比同源于 ai.progress，
  // 不按扇区跳位、不在 retry 时回退（停滞值冻结，重试只把缺口补上继续向 100% 走）。
  if (t < o(TL.aiDone)) return BLADE_REST + 360 * clamp01(ai.progress);
  const unwrap = (target, from) => {
    const delta = ((((target - from + 180) % 360) + 360) % 360) - 180;
    return from + (delta <= -180 ? delta + 360 : delta);
  };
  // 讲解位弹簧序列起点与新满圈终点 REST+360 连续，避免 aiDone 处跳变
  let a = BLADE_REST + 360;
  const targets = [
    [TL.present[0], ITEM_MID[0]],
    [TL.present[1], ITEM_MID[1]],
    [TL.present[2], ITEM_MID[2]],
    [TL.present[3], ITEM_MID[3]],
    [TL.keep, ITEM_MID[5]],
    [TL.confirmIn, BLADE_REST],
  ];
  for (const [tt, target] of targets) {
    a += (unwrap(target, a) - a) * spring(t, o(tt), { freq: 1.7, damp: 7.5 });
  }
  a += 360 * E.inOutSine(seg(t, o(TL.sweep[0]), o(TL.sweep[1])));
  return a;
}

/** 阻尼回弹：u 秒前触发，幅度随时间衰减 */
function bounce(t, t0, freq = 2.4, damp = 5) {
  const u = t - t0;
  return u <= 0 ? 0 : Math.exp(-damp * u) * Math.sin(TAU * freq * u);
}

// ------------------------------------------------------------------ #9 重扫纯时间函数（拨片扫掠 + 计数）

/** 两次重扫共用同一整圈扫掠时长（秒）：第一次在中途叫停，第二次完整扫完 */
const RESCAN_PASS_DUR = TL.scan2[1] - TL.scan2[0];

function rescanCountAt(tau, t0) {
  const o = (x) => t0 + x;
  const s1a = o(TL.scan1[0]), s1b = o(TL.scanStop[0]);
  const s2a = o(TL.scan2[0]), s2b = o(TL.scanDone);
  if (tau < s2a) {
    const u = clamp01((Math.min(tau, s1b) - s1a) / RESCAN_PASS_DUR);
    return Math.round(RESCAN_ITEMS * Math.pow(u, 0.62));
  }
  const u2 = clamp01((Math.min(tau, s2b) - s2a) / (s2b - s2a));
  return Math.round(RESCAN_ITEMS * Math.pow(u2, 0.62));
}

/** 拨片在重扫段的纯姿态角度 / 扇区进度 / 光效包络：主状态与气泡避障几何共用同一函数 */
function rescanBladeAt(tau, t0) {
  const o = (x) => t0 + x;
  const tPark = o(TL.toOverview[1]);
  const s1a = o(TL.scan1[0]), s1b = o(TL.scanStop[0]);
  const s2a = o(TL.scan2[0]), s2b = o(TL.scanDone);
  const passDur = RESCAN_PASS_DUR;

  const s1End = SEAM + 360 * E.inOutSine(clamp01((s1b - s1a) / passDur));
  const park1 = BLADE_REST + 360 * Math.round((s1End - BLADE_REST) / 360);
  const s2Base = SEAM + 360 * Math.round((park1 - SEAM) / 360);

  const env1 = seg(tau, s1a, s1a + 0.24) * (1 - seg(tau, s1b, s1b + 0.28));
  const env2 = seg(tau, s2a, s2a + 0.24) * (1 - seg(tau, s2b, s2b + 0.3));
  const scanEnv = Math.max(env1, env2);

  let ang;
  let posForSector;
  if (tau < s1a) {
    const swayK = seg(tau, tPark, tPark + 0.3);
    ang = BLADE_REST + 0.7 * swayK * Math.sin(tau * 2.2);
    posForSector = SEAM;
  } else if (tau < s1b) {
    const pos1 = SEAM + 360 * E.inOutSine(clamp01((tau - s1a) / passDur));
    const hop1 = E.inOutCubic(seg(tau, s1a, s1a + 0.34));
    ang = lerp(BLADE_REST, pos1, hop1);
    posForSector = pos1;
  } else if (tau < s2a) {
    ang = lerp(s1End, park1, E.inOutCubic(seg(tau, s1b, s1b + 0.8)));
    posForSector = s1End;
  } else if (tau < s2b) {
    const pos2 = s2Base + 360 * E.inOutSine(clamp01((tau - s2a) / passDur));
    const hop2 = E.inOutCubic(seg(tau, s2a, s2a + 0.34));
    ang = lerp(park1, pos2, hop2);
    posForSector = pos2;
  } else {
    const end2 = s2Base + 360;
    const park2 = BLADE_REST + 360 * Math.round((end2 - BLADE_REST) / 360);
    ang = lerp(end2, park2, E.inOutCubic(seg(tau, s2b, s2b + 0.65)));
    posForSector = end2;
  }

  const rel = (((posForSector - SEAM) % 360) + 360) % 360;
  let acc = 0, q = -1;
  const sectorP = [];
  for (let i = 0; i < OV_C.arcs.length; i++) {
    const span = OV_C.arcs[i].a1 - OV_C.arcs[i].a0;
    sectorP.push(clamp01((rel - acc) / span));
    if (q < 0 && rel < acc + span) q = i;
    acc += span;
  }
  if (q < 0) q = OV_C.arcs.length - 1;

  return {
    ang,
    scanEnv,
    glow: scanEnv * (0.55 + 0.3 * Math.sin(tau * 5.2)),
    leanK: scanEnv,
    sectorP,
    batchIdx: q,
    sectorName: OV_C.arcs[q].name,
    count: rescanCountAt(tau, t0),
    askPulse: win01(tau, o(TL.rescanAskBubble), o(TL.rescanClick1), 0.2, 0.2) * (0.55 + 0.45 * Math.sin(tau * 5.5)),
  };
}

// ------------------------------------------------------------------ cursor plan

/** 点击剧本：每个点返回光标落点（控件右下角，指针不遮住按钮上的字） */
function clickPlan(L, aiBubbleAtTl) {
  const c = (r) => ({ x: r.x + r.w - 14, y: r.y + r.h - 6 });
  // 气泡内按钮落指在右下内侧，避开居中的文字与图标
  const rc = (r) => ({ x: r.x + r.w - 6, y: r.y + r.h - 7 });
  const p = (x, y) => ({ x: x + 2, y: y + 2 });
  const bBtn = (tlT, key) => {
    const b = aiBubbleAtTl ? aiBubbleAtTl(tlT) : null;
    const btn = b && b.buttons.find((x) => x.key === key);
    return btn ? btn.r : { x: 860, y: 208, w: 80, h: 32 };
  };
  const cacheMid = (OV_C.arcs[0].a0 + OV_C.arcs[0].a1) / 2;
  const rowMid = (k) => PAGE.listY + PAGE.headH + k * PAGE.rowH + PAGE.rowH / 2;
  return [
    { key: 'pipD', t: TL.clickD, ...c(L.pipRect) },
    { key: 'pipC', t: TL.clickC, ...c(L.pipRect) },
    { key: 'aiClick1', t: TL.aiClick1, ...c(bBtn(TL.aiClick1, 'go')), follow: 'go' },
    { key: 'provider', t: TL.aiProvider, ...c(L.aiSetup.provider.deepseek) },
    { key: 'model', t: TL.aiModelClick, ...c(L.aiSetup.model) },
    { key: 'key', t: TL.aiKeyClick, ...c(L.aiSetup.key) },
    { key: 'test', t: TL.aiTestClick, ...c(L.aiSetup.test) },
    { key: 'save', t: TL.aiSaveClick, ...c(L.aiSetup.save) },
    { key: 'aiClick2', t: TL.aiClick2, ...c(bBtn(TL.aiClick2, 'start')), follow: 'start' },
    { key: 'aiConfirm', t: TL.aiConfirmClick, ...c(bBtn(TL.aiConfirmClick, 'confirmOk')) },
    // #10 移动中的「暂停」固定在底部按钮槽：落点取固定按钮，不再追气泡
    { key: 'pause', t: TL.aiPauseClick, ...c(L.fixedAction.btn), lead: 1.05 },
    { key: 'resume', t: TL.aiResumeClick, ...c(bBtn(TL.aiResumeClick, 'resume')), follow: 'resume' },
    { key: 'retry', t: TL.aiRetryClick, ...c(bBtn(TL.aiRetryClick, 'retry')), follow: 'retry' },
    {
      key: 'drill',
      t: TL.clickDrill,
      ...p(CX + 190 * Math.cos(cacheMid * D2R), CY + 190 * Math.sin(cacheMid * D2R)),
    },
    { key: 'inc0', t: TL.include[0], ...c(L.pills[0].inc) },
    { key: 'inc1', t: TL.include[1], ...c(L.pills[1].inc) },
    { key: 'inc2', t: TL.include[2], ...c(L.pills[2].inc) },
    { key: 'inc3', t: TL.include3a, ...c(L.pills[3].inc) },
    { key: 'undo3', t: TL.undo, ...c(L.pills[3].undo) },
    { key: 'ask3', t: TL.ask, ...c(L.pills[3].ask) },
    { key: 'inc3b', t: TL.include3b, ...c(L.pills[3].incA) },
    { key: 'keep5', t: TL.keep, ...c(L.pills[5].keep) },
    { key: 'confirm', t: TL.confirmClick, ...c(L.confirmBtn) },
    { key: 'files', t: TL.clickFiles, ...c(L.nav[1]) },
    { key: 'search', t: TL.searchClick, ...c(L.btn.search) },
    { key: 'check', t: TL.checkClick, ...p(PAGE.col.check, rowMid(0)) },
    { key: 'clear', t: TL.clearClick, ...c(L.btn.searchClear) },
    { key: 'detail', t: TL.detailClick, ...p(PAGE.col.act - 4, rowMid(1)) },
    { key: 'recycle', t: TL.clickRecycle, ...c(L.nav[2]) },
    { key: 'restore', t: TL.restoreClick, ...c(L.btn.restore) },
    { key: 'ok', t: TL.dialogOk, ...c(L.btn.dialogOk) },
    { key: 'overview', t: TL.clickOverview, ...c(L.nav[0]) },
    { key: 'rescan1', t: TL.rescanClick1, ...rc(bBtn(TL.rescanClick1, 'rescan1')), ride: true },
    { key: 'stop', t: TL.scanStopClick, ...c(L.fixedAction.btn), lead: 1.3 },
    { key: 'rescan2', t: TL.rescanClick2, ...rc(bBtn(TL.rescanClick2, 'rescan2')), ride: true },
  ];
}

/** 悬停演示点：落在扇区外沿附近，避开弧上的数值 */
function hoverPoint(arc, deg) {
  const mid = (arc.a0 + arc.a1) / 2 + deg;
  return { x: CX + 186 * Math.cos(mid * D2R), y: CY + 186 * Math.sin(mid * D2R) };
}

function buildCursor(t, o, L, show, aiBubbleAtTl) {
  if (!show) return { x: 0, y: 0, alpha: 0, press: 0 };
  const plan = clickPlan(L, aiBubbleAtTl);
  const key = [];
  const hold = (ta, tb, pos) => {
    key.push({ t: ta, x: pos.x, y: pos.y });
    key.push({ t: tb, x: pos.x, y: pos.y });
  };
  hold(o(TL.cursorIn), o(TL.cursorIn) + 0.02, { x: 1010, y: 600 });
  hold(o(TL.hoverA), o(TL.hoverA) + 0.55, hoverPoint(OV_C.arcs[1], 22));
  // 绕到圆环外侧再上去：指针不从环心文字上划过去
  hold(o(TL.hoverB) - 0.1, o(TL.hoverB), { x: 396, y: 404 });
  hold(o(TL.hoverB) + 0.35, o(TL.hoverB) + 1.15, hoverPoint(OV_C.arcs[3], -24));
  const bHover = aiBubbleAtTl ? aiBubbleAtTl(TL.aiHover) : null;
  const bHoverBtn = bHover && bHover.buttons.find((x) => x.key === 'go');
  hold(o(TL.aiHover), o(TL.aiHover) + 0.02, bHoverBtn ? { x: bHoverBtn.r.x + bHoverBtn.r.w - 14, y: bHoverBtn.r.y + bHoverBtn.r.h - 6 } : { x: 900, y: 240 });
  for (const p of plan) {
    if (p.ride) continue; // 仅停靠态气泡按钮（rescan1/rescan2）由下方连续骑乘关键帧负责
    if (p.follow) {
      // 跟随气泡内按钮的实时位置落指（按钮在拨片移动时也能稳稳被点中）
      for (const off of [-0.19, -0.16, -0.13, -0.1, -0.07, -0.04, -0.015, 0.005, 0.03, 0.05]) {
        const tlT = p.t + off;
        const b = aiBubbleAtTl(tlT);
        const btn = b && b.buttons.find((x) => x.key === p.follow);
        if (!btn) continue;
        const r = btn.r;
        key.push({ t: o(tlT), x: r.x + r.w - 14, y: r.y + r.h - 6 });
      }
    } else {
      hold(o(p.t) - (p.lead || 0.13), o(p.t) + (p.lead ? 0.14 : 0.16), p);
    }
  }
  // 跨环走位都绕外圈，不从环心文字或扇区标签上划过去；paused 期间拨片静止，resume 由 follow 精确落指
  hold(o(8.38), o(8.4), { x: 1105, y: 612 });
  // AI running 期间底部固定「暂停」在 y706 一带：光标在右侧外侧待命，避开底部固定条与环心
  hold(o(15.5), o(16.1), { x: 1120, y: 620 });
  hold(o(19.62), o(21.2), { x: 1120, y: 620 });
  hold(o(TL.confirmClick) + 0.7, o(TL.hoverC) - 0.45, { x: 1150, y: 470 });
  hold(o(TL.hoverC), o(TL.hoverC) + 0.8, hoverPoint(FIN_C.arcs[1], -20));
  hold(o(TL.navHover), o(TL.navHover) + 0.3, { x: L.nav[1].x + L.nav[1].w - 14, y: L.nav[1].y + L.nav[1].h - 6 });
  // 勾选前先绕到表头左侧，再竖着落进复选框：不从文件名上划过去
  hold(o(TL.checkClick) - 0.62, o(TL.checkClick) - 0.34, { x: PAGE.col.check + 2, y: PAGE.listY + 14 });
  hold(o(TL.clearClick) - 0.62, o(TL.clearClick) - 0.34, { x: PAGE.col.check + 2, y: PAGE.listY + 14 });
  hold(o(TL.dialogOk) + 0.9, o(TL.clickOverview) - 0.4, { x: 1010, y: 470 });
  // ---- #9/#10 重扫光标剧本：「重新扫描」点停靠气泡按钮，「停止」点底部固定按钮（不点左上胶囊）
  // 1) 点完「空间概览」后停在右侧外侧（标记帧 56.94s 时光标不挡气泡/拨片），随后从右侧接近气泡按钮
  const restRight = { x: 1158, y: 430 };
  hold(o(TL.clickOverview) + 0.4, o(TL.rescanAskBubble) + 0.25, restRight);
  key.push({ t: o(TL.rescanClick1 - 0.78), x: 1150, y: 244 });
  const rideBtn = (btnKey, tlA, tlB, step = 0.05) => {
    for (let tt = tlA; tt <= tlB + 1e-6; tt += step) {
      const b = aiBubbleAtTl ? aiBubbleAtTl(tt) : null;
      const btn = b && b.buttons.find((x) => x.key === btnKey);
      if (!btn) continue;
      key.push({ t: o(tt), x: btn.r.x + btn.r.w - 6, y: btn.r.y + btn.r.h - 7 });
    }
  };
  rideBtn('rescan1', TL.rescanClick1 - 0.52, TL.rescanClick1 + 0.04);
  // 2) 重扫开始：「停止」已固定在底部，光标绕右外侧滑到底部固定按钮并停在上面等点停（不再追拨片绕环）
  hold(o(TL.scan1[0] + 0.62), o(TL.scan1[0] + 0.66), { x: 1150, y: 480 });
  // 3) 停止瞬间底部固定条收起、拨片归位，随后停靠旁「重新扫描」气泡弹出：光标从外侧回点
  hold(o(TL.scanStopClick) + 0.55, o(TL.rescanClick2) - 0.78, { x: 1152, y: 300 });
  rideBtn('rescan2', TL.rescanClick2 - 0.48, TL.rescanClick2 + 0.02);
  hold(o(TL.rescanClick2) + 0.55, o(999), { x: 1090, y: 362 });
  key.sort((p, q) => p.t - q.t);

  let x = key[0].x;
  let y = key[0].y;
  if (t >= key[key.length - 1].t) {
    x = key[key.length - 1].x;
    y = key[key.length - 1].y;
  } else if (t > key[0].t) {
    for (let i = 0; i < key.length - 1; i++) {
      const a = key[i];
      const b = key[i + 1];
      if (t >= a.t && t <= b.t) {
        const u = E.inOutCubic(seg(t, a.t, b.t));
        x = lerp(a.x, b.x, u);
        y = lerp(a.y, b.y, u);
        break;
      }
    }
  }
  const press = plan.reduce((m, p) => Math.max(m, win01(t, o(p.t) - 0.04, o(p.t) + 0.12, 0.04, 0.08)), 0);
  return { x, y, alpha: tw(t, o(TL.cursorIn), o(TL.cursorIn) + 0.25), press };
}

// ------------------------------------------------------------------ 灵体（橙色拨片）

function bez2(p0, p1, p2, u) {
  const v = 1 - u;
  return [v * v * p0[0] + 2 * v * u * p1[0] + u * u * p2[0], v * v * p0[1] + 2 * v * u * p1[1] + u * u * p2[1]];
}

function leafMix(a, b, u) {
  const ang = a.ang + (((b.ang - a.ang) % 360) + 540) % 360 - 180;
  return {
    ax: lerp(a.ax, b.ax, u),
    ay: lerp(a.ay, b.ay, u),
    ang: lerp(a.ang, ang, u),
    rIn: lerp(a.rIn, b.rIn, u),
    len: lerp(a.len, b.len, u),
    half: lerp(a.half, b.half, u),
  };
}

// ------------------------------------------------------------------ main

export function computeState(t, t0, L, values) {
  const o = (x) => t0 + x;
  const accent = values.accent || '#f25408';
  const S = { t, t0, accent, brand: values.brandName || '大扫货', showVoice: values.voice !== false };
  S.logoScale = values.logoScale ?? 1.25;
  S.captionAlpha = win01(t, 0.1, t0 + 0.02, 0.3, 0.16);
  S.captionDone = seg(t, t0 - 0.3, t0 - 0.08);
  // 灵核（橙色拨片）离开圆环：#5 变形为模型设置条（#9 重扫询问不再离开圆环，改为停靠位旁气泡）
  const away5 = t >= o(TL.aiMorphIn[0]) && t < o(TL.aiMorphOut[1]);

  // ---- 页面时间轴：概览 ⇄ 文件浏览 ⇄ 回收记录
  const fT = TL.toFiles;
  const rT = TL.toRecycle;
  const bT = TL.toOverview;
  const fd = fT[1] - fT[0];
  const rd = rT[1] - rT[0];
  const bd = bT[1] - bT[0];
  const of = (x) => o(fT[0] + x * fd);
  const or = (x) => o(rT[0] + x * rd);
  const ob = (x) => o(bT[0] + x * bd);
  S.ovOut = seg(t, of(0.05), of(0.5));
  S.ovIn = seg(t, ob(0.38), ob(1.0));
  S.filesIn = seg(t, of(0.4), of(1.0));
  S.filesOut = seg(t, or(0.04), or(0.5));
  S.recIn = seg(t, or(0.38), or(1.0));
  S.recOut = seg(t, ob(0.04), ob(0.5));
  S.ovA = clamp01(1 - S.ovOut + S.ovIn);
  S.filesA = clamp01(S.filesIn - S.filesOut);
  S.recA = clamp01(S.recIn - S.recOut);
  const eOut = E.inOutCubic(S.ovOut);
  const eIn = E.outCubic(S.ovIn);
  if (S.ovIn > 0 && S.ovIn < 1) {
    S.ovShift = { dx: 72 * (1 - eIn), dy: -46 * (1 - eIn), s: 1 - 0.05 * (1 - eIn) };
  } else if (S.ovOut > 0 && S.ovIn === 0) {
    S.ovShift = { dx: -72 * eOut, dy: 46 * eOut, s: 1 - 0.05 * eOut };
  } else {
    S.ovShift = { dx: 0, dy: 0, s: 1 };
  }
  S.restored = tw(t, o(TL.restored), o(TL.restored) + 0.5, E.inOutCubic);

  // ---- 右上角三个入口：当前页的下划线
  const nw = (x) => seg(t, o(x), o(x) + 0.34);
  S.navW = [
    clamp01(1 - nw(TL.clickFiles) + nw(TL.clickOverview)),
    clamp01(nw(TL.clickFiles) - nw(TL.clickRecycle)),
    clamp01(nw(TL.clickRecycle) - nw(TL.clickOverview)),
  ];
  // ---- 100% → 身体：圆环舒展成「当前文件夹」的类别构成
  const k = (values.logoScale ?? 1.25) / 1.25;
  S.grow = E.outBack(E.inOutSine(seg(t, o(0.06), o(0.98))), 1.4);
  S.holeM = tw(t, o(0.22), o(0.98), E.inOutCubic);
  S.relax = spring(t, o(TL.relax), { freq: 1.3, damp: 5 });
  S.rOut = lerp(105 * k, RING.out, S.grow) + 6 * S.relax;
  const sL = S.rOut / 84;
  S.rIn = lerp(31.6 * sL, RING.in, S.holeM) + 10 * S.relax;
  S.discR = lerp(25.5 * sL, RING.disc, S.holeM) + 8 * S.relax;
  S.logoAlpha = 1 - seg(t, o(0), o(0.26));
  S.partM = tw(t, o(0.26), o(0.98), E.inOutCubic);
  S.bladeM = tw(t, o(0.22), o(0.76), E.inOutCubic);
  S.shadowM = tw(t, o(0.1), o(0.9), E.outCubic);

  // ---- 相机：正面平放（不再有常驻倾斜 / 转台），只留呼吸
  const breath = 1 + (values.breath ?? 1) * lerp(0.008, 0.012, clamp01(S.relax)) * Math.sin((TAU * t) / 3.4);
  S.breath = breath;
  S.tiltAmt = 0;
  S.floorA = 0;

  // ---- 切盘：两块盘交换「圆心」和「右上角泊位」（全程正面）
  const uD = tw(t, o(TL.clickD), o(TL.clickD + TL.swap), E.inOutCubic);
  const uC = tw(t, o(TL.clickC), o(TL.clickC + TL.swap), E.inOutCubic);
  S.heroMix = uD - uC;
  S.detC = clamp01(1 - uD + uC);
  S.detD = clamp01(uD - uC);
  const center = { cx: CX, cy: lerp(CY - 8, CY, tw(t, o(0.05), o(0.95), E.inOutCubic)), s: breath, tilt: 0, yaw: 0 };
  const pip = { cx: PIP.cx, cy: PIP.cy, s: PIP.s, tilt: 0, yaw: 0 };
  S.poseC = uC > 0 ? mixPose(pip, center, uC, -1) : mixPose(center, pip, uD, 1);
  S.poseD = uC > 0 ? mixPose(center, pip, uC, 1) : mixPose(pip, center, uD, -1);
  // #9 重扫不再冻结环体/呼吸/拨片：拨片按 AI 分析段同样方式绕环扫扇区，环保持正常呼吸与全彩对比度
  const rBlade = rescanBladeAt(t, t0);

  // ---- 下钻 / 回弹 / 还原
  S.drillM = tw(t, o(TL.drill[0]), o(TL.drill[1]), E.inOutCubic);
  S.reformM1 = tw(t, o(TL.reform[0]), o(TL.reform[1]), E.inOutCubic);
  S.reformM2 = tw(t, o(TL.reform[0]) + 0.16, o(TL.reform[1]) + 0.14, E.inOutCubic);

  // ---- AI 分析状态 + 灵体（橙色拨片）
  const aip = aiProgressAt(t, o);
  const aiState = t < o(TL.aiClick1) ? 'unconfigured'
    : t < o(TL.aiSaveClick) ? 'configuring'
    : t < o(TL.aiClick2) ? 'ready'
    : t < o(TL.aiConfirmClick) ? 'confirming'
    : t < o(TL.aiPauseClick) || t >= o(TL.aiResumeClick) && t < o(TL.aiStall) ? 'running'
    : t < o(TL.aiResumeClick) ? 'paused'
    : t < o(TL.aiRetryClick) ? 'incomplete'
    : t < o(TL.aiDone) ? 'retrying'
    : t < o(TL.aiPublish) ? 'done' : 'published';
  const currentBatch = Math.max(0, aip.batchIdx);
  const batch = BATCH[currentBatch] || BATCH[0];
  S.ai = {
    state: aiState,
    setupA: clamp01(
      E.outCubic(seg(t, o(TL.aiSetupIn[0]), o(TL.aiSetupIn[1]))) -
        E.inOutCubic(seg(t, o(TL.aiSetupOut[0]), o(TL.aiSetupOut[1]))),
    ),
    provider: t >= o(TL.aiProvider) ? 'deepseek' : null,
    model: t < o(TL.aiModelType) ? '' : AI_MODEL_TEXT.slice(0, Math.min(AI_MODEL_TEXT.length, Math.floor((t - o(TL.aiModelType)) / TL.aiModelStep) + 1)),
    keyLen: t < o(TL.aiKeyType) ? 0 : Math.min(AI_KEY_LEN, Math.floor((t - o(TL.aiKeyType)) / TL.aiKeyStep) + 1),
    test: t < o(TL.aiTestClick) ? '未测试' : t < o(TL.aiTestDone) ? '测试中…' : '连接成功',
    sectorP: aip.sectorP,
    progress: aip.progress,
    batchIdx: aip.batchIdx,
    batch,
    confirmA: E.outCubic(seg(t, o(TL.aiConfirmIn[0]), o(TL.aiConfirmIn[1]))) * (1 - seg(t, o(TL.aiConfirmOut[0]), o(TL.aiConfirmOut[1]))),
    publishA: tw(t, o(TL.aiPublish), o(TL.aiPublish) + 0.3) * (1 - seg(t, o(TL.clickDrill), o(TL.clickDrill) + 0.22)),
    failA: tw(t, o(TL.aiFail), o(TL.aiFail) + 0.2) * (1 - seg(t, o(TL.aiRetryFill[0]), o(TL.aiRetryFill[1]))),
    retryA: tw(t, o(TL.aiRetryClick), o(TL.aiRetryClick) + 0.25),
    // 灵核说「开始 AI 分析」时，入口跟着亮一下，指路
    readyPulse: win01(t, o(TL.aiReady), o(TL.aiClick2) + 0.05, 0.2, 0.15),
    nudgePulse: win01(t, o(TL.aiNudge), o(TL.aiClick1) + 0.05, 0.25, 0.3),
  };
  const bladeA = bladeAngle(t, o, aip);
  const idle = (1 - win01(t, o(TL.aiTestDone), o(TL.relax), 0.3, 0.6)) * bladeIdleK(t, o);
  S.bladeAng = t >= o(TL.toOverview[1]) ? rBlade.ang : bladeA + idle * 1.6 * Math.sin(t * 2.2);
  S.scanTrail = Math.max(win01(t, o(TL.aiStart), o(TL.aiStall) + 0.15, 0.15, 0.25), rBlade.scanEnv);
  const sLogo = S.rOut / 84;
  S.bladeHalf = lerp(15.5, values.bladeHalf ?? 9, S.bladeM);
  S.bladeRIn = lerp(11 * sLogo, S.rOut - 16, S.bladeM);
  S.bladeROut = lerp(101.3 * sLogo, S.rOut + 44, S.bladeM);
  S.bladeZ = 6 * S.bladeM;
  S.bladeLean = 0;
  // 唤醒：轻轻一跳（未配置提醒 / 配好回位时也跳一下，像在叫人）
  const wakeB =
    bounce(t, o(TL.aiStart), 2.6, 5.2) +
    bounce(t, o(TL.aiTestDone), 2.6, 5.2) * 0.5 +
    bounce(t, o(TL.aiNudge), 2.6, 5.2) +
    bounce(t, o(TL.aiReady), 2.6, 5.2) * 0.9 +
    bounce(t, o(TL.rescanAskBubble), 2.8, 5.6) * 0.85 +
    bounce(t, o(TL.rescanClick2), 2.8, 5.6) * 0.6;
  S.bladeRIn += 9 * wakeB;
  S.bladeROut += 11 * wakeB;
  S.bladeHalf += 1.2 * wakeB;
  // 讲解：滑到扇区边缘，尖端指向它，抵达时点一下头
  const focusSeq = [
    [TL.present[0], 0],
    [TL.present[1], 1],
    [TL.present[2], 2],
    [TL.present[3], 3],
    [TL.present[4], 5],
  ];
  for (const [tp, idx] of focusSeq) {
    const nod = bounce(t, o(tp) + 0.18, 2.2, 6);
    S.bladeRIn -= 5 * nod;
    S.bladeROut -= 3 * nod;
    void idx;
  }
  // 思考 / 追问：前倾斜靠
  const think = win01(t, o(TL.ask), o(TL.include3b), 0.2, 0.32);
  const thinkSign = LEAN_SIGN[3];
  S.bladeLean += 14 * think * thinkSign;
  S.bladeRIn -= 10 * think;
  S.bladeROut += 5 * think;
  S.bladeHalf += 1.4 * think;
  // 纳入：把扇区往外顶（推）
  let pushAmt = 0;
  for (const pt of [TL.include[0], TL.include[1], TL.include[2], TL.include3a, TL.include3b]) {
    pushAmt = Math.max(pushAmt, win01(t, o(pt), o(pt) + 0.44, 0.05, 0.3));
  }
  S.bladeRIn += 7 * pushAmt;
  S.bladeROut += 9 * pushAmt;
  S.bladeLean -= 8 * pushAmt * thinkSign;
  // 撤回：扇区回弹，灵体往后收（拉）
  const pullAmt = win01(t, o(TL.undo), o(TL.undo) + 0.52, 0.05, 0.36);
  S.bladeRIn += 15 * pullAmt;
  S.bladeROut += 15 * pullAmt;
  S.bladeLean += 9 * pullAmt * thinkSign;
  // 释怀：端正 + 轻弹跳
  const relaxB = bounce(t, o(TL.relax), 2.3, 4.2);
  S.bladeRIn += 6 * relaxB;
  S.bladeROut += 7 * relaxB;
  S.bladeLean += 4 * relaxB;
  const pauseAmt = win01(t, o(TL.aiPauseClick), o(TL.aiResumeClick), 0.2, 0.2);
  S.bladeRIn += 8 * pauseAmt;
  S.bladeROut += 8 * pauseAmt;
  S.bladeGlow = win01(t, o(TL.aiStart), o(TL.relax), 0.3, 0.6) * (1 - 0.7 * pauseAmt) * (pauseAmt > 0.01 ? 0.55 : 0.55 + 0.45 * Math.sin(t * 5.2));
  // 开口说话时（提醒未配置 / 引导开始分析）灵核自己亮起来
  const talk = Math.max(
    win01(t, o(TL.aiNudge), o(TL.aiClick1) + 0.1, 0.25, 0.3),
    win01(t, o(TL.aiReady), o(TL.aiClick2), 0.25, 0.2),
  );
  S.bladeGlow = Math.max(S.bladeGlow, talk * (0.6 + 0.4 * Math.sin(t * 6.4)));
  const rescanTalk = Math.max(
    win01(t, o(TL.rescanAskBubble), o(TL.rescanClick1) + 0.1, 0.2, 0.25),
    win01(t, o(TL.scanStopClick) + 0.52, o(TL.rescanClick2) + 0.1, 0.2, 0.25),
  );
  S.bladeGlow = Math.max(S.bladeGlow, rescanTalk * (0.5 + 0.3 * Math.sin(t * 6.2)), rBlade.glow);
  S.bladeLean += 3.5 * rBlade.leanK;

  // ---- 灵核旁边的对话气泡（七态：未配置 / 就绪 / 确认 / 分析 / 暂停 / 未完成 / 重试补齐 / 发布）
  const breathParam = values.breath ?? 1;
  const geomAt = (tau) => {
    const oT = o;
    const aipT = aiProgressAt(tau, oT);
    void aipT;
    const angAt = (tt) => tt >= oT(TL.toOverview[1])
      ? rescanBladeAt(tt, t0).ang
      : bladeAngle(tt, oT, aiProgressAt(tt, oT)) + (1 - win01(tt, oT(TL.aiTestDone), oT(TL.relax), 0.3, 0.6)) * bladeIdleK(tt, oT) * 1.6 * Math.sin(tt * 2.2);
    const ang = angAt(tau);
    const angS = (angAt(tau) * 2 + angAt(tau - 0.022) * 2 + angAt(tau - 0.044)) / 5;
    const k = (values.logoScale ?? 1.25) / 1.25;
    const growT = E.outBack(E.inOutSine(seg(tau, oT(0.06), oT(0.98))), 1.4);
    const relaxT = spring(tau, oT(TL.relax), { freq: 1.3, damp: 5 });
    const rOutT = lerp(105 * k, RING.out, growT) + 6 * relaxT;
    const wakeBT =
      bounce(tau, oT(TL.aiStart), 2.6, 5.2) +
      bounce(tau, oT(TL.aiTestDone), 2.6, 5.2) * 0.5 +
      bounce(tau, oT(TL.aiNudge), 2.6, 5.2) +
      bounce(tau, oT(TL.aiReady), 2.6, 5.2) * 0.9 +
      bounce(tau, oT(TL.rescanAskBubble), 2.8, 5.6) * 0.85 +
      bounce(tau, oT(TL.rescanClick2), 2.8, 5.6) * 0.6;
    const pauseAmtT = win01(tau, oT(TL.aiPauseClick), oT(TL.aiResumeClick), 0.2, 0.2);
    const bladeRInT = rOutT - 16 + 9 * wakeBT + 8 * pauseAmtT;
    const bladeROutT = rOutT + 44 + 11 * wakeBT + 8 * pauseAmtT;
    const breathT = 1 + breathParam * lerp(0.008, 0.012, clamp01(relaxT)) * Math.sin((TAU * tau) / 3.4);
    const rcyT = lerp(CY - 8, CY, tw(tau, oT(0.05), oT(0.95), E.inOutCubic));
    const midRT = (bladeRInT + bladeROutT) / 2;
    const bcx = CX + midRT * breathT * Math.cos(ang * D2R);
    const bcy = rcyT + midRT * breathT * Math.sin(ang * D2R);
    const tipR = bladeROutT - 3;
    const tipx = CX + tipR * breathT * Math.cos(ang * D2R);
    const tipy = rcyT + tipR * breathT * Math.sin(ang * D2R);
    const textRects = [], rects = [];
    const rr1 = rOutT * breathT;
    for (const c of OV_C.arcs) {
      let mid = (c.a0 + c.a1) / 2;
      if (c.labelAt !== undefined) {
        const rel = ((c.labelAt - c.a0) % 360 + 360) % 360;
        if (rel <= c.a1 - c.a0) mid = c.a0 + rel;
      }
      const cs = Math.cos(mid * D2R), sn = Math.sin(mid * D2R);
      const p0x = CX + (rr1 + 9) * cs, p0y = rcyT + (rr1 + 9) * sn;
      const p1x = CX + (rr1 + 30) * cs, p1y = rcyT + (rr1 + 30) * sn;
      const twid = c.name.length * 13;
      let tr;
      if (cs > 0.34) tr = { x: p1x + 5, y: p1y - 10, w: twid + 7, h: 21 };
      else if (cs < -0.34) tr = { x: p1x - 12 - twid, y: p1y - 10, w: twid + 7, h: 21 };
      else if (sn > 0) tr = { x: p1x - twid / 2 - 3, y: p1y + 5, w: twid + 6, h: 21 };
      else tr = { x: p1x - twid / 2 - 3, y: p1y - 25, w: twid + 6, h: 21 };
      const lr = { x: Math.min(p0x, p1x) - 2.5, y: Math.min(p0y, p1y) - 2.5, w: Math.abs(p1x - p0x) + 5, h: Math.abs(p1y - p0y) + 5 };
      textRects.push(tr); rects.push(tr, lr);
    }
    const uiR = [
      { x: 1056, y: 76, w: 158, h: 44 },
      { x: 50, y: 88, w: 106, h: 38 },
      { x: 38, y: 40, w: 106, h: 34 },
      { x: 1030, y: 30, w: 242, h: 30 },
    ];
    if (tau >= oT(TL.toOverview[1])) {
      uiR.push(
        { x: 370, y: 42, w: 540, h: 38 },
        { x: 48, y: 84, w: 330, h: 86 },
        { x: 992, y: 572, w: 172, h: 158 },
        { x: 40, y: 750, w: 360, h: 36 },
      );
    }
    // #10 底部固定操作条也是气泡避障区，跟随气泡不会压到固定按钮
    if (fixedActionKindAt(tau, t0)) {
      const fa = L.fixedAction;
      uiR.push({ x: fa.x - 10, y: fa.y - 10, w: fa.w + 20, h: fa.h + 30 });
    }
    for (const r of uiR) { textRects.push(r); rects.push(r); }
    const circles = [
      { cx: CX, cy: rcyT, r: rOutT * breathT + 12 },
      { cx: bcx, cy: bcy, r: 40 },
    ];
    return { angS, rcy: rcyT, tipx, tipy, circles, rects, textRects };
  };
  const aiAtTau = (tau) => {
    const st = tau < o(TL.aiClick1) ? 'unconfigured'
      : tau < o(TL.aiSaveClick) ? 'configuring'
      : tau < o(TL.aiClick2) ? 'ready'
      : tau < o(TL.aiConfirmClick) ? 'confirming'
      : tau < o(TL.aiPauseClick) || tau >= o(TL.aiResumeClick) && tau < o(TL.aiStall) ? 'running'
      : tau < o(TL.aiResumeClick) ? 'paused'
      : tau < o(TL.aiRetryClick) ? 'incomplete'
      : tau < o(TL.aiDone) ? 'retrying'
      : tau < o(TL.aiPublish) ? 'done' : 'published';
    const pT = aiProgressAt(tau, o);
    const bIdx = Math.max(0, pT.batchIdx);
    return {
      state: st,
      progress: pT.progress,
      batchIdx: pT.batchIdx,
      batch: BATCH[bIdx] || BATCH[0],
      readyPulse: win01(tau, o(TL.aiReady), o(TL.aiClick2) + 0.05, 0.2, 0.15),
      nudgePulse: win01(tau, o(TL.aiNudge), o(TL.aiClick1) + 0.05, 0.25, 0.3),
    };
  };
  const rescanBubbleInfoAt = (tau) => {
    const rb = rescanBladeAt(tau, t0);
    return { count: rb.count, sectorName: rb.sectorName, askPulse: rb.askPulse };
  };
  const aiBubbleAtTl = (tlT) => {
    const tau = o(tlT);
    const ctxFn = (tt) => ({ ai: aiAtTau(tt), geom: geomAt(tt) });
    return computeAiBubble(tau, t0, L, { t: tau, t0, ovA: 1, ai: aiAtTau(tau), rescan: rescanBubbleInfoAt(tau), bladeBubbleGeom: geomAt(tau), bubbleContextAt: ctxFn, cursor: null });
  };
  const bubbleContextAt = (tau) => ({ ai: aiAtTau(tau), geom: geomAt(tau) });
  S.aiBubble = computeAiBubble(t, t0, L, { t, t0, ovA: S.ovA, ai: S.ai, rescan: rescanBubbleInfoAt(t), bladeBubbleGeom: geomAt(t), bubbleContextAt, cursor: null });

  // ---- 光标与点击涟漪（依赖气泡按钮矩形，放在气泡之后求值）
  S.cursor = buildCursor(t, o, L, values.showCursor !== false, aiBubbleAtTl);

  // ---- #10 底部固定操作按钮：仅在移动分析/重扫进行时出现；暂停/停止瞬间收起
  const faKind = fixedActionKindAt(t, t0);
  if (faKind && S.ovA > 0.99) {
    const F = L.fixedAction;
    const isPause = faKind === 'aiPause';
    const btn = F.btn;
    const tk = o(isPause ? TL.aiPauseClick : TL.scanStopClick);
    S.fixedAction = {
      kind: faKind,
      x: F.x, y: F.y, w: F.w, h: F.h, r: F.r,
      btn,
      status: isPause ? '分析中' : '重扫中',
      label: isPause ? '暂停' : '停止',
      icon: isPause ? 'pause' : 'stop',
      statusDx: F.statusDx,
      dotX: F.dotX,
      hov: S.cursor.alpha > 0.5 && S.cursor.x >= btn.x - 2 && S.cursor.x <= btn.x + btn.w + 2 && S.cursor.y >= btn.y - 2 && S.cursor.y <= btn.y + btn.h + 2,
      press: win01(t, tk - 0.04, tk + 0.12, 0.04, 0.08),
    };
  } else {
    S.fixedAction = null;
  }
  S.ripples = clickPlan(L, aiBubbleAtTl)
    .map((k) => ({ x: k.x, y: k.y, p: seg(t, o(k.t), o(k.t) + 0.5) }))
    .filter((r) => r.p > 0 && r.p < 1);
  S.navHoverIdx = (() => {
    const c = S.cursor;
    if (!c || c.alpha < 0.5) return -1;
    for (const n of L.nav) if (c.x >= n.x - 4 && c.x <= n.x + n.w + 4 && c.y >= n.y - 14 && c.y <= n.y + 10) return n.i;
    return -1;
  })();
  if (S.aiBubble) {
    let hk = null;
    const c = S.cursor;
    for (const b of S.aiBubble.buttons) {
      b.hov = false;
      if (b.disabled) continue;
      if (c && c.alpha > 0.5 && c.x >= b.r.x - 3 && c.x <= b.r.x + b.r.w + 3 && c.y >= b.r.y - 3 && c.y <= b.r.y + b.r.h + 3) {
        b.hov = true;
        hk = b.key;
      }
    }
    S.aiBubble.hoverKey = hk;
  }

  // ---- 6 个候选的状态
  const incT = { 0: TL.include[0], 1: TL.include[1], 2: TL.include[2] };
  const labelsOut = seg(t, o(TL.confirmClick) + 0.02, o(TL.confirmClick) + 0.26);
  const sweepDur = TL.sweep[1] - TL.sweep[0];
  S.items = CANDIDATES.map((c, i) => {
    const mid = ITEM_MID[i];
    const tagT = o(TL.aiPublish) + i * 0.06;
    let incS = 0;
    if (i === 3) incS = spring(t, o(TL.include3a)) - spring(t, o(TL.undo)) + spring(t, o(TL.include3b));
    else if (incT[i] !== undefined) incS = spring(t, o(incT[i]));
    const incP = clamp01(incS);
    const keepP = i === 5 ? tw(t, o(TL.keep), o(TL.keep) + 0.4, E.outCubic) : 0;
    const fi = focusSeq.findIndex((f) => f[1] === i);
    let expand = 0;
    if (fi >= 0) {
      const tIn = o(focusSeq[fi][0]);
      const tOut = fi + 1 < focusSeq.length ? o(focusSeq[fi + 1][0]) : o(TL.confirmIn);
      expand = tw(t, tIn, tIn + 0.36, E.outCubic) - tw(t, tOut, tOut + 0.2, E.outCubic);
    }
    const depT = o(TL.sweep[0] + sweepDur * invInOutSine(fracOf(mid)));
    const flyU = SELECTED.includes(i) ? seg(t, depT, depT + 0.72) : 0;
    // 能量流：用户的决定沿着系带流进圆环（或退回）
    const flows = [];
    if (i === 3) {
      flows.push([TL.include3a, -1, 0.45], [TL.undo, 1, 0.45], [TL.ask, -1, 0.3], [TL.answer[0], 1, 0.5], [TL.include3b, -1, 0.45]);
    } else if (incT[i] !== undefined) {
      flows.push([incT[i], -1, 0.45]);
    } else if (i === 5) {
      flows.push([TL.keep, -1, 0.5]);
    }
    let flow = null;
    for (const [tf, dir, dur] of flows) {
      const p = seg(t, o(tf), o(tf) + dur);
      if (p > 0 && p < 1) flow = { p, dir };
    }
    // 用户点头的一瞬间，弧段外沿荡开一圈涟漪
    const hits = i === 3 ? [TL.include3a, TL.include3b] : incT[i] !== undefined ? [incT[i]] : i === 5 ? [TL.keep] : [];
    let pulse = 0;
    for (const th of hits) {
      const p = seg(t, o(th), o(th) + 0.55);
      if (p > 0 && p < 1) pulse = Math.max(pulse, p);
    }
    return {
      i,
      mid,
      tagT,
      tagP: spring(t, tagT, { freq: 2.0, damp: 8 }),
      tagA: tw(t, tagT, tagT + 0.2),
      incS,
      incP,
      pop: 10 * incS,
      keepP,
      expand: clamp01(expand),
      labelA: tw(t, o(TL.drill[1] - 0.32 + i * 0.07), o(TL.drill[1] - 0.02 + i * 0.07)) * (1 - labelsOut),
      answerP: i === 3 ? tw(t, o(TL.answer[0]), o(TL.answer[1]), E.outCubic) : 0,
      askP: i === 3 ? tw(t, o(TL.ask), o(TL.ask) + 0.2) : 0,
      depT,
      flyU,
      flow,
      pulse,
    };
  });

  // 手被弹出的弧段顶起，并在用户点头时「按」一下
  let push = 0;
  let press = 0;
  for (const it of S.items) {
    const near = clamp01(1 - Math.abs((((bladeA - it.mid) % 360) + 540) % 360 - 180) / 34);
    push = Math.max(push, it.pop * near);
  }
  const pressAt = [TL.include[0], TL.include[1], TL.include[2], TL.include3a, TL.undo, TL.ask, TL.include3b, TL.keep];
  for (const pt of pressAt) press = Math.max(press, win01(t, o(pt) - 0.03, o(pt) + 0.2, 0.04, 0.14));
  S.bladeRIn += push - 5 * press;
  S.bladeROut += push - 5 * press;

  // ---- 圆心读数（只报当前文件夹的口径）
  const incGB = SELECTED.reduce((s, i) => s + CANDIDATES[i].gb * S.items[i].incP, 0);
  const incN = SELECTED.filter((i) => S.items[i].incP > 0.5).length;
  const used0 = FOLDER_TOTAL * tw(t, o(0.26), o(1.0), E.outCubic);
  const usedDrill = lerp(FOLDER_TOTAL, DRILL_TOTAL, S.drillM);
  const usedFinal = lerp(FOLDER_TOTAL, FOLDER_TOTAL - FREED, tw(t, o(TL.relax) + 0.2, o(TL.relax) + 0.85, E.outCubic));
  const centerSwapT = o(TL.scanDone) + 0.11; // 旧数淡出与新数淡入之间的净隙里同步换弧上数值
  const num = (v, d = 1) => (v <= 0.04 ? '0' : v.toFixed(d));
  const where = `${DISK.letter} ${DISK.name} · 5 类`;
  // #17：AI 分析窗内环心大字由 762 GB 切为扫描百分比（与拨片角度同源于 aip.progress：
  // 已识别字节 / 762 GB，取整 %；暂停冻结、失败停滞在真实未满值、重试补齐后到 100%）。
  // 发布（aiPublish）后按 #11 互斥淡入淡出切回既有 762 GB 读数，再走原下钻逻辑。
  const aiPct = Math.round(clamp01(aip.progress) * 100);
  const aiCenterA =
    aiState === 'paused' ? '已暂停'
    : aiState === 'incomplete' ? '分析未完成'
    : aiState === 'retrying' ? '重试补齐中'
    : aiState === 'done' ? '分析完成'
    : 'AI 分析中';
  const segs = [
    {
      a: o(0.2),
      b: o(TL.aiStart),
      A: '当前文件夹',
      B: String(Math.round(used0)),
      U: 'GB',
      C: where,
      D: '',
    },
    {
      a: o(TL.aiStart),
      b: o(TL.aiPublish),
      A: aiCenterA,
      B: `${aiPct}%`,
      U: '',
      C: where,
      D: '',
    },
    {
      a: o(TL.aiPublish),
      b: o(TL.clickDrill),
      A: '当前文件夹',
      B: String(Math.round(used0)),
      U: 'GB',
      C: where,
      D: '',
    },
    {
      a: o(TL.clickDrill),
      b: o(TL.present[0]),
      A: '缓存与残留',
      B: String(Math.round(usedDrill)),
      U: 'GB',
      C: '5 项 · 默认 0 项预选',
      D: '',
    },
    {
      a: o(TL.present[0]),
      b: o(TL.confirmIn),
      A: '已纳入清理',
      B: num(incGB),
      U: 'GB',
      C: `${incN} 项 · 共 ${DRILL_TOTAL} GB 待你决定`,
      D: '',
    },
    {
      a: o(TL.confirmIn),
      b: o(TL.release),
      A: '确认移入回收站？',
      B: FREED.toFixed(1),
      U: 'GB',
      C: '4 项 · 回收站可还原',
      D: '',
    },
    {
      a: o(TL.release),
      b: o(TL.relax),
      A: '正在移入回收站',
      B: FREED.toFixed(1),
      U: 'GB',
      C: '4 项 · 可还原',
      D: '',
    },
    {
      a: o(TL.relax),
      b: o(TL.toFiles[0]) + 0.4,
      A: '当前文件夹',
      B: usedFinal.toFixed(1),
      U: 'GB',
      C: where,
      D: `已释放 ${FREED.toFixed(1)} GB`,
    },
    {
      // 「已还原」只属于还原后回到概览的窗口：与确认/扫描时段严格分离，绝不串段
      a: o(TL.toOverview[0]) + 0.55,
      b: centerSwapT,
      A: '当前文件夹',
      B: String(FOLDER_TOTAL),
      U: 'GB',
      C: where,
      D: `已还原 ${FREED.toFixed(1)} GB`,
    },
    {
      a: centerSwapT,
      b: 1e9,
      A: '当前文件夹',
      B: RESCAN_TOTAL.toFixed(1),
      U: 'GB',
      C: where,
      D: '',
    },
  ];
  // #11 环心互斥状态机：每段拥有互不重叠的时间窗 [a, b)；旧套在 b-0.03 前已完全淡出，新套从 a+0.03 后才开始淡入，
  // 任意时刻最多只有一套读数有非零透明度（先淡出旧套 → 短暂净隙 → 再淡入新套，数学上不可能两套半透明叠加）。
  S.center = segs
    .map((s, i) => {
      const last = i === segs.length - 1;
      if (t < s.a || (!last && t >= s.b)) return { ...s, alpha: 0, dy: 0 };
      const aIn = seg(t, s.a + 0.03, s.a + 0.24);
      const aOut = last ? 1 : 1 - seg(t, s.b - 0.24, s.b - 0.03);
      return { ...s, alpha: Math.min(aIn, aOut), dy: (1 - aIn) * 6 - (1 - aOut) * 5 };
    })
    .filter((s) => s.alpha > 0.003);
  S.centerD = {
    A: '当前文件夹',
    B: String(FOLDER_D_TOTAL),
    U: 'GB',
    C: `${OTHER_DISK.letter} ${OTHER_DISK.name} · 5 类`,
    D: '',
  };

  // ---- C: 盘圆环的几何
  const mA = S.partM;
  const mB = S.drillM * (1 - S.restored);
  const mC1 = S.reformM1 * (1 - S.restored);
  const mC2 = S.reformM2 * (1 - S.restored);
  const rIn = S.rIn;
  const rOut = S.rOut;
  const gap = 0.9 * mA;
  const arcs = [];
  const cacheCat = OV_C.arcs[0];
  const cacheCol = mix(INK, cacheCat.color, mA);
  if (mB <= 0) {
    const a0 = lerp(SRC.cache[0], cacheCat.a0, mA);
    const a1 = lerp(SRC.cache[1], cacheCat.a1, mA);
    arcs.push({
      a0: a0 + gap / 2,
      a1: a1 - gap / 2,
      r0: rIn,
      r1: rOut,
      color: cacheCol,
      rc: 3 * Math.min(1, mA * 3),
      cat: 'cache',
      val: String(Math.round(cacheCat.gb)),
      valA: mA,
    });
  } else {
    const popDrill = 14 * win01(t, o(TL.clickDrill), o(TL.clickDrill) + 0.5, 0.09, 0.32);
    const g = 1.1 * Math.min(1, mB * 1.5);
    for (let q = 0; q < 5; q++) {
      const it = S.items[q];
      if (it.flyU > 0) continue;
      let a0 = lerp(SUB_OV[q][0], SUB_DR[q][0], mB);
      let a1 = lerp(SUB_OV[q][1], SUB_DR[q][1], mB);
      if (q === 4) {
        a0 = lerp(a0, FIN_C.arcs[0].a0, mC1);
        a1 = lerp(a1, FIN_C.arcs[0].a1, mC1);
      }
      const base = mix(mix(cacheCol, ITEM_INK[q], mB), cacheCat.color, q === 4 ? mC2 : 0);
      const col = mix(base, accent, it.incP);
      arcs.push({
        a0: a0 + g / 2,
        a1: a1 - g / 2,
        r0: rIn + it.pop + popDrill,
        r1: rOut + it.pop + popDrill,
        color: col,
        rc: 3 * Math.min(1, mB * 1.6),
        item: q,
        cat: q === 4 ? 'cache' : undefined,
        val: CANDIDATES[q].gb.toFixed(1),
        valA: Math.min(1, mB * 2),
      });
    }
  }
  for (let j = 1; j < OV_C.arcs.length; j++) {
    const cat = OV_C.arcs[j];
    const src = SRC[cat.id];
    const fin = FIN_C.arcs[j];
    let a0 = lerp(src[0], cat.a0, mA);
    let a1 = lerp(src[1], cat.a1, mA);
    a0 = lerp(a0, fin.a0, mC2);
    a1 = lerp(a1, fin.a1, mC2);
    const r0 = lerp(lerp(rIn, RING.ghostIn, mB), rIn, mC2);
    const r1 = lerp(lerp(rOut, RING.ghostOut, mB), rOut, mC2);
    arcs.push({
      a0: a0 + gap / 2,
      a1: a1 - gap / 2,
      r0,
      r1,
      color: mix(mix(INK, cat.color, mA), '#f1ede4', 0.62 * mB * (1 - mC2)),
      rc: lerp(3 * Math.min(1, mA * 3), 2, mB),
      val: cat.gb.toFixed(1),
      valA: Math.max(mA * (1 - seg(mB, 0, 0.5)), mC2),
      cat: cat.id,
      labelAt: cat.labelAt,
      ghost: mB > 0.02 && mC2 < 0.98,
    });
  }
  // 「照片与视频」：个人数据弧上被护住的那一段
  const dataIdx = OV_C.arcs.findIndex((c) => c.id === 'data');
  const dataA0 = lerp(lerp(SRC.data[0], OV_C.arcs[dataIdx].a0, mA), FIN_C.arcs[dataIdx].a0, mC2);
  const photoIt = S.items[5];
  const gR0 = lerp(lerp(rIn, RING.ghostIn, mB), rIn, mC2);
  const gR1 = lerp(lerp(rOut, RING.ghostOut, mB), rOut, mC2);
  S.photoArc = {
    a0: dataA0 + 0.5,
    a1: dataA0 + PHOTO.off - 0.5,
    r0: gR0,
    r1: gR1,
    color: mix(mix(INK, OV_C.arcs[dataIdx].color, mA), '#d4546a', 0.25 + 0.75 * photoIt.keepP),
    alpha: photoIt.tagA,
    keepP: photoIt.keepP,
  };
  // 清理后空出来的槽位（还原后合上）
  const freeA0 = lerp(lerp(SRC_END, OV_C.endA, mA), FIN_C.endA, mC2);
  S.channelA0 = freeA0;
  S.channelA = mC2 * S.detC;

  // ---- 悬停：光标压在哪个扇区上，只有它浮起来（2–4px + 阴影加深），整盘不动
  const cur = S.cursor;
  let hoverIdx = -1;
  let hoverW = 0;
  if (cur.alpha > 0.5 && S.detC > 0.6 && S.heroMix < 0.2 && S.ovA > 0.6) {
    const dx = cur.x - S.poseC.cx;
    const dy = cur.y - S.poseC.cy;
    const r = Math.hypot(dx, dy) / S.poseC.s;
    const a = ((Math.atan2(dy, dx) / D2R) % 360 + 360) % 360;
    for (let q = 0; q < arcs.length; q++) {
      const arc = arcs[q];
      if (arc.ghost) continue;
      const a0 = ((arc.a0 % 360) + 360) % 360;
      const span = arc.a1 - arc.a0;
      const rel = (((a - a0) % 360) + 360) % 360;
      const dAng = rel <= span ? 0 : Math.min(rel - span, 360 - rel);
      const dRad = r < arc.r0 ? arc.r0 - r : r > arc.r1 ? r - arc.r1 : 0;
      const w = clamp01(1 - Math.max(dAng / 3.5, dRad / 10));
      if (w > hoverW) {
        hoverW = w;
        hoverIdx = q;
      }
    }
  }
  S.hoverIdx = hoverIdx;
  S.hoverW = hoverW;
  arcs.forEach((arc, q) => {
    arc.hover = q === hoverIdx ? hoverW : 0;
    if (arc.hover > 0) {
      arc.r0 += 3.8 * arc.hover;
      arc.r1 += 3.8 * arc.hover;
    }
  });
  // 悬停的那一块画在最上面，影子才压得住邻居
  arcs.sort((x, y) => (y.hover || 0) - (x.hover || 0));

  const docked = (t < of(0) || t >= ob(0.62)) && !away5;
  S.spiritDocked = docked;
  S.specC = {
    arcs,
    track: { a0: freeA0, a1: SEAM + 360, r0: rIn, r1: rOut, alpha: S.channelA },
    blade: {
      ang: S.bladeAng,
      rIn: S.bladeRIn,
      rOut: S.bladeROut,
      half: S.bladeHalf,
      lean: S.bladeLean,
      color: accent,
      alpha: docked ? 1 : 0,
      glow: S.bladeGlow,
      z: S.bladeZ,
      thick: 5 * S.bladeM * S.detC,
    },
    disc: { r: S.discR, alpha: 1 },
    h: 0,
    shadow: S.detC * S.shadowM,
  };

  const scan1Start = o(TL.scan1[0]);
  const scan1Stop = o(TL.scanStop[0]);
  const scan2Start = o(TL.scan2[0]);
  const scanDone = o(TL.scanDone);
  const scanningNow = (t >= scan1Start && t < scan1Stop) || (t >= scan2Start && t < scanDone);
  const scanState = scanningNow ? 'scanning' : t >= scanDone ? 'done' : t >= scan1Stop && t < scan2Start ? 'stopped' : 'idle';
  const rootBack = seg(t, o(TL.reform[1]) - 0.15, o(TL.reform[1]) + 0.1);
  const rootA = Math.max(1 - seg(t, o(TL.clickDrill), o(TL.clickDrill) + 0.25), rootBack);

  // 左上状态载体（只承载状态，不做常驻「重新扫描」入口）：状态边界干净硬切，墨色/琥珀恒为 100% 对比度，绝不出现半透明灰字
  const scanCardA = (t >= scan1Start && t < scan1Stop) || (t >= scan2Start && t < scanDone) ? 1 : 0;
  const stopCardA = t >= scan1Stop && t < scan2Start ? 1 : 0;
  const doneCardA = t >= scanDone ? 1 : 0;
  const line1 = t >= scanDone
    ? {
      s: `统计不完整 · 数字可能偏小 · ${String(RESCAN_SKIPPED).replace(/\B(?=(\d{3})+(?!\d))/g, ',')} 项读不到`,
      color: '#9a6409', alpha: t >= scanDone + 0.35 ? 1 : 0, kind: 'warn',
    }
    : {
      s: `保留上次完整数据 ${FOLDER_TOTAL} GB`,
      color: INK, alpha: stopCardA, kind: 'stop',
    };
  S.rescan = {
    a: S.ovA * rootA * tw(t, o(0.6), o(0.85)),
    state: scanState,
    count: rBlade.count,
    sectorName: rBlade.sectorName,
    batchIdx: rBlade.batchIdx,
    sectorP: rBlade.sectorP,
    scanA: rBlade.scanEnv,
    dim: 1, // 严禁环/扇区变淡或灰化：恒为 1
    spin: (t - scan1Start) * Math.PI * 2 * 1.25,
    bandA: rBlade.scanEnv,
    cardScanA: scanCardA,
    cardStopA: stopCardA,
    cardDoneA: doneCardA,
    line1,
    line2: { s: '6 条建议基于上次扫描 · 需重新核对', color: INK, alpha: t >= scanDone + 0.55 ? 1 : 0, kind: 'advice' },
    askPulse: rBlade.askPulse,
  };
  // 圆环弧段全程 alpha=1、原色不灰化：第二次扫完（scanDone）按类别把弧段角度平滑过渡到新结果 RESCAN_C，绝不整体淡出变灰
  if (t >= scanDone) {
    const mSwap = E.inOutCubic(seg(t, scanDone, scanDone + 0.38));
    const oldArcs = S.specC.arcs;
    S.specC.arcs = RESCAN_OV.arcs.map((cat) => {
      const old = oldArcs.find((a) => a.cat === cat.id) || { a0: cat.a0 + 0.45, a1: cat.a1 - 0.45, r0: rIn, r1: rOut, val: String(Math.round(cat.gb)) };
      return {
        a0: lerp(old.a0, cat.a0 + 0.45, mSwap),
        a1: lerp(old.a1, cat.a1 - 0.45, mSwap),
        r0: lerp(old.r0, rIn, mSwap),
        r1: lerp(old.r1, rOut, mSwap),
        color: cat.color,
        rc: 3,
        alpha: 1,
        cat: cat.id,
        val: t >= scanDone + 0.11 ? String(Math.round(cat.gb)) : (old.val || String(Math.round(cat.gb))),
        valA: 1,
        labelAt: cat.labelAt,
      };
    });
  }

  // ---- D: 盘圆环（静态总览）
  const gapD = 0.9;
  S.specD = {
    arcs: OV_D.arcs.map((cat) => ({
      a0: cat.a0 + gapD / 2,
      a1: cat.a1 - gapD / 2,
      r0: RING.in,
      r1: RING.out,
      color: cat.color,
      rc: 3,
      cat: cat.id,
      val: String(Math.round(cat.gb)),
      valA: S.detD,
    })),
    track: null,
    blade: {
      ang: BLADE_REST,
      rIn: RING.out - 16,
      rOut: RING.out + 44,
      half: values.bladeHalf ?? 9,
      lean: 0,
      color: accent,
      alpha: 1,
      glow: 0,
      z: 6,
      thick: 5 * S.detD,
    },
    disc: { r: RING.disc, alpha: 1 },
    h: 0,
    shadow: S.detD,
  };

  // ---- 标签与文字的显隐
  const ovC1 = tw(t, o(TL.labelsIn), o(TL.labelsIn) + 0.35) * (1 - seg(t, o(TL.clickD) - 0.12, o(TL.clickD) + 0.08));
  const ovC2 =
    tw(t, o(TL.clickC + TL.swap - 0.12), o(TL.clickC + TL.swap + 0.22)) *
    (1 - seg(t, o(TL.clickDrill), o(TL.clickDrill) + 0.2));
  const ovC3 = tw(t, o(TL.reform[1]) - 0.3, o(TL.reform[1]) + 0.15);
  S.ovLabelC = Math.max(ovC1, ovC2, ovC3);
  S.ovLabelD =
    tw(t, o(TL.clickD + TL.swap - 0.1), o(TL.clickD + TL.swap + 0.25)) *
    (1 - seg(t, o(TL.clickC), o(TL.clickC) + 0.18));
  S.ovFinal = clamp01(ovC3);
  S.brandA = tw(t, o(0.45), o(0.8));
  S.pipA = tw(t, o(0.6), o(0.95));
  S.pipHover = (() => {
    const c = S.cursor;
    const r = L.pipRect;
    return c.alpha > 0.5 && c.x >= r.x - 6 && c.x <= r.x + r.w + 6 && c.y >= r.y - 6 && c.y <= r.y + r.h + 6 ? 1 : 0;
  })();
  S.legendA = tw(t, o(TL.drill[1]) - 0.1, o(TL.drill[1]) + 0.3) * (1 - seg(t, o(TL.confirmIn), o(TL.confirmIn) + 0.22));
  S.footerA = tw(t, o(TL.present[0]) - 0.25, o(TL.present[0]) + 0.2);
  S.protectA = tw(t, o(TL.keep) + 0.1, o(TL.keep) + 0.45) * (1 - labelsOut);
  S.voiceA = tw(t, o(0.3), o(0.55)) * (S.showVoice ? 1 : 0);
  S.voices = VOICES.map((v, i) => {
    const a = o(v.t);
    const b = i + 1 < VOICES.length ? o(VOICES[i + 1].t) : a + 999;
    return {
      ...v,
      alpha: Math.min(seg(t, a, a + 0.16), 1 - seg(t, b - 0.12, b)),
      dy: (1 - seg(t, a, a + 0.22)) * 6 - seg(t, b - 0.12, b) * 4,
    };
  }).filter((v) => v.alpha > 0.003 && v.s);

  // ---- 确认（挂在圆环下沿的胶囊）
  S.confirm = {
    alpha: tw(t, o(TL.confirmIn), o(TL.confirmIn) + 0.25) * (1 - seg(t, o(TL.confirmClick) + 0.14, o(TL.confirmClick) + 0.38)),
    scale: 0.8 + 0.2 * spring(t, o(TL.confirmIn), { freq: 1.5, damp: 7 }),
    press: win01(t, o(TL.confirmClick) - 0.03, o(TL.confirmClick) + 0.18, 0.04, 0.12),
  };

  // ---- 释放：弧段飞进回收站
  S.flyers = SELECTED.map((i, q) => {
    const it = S.items[i];
    if (it.flyU <= 0) return null;
    return {
      i,
      k: q,
      u: it.flyU,
      a0: SUB_DR[i][0],
      a1: SUB_DR[i][1],
      r0: rIn + it.pop,
      r1: rOut + it.pop,
      mid: it.mid,
      slot: SLOTS[q],
    };
  }).filter(Boolean);
  S.recycle = {
    alpha: tw(t, o(TL.release) + 0.02, o(TL.release) + 0.34),
    scale: 0.72 + 0.28 * spring(t, o(TL.release) + 0.02, { freq: 1.6, damp: 6 }),
    bump: SELECTED.reduce(
      (s, i) => s + 0.07 * win01(t, S.items[i].depT + 0.68, S.items[i].depT + 0.98, 0.06, 0.24),
      0,
    ),
    restoreA: tw(t, o(TL.relax) + 0.5, o(TL.relax) + 0.85),
    slotsA: 1 - S.restored,
  };

  // ---- 文件浏览页
  const typed = t < o(TL.typeStart) ? 0 : Math.min(SEARCH_QUERY.length, Math.floor((t - o(TL.typeStart)) / TL.typeStep) + 1);
  const cleared = t >= o(TL.clearClick);
  const query = cleared ? '' : SEARCH_QUERY.slice(0, typed);
  const filterP =
    E.outCubic(seg(t, o(TL.typeStart), o(TL.typeStart) + 0.42)) *
    (1 - E.outCubic(seg(t, o(TL.clearClick), o(TL.clearClick) + 0.42)));
  const checkP = spring(t, o(TL.checkClick), { freq: 2.4, damp: 7 });
  const fadeOutP = seg(t, o(TL.typeStart), o(TL.typeStart) + 0.3);
  const fadeInP = seg(t, o(TL.clearClick) + 0.18, o(TL.clearClick) + 0.46);
  let filtIdx = 0;
  const fileRows = FILE_ROWS.map((row, q) => {
    const c = CANDIDATES[row.cand];
    const matches = c.name.includes(SEARCH_QUERY) || c.path.includes(SEARCH_QUERY) || c.short.includes(SEARCH_QUERY);
    const hit = !query || matches;
    const fi = hit ? filtIdx++ : -1;
    const fullY = PAGE.listY + PAGE.headH + q * PAGE.rowH + (q >= 2 ? PAGE.groupH : 0);
    const filtY = hit ? PAGE.listY + PAGE.headH + fi * PAGE.rowH : fullY;
    return {
      ...row,
      q,
      hit,
      matches,
      name: c.name,
      short: c.short,
      path: c.path,
      gb: c.gb,
      verdict: c.verdict,
      icon: c.icon,
      evidence: c.evidence,
      y: lerp(fullY, filtY, filterP),
      alpha: matches ? 1 : cleared ? fadeInP : 1 - fadeOutP,
    };
  });
  S.files = {
    query,
    caret: t >= o(TL.searchClick) && t < o(TL.clearClick) + 0.4 && Math.floor(t * 2.2) % 2 === 0,
    focus: tw(t, o(TL.searchClick), o(TL.searchClick) + 0.18) * (1 - seg(t, o(TL.clearClick) + 0.3, o(TL.clearClick) + 0.6)),
    filterP,
    checkP,
    clearPress: win01(t, o(TL.clearClick) - 0.03, o(TL.clearClick) + 0.2, 0.04, 0.12),
    drawer: E.outCubic(seg(t, o(TL.drawer[0]), o(TL.drawer[1]))),
    rows: fileRows,
    groupY: PAGE.listY + PAGE.headH + 2 * PAGE.rowH,
    groupA: cleared ? fadeInP : 1 - fadeOutP,
    selN: checkP > 0.5 ? 1 : 0,
    selGB: CANDIDATES[DEMO_CHECK].gb * clamp01(checkP),
    rowHover: (() => {
      const c = S.cursor;
      if (!c || c.alpha < 0.5) return -1;
      for (const row of fileRows) {
        if (row.alpha < 0.5) continue;
        if (c.x >= PAGE.x0 && c.x <= PAGE.x1 && c.y >= row.y && c.y <= row.y + PAGE.rowH) return row.q;
      }
      return -1;
    })(),
  };

  // ---- 回收记录页
  const dialogP = E.outCubic(seg(t, o(TL.dialog[0]), o(TL.dialog[1]))) * (1 - seg(t, o(TL.dialogOk) + 0.1, o(TL.dialogOk) + 0.32));
  S.rec = {
    dialog: dialogP,
    restorePress: win01(t, o(TL.restoreClick) - 0.03, o(TL.restoreClick) + 0.2, 0.04, 0.12),
    okPress: win01(t, o(TL.dialogOk) - 0.03, o(TL.dialogOk) + 0.2, 0.04, 0.12),
    restored: tw(t, o(TL.restored), o(TL.restored) + 0.45, E.outCubic),
    rows: RECYCLE_ROWS.map((row, q) => ({ ...row, q })),
    rowHover: (() => {
      const c = S.cursor;
      if (!c || c.alpha < 0.5) return -1;
      for (let q = 0; q < RECYCLE_ROWS.length; q++) {
        const y = PAGE.listY + PAGE.headH + q * PAGE.rowHBig;
        if (c.x >= PAGE.x0 && c.x <= PAGE.x1 && c.y >= y && c.y <= y + PAGE.rowHBig) return q;
      }
      return -1;
    })(),
  };

  // ---- 灵体：环上停靠 ↔ 自由飞行（领飞页面跳转 / 变形为配置栏 / 飞到重新扫描旁询问）
  S.spirit = null;
  const PC = makeProjector(S.poseC);
  const ringLeaf = (angOverride) => {
    const ang = angOverride ?? S.bladeAng;
    const p = PC(S.bladeRIn * Math.cos(ang * D2R), S.bladeRIn * Math.sin(ang * D2R), S.bladeZ);
    return { ax: p[0], ay: p[1], ang, rIn: S.bladeRIn, len: S.bladeROut - S.bladeRIn, half: S.bladeHalf };
  };
  if (away5) {
    // #5：灵核离开圆环 → 飞到配置栏右端 → 展开成模型设置条；配置完再收回成灵核，飞回原位
    const R = L.AI.setup;
    const A0 = ringLeaf();
    const A1 = { ax: R.x + R.w, ay: R.y + R.h / 2, ang: 180, rIn: A0.rIn, len: A0.len, half: A0.half };
    const ctrl = [1215, 430];
    const going = t < o(TL.aiMorphOut[0]);
    const tin = seg(t, o(TL.aiMorphIn[0]), o(TL.aiMorphIn[1]));
    const tout = seg(t, o(TL.aiMorphOut[0]), o(TL.aiMorphOut[1]));
    const f = going ? E.inOutSine(seg(tin, 0, 0.5)) : 1 - E.inOutSine(seg(tout, 0.4, 1));
    const shp = going ? E.outCubic(seg(tin, 0, 0.5)) : 1 - E.outCubic(seg(tout, 0.45, 1));
    // 变形与飞行重叠：先飞到配置栏右端，再向左展开成整条；收回时反向
    const morph = going ? E.inOutSine(seg(tin, 0.3, 1)) : 1 - E.inOutSine(seg(tout, 0.1, 0.85));
    const p = bez2([A0.ax, A0.ay], ctrl, [A1.ax, A1.ay], f);
    const m = leafMix(A0, A1, shp);
    S.spirit = {
      ...m,
      ax: p[0],
      ay: p[1],
      alpha: 1,
      glow: Math.max(S.bladeGlow, 0.5 * Math.sin(Math.PI * f)),
      trail: [],
      flying: f > 0.02 && f < 0.98,
      morph,
    };
  } else if (!docked) {
    // 离开概览期间：拨片飞到顶栏当前页 tab 下方停靠，离开该页时飞回概览交还原飞行
    let A0;
    let A1;
    let ctrl;
    let u;
    let landT;
    let dockIdx;
    if (t < or(0)) {
      A0 = ringLeaf();
      A1 = L.dock[1];
      ctrl = [A0.ax + 90, A1.ay + 30];
      u = E.inOutCubic(seg(t, of(0), of(0.62)));
      landT = of(0.62);
      dockIdx = 1;
    } else if (t < ob(0)) {
      A0 = L.dock[1];
      A1 = L.dock[2];
      ctrl = [A0.ax - 180, A0.ay + 190];
      u = E.inOutCubic(seg(t, or(0), or(0.7)));
      landT = or(0.7);
      dockIdx = 2;
    } else {
      A0 = L.dock[0];
      A1 = ringLeaf();
      ctrl = [A1.ax + 90, A0.ay + 30];
      u = E.inOutCubic(seg(t, ob(0), ob(0.62)));
      landT = ob(0.62);
      dockIdx = -1;
    }
    const pose = (uu) => {
      const p = bez2([A0.ax, A0.ay], ctrl, [A1.ax, A1.ay], uu);
      const m = leafMix(A0, A1, uu);
      const stretch = 1 + (dockIdx === 2 ? 0.85 : 0.32) * Math.sin(Math.PI * uu);
      return { ...m, ax: p[0], ay: p[1], len: m.len * stretch };
    };
    const main = pose(u);
    const trail = [];
    if (u > 0.02 && u < 0.98) {
      for (let q = 1; q <= 5; q++) {
        const uu = u - q * 0.045;
        if (uu <= 0) break;
        trail.push({ ...pose(uu), alpha: 0.3 * (1 - q / 6) * Math.sin(Math.PI * u) });
      }
    }
    // 落位后轻轻点头；页面上用户每点一下，它也跟着应一声
    let nod = 0;
    if (t >= landT) nod += bounce(t, landT, 3, 7);
    if (dockIdx === 1) {
      for (const pt of [TL.searchClick, TL.checkClick, TL.clearClick, TL.detailClick]) nod += 0.6 * bounce(t, o(pt), 3, 8);
    } else if (dockIdx === 2) {
      for (const pt of [TL.restoreClick, TL.dialogOk]) nod += 0.6 * bounce(t, o(pt), 3, 8);
    }
    main.ay += 2.6 * nod;
    main.len += 1.6 * nod;
    S.spirit = {
      ...main,
      alpha: 1,
      glow: 0.55 * Math.sin(Math.PI * u) + 0.25 * Math.min(1, Math.abs(nod) * 2),
      trail,
      flying: u > 0.02 && u < 0.98,
      morph: 0,
    };
  }

  // ---- 旧静态小气泡不再用于重扫：#9 询问/重扫/停止/再扫全部统一走 aiBubble（S.aiBubble），避免两套询问
  S.bubbles = [];

  return S;
}
