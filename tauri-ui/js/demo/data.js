// 大扫货 (DashaoHuo) — product model + demo timeline for the ring-first concept film.
// Everything the film shows is derived from this data, so the ring is always "the truth".
//
// 口径：圆环 = 「当前文件夹」各类别的逻辑构成（不是整块磁盘的已用 / 剩余）。
// 环心只报当前文件夹的总量与分类，清理后空出来的槽位写「已释放」。

export const DISK = {
  key: 'C',
  letter: 'C:',
  name: '系统盘',
  model: 'NVMe SSD',
};

export const OTHER_DISK = {
  key: 'D',
  letter: 'D:',
  name: '数据盘',
  model: 'SATA HDD',
};

/** C: 当前文件夹的类别构成。`drill` 标记可下钻的那一类。合计 = FOLDER_TOTAL。 */
export const CATS_C = [
  { id: 'cache', name: '缓存与残留', gb: 145.0, color: '#8d867a', drill: true },
  { id: 'app', name: '应用与游戏', gb: 253.9, color: '#1f1e1d' },
  { id: 'sys', name: '系统', gb: 95.4, color: '#3b3936' },
  { id: 'data', name: '个人数据', gb: 214.4, color: '#5d5952' },
  { id: 'other', name: '其他', gb: 53.3, color: '#b4aea2', labelAt: 334 },
];

/** D: 当前文件夹的类别构成。合计 = FOLDER_D_TOTAL。 */
export const CATS_D = [
  { id: 'game', name: '游戏与素材库', gb: 412, color: '#1f1e1d' },
  { id: 'video', name: '视频工程', gb: 268, color: '#3b3936' },
  { id: 'backup', name: '项目备份', gb: 196, color: '#5d5952' },
  { id: 'sync', name: '同步盘', gb: 148, color: '#8d867a' },
  { id: 'misc', name: '其他', gb: 100, color: '#b4aea2' },
];

export const FOLDER_TOTAL = Math.round(CATS_C.reduce((s, c) => s + c.gb, 0) * 10) / 10; // 762
export const FOLDER_D_TOTAL = Math.round(CATS_D.reduce((s, c) => s + c.gb, 0) * 10) / 10; // 1124

export const VERDICTS = {
  clean: { label: '建议清理', color: '#c2400a', bg: '#fdeee3', rim: '#f25408' },
  verify: { label: '按需核对', color: '#9a6409', bg: '#fbefd6', rim: '#d9952b' },
  protect: { label: '个人数据保护', color: '#a83248', bg: '#fbe3e7', rim: '#d4546a' },
};

/**
 * AI 逐项看过的 6 项。默认 0 项预勾选 —— 纳入 / 保留 / 撤回全部由用户亲手点。
 * 下钻后的圆环顺序即数组前 5 项（合计 145 GB）；第 6 项在「个人数据」弧上，默认护住。
 */
export const CANDIDATES = [
  {
    id: 'wcache',
    name: '微信缓存（图片 / 视频）',
    short: '微信缓存',
    path: 'C:\\Users\\<账户>\\Documents\\WeChat Files\\Cache',
    gb: 38.7,
    verdict: 'clean',
    evidence: '依据：均为已看过媒体的缓存副本 · 清理后可重新下载',
    icon: 'bubble',
  },
  {
    id: 'temp',
    name: 'Temp 临时文件',
    short: 'Temp 临时文件',
    path: 'C:\\Users\\<账户>\\AppData\\Local\\Temp',
    gb: 24.6,
    verdict: 'clean',
    evidence: '依据：90 天未访问 · 无任何进程占用',
    icon: 'clock',
  },
  {
    id: 'bin',
    name: '回收站',
    short: '回收站',
    path: 'C:\\$Recycle.Bin',
    gb: 12.6,
    verdict: 'clean',
    evidence: '依据：已删除超过 120 天 · 无还原记录',
    icon: 'bin',
  },
  {
    id: 'setup',
    name: '旧版安装包',
    short: '旧版安装包',
    path: 'C:\\Users\\<账户>\\Downloads',
    gb: 27.3,
    verdict: 'verify',
    evidence: '依据：3 个安装包 · 其中 2 个与已安装版本重复',
    answer: ['AI 答复：2 个重复安装包可清理（21.8 GB），', '1 个显卡驱动离线包建议保留'],
    icon: 'box',
  },
  {
    id: 'wsl',
    name: 'WSL / Docker 旧镜像',
    short: 'WSL 旧镜像',
    path: 'C:\\Users\\<账户>\\AppData\\Local\\Docker\\wsl\\data',
    gb: 41.8,
    verdict: 'verify',
    evidence: '依据：2 个镜像 8 个月未启动 · 仍被 1 个项目引用',
    icon: 'layers',
  },
  {
    id: 'photo',
    name: '照片与视频',
    short: '照片与视频',
    path: 'C:\\Users\\<账户>\\Pictures',
    gb: 48.6,
    verdict: 'protect',
    evidence: '依据：唯一副本 · 无云端备份 · 默认保护，不建议清理',
    icon: 'image',
  },
];

