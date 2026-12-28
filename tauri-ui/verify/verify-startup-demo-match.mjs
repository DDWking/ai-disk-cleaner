// 启动动画重做专项验收（全部在 headless Chrome 中以模拟 window.__TAURI__ IPC 驱动真实 dist/ 前端，非提权真实扫描）：
// 1) 四个扫圈刻度（25/50/75/100%）与原 demo 原版 scene.js / computeSplashFrame 同刻度帧逐像素对比 + Logo 几何/颜色/位置数值对比，
//    另对比 morph open=0 交接起点帧与原 demo t=t0 帧；对比图与分帧存 tauri-ui/verify/。
// 2) 虚拟时钟时序断言：
//    - mock complete 在 50ms 到达：动画段总时长 ≥1.0s（且在 1.0~1.3s），morph 起点 sweep 已满圈（progress=1、turnDeg=360、arc=1、100%），
//      morph 首帧 open=0 且 Logo 满圈几何与扫圈连续（logoScale→S.rOut/84 零跳变），虚拟时间与角度单调不回退、速率连续无突跳；
//    - 确定性 MFT：中心 % 与真实 mftDone/mftTotal 比例一致（延迟旧样本不回退）、100% MFT 未 complete 不提前 morph、complete 后先满圈再 morph；
//    - 无总量：扫圈以 demo 名义节奏运转，满圈后拨片匀速绕行、Logo 保持完整不回退、下方只报已访问数且无假百分比；
//      在无人区（新一圈中途）收到 complete 时沿正向平滑补完当圈（≤约一个名义 sweep 时长）再 morph，速率渐变无瞬跳；
//    - 停止/错误出口不变（停止→首页已停止态+重新扫描气泡；错误→可重试气泡），收尾/补完/morph 阶段不再响应 stop；
//    - morph 1.10s 同几何交接全程不闪 762 示例数，完成首页 fixture 精确数字保留。
import http from 'node:http';
import { spawn } from 'node:child_process';
import { createReadStream, readFileSync, statSync, writeFileSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, extname, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';

const verifyDir = fileURLToPath(new URL('.', import.meta.url));
const uiRoot = fileURLToPath(new URL('..', import.meta.url));
const distRoot = join(uiRoot, 'dist');
const goldRoot = 'D:\\dashaohuo-motion-lab\\minimax-astra-fusion';
const chromeExe = 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';
const realDrives = JSON.parse(readFileSync(join(verifyDir, 'drives-real.json'), 'utf8'));

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.png': 'image/png',
};

function serveFile(res, full) {
  const st = statSync(full, { throwIfNoEntry: false });
  if (!st || !st.isFile()) {
    res.writeHead(404).end('Not Found');
    return;
  }
  res.writeHead(200, {
    'Content-Type': MIME[extname(full).toLowerCase()] || 'application/octet-stream',
    'Cache-Control': 'no-store',
  });
  createReadStream(full).pipe(res);
}

const server = http.createServer((req, res) => {
  const url = new URL(req.url || '/', 'http://127.0.0.1');
  let pathname = decodeURIComponent(url.pathname);
  if (pathname === '/__goldtest.html') {
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    res.end('<!doctype html><html><body style="margin:0"></body></html>');
    return;
  }
  if (pathname.startsWith('/gold/')) {
    const full = normalize(join(goldRoot, pathname.slice('/gold/'.length)));
    if (!full.startsWith(goldRoot)) return res.writeHead(403).end();
    return serveFile(res, full);
  }
  if (pathname.endsWith('/')) pathname += 'index.html';
  const full = normalize(join(distRoot, pathname));
  if (!full.startsWith(distRoot)) return res.writeHead(403).end();
  serveFile(res, full);
});

await new Promise((r) => server.listen(0, '127.0.0.1', r));
const baseUrl = `http://127.0.0.1:${server.address().port}`;
const profileDir = mkdtempSync(join(tmpdir(), 'startup-demo-match-chrome-'));

const chrome = spawn(
  chromeExe,
  [
    '--headless=new',
    '--no-first-run',
    '--no-default-browser-check',
    '--disable-extensions',
    '--disable-background-networking',
    '--no-sandbox',
    '--disable-accelerated-2d-canvas',
    '--force-device-scale-factor=1',
    '--remote-debugging-port=0',
    '--window-size=1280,800',
    `--user-data-dir=${profileDir}`,
    'about:blank',
  ],
  { stdio: ['ignore', 'ignore', 'pipe'] },
);

const wsUrl = await new Promise((resolveWs, rejectWs) => {
  let buf = '';
  const timer = setTimeout(() => rejectWs(new Error('chrome DevTools ws timeout')), 20000);
  chrome.stderr.on('data', (chunk) => {
    buf += chunk.toString('utf8');
    const m = buf.match(/DevTools listening on (ws:\/\/[^\s]+)/);
    if (m) {
      clearTimeout(timer);
      resolveWs(m[1]);
    }
  });
});
const devtoolsPort = new URL(wsUrl).port;

let pageTarget = null;
for (let i = 0; i < 50; i++) {
  const list = await fetch(`http://127.0.0.1:${devtoolsPort}/json/list`).then((r) => r.json());
  pageTarget = list.find((t) => t.type === 'page');
  if (pageTarget) break;
  await new Promise((r) => setTimeout(r, 100));
}

const ws = new WebSocket(pageTarget.webSocketDebuggerUrl);
await new Promise((res, rej) => {
  ws.onopen = res;
  ws.onerror = rej;
});

let seq = 0;
const pending = new Map();
const exceptions = [];
ws.onmessage = (ev) => {
  const msg = JSON.parse(typeof ev.data === 'string' ? ev.data : Buffer.from(ev.data).toString('utf8'));
  if (msg.id && pending.has(msg.id)) {
    const p = pending.get(msg.id);
    pending.delete(msg.id);
    if (msg.error) p.reject(new Error(JSON.stringify(msg.error)));
    else p.resolve(msg.result);
  } else if (msg.method === 'Runtime.exceptionThrown') {
    exceptions.push(JSON.stringify(msg.params.exceptionDetails).slice(0, 400));
  }
};
const send = (method, params = {}) =>
  new Promise((resolveMsg, rejectMsg) => {
    const id = ++seq;
    pending.set(id, { resolve: resolveMsg, reject: rejectMsg });
    ws.send(JSON.stringify({ id, method, params }));
  });
