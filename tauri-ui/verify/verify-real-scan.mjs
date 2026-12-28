// 真实 Tauri v2 验收脚本（无边框标题栏 + 真实扫描正确性 + 停止路径 + 截图留证）：
// 1) 创建嵌套临时测试目录（5 个类别子目录 + 嵌套目录 + 7 个精确已知大小文件，含 220 MiB 大文件，合计 640,684,032 B ≈ 0.6 GB）；
// 2) 启动真实编译的 dashao-huo-tauri.exe（开启 WebView2 本地 CDP 端口，独立临时 UDF）；
// 3) 校验无边框标题栏：无 WS_CAPTION 原生标题栏（无重复 Logo）、自定义标题栏高度 30px 且 3 颗按钮严格在画布导航上方、data-tauri-drag-region 存在；
// 4) 等待开场 Logo 扫圈结束 → 自动对当前盘根 start_scan → 截「扫描中态」图（含底部 HTML 固定停止胶囊 + 跟随气泡 + 拨片扫动 + 中心已访问计数）；
// 5) 真实点击底部 HTML `#btn-scan-stop` 按钮 → 核对收到 scan-cancelled、无完整结果冒充、停止气泡含「重新扫描」→ 截「停止态」图；
// 6) 在真实 WebView2 内 invoke('start_scan', { path: testDir }) → 等 scan-complete → 严格核对 totalBytes、visited、五桶之和 === totalBytes、画面无 762/145 残留 → 截「完成态真实数字环面」图；
// 7) 额外验证窗口按钮（最大化/还原、最小化、关闭）：真实点击按钮并核对窗口状态与进程干净退出；
// 8) 证据 JSON 存 verify/real-scan-verify-report.json，截图存 verify/21-*.png ~ 23-*.png，结束后清理临时目录。
import { spawn, execSync } from 'node:child_process';
import {
  mkdirSync,
  mkdtempSync,
  openSync,
  writeSync,
  closeSync,
  writeFileSync,
  rmSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const verifyDir = fileURLToPath(new URL('.', import.meta.url));
const exePath = join(verifyDir, '..', 'src-tauri', 'target', 'debug', 'dashao-huo-tauri.exe');
const udfDir = mkdtempSync(join(tmpdir(), 'tauri-ui-webview2-scan-'));
const testRoot = mkdtempSync(join(tmpdir(), 'dashaohuo-scan-fixture-'));
const cdpPort = 9241;

const MiB = 1024 * 1024;
const chunkBuf = Buffer.alloc(4 * MiB, 0x5a);

function writeExactFile(filePath, byteLen) {
  const fd = openSync(filePath, 'w');
  try {
    let remaining = byteLen;
    while (remaining > 0) {
      const n = Math.min(remaining, chunkBuf.length);
      writeSync(fd, chunkBuf, 0, n);
      remaining -= n;
    }
  } finally {
    closeSync(fd);
  }
}

// 构造精确已知大小与层级的测试目录
const fixtureSpec = [
  { rel: join('Photos', '2026', 'holiday_4k.mp4'), bytes: 160 * MiB, bucket: 'data' },
  { rel: join('Photos', 'notes.txt'), bytes: 4096, bucket: 'data' },
  { rel: join('Steam', 'game_a', 'assets.pak'), bytes: 220 * MiB, bucket: 'app' }, // 大文件 220 MiB
  { rel: join('Temp', 'shader_dump.tmp'), bytes: 80 * MiB, bucket: 'cache' },
  { rel: join('Temp', 'sub', 'old.log'), bytes: 1 * MiB, bucket: 'cache' },
  { rel: join('Windows', 'kernel_img.sys'), bytes: 90 * MiB, bucket: 'sys' },
  { rel: join('Workspace', 'blob.bin'), bytes: 60 * MiB, bucket: 'other' },
];
const expectedByBucket = { cache: 0, app: 0, sys: 0, data: 0, other: 0 };
let expectedTotalBytes = 0;

mkdirSync(join(testRoot, 'Photos', '2026'), { recursive: true });
mkdirSync(join(testRoot, 'Steam', 'game_a'), { recursive: true });
mkdirSync(join(testRoot, 'Temp', 'sub'), { recursive: true });
mkdirSync(join(testRoot, 'Windows'), { recursive: true });
mkdirSync(join(testRoot, 'Workspace'), { recursive: true });
for (const f of fixtureSpec) {
  writeExactFile(join(testRoot, f.rel), f.bytes);
  expectedTotalBytes += f.bytes;
  expectedByBucket[f.bucket] += f.bytes;
}
// visited = 5 direct dirs (Photos, Steam, Temp, Windows, Workspace) + 3 nested dirs (2026, game_a, sub) + 7 files = 15
const expectedVisited = 5 + 3 + fixtureSpec.length;

console.log(
  `created fixture: ${testRoot} | files=${fixtureSpec.length}, expectedVisited=${expectedVisited}, expectedTotalBytes=${expectedTotalBytes}`,
);

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (cond, msg) => {
  if (!cond) throw new Error('ASSERT FAILED: ' + msg);
};

function queryWin32WindowState(pid, explicitHwnd = null) {
  const hwndInit = explicitHwnd
    ? `$h = [IntPtr]::new(${explicitHwnd})`
    : [
        `$p = Get-Process -Id ${pid} -ErrorAction SilentlyContinue`,
        'if (-not $p -or $p.MainWindowHandle -eq 0) { Write-Output \'{"found":false}\'; exit 0 }',
        '$h = $p.MainWindowHandle',
      ].join('\n');
  const ps = [
    'Add-Type -TypeDefinition @"',
    'using System;',
    'using System.Runtime.InteropServices;',
    'public class WinProbe {',
    '  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }',
    '  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }',
    '  [DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr hWnd, int nIndex);',
    '  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);',
    '  [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr hWnd);',
    '  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT r);',
    '  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hWnd, out RECT r);',
    '  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hWnd, ref POINT pt);',
    '}',
    '"@',
    hwndInit,
    '$wr = New-Object WinProbe+RECT; [WinProbe]::GetWindowRect($h, [ref]$wr) | Out-Null',
    '$cr = New-Object WinProbe+RECT; [WinProbe]::GetClientRect($h, [ref]$cr) | Out-Null',
    '$pt = New-Object WinProbe+POINT; $pt.X = 0; $pt.Y = 0; [WinProbe]::ClientToScreen($h, [ref]$pt) | Out-Null',
    '$style = [WinProbe]::GetWindowLong($h, -16)',
    '$iconic = [WinProbe]::IsIconic($h)',
    '$zoomed = [WinProbe]::IsZoomed($h)',
    '$winW = $wr.Right - $wr.Left; $winH = $wr.Bottom - $wr.Top',
    '$clientW = $cr.Right - $cr.Left; $clientH = $cr.Bottom - $cr.Top',
    '$ncTop = $pt.Y - $wr.Top',
    'Write-Output (@{ found=$true; hwnd=$h.ToInt64(); style=$style; iconic=$iconic; zoomed=$zoomed; winW=$winW; winH=$winH; clientW=$clientW; clientH=$clientH; ncTop=$ncTop } | ConvertTo-Json -Compress)',
  ].join('\n');
  const encoded = Buffer.from(ps, 'utf16le').toString('base64');
  const raw = execSync(`powershell -NoProfile -EncodedCommand ${encoded}`, { encoding: 'utf8' }).trim();
  return JSON.parse(raw);
}

const app = spawn(exePath, [], {
  cwd: join(verifyDir, '..', 'src-tauri'),
  env: {
    ...process.env,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${cdpPort}`,
    WEBVIEW2_USER_DATA_FOLDER: udfDir,
  },
  stdio: 'ignore',
});
console.log('started Tauri exe pid=', app.pid);

const report = {
  ok: false,
  pid: app.pid,
  cdpPort,
  fixture: {
    root: testRoot,
    folderName: basename(testRoot),
    files: fixtureSpec,
    expectedTotalBytes,
    expectedVisited,
    expectedByBucket,
  },
  checks: [],
  screenshots: [],
};
const pass = (name, detail) => {
  report.checks.push({ name, ok: true, detail });
  console.log('PASS:', name, typeof detail === 'string' ? detail : JSON.stringify(detail));
};

let ws = null;
let closedByButton = false;

try {
  let targets = null;
  for (let i = 0; i < 80; i++) {
    try {
      const r = await fetch(`http://127.0.0.1:${cdpPort}/json/list`);
      if (r.ok) {
        const j = await r.json();
        targets = j.filter((t) => t.type === 'page');
        if (targets.length) break;
      }
    } catch {}
    await sleep(250);
  }
  if (!targets || !targets.length) throw new Error('Tauri WebView2 CDP target not found');

  const page = targets.find((t) => (t.url || '').includes('tauri.localhost')) || targets[0];
  report.pageUrl = page.url;
  ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((res, rej) => {
    ws.onopen = res;
    ws.onerror = rej;
  });

  let id = 0;
  const pending = new Map();
  const exceptions = [];
  ws.onmessage = (ev) => {
    const m = JSON.parse(typeof ev.data === 'string' ? ev.data : Buffer.from(ev.data).toString('utf8'));
    if (m.id && pending.has(m.id)) {
      pending.get(m.id)(m);
      pending.delete(m.id);
    } else if (m.method === 'Runtime.exceptionThrown') {
      exceptions.push(JSON.stringify(m.params.exceptionDetails).slice(0, 400));
    }
  };
  const send = (method, params = {}) =>
    new Promise((res, rej) => {
      const i = ++id;
      pending.set(i, (m) => (m.error ? rej(new Error(JSON.stringify(m.error))) : res(m.result)));
      ws.send(JSON.stringify({ id: i, method, params }));
    });
  const evaluate = async (expression, awaitPromise = true) => {
    const r = await send('Runtime.evaluate', { expression, awaitPromise, returnByValue: true });
    if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails).slice(0, 800));
    return r.result.value;
  };
  const shot = async (filename) => {
    const r = await send('Page.captureScreenshot', { format: 'png' });
    const full = join(verifyDir, filename);
    writeFileSync(full, Buffer.from(r.data, 'base64'));
    report.screenshots.push(full);
    return full;
  };

  await send('Page.enable');
  await send('Runtime.enable');

  for (let i = 0; i < 100; i++) {
    if (await evaluate('typeof window.__dashao !== "undefined"')) break;
    await sleep(100);
  }
  await evaluate('window.__dashao.ready');

  // 1) 校验无边框标题栏（无原生 31px 标题栏，Windows 10/11 无边框窗口 ncTop 仅 0~2px 细边，左右/底 7px 隐形缩放边）
  const winProbe = queryWin32WindowState(app.pid);
  report.win32Initial = winProbe;
  assert(
    winProbe.found && winProbe.ncTop <= 2 && winProbe.winH - winProbe.clientH <= 16,
    `expected frameless decorations:false (ncTop <= 2), got ${JSON.stringify(winProbe)}`,
  );

  const tbLayout = await evaluate(`(() => {
    const tb = document.getElementById('titlebar');
    const drag = document.getElementById('titlebar-drag');
    const minB = document.getElementById('btn-win-min');
    const maxB = document.getElementById('btn-win-max');
    const closeB = document.getElementById('btn-win-close');
    const canvas = document.getElementById('stage');
    const rect = (el) => { const r = el.getBoundingClientRect(); return { x: r.x, y: r.y, w: r.width, h: r.height, bottom: r.bottom }; };
    return {
      dataTauri: document.body.dataset.tauri,
      titlebarText: (tb.textContent || '').trim(),
      hasDragRegion: drag.hasAttribute('data-tauri-drag-region'),
      titlebar: rect(tb),
      minBtn: rect(minB),
      maxBtn: rect(maxB),
      closeBtn: rect(closeB),
      canvas: rect(canvas),
      // 画布导航文字位于逻辑 y=35..57，映射到 CSS 像素：
      navTopCss: rect(canvas).y + 35 * (rect(canvas).h / 800),
    };
  })()`);
  report.titlebarLayout = tbLayout;
  assert(tbLayout.dataTauri === '1', 'data-tauri must be 1');
  assert(tbLayout.titlebarText === '', `titlebar must have no second title/logo text, got "${tbLayout.titlebarText}"`);
  assert(tbLayout.hasDragRegion === true, 'drag region attribute missing');
  assert(tbLayout.titlebar.h <= 32, `titlebar height too tall: ${tbLayout.titlebar.h}`);
  assert(tbLayout.closeBtn.bottom <= tbLayout.navTopCss, `titlebar buttons overlap nav: btnBottom=${tbLayout.closeBtn.bottom}, navTop=${tbLayout.navTopCss}`);
  pass('无边框自定义标题栏（无原生重复 Logo，拖区与三按钮不遮挡画布导航）', {
    ncTop: winProbe.ncTop,
    winSize: `${winProbe.winW}x${winProbe.winH}`,
    clientSize: `${winProbe.clientW}x${winProbe.clientH}`,
    titlebarH: tbLayout.titlebar.h,
    btnBottom: tbLayout.closeBtn.bottom,
    navTopCss: Number(tbLayout.navTopCss.toFixed(1)),
  });

  // 2) 等待开场约 2.16s Logo 扫圈完成后自动对当前盘根（C:\）进入扫描中态
  let scanState = null;
  for (let i = 0; i < 80; i++) {
    scanState = await evaluate('window.__dashao.getState()');
    if (scanState.scan.status === 'scanning' && scanState.stopBarVisible && scanState.t >= 3.2) {
      if (scanState.scan.visited > 0) break;
    }
    if (scanState.scan.status === 'complete' && scanState.t >= 3.2) break;
    await sleep(120);
  }
  report.autoScanMidState = {
    status: scanState.scan.status,
    root: scanState.scan.root,
    visited: scanState.scan.visited,
    bytesSoFar: scanState.scan.bytesSoFar,
    childName: scanState.scan.childName,
    stopBarVisible: scanState.stopBarVisible,
    center: scanState.center,
    bubble: scanState.bubble,
  };

  // 如果 C:\ 仍在扫描中（预期），截「扫描中态」图并真实点击底部 HTML 停止按钮验证停止路径
  if (scanState.scan.status === 'scanning') {
    assert(scanState.stopBarVisible === true, 'HTML stop bar must be visible while scanning');
    assert(scanState.bubble && scanState.bubble.buttons.length === 0, 'moving scan bubble must have no buttons');
    assert(scanState.center && !JSON.stringify(scanState.center).includes('762'), 'scanning center must never show 762');
    assert(scanState.center && !JSON.stringify(scanState.center).includes('%'), 'scanning center must not show fake %');
    await shot('21-real-tauri-scanning-c-drive.png');
    pass('开场后自动开始扫描当前盘根（扫描中态 + 跟随气泡无按钮 + HTML 底部停止胶囊）', {
      root: scanState.scan.root,
      visited: scanState.scan.visited,
      bubbleLines: scanState.bubble.lines,
      center: scanState.center[0],
    });

    // 真实点击 HTML `#btn-scan-stop` 按钮
    await evaluate('document.getElementById("btn-scan-stop").click()');
    let stoppedSnap = null;
    for (let i = 0; i < 60; i++) {
      stoppedSnap = await evaluate('window.__dashao.getState()');
      if (stoppedSnap.scan.status === 'stopped') break;
      await sleep(80);
    }
    assert(stoppedSnap && stoppedSnap.scan.status === 'stopped', `expected stopped after clicking #btn-scan-stop, got ${stoppedSnap && stoppedSnap.scan.status}`);
    assert(stoppedSnap.stopBarVisible === false, 'stop bar must hide after stop');
    assert(stoppedSnap.scan.complete === null, 'first-scan stop must NOT fake a complete result');
    assert(stoppedSnap.scan.cancelled && stoppedSnap.scan.cancelled.incomplete === true, 'cancelled payload must mark incomplete=true');
    assert(
      stoppedSnap.bubble &&
        stoppedSnap.bubble.kind === 'rescanStopped' &&
        stoppedSnap.bubble.lines.some((s) => s.includes('我先停啦')) &&
        stoppedSnap.bubble.buttons.some((b) => b.key === 'rescan' && b.label === '重新扫描'),
      `unexpected stopped bubble: ${JSON.stringify(stoppedSnap.bubble)}`,
    );
    assert(!JSON.stringify(stoppedSnap.center).includes('762'), 'stopped center must never show 762');
    await sleep(300); // 等拨片回停靠位
    await shot('22-real-tauri-stopped-state.png');
    report.stopVerification = {
      status: stoppedSnap.scan.status,
      cancelled: {
        root: stoppedSnap.scan.cancelled.root,
        doneChildren: stoppedSnap.scan.cancelled.doneChildren,
        totalChildren: stoppedSnap.scan.cancelled.totalChildren,
        visited: stoppedSnap.scan.cancelled.visited,
        bytesSoFar: stoppedSnap.scan.cancelled.bytesSoFar,
        incomplete: stoppedSnap.scan.cancelled.incomplete,
        childrenCount: stoppedSnap.scan.cancelled.children.length,
      },
      completeIsNull: stoppedSnap.scan.complete === null,
      center: stoppedSnap.center,
      bubble: stoppedSnap.bubble,
    };
    pass('点击底部 HTML「停止」按钮 → 收到 scan-cancelled，不冒充完整结果，静止气泡带「重新扫描」', report.stopVerification.cancelled);
  } else {
    throw new Error('Expected C: auto-scan to be in scanning state to verify Stop button, got ' + scanState.scan.status);
  }

  // 3) 真实扫描正确性：在真实 Tauri WebView 中直接 invoke('start_scan', { path: testRoot })
  await evaluate('window.__dashao.clearScanEvents()');
  const startAck = await evaluate(
    `window.__TAURI__.core.invoke("start_scan", { path: ${JSON.stringify(testRoot)} })`,
  );
  report.fixtureStartAck = startAck;
  assert(startAck && startAck.scanId > 0, `invalid start_scan ack: ${JSON.stringify(startAck)}`);

  let doneSnap = null;
  for (let i = 0; i < 120; i++) {
    doneSnap = await evaluate('window.__dashao.getState()');
    if (
      doneSnap.scan.status === 'complete' &&
      doneSnap.scan.complete &&
      doneSnap.scan.complete.scanId === startAck.scanId
    ) {
      break;
    }
    await sleep(100);
  }
  assert(doneSnap && doneSnap.scan.status === 'complete' && doneSnap.scan.complete, 'fixture scan did not complete');

  const comp = doneSnap.scan.complete;
  const catSum = comp.categories.reduce((s, c) => s + Number(c.bytes || 0), 0);
  const catMap = Object.fromEntries(comp.categories.map((c) => [c.id, Number(c.bytes || 0)]));

  assert(comp.totalBytes === expectedTotalBytes, `totalBytes mismatch: actual=${comp.totalBytes}, expected=${expectedTotalBytes}`);
  assert(comp.visited === expectedVisited, `visited mismatch: actual=${comp.visited}, expected=${expectedVisited}`);
  assert(catSum === comp.totalBytes, `sum(categories) mismatch: catSum=${catSum}, totalBytes=${comp.totalBytes}`);
  assert(comp.incomplete === false && comp.unreadable === 0, `expected complete & 0 unreadable, got incomplete=${comp.incomplete} unreadable=${comp.unreadable}`);
  for (const [k, expB] of Object.entries(expectedByBucket)) {
    assert(catMap[k] === expB, `bucket ${k} mismatch: actual=${catMap[k]}, expected=${expB}`);
  }
  assert(doneSnap.arcs.length === 5, `expected 5 non-zero arcs, got ${doneSnap.arcs.length}`);
  const centerStr = JSON.stringify(doneSnap.center);
  const arcVals = doneSnap.arcs.map((a) => String(a.val || ''));
  assert(
    !centerStr.includes('762') &&
      !arcVals.includes('253.9') &&
      !arcVals.includes('214.4') &&
      !arcVals.includes('145') &&
      !arcVals.includes('95.4') &&
      !arcVals.includes('53.3'),
    `demo constants leaked into complete state: center=${centerStr}, arcVals=${JSON.stringify(arcVals)}`,
  );

  // 等拨片平滑停靠后截取完成态真实数字环面图
  await sleep(450);
  const finalCompleteSnap = await evaluate('window.__dashao.getState()');
  await shot('23-real-tauri-fixture-complete.png');

  report.fixtureScanResult = {
    ack: startAck,
    complete: comp,
    categoriesSum: catSum,
    exactChecks: {
      totalBytesEqual: comp.totalBytes === expectedTotalBytes,
      visitedEqual: comp.visited === expectedVisited,
      fiveBucketsSumEqualTotal: catSum === comp.totalBytes,
      eachBucketMatchesExpected: true,
      noDemoConstantsOnScreen: true,
    },
    renderedCenter: finalCompleteSnap.center,
    renderedArcs: finalCompleteSnap.arcs,
    renderedBubble: finalCompleteSnap.bubble,
    otherDisk: finalCompleteSnap.otherDisk,
  };
  pass('临时测试文件夹真实扫描核对（totalBytes / visited / 五桶之和 100% 精确一致）', {
    totalBytes: comp.totalBytes,
    visited: comp.visited,
    categories: catMap,
    renderedCenter: finalCompleteSnap.center[0],
    renderedArcVals: finalCompleteSnap.arcs.map((a) => `${a.cat}:${a.val}`),
  });

  // 4) 验证未授权插件命令仍被最小 capabilities 拒绝
  const denyCheck = await evaluate(
    `window.__TAURI__.core.invoke('plugin:shell|open', {}).then(() => 'unexpected-allowed', (e) => 'rejected: ' + String(e))`,
  );
  report.shellDenyCheck = denyCheck;
  assert(String(denyCheck).startsWith('rejected:'), `shell plugin should be rejected: ${denyCheck}`);
  pass('最小 capabilities 校验（plugin:shell|open 被拒绝）', denyCheck);

  // 4.5) 验证点右上另一盘芯片切换真实盘并触发扫描该盘根（然后立即停止避免长时间扫满整盘）
  const beforeSwitch = await evaluate('window.__dashao.getState()');
  if (beforeSwitch.bridge.drives && beforeSwitch.bridge.drives.length >= 2) {
    // 右上另一盘芯片命中区（PIP_HIT_RECT 中心约 x=1160, y=96）
    await evaluate('window.__dashao.clickLogical(1160, 96)');
    await sleep(300);
    const afterSwitch = await evaluate('window.__dashao.getState()');
    const switchedToOther = afterSwitch.disk.letter !== beforeSwitch.disk.letter;
    assert(switchedToOther, `pip click did not switch drive: before=${beforeSwitch.disk.letter}, after=${afterSwitch.disk.letter}`);
    assert(
      afterSwitch.scan.root.toUpperCase().startsWith(afterSwitch.disk.letter.toUpperCase()),
      `switched scan root mismatch: root=${afterSwitch.scan.root}, disk=${afterSwitch.disk.letter}`,
    );
    await evaluate('window.__dashao.stopScan()');
    await sleep(200);
    report.driveSwitchCheck = {
      beforeDisk: beforeSwitch.disk.letter,
      afterDisk: afterSwitch.disk.letter,
      afterOtherDisk: afterSwitch.otherDisk.letter,
      scanRoot: afterSwitch.scan.root,
    };
    pass('点击右上另一盘芯片 → 切换真实盘并启动扫描该盘根', report.driveSwitchCheck);
  }

  // 5) 验证自定义标题栏窗口控制按钮（真实点击最大化/还原、最小化、关闭）
  await evaluate('document.getElementById("btn-win-max").click()');
  await sleep(300);
  const afterMax = await evaluate('window.__dashao.windowAction("isMaximized")');
  assert(afterMax.ok && afterMax.maximized === true, `maximize button failed: ${JSON.stringify(afterMax)}`);
  await evaluate('document.getElementById("btn-win-max").click()');
  await sleep(300);
  const afterRestore = await evaluate('window.__dashao.windowAction("isMaximized")');
  assert(afterRestore.ok && afterRestore.maximized === false, `restore button failed: ${JSON.stringify(afterRestore)}`);

  await evaluate('document.getElementById("btn-win-min").click()');
  await sleep(350);
  const afterMinWin32 = queryWin32WindowState(app.pid, winProbe.hwnd);
  assert(afterMinWin32.found && afterMinWin32.iconic === true, `minimize button failed: ${JSON.stringify(afterMinWin32)}`);
  pass('标题栏窗口按钮真实点击验证（最大化/还原 + 最小化）', {
    maximized: afterMax.maximized,
    restored: !afterRestore.maximized,
    minimizedIconic: afterMinWin32.iconic,
  });

  // 最后通过真实点击关闭按钮退出窗口，验证 core:window:allow-close 与进程干净退出
  const exitPromise = new Promise((resolveExit) => {
    app.once('exit', (code, signal) => resolveExit({ code, signal }));
  });
  await evaluate('document.getElementById("btn-win-close").click()');
  const exitInfo = await Promise.race([
    exitPromise,
    sleep(4000).then(() => ({ timeout: true })),
  ]);
  report.closeButtonExit = exitInfo;
  assert(!exitInfo.timeout && exitInfo.code === 0, `close button did not cleanly exit app: ${JSON.stringify(exitInfo)}`);
  closedByButton = true;
  pass('标题栏关闭按钮真实点击验证（进程干净退出 code=0）', exitInfo);

  report.exceptions = exceptions;
  assert(exceptions.length === 0, `Runtime exceptions: ${exceptions.join(' | ')}`);
  report.ok = true;
} catch (err) {
  report.ok = false;
  report.error = String(err && err.stack ? err.stack : err);
  console.error('REAL SCAN VERIFY FAILED:', report.error);
} finally {
  writeFileSync(join(verifyDir, 'real-scan-verify-report.json'), JSON.stringify(report, null, 2), 'utf8');
  try {
    if (ws) ws.close();
  } catch {}
  if (!closedByButton) {
    try {
      execSync(
        `powershell -NoProfile -Command "Get-Process -Id ${app.pid} -ErrorAction SilentlyContinue | ForEach-Object { $_.CloseMainWindow() | Out-Null }"`,
        { stdio: 'ignore' },
      );
    } catch {}
    await sleep(1500);
    try {
      if (app.exitCode === null) {
        execSync(`taskkill /PID ${app.pid} /T /F`, { stdio: 'ignore' });
      }
    } catch {}
  }
  await sleep(400);
  try {
    rmSync(udfDir, { recursive: true, force: true });
  } catch {}
  try {
    rmSync(testRoot, { recursive: true, force: true });
  } catch {}
}

if (!report.ok) process.exit(1);
console.log('ALL REAL SCAN VERIFY CHECKS PASSED');
