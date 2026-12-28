// Static layout for the 1280×800 stage. The ring is the only "window": everything else is
// a satellite tethered to it. Built once with a canvas context (text metrics), then reused.

import { AI_KEY_LEN, AI_MODEL_TEXT, AI_PROVIDERS, FOLDER_TOTAL, NAV, RESCAN_ITEMS, RESCAN_TOTAL } from './data.js';
import { textW } from './kit.js';

export const CX = 640;
export const CY = 408;
/** 圆环的「接缝」角度：Logo 扫圈结束处，也是第一个类别的起点（度，canvas 顺时针） */
export const SEAM = 339.5;

export const RING = { out: 208, in: 126, disc: 116, ghostIn: 233, ghostOut: 241 };
/** 另一块盘停泊的位置（原版 demo 右上角泊位，保留供纯 demo 逐像素对照使用） */
export const PIP = { cx: 1196, cy: 96, s: 0.065 };
/** 左置顶栏模式下的另一块盘芯片（品牌行正下方左对齐：小圆环在左、盘名与容量在右） */
export const TOPBAR_LEFT_PIP = Object.freeze({
  cx: 60,
  cy: 114,
  s: PIP.s,
  align: 'left',
  textX: 84,
  card: Object.freeze({ x: 34, y: 88, w: 186, h: 52 }),
  pivotX: 127,
  pivotY: 114,
});
/** 回收站小圆环（释放后停在右下角） */
export const RECYCLE = { cx: 1078, cy: 628, rIn: 33, rOut: 46 };

export const PANEL_W = 330;
export const AI = {
  setup: { x: 150, y: 678, w: 980, h: 100, r: 18 },
};
export const RESCAN = { x: 56, y: 90, h: 32, line1Y: 140, line2Y: 162 };
/** 左置顶栏模式下「统计不完整」警告行顺延位置（紧跟盘芯片下方，左缘与品牌/盘芯片对齐） */
export const TOPBAR_LEFT_WARN = Object.freeze({ x: 42, line1Y: 164, line2Y: 186 });

/**
 * 6 个候选的标签锚点（标题行顶端）。
 * align = 圆环在标签的哪一侧：left → 标签向右展开；right → 标签向左展开；center → 向两侧展开。
 */
export const ITEM_ANCHOR = [
  { x: 908, y: 452, align: 'left' }, // 0 微信缓存
  { x: 556, y: 654, align: 'center' }, // 1 Temp（底部，贴近它自己的弧）
  { x: 372, y: 500, align: 'right' }, // 2 回收站
  { x: 372, y: 212, align: 'right' }, // 3 旧版安装包
  { x: 908, y: 186, align: 'left' }, // 4 WSL 旧镜像
  { x: 372, y: 356, align: 'right' }, // 5 照片与视频（护住）
];

/** 新页面的版面常量（文件浏览 / 回收记录 共用一套栅格）。 */
export const PAGE = {
  x0: 56,
  x1: 1224,
  titleY: 150,
  subY: 180,
  card: { x: 876, y: 100, w: 348, h: 106 },
  search: { x: 56, y: 214, w: 452, h: 42 },
  chipsX: 528,
  listY: 274,
  headH: 34,
  rowH: 66,
  rowHBig: 84,
  groupH: 36,
  drawer: { x: 806, y: 92, w: 434, h: 676 },
  dialog: { x: 410, y: 268, w: 460, h: 244 },
  note: { x: 56, y: 664, w: 1168, h: 82 },
  col: { check: 86, icon: 124, name: 152, size: 716, tag: 746, state: 930, act: 1200 },
};