const evaluate = async (expression) => {
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error('evaluate exception: ' + JSON.stringify(r.exceptionDetails).slice(0, 1000));
  return r.result.value;
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (cond, msg) => {
  if (!cond) throw new Error('ASSERT FAILED: ' + msg);
};

async function navigateAndReady(url, needsApp = true) {
  await send('Page.navigate', { url });
  if (needsApp) {
    for (let i = 0; i < 100; i++) {
      if (await evaluate(`location.href === ${JSON.stringify(url)} && typeof window.__dashao !== 'undefined'`)) break;
      await sleep(50);
    }
    await evaluate(
      'window.__dashao.ready.then(() => document.fonts ? document.fonts.ready : true).then(() => new Promise(r => setTimeout(r, 80))).then(() => true)',
    );
  } else {
    await evaluate('(document.fonts ? document.fonts.ready : Promise.resolve()).then(() => new Promise(r => setTimeout(r, 80))).then(() => true)');
  }
}

function saveDataUrlPng(name, dataUrl) {
  const b64 = dataUrl.split(',')[1];
  writeFileSync(join(verifyDir, name), Buffer.from(b64, 'base64'));
  return `verify/${name}`;
}

const report = {
  mode: 'mock IPC in headless Chrome against dist/ (non-elevated, simulated scan events)',
  constants: null,
  assertions: [],
  ticks: [],
  morphOpen0: null,
  timing: {},
  screenshots: [],
};
function pass(name, detail = '') {
  report.assertions.push({ name, ok: true, detail });
  console.log('PASS:', name, typeof detail === 'string' ? detail : JSON.stringify(detail));
}
function shot(name) {
  return saveDataUrlPng(name, null) || name;
}
async function saveStageShot(name, withBadge = true) {
  const dataUrl = await evaluate(`(() => {
    const c = document.getElementById('stage');
    if (!${withBadge ? 'true' : 'false'}) return c.toDataURL('image/png');
    const out = document.createElement('canvas');
    out.width = c.width; out.height = c.height;
    const octx = out.getContext('2d');
    octx.drawImage(c, 0, 0);
    octx.save();
    octx.setTransform(1, 0, 0, 1, 0, 0);
    octx.fillStyle = '#fffdf9';
    octx.strokeStyle = '#827b6d';
    octx.lineWidth = 1;
    octx.fillRect(8, 8, 196, 20);
    octx.strokeRect(8.5, 8.5, 196, 20);
    octx.fillStyle = '#5d5952';
    octx.font = '600 11px system-ui, sans-serif';
    octx.textBaseline = 'middle';
    octx.fillText('MOCK IPC · SIMULATED SCAN', 14, 18);
    octx.restore();
    return out.toDataURL('image/png');
  })()`);
  const p = saveDataUrlPng(name, dataUrl);
  report.screenshots.push(p);
  void shot;
  return p;
}

const fixture = {
  totalBytes: 640684032,
  visited: 15,
  source: '目录扫描',
  sourceKind: 'Directory',
  elapsedMs: 6120,
  categories: Object.entries({
    cache: 84934656,
    app: 230686720,
    sys: 0,
    data: 167776256,
    other: 157286400,
  }).map(([id, bytes]) => ({ id, bytes })),
};

try {
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });

  await send('Page.addScriptToEvaluateOnNewDocument', {
    source: `(() => {
      if (!new URLSearchParams(location.search).has('startupTest')) return;
      window.requestAnimationFrame = () => 1; // 手动 tickManual 推进时钟，保证确定性
      const listeners = new Map();
      let scanSeq = 0;
      const test = new URLSearchParams(location.search).get('startupTest');
      window.__scanCalls = [];
      window.__mockTauriEmit = (evName, payload) => {
        const list = listeners.get(evName) || [];
        for (const fn of list) fn({ payload });
      };
      window.__TAURI__ = {
        core: {
          invoke: (cmd, args) => {
            window.__scanCalls.push(cmd);
            if (cmd === 'list_drives') return Promise.resolve(${JSON.stringify(realDrives)});
            if (cmd === 'start_scan') {
              scanSeq += 1;
              if (test === 'reject') return Promise.reject(new Error('启动失败'));
              return Promise.resolve({ scanId: scanSeq, root: (args && args.path) || 'C:\\\\' });
            }
            if (cmd === 'stop_scan') return Promise.resolve(true);
            return Promise.reject(new Error('unexpected cmd ' + cmd));
          },
        },
        event: {
          listen: (evName, cb) => {
            if (!listeners.has(evName)) listeners.set(evName, []);
            listeners.get(evName).push(cb);
            return Promise.resolve(() => {});
          },
        },
        window: {
          getCurrentWindow: () => ({
            minimize: () => Promise.resolve(),
            toggleMaximize: () => Promise.resolve(),
            isMaximized: () => Promise.resolve(false),
            close: () => Promise.resolve(),
            startDragging: () => Promise.resolve(),
          }),
        },
      };
    })();`,
  });

  const boot = async (name) => {
    await navigateAndReady(`${baseUrl}/?startupTest=${name}&scale=1&dpr=1`);
    const calls = await evaluate('window.__scanCalls');
    assert(calls.filter((x) => x === 'start_scan').length === 1, `startup must call start_scan once, got ${JSON.stringify(calls)}`);
    return evaluate('window.__dashao.getState()');
  };
  const tick = (dt) => evaluate(`window.__dashao.tickManual(${dt})`);
  const emit = (event, payload) =>
    evaluate(`(() => {
      window.__mockTauriEmit(${JSON.stringify(event)}, ${JSON.stringify({ scanId: 1, ...payload })});
      return window.__dashao.getState();
    })()`);

  // =========================================================================
  // 1) 四个扫圈刻度（25/50/75/100%）与原 demo 同刻度帧逐像素 + 几何/颜色对比
  // =========================================================================
  // 同源挂载 /gold/：在原 Tauri 页面内直接实例化原版 demo scene.js 作金标准对照（不因跳转丢失句柄）
  const goldSetupExpr = `(async () => {
    if (!window.__goldHandle) {
      const [{ default: createGoldScene }, { LOGO_GEOMETRY, paintLogoSplash, computeSplashFrame }, docMod, { STARTUP_MOTION }, { paintBackdrop }] = await Promise.all([
        import('/gold/src/scene.js'),
        import('/gold/src/logoSplash.js'),
        import('/gold/document.json', { with: { type: 'json' } }),
        import('/js/flow.js'),
        import('/gold/src/ui.js'),
      ]);
      const values = docMod.default.values;
      const host2 = document.createElement('div');
      document.body.appendChild(host2);
      const h2 = createGoldScene({ root: host2, width: 1280, height: 800, pixelRatio: 1 });
      const gc = host2.querySelector('canvas');
      host2.remove();
      // 纯 Logo 金标准画布：完全用原 demo logoSplash.js + ui.js paintBackdrop 绘制（不经 scene.js 的 t>=t0 概览底层）
      const pureLogoC = document.createElement('canvas');
      pureLogoC.width = 1280; pureLogoC.height = 800;
      window.__pureLogoHandle = {
        canvas: pureLogoC,
        draw(t) {
          const ctx = pureLogoC.getContext('2d');
          ctx.save();
          ctx.setTransform(1, 0, 0, 1, 0, 0);
          ctx.clearRect(0, 0, 1280, 800);
          paintBackdrop(ctx, 1280, 800, values.backdrop);
          const frame = computeSplashFrame(t, values);
          paintLogoSplash(ctx, 1280 / 2, 800 / 2, frame, values.logoScale, 1);
          ctx.restore();
        },
      };
      window.__goldHandle = h2;
      window.__goldCanvas = gc;
      window.__goldValues = values;
      window.__goldLogoGeo = LOGO_GEOMETRY;
      window.__goldMotion = STARTUP_MOTION;
    }
    const rc = document.createElement('canvas');
    rc.width = 1280; rc.height = 800;
    const rctx = rc.getContext('2d', { willReadFrequently: true });
    window.__readCpu = (src) => {
      rctx.setTransform(1, 0, 0, 1, 0, 0);
      rctx.globalAlpha = 1;
      rctx.clearRect(0, 0, 1280, 800);
      rctx.drawImage(src, 0, 0, 1280, 800);
      return new Uint8ClampedArray(rctx.getImageData(0, 0, 1280, 800).data);
    };
    const values = window.__goldValues;
    const times = [0.25, 0.5, 0.75, 1.0].map(u => values.initialHold + u * values.sweepDuration);
    window.__tickTimes = times;
    return { values, times, t0: values.initialHold + values.sweepDuration, motion: window.__goldMotion, logoGeo: window.__goldLogoGeo };
  })()`;

  // 用无总量扫描（indeterminate nominal clockRate=1）把 Tauri 推到精确虚拟时间 vt = initialHold + u*sweepDuration
  await boot('ticks');
  const tickSetup = await evaluate(goldSetupExpr);
  report.constants = tickSetup.motion;
  assert(Math.abs(tickSetup.motion.initialHold - tickSetup.values.initialHold) < 1e-12 &&
    Math.abs(tickSetup.motion.sweepDuration - tickSetup.values.sweepDuration) < 1e-12 &&
    Math.abs(tickSetup.motion.sweepGamma - tickSetup.values.sweepGamma) < 1e-12 &&
    Math.abs(tickSetup.motion.logoScale - tickSetup.values.logoScale) < 1e-12,
    'startup curve constants must equal demo document.json values');
  const tickLabels = ['25', '50', '75', '100'];
  for (let i = 0; i < 4; i++) {
    const vtTarget = tickSetup.times[i];
    const curAge = await evaluate('window.__dashao.getState().startup.age');
    await tick(vtTarget - curAge);
    const snap = await evaluate('window.__dashao.getState()');
    assert(Math.abs(snap.startup.vt - vtTarget) < 1e-9, `vt must land on exact tick virtual time: ${snap.startup.vt} vs ${vtTarget}`);
    assert(snap.stage === 'splash', 'tick must still be in splash stage');
    report.screenshots.push(await saveStageShot(`tick-${tickLabels[i]}pct-tauri.png`, false));

    const cmp = await evaluate(`(async () => {
      const t = window.__tickTimes[${i}];
      const values = ${JSON.stringify(tickSetup.values)};
      // 原 demo 同刻度 Logo 帧：paintLogoSplash + computeSplashFrame（demo Logo 本身，去除 scene.js 在 t>=t0 的概览底层/导航 chrome 干扰）
      window.__pureLogoHandle.draw(t);
      const goldC = window.__pureLogoHandle.canvas;
      const tauriC = document.getElementById('stage');
      const read = window.__readCpu;
      const dG = read(goldC), dT = read(tauriC);
      // 同时记录 demo scene.js 完整帧（t>=t0 时含概览底层与右上导航/PIP）作为参考
      window.__goldHandle.prepareFrame(t, values);
      const dScene = read(window.__goldCanvas);

      // 区域定义：Logo 外接盒（bladeOuter*1.25 = 126.6px + 余量 → 半径 150px）；下方字幕文案替换区（demo paintSplashCaption 文本带）
      const cx = 640, cy = 400;
      const logoBox = { x0: cx - 150, y0: cy - 150, x1: cx + 150, y1: cy + 150 };
      const captionBox = { x0: 400, y0: 545, x1: 880, y1: 610 };
      const inBox = (x, y, b) => x >= b.x0 && x <= b.x1 && y >= b.y0 && y <= b.y1;
      let diffAll = 0, diffOutsideCaption = 0, diffLogoBox = 0, maxDeltaAll = 0, maxDeltaLogo = 0;
      for (let y = 0; y < 800; y++) {
        for (let x = 0; x < 1280; x++) {
          const k = (y * 1280 + x) * 4;
          const dr = Math.abs(dG[k] - dT[k]), dg = Math.abs(dG[k+1] - dT[k+1]), db = Math.abs(dG[k+2] - dT[k+2]);
          const m = Math.max(dr, dg, db);
          if (m > 0) {
            diffAll++;
            if (m > maxDeltaAll) maxDeltaAll = m;
            if (!inBox(x, y, captionBox)) diffOutsideCaption++;
            if (inBox(x, y, logoBox)) { diffLogoBox++; if (m > maxDeltaLogo) maxDeltaLogo = m; }
          }
        }
      }
      // Logo 颜色掩码几何/位置测量：橙色叶片与深色环体
      function measureLogo(d) {
        let oN = 0, oX = 0, oY = 0, oMinX = 1e9, oMinY = 1e9, oMaxX = -1, oMaxY = -1;
        let kN = 0, kX = 0, kY = 0;
        for (let y = cy - 150; y <= cy + 150; y++) {
          for (let x = cx - 150; x <= cx + 150; x++) {
            const k = (y * 1280 + x) * 4;
            const r = d[k], g = d[k+1], b = d[k+2];
            if (r > 200 && g > 50 && g < 130 && b < 50) { // orange blade #f25408
              oN++; oX += x; oY += y;
              if (x < oMinX) oMinX = x; if (x > oMaxX) oMaxX = x;
              if (y < oMinY) oMinY = y; if (y > oMaxY) oMaxY = y;
            } else if (r < 50 && g < 50 && b < 50) { // ring black #181817
              kN++; kX += x; kY += y;
            }
          }
        }
        return {
          orangeCount: oN, orangeCx: oN ? oX / oN : null, orangeCy: oN ? oY / oN : null,
          orangeBox: [oMinX, oMinY, oMaxX, oMaxY],
          blackCount: kN, blackCx: kN ? kX / kN : null, blackCy: kN ? kY / kN : null,
        };
      }
      const mg = measureLogo(dG), mt = measureLogo(dT);
      const geomDelta = {
        orangeCountDiff: mt.orangeCount - mg.orangeCount,
        orangeCenterShiftPx: mg.orangeCx === null ? null : Math.hypot(mt.orangeCx - mg.orangeCx, mt.orangeCy - mg.orangeCy),
        orangeBoxMaxDiffPx: Math.max(...mg.orangeBox.map((v, idx) => Math.abs(mt.orangeBox[idx] - v))),
        blackCountDiff: mt.blackCount - mg.blackCount,
        blackCenterShiftPx: Math.hypot(mt.blackCx - mg.blackCx, mt.blackCy - mg.blackCy),
      };

      // 生成三联对比图（左：原 demo 金标准；中：Tauri mock；右：像素差异高亮）
      const out = document.createElement('canvas');
      out.width = 1280 * 3; out.height = 800;
      const octx = out.getContext('2d');
      octx.drawImage(goldC, 0, 0);
      octx.drawImage(tauriC, 1280, 0);
      const diffImg = octx.createImageData(1280, 800);
      for (let k = 0; k < dG.length; k += 4) {
        const dr = Math.abs(dG[k] - dT[k]), dg = Math.abs(dG[k+1] - dT[k+1]), db = Math.abs(dG[k+2] - dT[k+2]);
        const m = Math.max(dr, dg, db);
        diffImg.data[k] = m > 0 ? 255 : 245;
        diffImg.data[k+1] = m > 0 ? Math.max(0, 200 - m) : 245;
        diffImg.data[k+2] = m > 0 ? 0 : 245;
        diffImg.data[k+3] = 255;
      }
      octx.putImageData(diffImg, 2560, 0);
      octx.font = '700 22px system-ui, sans-serif';
      octx.fillStyle = '#181817';
      octx.fillText('ORIGINAL DEMO Logo (paintLogoSplash t=' + t.toFixed(2) + ')', 20, 40);
      octx.fillText('TAURI (mock IPC, vt=' + t.toFixed(2) + ')', 1300, 40);
      octx.fillText('DIFF HEATMAP (bright = diff)', 2580, 40);
      // scene.js 完整帧的参考差异（含 t>=t0 时 demo 自带右上导航/PIP/概览底层）
      let sceneDiffOutsideCaption = 0, sceneDiffAll = 0;
      for (let y = 0; y < 800; y++) for (let x = 0; x < 1280; x++) {
        const k = (y * 1280 + x) * 4;
        const m = Math.max(Math.abs(dScene[k] - dT[k]), Math.abs(dScene[k+1] - dT[k+1]), Math.abs(dScene[k+2] - dT[k+2]));
        if (m > 0) { sceneDiffAll++; if (!inBox(x, y, captionBox)) sceneDiffOutsideCaption++; }
      }
      return { diffAll, diffOutsideCaption, diffLogoBox, maxDeltaAll, maxDeltaLogo, geomDelta, sceneDiffAll, sceneDiffOutsideCaption, compareDataUrl: out.toDataURL('image/png'), goldDataUrl: goldC.toDataURL('image/png') };
    })()`);
    const comparePath = saveDataUrlPng(`tick-${tickLabels[i]}pct-compare.png`, cmp.compareDataUrl);
    const goldPath = saveDataUrlPng(`tick-${tickLabels[i]}pct-gold.png`, cmp.goldDataUrl);
    report.screenshots.push(comparePath, goldPath);
    delete cmp.compareDataUrl;
    delete cmp.goldDataUrl;
    report.ticks.push({ tickPercent: Number(tickLabels[i]), vt: vtTarget, ...cmp });
    console.log(`tick ${tickLabels[i]}%:`, JSON.stringify(cmp));
  }

  // 前三个刻度在扫圈曲线内部（t < t0），Logo 区域应逐像素 0 差异（几何/颜色/位置差异为 0）
  for (const tk of report.ticks.slice(0, 3)) {
    assert(tk.diffLogoBox === 0 && tk.diffOutsideCaption === 0 && tk.maxDeltaLogo === 0,
      `tick ${tk.tickPercent}% logo/outside-caption pixels must be identical to demo: ${JSON.stringify(tk)}`);
    assert(tk.geomDelta.orangeCountDiff === 0 && tk.geomDelta.blackCountDiff === 0 &&
      tk.geomDelta.orangeCenterShiftPx === 0 && tk.geomDelta.blackCenterShiftPx === 0 &&
      tk.geomDelta.orangeBoxMaxDiffPx === 0, `tick ${tk.tickPercent}% geometry deltas must be 0`);
  }
  pass('扫圈 25/50/75% 刻度 Logo 区域与原 demo 逐像素 diff = 0（几何/颜色/位置差异全为 0，差异仅限下方真实文案区）',
    report.ticks.slice(0, 3).map((t) => ({ tick: t.tickPercent, diffLogoBox: t.diffLogoBox, diffOutsideCaption: t.diffOutsideCaption })));

  // 额外对比：morph open=0 交接帧 vs demo t=t0 帧（同一几何交接起点）
  await boot('morph0cmp');
  await evaluate(goldSetupExpr);
  await tick(0.05);
  await emit('scan-complete', fixture);
  let guard0 = 0;
  while ((await evaluate('window.__dashao.getState().stage')) !== 'morph' && guard0++ < 200) {
    await tick(1 / 60);
  }
  const m0Snap = await evaluate('window.__dashao.getState()');
  assert(m0Snap.stage === 'morph' && m0Snap.startup.open === 0, 'morph first frame open=0');
  const m0Cmp = await evaluate(`(async () => {
    const t0 = ${tickSetup.t0};
    const values = ${JSON.stringify(tickSetup.values)};
    window.__goldHandle.prepareFrame(t0, values);
    const goldC = window.__goldCanvas, tauriC = document.getElementById('stage');
    const read = window.__readCpu;
    const dG = read(goldC), dT = read(tauriC);
    const captionBox = { x0: 400, y0: 545, x1: 880, y1: 610 };
    const logoBox = { x0: 640 - 150, y0: 400 - 150, x1: 640 + 150, y1: 400 + 150 };
    const inBox = (x, y, b) => x >= b.x0 && x <= b.x1 && y >= b.y0 && y <= b.y1;
    let diffAll = 0, diffOutsideCaption = 0, diffLogoBox = 0, maxDeltaLogo = 0;
    const out = document.createElement('canvas'); out.width = 1280 * 3; out.height = 800;
    const octx = out.getContext('2d');
    octx.drawImage(goldC, 0, 0); octx.drawImage(tauriC, 1280, 0);
    const diffImg = octx.createImageData(1280, 800);
    for (let y = 0; y < 800; y++) for (let x = 0; x < 1280; x++) {
      const k = (y * 1280 + x) * 4;
      const m = Math.max(Math.abs(dG[k]-dT[k]), Math.abs(dG[k+1]-dT[k+1]), Math.abs(dG[k+2]-dT[k+2]));
      if (m > 0) {
        diffAll++;
        if (!inBox(x, y, captionBox)) diffOutsideCaption++;
        if (inBox(x, y, logoBox)) { diffLogoBox++; if (m > maxDeltaLogo) maxDeltaLogo = m; }
      }
      diffImg.data[k] = m > 0 ? 255 : 245; diffImg.data[k+1] = m > 0 ? 210 : 245; diffImg.data[k+2] = m > 0 ? 0 : 245; diffImg.data[k+3] = 255;
    }
    octx.putImageData(diffImg, 2560, 0);
    octx.font = '700 22px system-ui, sans-serif'; octx.fillStyle = '#181817';
    octx.fillText('ORIGINAL DEMO t=t0=' + t0, 20, 40);
    octx.fillText('TAURI MORPH open=0 (full sweep start)', 1300, 40);
    octx.fillText('DIFF HEATMAP', 2580, 40);
    window.__pureLogoHandle.draw(t0);
    const dPure = read(window.__pureLogoHandle.canvas);
    let vsPureLogoDiffBox = 0, vsPureLogoMaxDelta = 0, vsPureLogoDiffOutsideCaption = 0;
    let pureMinX = 1e9, pureMinY = 1e9, pureMaxX = -1, pureMaxY = -1;
    const pureSamples = [];
    for (let y = 0; y < 800; y++) for (let x = 0; x < 1280; x++) {
      const k = (y * 1280 + x) * 4;
      const m = Math.max(Math.abs(dPure[k]-dT[k]), Math.abs(dPure[k+1]-dT[k+1]), Math.abs(dPure[k+2]-dT[k+2]));
      if (m > 0) {
        if (inBox(x, y, logoBox)) {
          vsPureLogoDiffBox++;
          if (m > vsPureLogoMaxDelta) vsPureLogoMaxDelta = m;
          if (x < pureMinX) pureMinX = x; if (x > pureMaxX) pureMaxX = x;
          if (y < pureMinY) pureMinY = y; if (y > pureMaxY) pureMaxY = y;
          if (pureSamples.length < 8) pureSamples.push({ x, y, g: [dPure[k], dPure[k+1], dPure[k+2]], t: [dT[k], dT[k+1], dT[k+2]] });
        }
        if (!inBox(x, y, captionBox)) vsPureLogoDiffOutsideCaption++;
      }
    }
    return { diffAll, diffOutsideCaption, diffLogoBox, maxDeltaLogo, vsPureLogoDiffBox, vsPureLogoMaxDelta, vsPureLogoDiffOutsideCaption, pureBox: [pureMinX, pureMinY, pureMaxX, pureMaxY], pureSamples, dataUrl: out.toDataURL('image/png') };
  })()`);
  report.screenshots.push(saveDataUrlPng('morph-open0-compare.png', m0Cmp.dataUrl));
  delete m0Cmp.dataUrl;
  report.morphOpen0 = { ...m0Cmp, radius: m0Snap.startup.radius, cx: m0Snap.startup.cx, cy: m0Snap.startup.cy, arc: m0Snap.startup.arc };
  console.log('morph open=0 vs gold t0:', JSON.stringify(report.morphOpen0));
  const t100 = report.ticks[3];
  assert(t100.diffLogoBox === 0 && t100.diffOutsideCaption === 0 && t100.maxDeltaLogo === 0,
    `100% tick Logo must be pixel-identical to demo Logo splash frame: ${JSON.stringify(t100)}`);
  assert(t100.geomDelta.orangeCountDiff === 0 && t100.geomDelta.blackCountDiff === 0 &&
    t100.geomDelta.orangeCenterShiftPx === 0 && t100.geomDelta.blackCenterShiftPx === 0 &&
    t100.geomDelta.orangeBoxMaxDiffPx === 0, `100% tick geometry deltas must all be 0: ${JSON.stringify(t100.geomDelta)}`);
  pass('四个扫圈刻度（25/50/75/100%）Logo 与原 demo paintLogoSplash 同刻度帧逐像素 diff = 0、几何差异 = 0', {
    ticks: report.ticks.map((t) => ({ tick: t.tickPercent, diffLogoBox: t.diffLogoBox, diffOutsideCaption: t.diffOutsideCaption, sceneRefDiffOutsideCaption: t.sceneDiffOutsideCaption })),
  });
  pass('morph open=0 交接对比完成（记录精确像素差与几何差异数值）', {
    tick100: { diffAll: t100.diffAll, diffOutsideCaption: t100.diffOutsideCaption, diffLogoBox: t100.diffLogoBox, geomDelta: t100.geomDelta },
    morphOpen0: report.morphOpen0,
  });

  // =========================================================================
  // 2) 快照/秒回完整播放：mock complete 在 50ms 到达
  // =========================================================================
  await boot('snapshot50');
  await tick(0.05);
  const preComplete = await evaluate('window.__dashao.getState()');
  const atComplete = await emit('scan-complete', { ...fixture, source: '快照复用', sourceKind: 'Snapshot', elapsedMs: 8 });
  assert(atComplete.stage === 'splash' && atComplete.startup.terminal === 'complete' && !atComplete.stopBarVisible,
    'complete enters sweep catch-up, hides stop immediately');
  assert(atComplete.startup.vt === preComplete.startup.vt && atComplete.startup.arc === preComplete.startup.arc &&
    JSON.stringify(atComplete.startup.blade) === JSON.stringify(preComplete.startup.blade) &&
    atComplete.startup.percent === preComplete.startup.percent,
    'complete event itself must not jump vt/arc/blade/percent');

  // 收尾/补完阶段 stop 不再响应（HTML 按钮已隐藏 + Escape 不触发 stop_scan）
  await evaluate(`document.getElementById('btn-scan-stop').click(); window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));`);
  assert(!(await evaluate(`window.__scanCalls.includes('stop_scan')`)), 'stop_scan must not be invoked during catch-up');

  const snapTrack = [];
  let prev = atComplete.startup;
  let midCatchupShot = false;
  let morphSnap = null;
  let maxFrameRateDelta = 0, maxRateDeriv = 0, maxFrameTurnDelta = 0, minDvt = 0, minDturn = 0, minDarc = 0;
  for (let i = 0; i < 300; i++) {
    const f = await tick(1 / 60);
    if (f.stage === 'morph') { morphSnap = f; break; }
    const s = f.startup;
    const dRate = Math.abs(s.clockRate - prev.clockRate);
    maxFrameRateDelta = Math.max(maxFrameRateDelta, dRate);
    maxRateDeriv = Math.max(maxRateDeriv, dRate / (1 / 60));
    const prevMid = (prev.blade[0] + prev.blade[1]) * 0.5;
    const curMid = (s.blade[0] + s.blade[1]) * 0.5;
    maxFrameTurnDelta = Math.max(maxFrameTurnDelta, Math.abs(curMid - prevMid));
    minDvt = Math.min(minDvt, s.vt - prev.vt);
    minDarc = Math.min(minDarc, s.arc - prev.arc);
    if (!midCatchupShot && s.age >= 0.55) { midCatchupShot = true; report.screenshots.push(await saveStageShot('snapshot-catchup-mid-sweep.png', true)); }
    snapTrack.push({ age: s.age, vt: s.vt, rate: s.clockRate, arc: s.arc, percent: s.percent, mid: curMid });
    prev = s;
  }
  const visibleTextHas762 = (f) => {
    const strings = [];
    for (const c of f.center || []) strings.push(c.A, c.B, c.U, c.C, c.D);
    if (f.bubble) {
      for (const l of f.bubble.lines || []) strings.push(l);
      for (const b of f.bubble.buttons || []) strings.push(b.label);
    }
    for (const a of f.arcs || []) strings.push(a.val);
    return strings.some((s) => typeof s === 'string' && s.includes('762'));
  };
  assert(morphSnap !== null, 'snapshot catch-up must reach morph');
  const animDuration = morphSnap.startup.openAt;
  assert(animDuration >= 1.0 - 1e-9, `animation segment total duration must be >= 1.0s, got ${animDuration}`);
  assert(animDuration >= 1.0 && animDuration <= 1.3, `snapshot animation segment duration must be in [1.0, 1.3]s, got ${animDuration}`);
  assert(morphSnap.startup.arc === 1 && morphSnap.startup.percent === 100 && morphSnap.startup.vt >= 2.16 - 1e-9,
    `morph start must have full sweep completed: arc=${morphSnap.startup.arc} percent=${morphSnap.startup.percent} vt=${morphSnap.startup.vt}`);
  assert(morphSnap.startup.open === 0, 'morph first frame open=0');
  assert(Math.abs(morphSnap.startup.cx - 640) < 1e-9 && Math.abs(morphSnap.startup.cy - 400) < 1e-9 && Math.abs(morphSnap.startup.radius - 105) < 1e-9,
    `morph start logo geometry must equal full sweep logo (640,400) r=105: ${morphSnap.startup.cx},${morphSnap.startup.cy},${morphSnap.startup.radius}`);
  assert(minDvt >= -1e-12 && minDarc >= -1e-9, 'vt and arc must be monotonic non-decreasing');
  assert(maxFrameRateDelta < 0.25 && maxFrameTurnDelta < 16,
    `speed must be smooth without jumps: maxFrameRateDelta=${maxFrameRateDelta}, maxFrameTurnDelta=${maxFrameTurnDelta}`);

  report.screenshots.push(await saveStageShot('snapshot-catchup-last-sweep.png', true));
  // morph 过程：验证时长 1.10s、不闪 762、无 stop
  let morphMidShotSaved = false;
  let morphTickCount = 0;
  for (let i = 0; i < 200; i++) {
    const f = await tick(1 / 60);
    morphTickCount += 1;
    if (f.stage === 'morph') {
      assert(!visibleTextHas762(f), `morph leaked 762 text at age=${f.startup?.age}: center=${JSON.stringify(f.center)} lines=${JSON.stringify(f.bubble?.lines)}`);
      assert(!f.stopBarVisible, 'stop bar must stay hidden during morph');
      if (!morphMidShotSaved && f.startup.open >= 0.45) {
        report.screenshots.push(await saveStageShot('snapshot-morph-mid.png', true));
        morphMidShotSaved = true;
      }
    } else if (f.stage === 'home') {
      break;
    }
  }
  const morphDurationMeasured = morphTickCount / 60;
  const homeSnap = await evaluate('window.__dashao.getState()');
  assert(homeSnap.stage === 'home' && homeSnap.scan.status === 'complete' && !homeSnap.startup, 'morph must end at home');
  assert(morphDurationMeasured >= 1.1 - 1e-6 && morphDurationMeasured <= 1.1 + 1 / 60 + 1e-6,
    `morph duration must be 1.10s (+ up to one 1/60 frame quantization), measured ${morphDurationMeasured}`);
  assert(homeSnap.center[0].B !== '762' && homeSnap.arcs.reduce((s, a) => s + a.bytes, 0) === fixture.totalBytes &&
    homeSnap.bubble && homeSnap.bubble.kind === 'scanComplete',
  'home must show exact real fixture and scanComplete bubble');
  report.screenshots.push(await saveStageShot('snapshot-home.png', true));
  report.timing.snapshot50 = {
    completeAtAge: 0.05,
    animationSegmentDuration: animDuration,
    minAnimDurationConstant: report.constants.minAnimDuration,
    morphNominalDuration: 1.1,
    morphDurationMeasured,
    morphStart: { vt: morphSnap.startup.vt, arc: morphSnap.startup.arc, percent: morphSnap.startup.percent, radius: morphSnap.startup.radius, cx: morphSnap.startup.cx, cy: morphSnap.startup.cy, open: morphSnap.startup.open },
    smoothness: { maxFrameRateDelta, maxRateDerivPerSec: maxRateDeriv, maxFrameBladeAngleDeltaDeg: maxFrameTurnDelta, minDvt, minDarc },
    homeCenter: homeSnap.center[0],
  };
  pass('快照秒回（mock complete@50ms）完整播放：动画段 ≥1.0s（约1.15s）且满圈后才 morph，速率连续无突跳', report.timing.snapshot50);

  // 快照 50ms 在抖动帧间隔（8~33ms 伪随机）下仍 ≥1.0s 且落在 1.0~1.3s、速度平滑
  await boot('snapshotJitter');
  let accAge = 0;
  for (const d of [0.02, 0.03]) { await tick(d); accAge += d; } // 到 0.05s
  await emit('scan-complete', { ...fixture, source: '快照复用' });
  let jPrev = (await evaluate('window.__dashao.getState()')).startup;
  let jMaxRateDelta = 0, jMinDvt = 0, jMorph = null;
  for (let i = 0; i < 500; i++) {
    const dt = 0.008 + 0.025 * Math.abs(Math.sin(i * 78.233 + 0.37));
    const f = await tick(dt);
    if (f.stage === 'morph') { jMorph = f; break; }
    jMaxRateDelta = Math.max(jMaxRateDelta, Math.abs(f.startup.clockRate - jPrev.clockRate) / (dt / (1 / 60))); // 归一到 60fps 等效单帧变化
    jMinDvt = Math.min(jMinDvt, f.startup.vt - jPrev.vt);
    jPrev = f.startup;
  }
  assert(jMorph && jMorph.startup.openAt >= 1.0 - 1e-9 && jMorph.startup.openAt <= 1.3 && jMorph.startup.arc === 1 &&
    jMinDvt >= -1e-12 && jMaxRateDelta < 0.45,
    `jittered snapshot 50ms failed: morphAt=${jMorph?.startup.openAt} minDvt=${jMinDvt} maxNormRateDelta=${jMaxRateDelta}`);
  report.timing.snapshot50Jitter = { morphAtAge: jMorph.startup.openAt, arc: jMorph.startup.arc, normalizedMaxFrameRateDelta: jMaxRateDelta, minDvt: jMinDvt };
  pass('快照秒回在抖动帧间隔（8~33ms）下仍完整播放 1.0~1.3s 且速度平滑', report.timing.snapshot50Jitter);

  // 无总量目录列举中途切到 MFT 低比例：vt 绝不回退、无速度突跳
  await boot('listingToMft');
  await emit('scan-progress', { visited: 500, mftDone: 0, mftTotal: 0 });
  await tick(1.0);
  const preMftSwitch = await evaluate('window.__dashao.getState()');
  await emit('scan-progress', { mftDone: 1, mftTotal: 100, phase: 'mft' });
  let prevVtSw = preMftSwitch.startup.vt, minVtSw = 0, maxRateDeltaSw = 0, prevRateSw = preMftSwitch.startup.clockRate;
  for (let i = 0; i < 60; i++) {
    const f = await tick(1 / 60);
    minVtSw = Math.min(minVtSw, f.startup.vt - prevVtSw);
    maxRateDeltaSw = Math.max(maxRateDeltaSw, Math.abs(f.startup.clockRate - prevRateSw));
    prevVtSw = f.startup.vt; prevRateSw = f.startup.clockRate;
  }
  const swEnd = await evaluate('window.__dashao.getState()');
  assert(minVtSw >= -1e-12 && swEnd.startup.percent === 1 && maxRateDeltaSw < 0.5,
    `listing→MFT transition must never rewind vt and must settle at real percent 1%: minDvt=${minVtSw} pct=${swEnd.startup.percent}`);
  pass('无总量列举→低 MFT 比例切换：虚拟时间不回退、中心 % 收敛真实 1%', { preVt: preMftSwitch.startup.vt, endVt: swEnd.startup.vt, percent: swEnd.startup.percent, maxFrameRateDelta: maxRateDeltaSw });

  // =========================================================================
  // 3) 确定性 MFT 比例 → demo γ 扫圈 & 中心 % 一致；100% 未 complete 不 morph；短完成补圈
  // =========================================================================
  await boot('mft');
  const mftSamples = [];
  for (const done of [2, 13, 13]) {
    const f = await emit('scan-progress', { phase: 'mft', mftDone: done, mftTotal: 20, visited: done });
    await tick(0.35); // 让虚拟时钟平滑跟上目标比例
    const s = await evaluate('window.__dashao.getState()');
    assert(s.startup.percent === done * 5 && s.startup.badgeAlpha > 0.99,
      `center percent must equal real MFT ratio percent (${done}/20 -> ${done * 5}%), got ${s.startup.percent}`);
    // 套 demo γ 曲线：vt 收敛于 initialHold + ratio*sweepDuration
    const expectedVt = 0.16 + (done / 20) * 2.0;
    assert(Math.abs(s.startup.vt - expectedVt) < 0.01, `vt should approach demo curve input for ratio ${done / 20}: vt=${s.startup.vt} expected≈${expectedVt}`);
    mftSamples.push({ done, total: 20, percent: s.startup.percent, vt: s.startup.vt, arc: s.startup.arc, bladeMid: (s.startup.blade[0] + s.startup.blade[1]) / 2 });
  }
  report.screenshots.push(await saveStageShot('mft-65pct-demo-curve.png', true));
  const stale = await emit('scan-progress', { mftDone: 10, mftTotal: 20 });
  assert(stale.startup.percent === 65 && stale.startup.vt >= mftSamples.at(-1).vt - 1e-9, 'delayed MFT sample must not rewind percent or vt');
  await emit('scan-progress', { mftDone: 20, mftTotal: 20, visited: 20 });
  await tick(5.0);
  const mftFullWait = await evaluate('window.__dashao.getState()');
  assert(mftFullWait.stage === 'splash' && mftFullWait.stopBarVisible, '100% MFT must await scan-complete');
  report.screenshots.push(await saveStageShot('mft-100pct-await-complete.png', true));
  const atMftComplete = await emit('scan-complete', fixture);
  let mftMorph = atMftComplete.stage === 'morph' ? atMftComplete : null;
  let prevM = atMftComplete.startup || mftFullWait.startup;
  for (let i = 0; !mftMorph && i < 400; i++) {
    const f = await tick(1 / 60);
    if (f.stage === 'morph') { mftMorph = f; break; }
    assert(f.startup.vt >= prevM.vt - 1e-12 && f.startup.percent >= prevM.percent, 'MFT catch-up vt and percent monotonic');
    prevM = f.startup;
  }
  assert(mftMorph && mftMorph.startup.arc === 1 && mftMorph.startup.percent === 100 && mftMorph.startup.open === 0,
    'MFT complete catch-up must reach full circle before morph');
  report.timing.mftDeterminate = { samples: mftSamples, morphAtAge: mftMorph.startup.openAt, morphArc: mftMorph.startup.arc };
  pass('确定性 MFT：中心 % 与记录比例一致、γ 曲线映射、延迟样本不回退、100% 等 complete、满圈后 morph', report.timing.mftDeterminate);

  // MFT 15% 早完成：中心 % 从 15% 单调升至 100%，总动画段 ≥1.0s
  await boot('mftEarly');
  await emit('scan-progress', { mftDone: 3, mftTotal: 20, visited: 3 });
  await tick(0.3);
  await emit('scan-complete', { ...fixture, source: '快照复用' });
  let minPctSeen = 100, prevPct = 15, earlyMorph = null;
  for (let i = 0; i < 400; i++) {
    const f = await tick(1 / 60);
    if (f.stage === 'morph') { earlyMorph = f; break; }
    minPctSeen = Math.min(minPctSeen, f.startup.percent);
    assert(f.startup.percent >= prevPct, 'center percent must not regress during catch-up');
    prevPct = f.startup.percent;
  }
  assert(minPctSeen >= 15 && earlyMorph && earlyMorph.startup.openAt >= 1.0 - 1e-9 && earlyMorph.startup.arc === 1,
    `MFT 15% early complete must play full curve >=1.0s without % dip: minPct=${minPctSeen} morphAt=${earlyMorph?.startup.openAt}`);
  pass('MFT 15% 早完成：中心 % 不回退，整段曲线 ≥1.0s 播满后 morph', { minPctSeen, morphAtAge: earlyMorph.startup.openAt });

  // =========================================================================
  // 4) 无总量扫描：名义节奏、满圈后匀速绕行、Logo 不回退、下方仅已访问数；无人区 complete 平滑补当圈
  // =========================================================================
  await boot('indet');
  await emit('scan-progress', { visited: 1234, phase: 'measuring' });
  // 运行至满圈后的新一圈中途（无人区）
  let tNow = 0;
  for (let i = 0; i < 240; i++) { await tick(1 / 60); tNow += 1 / 60; } // 4.0s：首圈 t0=2.16s 后已进入第 2 圈绕行
  const orbitSnap = await evaluate('window.__dashao.getState()');
  assert(orbitSnap.stage === 'splash' && orbitSnap.startup.indeterminate, 'indeterminate must still be in splash');
  assert(orbitSnap.startup.vt > 2.16, 'virtual clock advanced beyond first full sweep');
  assert(orbitSnap.startup.arc === 1, 'Logo ring must stay complete (progress=1) during orbit');
  assert(orbitSnap.startup.badgeAlpha < 0.01, 'center badge must be hidden during indeterminate orbit (no fake 100%)');
  assert(!orbitSnap.startup.caption.line1.includes('%') && !orbitSnap.startup.caption.line2.includes('%') &&
    orbitSnap.startup.caption.line2 === '已访问 1,234 项',
    `indeterminate caption must report visited count only without %: ${JSON.stringify(orbitSnap.startup.caption)}`);

  // 测量绕行角速度（匀速 ≈ 180°/s，clockRate=1 稳态）
  const midBefore = (orbitSnap.startup.blade[0] + orbitSnap.startup.blade[1]) * 0.5;
  let prevOrbitMid = midBefore, orbitStepRates = [];
  for (let i = 0; i < 60; i++) {
    const f = await tick(1 / 60);
    const m = (f.startup.blade[0] + f.startup.blade[1]) * 0.5;
    orbitStepRates.push((m - prevOrbitMid) * 60);
    prevOrbitMid = m;
  }
  const orbitAvgDegPerSec = prevOrbitMid - midBefore; // 60 帧（1 秒）内的总转角即为 °/s
  assert(Math.abs(orbitAvgDegPerSec - 180) < 3, `orbit blade must rotate uniformly near 180°/s, got ${orbitAvgDegPerSec}`);
  assert(orbitStepRates.every((r) => r > 170 && r < 190), 'orbit per-frame angular speed must be uniform');
  report.screenshots.push(await saveStageShot('orbit-indeterminate-waiting.png', true));

  // 再前进到明确的「无人区」（非整圈边界，frac 远离 0/360）
  for (let i = 0; i < 25; i++) await tick(1 / 60);
  const preLap = await evaluate('window.__dashao.getState()');
  const preMid = (preLap.startup.blade[0] + preLap.startup.blade[1]) * 0.5;
  const preHeadDeg = preLap.startup.headDeg;
  const fracInLap = ((preHeadDeg % 360) + 360) % 360;
  assert(fracInLap > 10 && fracInLap < 350, `pre-complete blade should be in no-man's-land (not near lap boundary), frac=${fracInLap}`);

  const atLapComplete = await emit('scan-complete', fixture);
  assert(atLapComplete.startup.arc === 1 &&
    (atLapComplete.startup.blade[0] === preLap.startup.blade[0]) &&
    JSON.stringify(atLapComplete.startup.blade) === JSON.stringify(preLap.startup.blade),
    'complete during orbit must not snap blade or ring');

  // 追踪补完当圈：headDeg（单调正向）与 blade 角度平滑，补完时长 ≤ 一个名义 sweep 时长 + 帧容差
  let prevHead = preHeadDeg, minDHead = 0, maxFrameOmegaDelta = 0, maxFrameBladeStepDeg = 0, prevOmega = preLap.startup.orbitOmega;
  let lapMorph = null, lapPrevMid = preMid;
  for (let i = 0; i < 300; i++) {
    const f = await tick(1 / 60);
    if (f.stage === 'morph') { lapMorph = f; break; }
    const s = f.startup;
    assert(s.arc === 1, 'ring must stay complete throughout lap catch-up');
    minDHead = Math.min(minDHead, s.headDeg - prevHead);
    maxFrameOmegaDelta = Math.max(maxFrameOmegaDelta, Math.abs(s.orbitOmega - prevOmega));
    const curMid = (s.blade[0] + s.blade[1]) * 0.5;
    maxFrameBladeStepDeg = Math.max(maxFrameBladeStepDeg, Math.abs(curMid - lapPrevMid));
    prevHead = s.headDeg; prevOmega = s.orbitOmega; lapPrevMid = curMid;
  }
  const lapCatchupDuration = lapMorph.startup.openAt - preLap.startup.age;
  assert(lapMorph !== null && lapCatchupDuration <= report.constants.sweepDuration + 1 / 60 + 1e-6,
    `lap catch-up must complete within ~one nominal sweepDuration, got ${lapCatchupDuration}`);
  assert(minDHead >= -1e-9, 'blade head angle must advance forward (never backward) during lap catch-up');
  assert(maxFrameOmegaDelta < 12 && maxFrameBladeStepDeg < 8,
    `lap catch-up speed must interpolate smoothly without spikes: maxFrameOmegaDelta=${maxFrameOmegaDelta}, maxFrameBladeStepDeg=${maxFrameBladeStepDeg}`);
  assert(lapMorph.startup.open === 0 && lapMorph.startup.arc === 1,
    'morph after lap catch-up must start at full circle open=0');
  const lapHeadMod360 = ((lapMorph.startup.headDeg % 360) + 360) % 360;
  assert(Math.min(lapHeadMod360, 360 - lapHeadMod360) < 1e-6, `blade must be back at exact lap boundary at morph start, mod360=${lapHeadMod360}`);

  report.timing.indeterminateOrbitAndLap = {
    orbitStart: { vt: orbitSnap.startup.vt, arc: orbitSnap.startup.arc, badgeAlpha: orbitSnap.startup.badgeAlpha, captionLine2: orbitSnap.startup.caption.line2 },
    orbitUniformSpeedDegPerSec: orbitAvgDegPerSec,
    preComplete: { age: preLap.startup.age, headDeg: preHeadDeg, fracInLapDeg: fracInLap },
    lapCatchupDuration,
    smoothness: { minDHead, maxFrameOmegaDelta, maxFrameBladeStepDeg },
    morphStart: { age: lapMorph.startup.openAt, headDegMod360: lapHeadMod360, arc: lapMorph.startup.arc, percent: lapMorph.startup.percent, open: lapMorph.startup.open },
  };
  pass('无总量扫描：名义节奏满圈→匀速绕行且 Logo 完整无假百分比→无人区 complete 平滑正向补完当圈（≤名义 sweep 时长）再 morph',
    report.timing.indeterminateOrbitAndLap);

  // 首页落点（fixture 精确数字）
  for (let i = 0; i < 80; i++) {
    const f = await tick(1 / 60);
    if (f.stage === 'home') break;
  }
  const lapHome = await evaluate('window.__dashao.getState()');
  assert(lapHome.stage === 'home' && lapHome.arcs.reduce((s, a) => s + a.bytes, 0) === fixture.totalBytes, 'lap morph must land on exact fixture home');

  // =========================================================================
  // 5) 停止 / 错误出口不变、重扫、reject
  // =========================================================================
  await boot('stopExit');
  await emit('scan-progress', { phase: 'mft', mftDone: 7, mftTotal: 20, visited: 7 });
  await tick(0.4);
  const preStop = await evaluate('window.__dashao.getState()');
  await evaluate(`document.getElementById('btn-scan-stop').click()`);
  assert(await evaluate(`window.__scanCalls.includes('stop_scan')`), 'splash stop button must invoke stop_scan IPC');
  const cancelState = await emit('scan-cancelled', { visited: 7 });
  assert(cancelState.stage === 'morph' && cancelState.startup.open === 0 && !cancelState.stopBarVisible,
    'cancelled during splash must enter morph immediately with stop bar hidden');
  assert(cancelState.startup.arc < 0.7, `cancelled must not fill arc to fake completion, arc=${cancelState.startup.arc}`);
  let stopHome = null;
  for (let i = 0; i < 90; i++) {
    const f = await tick(1 / 60);
    if (f.stage === 'home') { stopHome = f; break; }
  }
  assert(stopHome && stopHome.scan.status === 'stopped' && stopHome.bubble?.kind === 'rescanStopped' &&
    stopHome.bubble.buttons.some((b) => b.key === 'rescan'),
    'stop exit must land on home stopped state with rescan bubble');
  report.screenshots.push(await saveStageShot('startup-stopped-home.png', true));
  const beforeRescanCalls = (await evaluate('window.__scanCalls')).filter((c) => c === 'start_scan').length;
  await evaluate(`window.__dashao.clickLogical(${stopHome.bubble.buttons.find((b) => b.key === 'rescan').r.x + 10}, ${stopHome.bubble.buttons.find((b) => b.key === 'rescan').r.y + 8})`);
  await evaluate('new Promise(r => setTimeout(r, 60))');
  await tick(0.05);
  const rescanState = await evaluate('window.__dashao.getState()');
  const afterRescanCalls = (await evaluate('window.__scanCalls')).filter((c) => c === 'start_scan').length;
  assert(afterRescanCalls === beforeRescanCalls + 1 && rescanState.scan.status === 'scanning' && rescanState.stopBarVisible && !rescanState.startup,
    'rescan button on stopped home must start new scan in home without replaying startup');
  pass('启动幕停止出口：stop_scan → scan-cancelled → 部分弧长不补齐交接首页已停止态 + 重新扫描气泡可重扫', { preStopArc: preStop.startup.arc, cancelArc: cancelState.startup.arc });

  await boot('errorExit');
  await emit('scan-error', { message: '读取失败' });
  let errHome = null;
  for (let i = 0; i < 90; i++) {
    const f = await tick(1 / 60);
    if (f.stage === 'home') { errHome = f; break; }
  }
  assert(errHome && errHome.scan.status === 'error' && errHome.bubble?.kind === 'scanError' &&
    errHome.bubble.buttons.some((b) => b.key === 'rescan'), 'error exit must land on home error retry bubble');
  report.screenshots.push(await saveStageShot('startup-error-home.png', true));
  await boot('reject');
  await evaluate('new Promise(r => setTimeout(r, 80))');
  await tick(1.3);
  const rejState = await evaluate('window.__dashao.getState()');
  assert(rejState.bubble?.kind === 'scanError', 'rejected start_scan must reach retryable error state');
  pass('启动幕错误出口与 start_scan 拒绝均到达可重试错误态', { errorBubble: errHome.bubble.kind, rejectBubble: rejState.bubble.kind });

  assert(exceptions.length === 0, 'no uncaught page exceptions: ' + exceptions.join(' | '));

  writeFileSync(join(verifyDir, 'startup-demo-match-report.json'), JSON.stringify(report, null, 2));
  console.log(`\nALL STARTUP DEMO MATCH CHECKS PASSED (${report.assertions.length} assertion groups). Report: verify/startup-demo-match-report.json`);
} finally {
  ws.close();
  chrome.kill();
  server.close();
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