/** 下钻后圆环上的 5 段（合计 145 GB） */
export const DRILL_ITEMS = [0, 1, 2, 3, 4];
export const DRILL_TOTAL = DRILL_ITEMS.reduce((s, i) => s + CANDIDATES[i].gb, 0);

/** 最终被用户亲手纳入清理的 4 项（可还原） */
export const SELECTED = [0, 1, 2, 3];
export const FREED = SELECTED.reduce((s, i) => s + CANDIDATES[i].gb, 0); // 103.2 GB

/** 清理后「缓存与残留」只剩 WSL 旧镜像；文件夹总量 762 → 658.8 GB。 */
export const FOLDER_AFTER = FOLDER_TOTAL - FREED;

/** 右上角三个入口（空间概览 = 本页）。 */
export const NAV = ['空间概览', '文件浏览', '回收记录'];
export const AI_PROVIDERS = [
  { id: 'deepseek', label: 'DeepSeek', model: 'deepseek-chat' },
  { id: 'gemini', label: 'Gemini', model: 'gemini-2.5-pro' },
  { id: 'custom', label: '自定义' },
];
export const AI_MODEL_TEXT = 'deepseek-chat';
export const AI_KEY_LEN = 16;

/**
 * 文件浏览页的行：同一套示例数据，按「还在文件夹里 / 已移入回收站」分组，组内按大小降序。
 * 演示里被搜索、被手动勾选、被点开详情的是 WSL 旧镜像（cand 4）。
 */
export const FILE_ROWS = [
  { cand: 5, state: 'folder' },
  { cand: 4, state: 'folder' },
  { cand: 0, state: 'recycled' },
  { cand: 3, state: 'recycled' },
  { cand: 1, state: 'recycled' },
  { cand: 2, state: 'recycled' },
];
export const SEARCH_QUERY = '镜像';
export const DEMO_CHECK = 4; // 演示里用户手动勾选的那一行
export const DEMO_DETAIL = 4; // 演示里点开详情的那一行

/** 回收记录页的行：4 项被移入回收站的文件，随时可还原。 */
export const RECYCLE_ROWS = SELECTED.map((i) => ({ cand: i }));

/**
 * 演示时间轴：单位秒，起点为 Logo 扫圈完成（t0）之后。
 * 场景会把 t0 加回去，所以 Studio 里把扫圈调长只会整体顺延。
 */