export function buildLayout(ctx, W, H, brandName = '大扫货', options = {}) {
  const topbarLeft = Boolean(options && options.topbarLeft);
  const L = { W, H, CX, CY, SEAM, RING, PIP, RECYCLE, PANEL_W, brandName, topbarLeft, itemAnchor: ITEM_ANCHOR, PAGE, AI };

  // ---- pill metrics (fully rounded, never a box)
  const pill = { h: 28, size: 12.5, padX: 12, icon: 15, gap: 7 };
  const w = (s) => textW(ctx, s, pill.size, 600) + pill.padX * 2 + pill.icon;
  pill.wInc = w('纳入清理');
  pill.wDone = w('已纳入');
  pill.wAsk = w('追问 AI');
  pill.wUndo = w('撤回');
  pill.wKeep = w('保留');
  pill.wKept = w('已保留');
  L.pill = pill;

  // ---- expanded panel geometry per item (content is always laid out left → right from x0)
  L.panels = ITEM_ANCHOR.map((a) => {
    const x0 = a.align === 'right' ? a.x - PANEL_W : a.align === 'center' ? a.x - PANEL_W / 2 : a.x;
    return { x0, x1: x0 + PANEL_W, y: a.y, align: a.align };
  });

  // 供纯函数气泡/避障计算实时文字宽度（持有同一 canvas 上下文的字体度量）
  L.measureText = (s, size = 12, weight = 400) => textW(ctx, s, size, weight);

  const rect = (x, y, width) => ({ x, y, w: width, h: pill.h });
  L.pills = L.panels.map((p) => {
    const y0 = p.y + 94; // 依据 1 行
    const y1 = p.y + 111; // 依据 2 行（AI 答复出现后）
    const x0 = p.x0;
    const incX = x0;
    const doneX = x0;
    const askX = incX + pill.wInc + pill.gap;
    const undoX = doneX + pill.wDone + pill.gap;
    const ask2X = undoX + pill.wUndo + pill.gap;
    return {
      inc: rect(incX, y0, pill.wInc),
      ask: rect(askX, y0, pill.wAsk),
      done: rect(doneX, y0, pill.wDone),
      undo: rect(undoX, y0, pill.wUndo),
      ask2: rect(ask2X, y0, pill.wAsk),
      incA: rect(incX, y1, pill.wInc),
      askA: rect(askX, y1, pill.wAsk),
      keep: rect(x0, y0, pill.wKeep),
      kept: rect(x0, y0, pill.wKept),
    };
  });

  // ---- confirm (a pendant pill hanging under the ring) + its "再想想" twin
  const cw = textW(ctx, '确认移入回收站', 14.5, 700) + 22 + 44;
  const bw = 84;
  const group = bw + 12 + cw;
  L.confirmBtn = { x: CX - group / 2 + bw + 12, y: 706, w: cw, h: 44 };
  L.backBtn = { x: CX - group / 2, y: 706, w: bw, h: 44 };

  // ---- 品牌 + 导航 + 盘芯片 + 统计警告行（topbarLeft=true 时整体左置，右上角只留系统窗口控制按钮）
  const brandTextW = textW(ctx, brandName, 16, 700);
  L.brand = {
    cx: 60,
    cy: 58,
    textX: 84,
    textY: 64,
    textW: brandTextW,
    hitRect: { x: 34, y: 34, w: Math.ceil(84 + brandTextW - 34 + 8), h: 46 },
  };

  const navSize = 13;
  const nav = [];
  let navY = 48;
  if (topbarLeft) {
    const dividerX = Math.round(84 + brandTextW + 22);
    L.navDivider = { x: dividerX, y0: 50, y1: 66 };
    navY = 63;
    const navGap = 28;
    let x = dividerX + 22;
    for (let i = 0; i < NAV.length; i++) {
      const tw = textW(ctx, NAV[i], navSize, 600);
      nav.push({ i, label: NAV[i], x, y: navY, w: tw, h: 22 });
      x += tw + navGap;
    }
    L.navHitRect = (n) => ({ x: n.x - 8, y: n.y - 15, w: n.w + 16, h: 28 });
    const lastNav = nav[nav.length - 1];
    const settingsDividerX = Math.round(lastNav.x + lastNav.w + 16);
    L.settingsDivider = { x: settingsDividerX, y0: 50, y1: 66 };
    L.settingsBtn = {
      x: settingsDividerX + 12,
      y: 44.5,
      w: 28,
      h: 28,
      cx: settingsDividerX + 26,
      cy: 58.5,
      r: 14,
    };
    L.pip = {
      cx: TOPBAR_LEFT_PIP.cx,
      cy: TOPBAR_LEFT_PIP.cy,
      s: TOPBAR_LEFT_PIP.s,
      align: TOPBAR_LEFT_PIP.align,
      textX: TOPBAR_LEFT_PIP.textX,
      card: { ...TOPBAR_LEFT_PIP.card },
      pivotX: TOPBAR_LEFT_PIP.pivotX,
      pivotY: TOPBAR_LEFT_PIP.pivotY,
    };
    L.pipRect = { ...TOPBAR_LEFT_PIP.card };
    L.warn = { ...TOPBAR_LEFT_WARN };
  } else {
    L.navDivider = null;
    navY = 48;
    const navGap = 30;
    let x = 1270;
    for (let i = NAV.length - 1; i >= 0; i--) {
      const tw = textW(ctx, NAV[i], navSize, 600);
      nav.unshift({ i, label: NAV[i], x: x - tw, y: navY, w: tw, h: 22 });
      x -= tw + navGap;
    }
    L.navHitRect = (n) => ({ x: n.x - 4, y: n.y - 18, w: n.w + 8, h: n.h + 32 });
    L.settingsDivider = null;
    L.settingsBtn = null;
    L.pip = {
      cx: PIP.cx,
      cy: PIP.cy,
      s: PIP.s,
      align: 'right',
      textX: PIP.cx - 25,
      card: { x: PIP.cx - 144, y: PIP.cy - 26, w: 172, h: 52 },
      pivotX: PIP.cx - 58,
      pivotY: PIP.cy,
    };
    L.pipRect = { x: PIP.cx - 78, y: PIP.cy - 24, w: 118, h: 48 };
    L.warn = { x: RESCAN.x, line1Y: RESCAN.line1Y, line2Y: RESCAN.line2Y };
  }
  L.nav = nav;
  L.navY = navY;
  // 灵体停靠位：悬在当前入口正下方，尖朝上指着它
  L.dock = nav.map((n) => ({ ax: n.x + n.w / 2, ay: navY + 15, ang: 90, rIn: 6, len: 19, half: 17 }));

  // ---- 文件浏览页：每一行的几何（随搜索过滤后的可见行重排）
  const rowRect = (k, h) => ({ x: PAGE.x0, y: PAGE.listY + PAGE.headH + k * h, w: PAGE.x1 - PAGE.x0, h });
  L.fileRow = (k) => rowRect(k, PAGE.rowH);
  L.recycleRow = (k) => rowRect(k, PAGE.rowHBig);

  // ---- 页面上的按钮几何（光标要点的就是它们）
  const card = PAGE.card;
  L.btn = {
    search: { ...PAGE.search },
    searchClear: { x: PAGE.search.x + PAGE.search.w - 34, y: PAGE.search.y + 9, w: 24, h: 24 },
    fileAction: { x: card.x + card.w - 22 - 132, y: card.y + card.h - 22 - 36, w: 132, h: 36 },
    fileSecondary: { x: card.x + card.w - 22 - 132 - 10 - 96, y: card.y + card.h - 22 - 36, w: 96, h: 36 },
    restore: { x: card.x + card.w - 22 - 168, y: card.y + card.h - 22 - 40, w: 168, h: 40 },
    dialogCancel: { x: PAGE.dialog.x + PAGE.dialog.w - 24 - 92 - 12 - 128, y: PAGE.dialog.y + PAGE.dialog.h - 24 - 40, w: 92, h: 40 },
    dialogOk: { x: PAGE.dialog.x + PAGE.dialog.w - 24 - 128, y: PAGE.dialog.y + PAGE.dialog.h - 24 - 40, w: 128, h: 40 },
  };
  // #12 配置栏按实测文字宽度排布：服务商 / 模型 / 密钥 / 测试连接 / 保存 各列互不挤压，标签完整露出
  const cfgChipW = (label) => Math.ceil(textW(ctx, label, 12.5, 600) + 22); // chip padX=11 ×2
  const cfgChipY = 722;
  const provDeep = { x: 310, y: cfgChipY, w: cfgChipW(AI_PROVIDERS[0].label), h: 28 };
  const provGem = { x: provDeep.x + provDeep.w + 8, y: cfgChipY, w: cfgChipW(AI_PROVIDERS[1].label), h: 28 };
  const provCus = { x: provGem.x + provGem.w + 8, y: cfgChipY, w: cfgChipW(AI_PROVIDERS[2].label), h: 28 };
  const cfgProvRight = provCus.x + provCus.w;
  const cfgModelX = cfgProvRight + 20;
  const cfgModelW = Math.max(146, Math.ceil(textW(ctx, AI_MODEL_TEXT, 13.5, 500) + 34));
  const cfgKeyX = cfgModelX + cfgModelW + 22;
  const cfgKeyDotsW = (AI_KEY_LEN - 1) * 8.5 + 4.8 + 32;
  const cfgKeyW = Math.max(166, Math.ceil(cfgKeyDotsW));
  const cfgTestX = cfgKeyX + cfgKeyW + 18;
  const cfgTestW = Math.max(88, Math.ceil(textW(ctx, '测试连接', 13, 600) + 30));
  const cfgSaveX = cfgTestX + cfgTestW + 12;
  const cfgSaveW = Math.max(98, Math.ceil(textW(ctx, '保存并启用', 13, 600) + 30));
  const cfgSaveRight = cfgSaveX + cfgSaveW;
  const cfgCloseCx = Math.min(AI.setup.x + AI.setup.w - 24, cfgSaveRight);
  L.aiSetup = {
    ...AI.setup,
    dividerX: 294,
    labelY: 709,
    provider: { deepseek: provDeep, gemini: provGem, custom: provCus },
    model: { x: cfgModelX, y: 719, w: cfgModelW, h: 34 },
    key: { x: cfgKeyX, y: 719, w: cfgKeyW, h: 34 },
    test: { x: cfgTestX, y: 719, w: cfgTestW, h: 34 },
    save: { x: cfgSaveX, y: 719, w: cfgSaveW, h: 34 },
    close: { x: cfgCloseCx - 10, y: 686, w: 20, h: 20 },
  };

  // #10 会动的操作按钮固定在画面下方胶囊槽位（y706 一带，小而稳）；静止时按钮仍留在气泡里
  const fixedStatusW = Math.max(textW(ctx, '分析中', 12.5, 600), textW(ctx, '重扫中', 12.5, 600));
  const fixedBtnW = Math.max(88, Math.ceil(textW(ctx, '暂停', 13, 600) + 48), Math.ceil(textW(ctx, '停止', 13, 600) + 48));
  const fixedW = Math.ceil(16 + 8 + 10 + fixedStatusW + 18 + fixedBtnW + 10);
  const fixedX = CX - fixedW / 2;
  L.fixedAction = {
    x: fixedX, y: 706, w: fixedW, h: 46, r: 23,
    statusDx: 32, dotX: fixedX + 20,
    btn: { x: fixedX + fixedW - 10 - fixedBtnW, y: 712, w: fixedBtnW, h: 34 },
  };
  // 灵核旁边的对话气泡尺寸与按钮宽度（文本度量在此一次算清，气泡位置由 aiBubble.js 纯函数给出）
  const twOf = (s, size, weight = 400) => textW(ctx, s, size, weight);
  const btnW = {
    go: Math.ceil(twOf('去配置', 12.5, 600) + 28),
    pause: Math.ceil(twOf('暂停', 12.5, 600) + 46),
    resume: Math.ceil(twOf('继续', 12.5, 600) + 48),
    cancel: Math.ceil(twOf('取消', 12.5, 600) + 48),
    retry: Math.ceil(twOf('重试失败项', 12, 600) + 42),
    continue: Math.ceil(twOf('继续未开始项', 12, 600) + 42),
    reidentify: Math.ceil(twOf('重新识别', 12, 600) + 40),
    confirmOk: Math.ceil(twOf('确认分析整个磁盘', 13, 600) + 30),
    stop: Math.ceil(twOf('停止', 12.5, 600) + 56),
  };
  const confRowW = 76 + 10 + btnW.confirmOk;
  const confW = Math.ceil(Math.max(
    twOf('我想分析整个磁盘，可以吗？', 14.5, 700) + 48 + 18,
    twOf('范围锁定：C: 当前文件夹 762 GB · 5 类', 12, 600) + 36,
    twOf('只发脱敏线索 · 不自动勾选 · 结果只是建议', 12, 400) + 36,
    twOf('确认前不建索引，也不发送任何请求', 11.5, 600) + 38 + 18,
    confRowW + 36,
  ));
  const runLineW = Math.max(twOf('第 5 / 5 批 · 缓存与残留', 13, 600), twOf('已识别 888.8 / 762 GB · 100%', 11.5, 500));
  const incRowW = btnW.retry + 8 + btnW.continue + 8 + btnW.reidentify;
  L.aiBub = {
    btnW,
    sizes: {
      unconfigured: { w: Math.ceil(38 + Math.max(twOf('我还没配模型，点我配置', 13.5, 600), twOf('配好我就能帮你看整盘', 11.5, 400)) + 12 + btnW.go + 14), h: 64 },
      ready: { w: Math.ceil(Math.max(twOf('配好啦，点我就开始', 13.5, 600) + 44, twOf('开始 AI 分析', 13, 600) + 76, 196)), h: 88 },
      confirming: { w: confW, h: 158 },
      // #10 移动中按钮固定在底部，气泡只报进度不带按钮
      running: { w: Math.ceil(32 + runLineW + 22), h: 64 },
      paused: { w: Math.ceil(Math.max(32 + twOf('已暂停 · 58% · 不会发布建议', 13, 600) + 18, btnW.resume + btnW.cancel + 58)), h: 98 },
      incomplete: { w: Math.ceil(Math.max(34 + twOf('1 项失败 · 不完整我不发布', 13, 600) + 16, incRowW + 32)), h: 98 },
      retrying: { w: Math.ceil(34 + Math.max(twOf('我去补失败那一项…', 13, 600), twOf('补齐前不发布 · 888.8 / 762 GB', 11.5, 500)) + 18), h: 62 },
      done: { w: Math.ceil(34 + Math.max(twOf('补齐啦，全部看完整了', 13, 600), twOf('正在把建议递给你…', 11.5, 400)) + 18), h: 62 },
      published: { w: Math.ceil(38 + Math.max(twOf('看完了：5项可清，1项要护住', 13.5, 600), twOf('默认 0 项勾选，点扇区听我细说', 11.5, 400)) + 16), h: 64 },
      // #9 重新扫描：停靠询问 / 扫描计数与停止 / 停止后保留旧数据再扫（宽度按最长文案与最大计数预留）
      rescanAsk: { w: Math.ceil(Math.max(twOf('要我再扫一遍吗？', 13.5, 600) + 56, twOf('重新扫描', 13, 600) + 108, 216)), h: 88 },
      rescanRunning: {
        // #10 重扫气泡只显示扇区与已访问计数，停止按钮固定到底部
        w: Math.ceil(32 + Math.max(
          twOf('我在重扫 · 缓存与残留', 13, 600),
          twOf('我在重扫 · 应用与游戏', 13, 600),
          twOf(`已访问 ${String(RESCAN_ITEMS).replace(/\B(?=(\d{3})+(?!\d))/g, ',')} 项`, 12, 600),
        ) + 22),
        h: 64,
      },
      rescanStopped: { w: Math.ceil(Math.max(twOf(`我先停啦，还是上次的 ${FOLDER_TOTAL} GB`, 13, 600) + 36 + 16, 236)), h: 88 },
    },
  };
  // 左上只作扫描状态载体（非常驻「重新扫描」入口，入口统一在拨片旁气泡）：墨色文字 + 白底卡片
  const cardW = (s) => Math.ceil(textW(ctx, s, 12.5, 600) + 56);
  L.rescanCardScan = { x: RESCAN.x, y: RESCAN.y, w: cardW('重扫进行中 · 扫完才知道总量'), h: RESCAN.h };
  L.rescanCardStop = { x: RESCAN.x, y: RESCAN.y, w: cardW('已停止 · 未采用半截结果'), h: RESCAN.h };
  L.rescanCardDone = { x: RESCAN.x, y: RESCAN.y, w: cardW(`扫描完成 · ${RESCAN_TOTAL.toFixed(1)} GB`), h: RESCAN.h };
  L.rescanStopText = '已停止 · 未采用半截结果';
  L.rescanScanText = '重扫进行中 · 扫完才知道总量';
  return L;
}