export const TL = {
  // ---- 概览：唤醒 → 悬停 → 切盘 → 下钻
  wake: [0.0, 1.0], // 100% → 圆环舒展成「身体」
  labelsIn: 0.62,
  cursorIn: 1.45,
  hoverA: 2.05, // 悬停「应用与游戏」
  hoverB: 3.05, // 悬停「个人数据」
  clickD: 4.65, // 切盘 → D:
  swap: 0.72,
  clickC: 5.9, // 回到 C:
  // ---- 灵核（橙色拨片）第一次开口：未配置 → 主动提醒
  aiNudge: 6.7, // 灵核醒来，冒出「还没配置模型」气泡
  aiHover: 7.6,
  aiClick1: 8.0,
  aiMorphIn: [8.0, 8.75], // 灵核离开圆环 → 变形为模型设置条
  aiSetupIn: [8.45, 8.85],
  aiProvider: 8.95,
  aiModelClick: 9.4,
  aiModelType: 9.5,
  aiModelStep: 0.03,
  aiKeyClick: 10.15,
  aiKeyType: 10.25,
  aiKeyStep: 0.03,
  aiTestClick: 11.05,
  aiTestDone: 11.6,
  aiSaveClick: 12.15,
  aiMorphOut: [12.15, 12.85], // 配置栏收回成灵核 → 飞回圆环原位
  aiSetupOut: [12.15, 12.32],
  aiReady: 12.85, // 回到原位 → 冒出「开始 AI 分析」气泡
  aiClick2: 13.6,
  aiConfirmIn: [13.6, 13.95],
  aiConfirmClick: 14.95,
  aiConfirmOut: [14.95, 15.25],
  aiStart: 15.0,
  batch1: [15.5, 16.4],
  batch2: [16.4, 17.2],
  batch3a: [17.2, 17.65],
  aiPauseClick: 17.65,
  aiResumeClick: 19.2,
  batch3b: [19.2, 19.55],
  batch4: [19.55, 20.35],
  aiFail: 20.35,
  batch5: [20.35, 21.05],
  aiStall: 21.05,
  aiRetryClick: 22.2,
  aiRetryFill: [22.48, 22.7],
  aiRetryBack: [22.7, 23.0],
  aiDone: 23.0,
  aiPublish: 23.25,
  clickDrill: 24.2,
  drill: [24.32, 25.0],
  present: [26.3, 27.1, 27.9, 28.7, 30.9],
  include: [26.9, 27.7, 28.5],
  include3a: 29.2,
  undo: 29.7,
  ask: 30.0,
  answer: [30.1, 30.5],
  include3b: 30.65,
  keep: 31.5,
  confirmIn: 31.75,
  confirmClick: 32.9,
  release: 32.95,
  sweep: [32.98, 34.0],
  reform: [34.0, 34.6],
  relax: 34.55,
  // ---- 页面跳转：文件浏览
  hoverC: 35.4,
  navHover: 36.85,
  clickFiles: 37.35,
  toFiles: [37.35, 38.8],
  filesLand: 38.8,
  searchClick: 39.55,
  typeStart: 39.75,
  typeStep: 0.28,
  checkClick: 41.15,
  clearClick: 42.25,
  detailClick: 43.45,
  drawer: [43.45, 43.95],
  // ---- 页面跳转：回收记录
  clickRecycle: 46.45,
  toRecycle: [46.45, 47.85],
  recLand: 47.85,
  // #14 还原闭环整体后移：给拨片逐项讲「能否回原位置」与还原后带下一步留足时间；闭环内部相对间隔不变
  restoreClick: 50.8,
  dialog: [50.9, 51.3],
  dialogOk: 52.55,
  restored: 52.65,
  // ---- 领飞回概览收尾（#14 起整体顺延 2.2s，重扫段内部相对节奏逐帧不变）
  clickOverview: 55.65,
  toOverview: [55.65, 56.82], // 概览落定、拨片停靠回环右上
  // ---- 重新扫描（片尾 #9）：停靠位拨片旁冒气泡询问 → 点气泡「重新扫描」→ 拨片绕环全彩重扫
  // 不再飞到左上角：唯一入口是拨片旁气泡；扫描与 AI 分析段同语言（拨片扫扇区 + 余光 + 扇区高亮 + 跟随气泡计数/停止）
  rescanAskBubble: 56.88, // 停靠位旁冒出「要我再扫一遍吗？」+「重新扫描」气泡
  rescanHover: 57.65, // 光标落进气泡「重新扫描」按钮悬停
  rescanClick1: 58.15, // 第一次点气泡里的「重新扫描」
  scan1: [58.23, 60.85], // 第一次重扫（中途被停止，不采用半截结果）
  scanStopClick: 60.85, // 点底部固定「停止」按钮
  scanStop: [60.85, 61.65], // 拨片停扫并沿右侧外轨滑回停靠位
  scanStoppedHold: [61.65, 63.05],
  rescanClick2: 63.05, // 第二次点停靠位旁气泡里的「重新扫描」
  scan2: [63.13, 67.25], // 第二次完整重扫（拨片整圈扫完 5 类扇区）
  scanDone: 67.25,
  scanSwap: [67.25, 67.95],
  scanDoneHold: [67.95, 71.0],
  end: 74.04, // t0=2.16 时总长 76.2s
};

export const RESCAN_C = [
  { id: 'cache', name: '缓存与残留', gb: 138.2, color: '#8d867a', drill: true },
  { id: 'app', name: '应用与游戏', gb: 253.9, color: '#1f1e1d' },
  { id: 'sys', name: '系统', gb: 95.4, color: '#3b3936' },
  { id: 'data', name: '个人数据', gb: 214.4, color: '#5d5952' },
  { id: 'other', name: '其他', gb: 53.3, color: '#b4aea2', labelAt: 334 },
];
export const RESCAN_TOTAL = Math.round(RESCAN_C.reduce((s, c) => s + c.gb, 0) * 10) / 10;
export const RESCAN_ITEMS = 2846318;
export const RESCAN_SKIPPED = 1204;

/** 顶部一句话：sys = 系统字幕，ai = AI 第一人称 */
export const VOICES = [
  { t: 0.35, ai: false, s: '当前文件夹 · C: 系统盘 · 762 GB' },
  { t: 1.05, ai: false, s: '762 GB 都去哪了？一眼看穿' },
  { t: 2.05, ai: false, s: '鼠标悬停，扇区自己浮起来' },
  { t: 4.65, ai: false, s: '切到 D: 数据盘' },
  { t: 5.9, ai: false, s: '回到 C: 系统盘' },
  { t: 6.7, ai: true, s: '' },
  { t: 7.6, ai: false, s: '' },
  { t: 8.35, ai: false, s: '' },
  { t: 11.05, ai: false, s: '' },
  { t: 11.6, ai: false, s: '' },
  { t: 12.2, ai: true, s: '' },
  { t: 12.85, ai: true, s: '' },
  { t: 13.6, ai: false, s: '' },
  { t: 15.0, ai: true, s: '' },
  { t: 17.65, ai: false, s: '' },
  { t: 19.2, ai: false, s: '' },
  { t: 21.05, ai: false, s: '' },
  { t: 22.2, ai: false, s: '' },
  { t: 23.25, ai: true, s: '' },
  { t: 24.2, ai: false, s: '下钻 · 缓存与残留 145 GB' },
  { t: 25.02, ai: false, s: '5 项待定 · 默认 0 项预选' },
  { t: 26.3, ai: true, s: '先看这个：微信缓存 38.7 GB。' },
  { t: 27.1, ai: true, s: '这个也是，Temp 24.6 GB。' },
  { t: 27.9, ai: true, s: '回收站，12.6 GB。' },
  { t: 28.7, ai: true, s: '这个我拿不准，你定。' },
  { t: 29.7, ai: true, s: '好，撤回。' },
  { t: 30.0, ai: true, s: '我再查一下……' },
  { t: 30.3, ai: true, s: '2 个重复可清，1 个驱动包要留。' },
  { t: 30.9, ai: true, s: '你的照片，我建议护住。' },
  { t: 31.75, ai: true, s: '确认后移入回收站，随时能还原。' },
  { t: 32.95, ai: true, s: '走，103.2 GB。' },
  { t: 34.55, ai: true, s: '当前文件夹清爽了。' },
  { t: 35.4, ai: false, s: '清理之后再悬停，扇区照样浮起' },
  { t: 36.85, ai: false, s: '去「文件浏览」看看' },
  { t: 38.8, ai: false, s: '文件浏览 · 当前文件夹 658.8 GB' },
  { t: 39.75, ai: false, s: '搜索「镜像」→ 只剩 1 项' },
  { t: 41.15, ai: false, s: '手动勾选 · 默认 0 项预选' },
  { t: 43.45, ai: false, s: '点开详情' },
  { t: 46.45, ai: false, s: '去「回收记录」' },
  { t: 47.85, ai: false, s: '回收记录 · 4 项 · 103.2 GB' },
  { t: 50.8, ai: false, s: '还原到原位置 → 二次确认' },
  { t: 52.65, ai: true, s: '已还原，4 项回到原位置。' },
  { t: 55.65, ai: false, s: '回到空间概览' },
  { t: 56.82, ai: true, s: '要我再扫一遍吗？' },
  { t: 58.18, ai: false, s: '重扫开始 · 拨片逐类扫过扇区，已访问项数实时递增' },
  { t: 60.35, ai: false, s: '随时可以点下方的「停止」' },
  { t: 61.4, ai: false, s: '已停止 · 保留上次完整数据 762 GB，未采用半截结果' },
  { t: 63.05, ai: false, s: '再点气泡里的「重新扫描」，完整扫一遍' },
  { t: 64.5, ai: false, s: '第二次重扫 · 环保持原色与扇区高亮，扫完才换总量' },
  { t: 67.3, ai: false, s: '扫描完成 · 环数据更新为 755.2 GB' },
  { t: 68.2, ai: false, s: '统计不完整 · 1,204 项读不到，数字可能偏小' },
  { t: 69.7, ai: false, s: '6 条建议基于上次扫描 · 需重新核对' },
  { t: 71.5, ai: true, s: '想清理，随时找我。' },
];
