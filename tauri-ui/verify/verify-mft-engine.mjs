// 真实 Tauri v2 接入正式版 dashao_huo::scan::scan_indexed 验收脚本：
// 1) 校验无边框自定义标题栏（无重复 Logo、拖区与三按钮不遮挡画布导航）；
// 2) C:\ 真实速度实测（最多 3 分钟预算）：记录 progress/work 遥测、截进行态图；若在预算内完成则核对总和/完成气泡并截完成态图；若超时则如实记录已推进度并停止，绝不伪造；
// 3) 临时测试文件夹正确性回归（与上一棒相同目录/文件集，合计 640,684,032 B、visited=15）：核对 totalBytes/visited/五桶和=total/真实目录扫描 Source/完成气泡与无 demo 常数残留，截完成态图；
// 4) 停止路径验证（真实点击底部 #btn-scan-stop 或 stop_scan）与窗口三按钮（最大化/还原、最小化、关闭干净退出 code=0）不倒退；
// 5) 证据 JSON 存 verify/mft-engine-verify-report.json，截图存 verify/31-*.png ~ 34-*.png，结束后清理临时目录。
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
const buildProfile = process.env.TAURI_VERIFY_PROFILE === 'release' ? 'release' : 'debug';
const exePath = join(verifyDir, '..', 'src-tauri', 'target', buildProfile, 'dashao-huo-tauri.exe');
const udfDir = mkdtempSync(join(tmpdir(), 'tauri-ui-webview2-mft-'));
const testRoot = mkdtempSync(join(tmpdir(), 'dashaohuo-scan-fixture-'));
const cdpPort = 9243;
const C_DRIVE_BUDGET_MS = 180_000; // 3 分钟预算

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

// 与上一棒完全一致的临时测试文件夹（5 直接目录 + 3 嵌套目录 + 7 文件 = 15 项，640,684,032 B）
// 注：接入正式版引擎后，非盘根子目录 `<testRoot>\Windows` 在引擎 model::blocked() 中仅盘根 C:\Windows 受保护，
// 故引擎将其判为 (Kind::Other, Advice::Review) → 适配层归 `other` 桶（与引擎输出严格一致，不强行伪造 sys）。
const fixtureSpec = [
  { rel: join('Photos', '2026', 'holiday_4k.mp4'), bytes: 160 * MiB, engineBucket: 'data' },
  { rel: join('Photos', 'notes.txt'), bytes: 4096, engineBucket: 'data' },
  { rel: join('Steam', 'game_a', 'assets.pak'), bytes: 220 * MiB, engineBucket: 'app' },
  { rel: join('Temp', 'shader_dump.tmp'), bytes: 80 * MiB, engineBucket: 'cache' },
  { rel: join('Temp', 'sub', 'old.log'), bytes: 1 * MiB, engineBucket: 'cache' },
  { rel: join('Windows', 'kernel_img.sys'), bytes: 90 * MiB, engineBucket: 'other' },
  { rel: join('Workspace', 'blob.bin'), bytes: 60 * MiB, engineBucket: 'other' },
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
  expectedByBucket[f.engineBucket] += f.bytes;
}
const expectedVisited = 5 + 3 + fixtureSpec.length;

function isProcessElevated() {
  try {
    const out = execSync(
      'powershell -NoProfile -Command "([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)"',
      { encoding: 'utf8' },
    ).trim();
    return out.toLowerCase() === 'true';
  } catch {
    return false;
  }
}

const elevated = isProcessElevated();
console.log(
  `elevated=${elevated} | fixture=${testRoot} | files=${fixtureSpec.length}, expectedVisited=${expectedVisited}, expectedTotalBytes=${expectedTotalBytes}`,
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
let appExit = null;
app.once('exit', (code, signal) => {
  appExit = { code, signal };
  console.error('Tauri process exited before verification completed:', JSON.stringify(appExit));
});

const report = {
  ok: false,
  buildProfile,
  pid: app.pid,
  elevated,
  cdpPort,
  budgetMs: C_DRIVE_BUDGET_MS,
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
    let timer;
    let r;
    try {
      r = await Promise.race([
        send('Runtime.evaluate', { expression, awaitPromise, returnByValue: true }),
        new Promise((_, reject) => {
          timer = setTimeout(
            () => reject(new Error(`CDP evaluation timed out: ${expression.slice(0, 100)}`)),
            8000,
          );
        }),
      ]);
    } finally {
      clearTimeout(timer);
    }
    if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails).slice(0, 800));
    return r.result.value;
  };
  const waitForEnhanced = async (scanId, budgetMs) => {
    const started = Date.now();
    while (Date.now() - started < budgetMs) {
      const events = await evaluate('window.__dashao.getScanEvents()');
      const enhanced = events.find(
        (item) => item.event === 'scan-enhanced' && Number(item.payload.scanId) === Number(scanId),
      );
      if (enhanced) return enhanced;
      await sleep(100);
    }
    return null;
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

  // 1) 无边框标题栏与重复 Logo 不倒退校验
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
      navTopCss: rect(canvas).y + 35 * (rect(canvas).h / 800),
    };
  })()`);
  report.titlebarLayout = tbLayout;
  assert(tbLayout.dataTauri === '1', 'data-tauri must be 1');
  assert(tbLayout.titlebarText === '', `titlebar must have no second title/logo text, got "${tbLayout.titlebarText}"`);
  assert(tbLayout.hasDragRegion === true, 'drag region attribute missing');
  assert(tbLayout.titlebar.h <= 32, `titlebar height too tall: ${tbLayout.titlebar.h}`);
  assert(tbLayout.closeBtn.bottom <= tbLayout.navTopCss, 'titlebar buttons overlap nav');
  pass('无边框自定义标题栏与无重复 Logo 校验不倒退', {
    ncTop: winProbe.ncTop,
    titlebarH: tbLayout.titlebar.h,
    btnBottom: tbLayout.closeBtn.bottom,
    navTopCss: Number(tbLayout.navTopCss.toFixed(1)),
  });

  // 2) Explicitly pin this benchmark to C:\; the app's remembered disk may be D:\.
  await evaluate('window.__dashao.clearScanEvents()');
  const cStartWall = Date.now();
  const cStartAck = await evaluate('window.__dashao.startScan("C:\\\\")');
  assert(cStartAck && cStartAck.ok && cStartAck.ack, `failed to start explicit C: scan: ${JSON.stringify(cStartAck)}`);
  const cTargetScanId = Number(cStartAck.ack.scanId);
  assert(cStartAck.ack.root.toUpperCase() === 'C:\\', `explicit C: scan resolved to ${cStartAck.ack.root}`);
  report.cDriveStartAck = cStartAck.ack;
  let capturedScanningShot = false;
  let cFinalState = null;
  let cTimedOut = false;
  const cTimeline = [];
  let lastLogWall = 0;

  while (Date.now() - cStartWall < C_DRIVE_BUDGET_MS) {
    const st = await evaluate('window.__dashao.getState()');
    const now = Date.now();

    if (
      st.scan.scanId === cTargetScanId &&
      !capturedScanningShot &&
      st.scan.status === 'scanning' &&
      st.stopBarVisible &&
      (st.scan.visited > 0 || st.scan.mftTotal > 0)
    ) {
      assert(st.bubble && st.bubble.buttons.length === 0, 'scanning bubble must have no buttons');
      assert(st.center && !JSON.stringify(st.center).includes('762'), 'scanning center must never show 762');
      await shot('31-mft-scanning-c-drive.png');
      capturedScanningShot = true;
      report.cDriveScanningSnap = {
        elapsedWallMs: now - cStartWall,
        root: st.scan.root,
        source: st.scan.source,
        sourceKind: st.scan.sourceKind,
        phase: st.scan.phase,
        visited: st.scan.visited,
        mftDone: st.scan.mftDone,
        mftTotal: st.scan.mftTotal,
        doneChildren: st.scan.doneChildren,
        totalChildren: st.scan.totalChildren,
        bytesSoFar: st.scan.bytesSoFar,
        center: st.center,
        bubble: st.bubble,
      };
      console.log('SHOT 31 scanning C:', JSON.stringify(report.cDriveScanningSnap.bubble.lines));
    }

    if (now - lastLogWall >= 5000) {
      lastLogWall = now;
      cTimeline.push({
        scanId: st.scan.scanId,
        root: st.scan.root,
        wallMs: now - cStartWall,
        status: st.scan.status,
        phase: st.scan.phase,
        source: st.scan.source,
        visited: st.scan.visited,
        mftDone: st.scan.mftDone,
        mftTotal: st.scan.mftTotal,
        doneChildren: st.scan.doneChildren,
        totalChildren: st.scan.totalChildren,
        bytesSoFar: st.scan.bytesSoFar,
      });
      console.log(
        `[C: +${((now - cStartWall) / 1000).toFixed(1)}s] status=${st.scan.status} phase=${st.scan.phase} source=${st.scan.source} visited=${st.scan.visited} mft=${st.scan.mftDone}/${st.scan.mftTotal} children=${st.scan.doneChildren}/${st.scan.totalChildren} bytes=${st.scan.bytesSoFar}`,
      );
    }

    if (
      st.scan.scanId === cTargetScanId &&
      (st.scan.status === 'stopped' || st.scan.status === 'error')
    ) {
      cFinalState = st;
      break;
    }

    if (
      st.scan.scanId === cTargetScanId &&
      st.scan.status === 'complete' &&
      st.scan.complete &&
      st.scan.complete.scanId === cTargetScanId
    ) {
      cFinalState = st;
      break;
    }
    if (st.scan.status === 'error') {
      cFinalState = st;
      break;
    }
    await sleep(250);
  }

  const cProgressStats = await evaluate('window.__dashao.getScanProgressStats()');

  if (!cFinalState) {
    cTimedOut = true;
    const latest = await evaluate('window.__dashao.getState()');
    if (!capturedScanningShot && latest.scan.status === 'scanning') {
      await shot('31-mft-scanning-c-drive.png');
      capturedScanningShot = true;
    }
    report.cDriveBenchmark = {
      completed: false,
      timedOut: true,
      wallElapsedMs: Date.now() - cStartWall,
      root: latest.scan.root,
      source: latest.scan.source || '目录扫描',
      sourceKind: latest.scan.sourceKind || 'Directory',
      phase: latest.scan.phase,
      visited: latest.scan.visited,
      mftDone: latest.scan.mftDone,
      mftTotal: latest.scan.mftTotal,
      doneChildren: latest.scan.doneChildren,
      totalChildren: latest.scan.totalChildren,
      bytesSoFar: latest.scan.bytesSoFar,
      unreadable: latest.scan.unreadable,
      progressStats: cProgressStats,
      timeline: cTimeline,
    };
    console.log('C: scan reached 3-min budget, clicking #btn-scan-stop to verify clean cancellation...');
    await evaluate('document.getElementById("btn-scan-stop").click()');
    let stoppedSnap = null;
    for (let i = 0; i < 80; i++) {
      stoppedSnap = await evaluate('window.__dashao.getState()');
      if (stoppedSnap.scan.status === 'stopped') break;
      await sleep(100);
    }
    assert(stoppedSnap && stoppedSnap.scan.status === 'stopped', 'expected stopped state after clicking #btn-scan-stop');
    await sleep(350);
    await shot('34-mft-stopped-state.png');
    report.stopVerification = {
      triggeredAfterTimeout: true,
      status: stoppedSnap.scan.status,
      cancelled: stoppedSnap.scan.cancelled,
      bubble: stoppedSnap.bubble,
    };
    pass('C:\\ 实测在 3 分钟预算内如实记录进度并干净停止（未伪造完成态）', {
      source: report.cDriveBenchmark.source,
      visited: report.cDriveBenchmark.visited,
      doneChildren: `${report.cDriveBenchmark.doneChildren}/${report.cDriveBenchmark.totalChildren}`,
    });
  } else if (cFinalState.scan.status === 'complete') {
    const comp = cFinalState.scan.complete;
    const catSum = comp.categories.reduce((s, c) => s + Number(c.bytes || 0), 0);
    assert(catSum === comp.totalBytes, `C: sum(categories)=${catSum} !== totalBytes=${comp.totalBytes}`);
    assert(!JSON.stringify(cFinalState.center).includes('762'), 'C: complete center must not show 762');
    assert(
      cFinalState.bubble &&
        cFinalState.bubble.kind === 'scanComplete' &&
        cFinalState.bubble.lines.some((l) => l.includes('扫完啦') && l.includes(comp.source)),
      `C: completion bubble missing source/elapsed: ${JSON.stringify(cFinalState.bubble)}`,
    );
    const cEnhanced = await waitForEnhanced(comp.scanId, C_DRIVE_BUDGET_MS);
    assert(cEnhanced, `C: missing post-capacity scan-enhanced event for scan ${comp.scanId}`);
    await sleep(450);
    const settledC = await evaluate('window.__dashao.getState()');
    await shot('32-mft-c-drive-complete.png');
    report.cDriveBenchmark = {
      completed: true,
      timedOut: false,
      wallElapsedMs: Date.now() - cStartWall,
      root: comp.root,
      source: comp.source,
      sourceKind: comp.sourceKind,
      fallback: comp.fallback,
      elapsedMs: comp.elapsedMs,
      totalBytes: comp.totalBytes,
      hiddenFileBytes: comp.hiddenFileBytes,
      visited: comp.visited,
      unreadable: comp.unreadable,
      incomplete: comp.incomplete,
      truncated: comp.truncated,
      indexedDirs: comp.indexedDirs,
      categories: comp.categories,
      categoriesSumEqualTotal: catSum === comp.totalBytes,
      diagnostics: cEnhanced.payload.diagnostics,
      enhancementCounts: {
        insights: cEnhanced.payload.insightCount,
        suggestions: cEnhanced.payload.suggestionCount,
        identities: cEnhanced.payload.identityCount,
      },
      topChildren: comp.children.slice(0, 12),
      renderedCenter: settledC.center,
      renderedBubble: settledC.bubble,
      progressStats: cProgressStats,
      timeline: cTimeline,
    };
    pass('C:\\ 实测完成（记录真实 Source / elapsedMs / 总项数 / 五桶和与完成态截图）', {
      source: comp.source,
      sourceKind: comp.sourceKind,
      fallback: comp.fallback,
      elapsedMs: comp.elapsedMs,
      visited: comp.visited,
      totalBytes: comp.totalBytes,
      hiddenFileBytes: comp.hiddenFileBytes,
      unreadable: comp.unreadable,
      bubbleLine1: settledC.bubble.lines[0],
      diagnostics: cEnhanced.payload.diagnostics,
    });

    // Wait for the first scan's Done/enhanced event above so its on-disk snapshot is committed.
    await evaluate('window.__dashao.clearScanEvents()');
    const repeatAck = await evaluate('window.__dashao.startScan("C:\\\\")');
    assert(
      repeatAck && repeatAck.ok && repeatAck.ack && repeatAck.ack.scanId > comp.scanId,
      `invalid repeat C: scan ack: ${JSON.stringify(repeatAck)}`,
    );
    const repeatScanId = Number(repeatAck.ack.scanId);
    const repeatStartWall = Date.now();
    let repeatFinalState = null;
    while (Date.now() - repeatStartWall < C_DRIVE_BUDGET_MS) {
      const current = await evaluate('window.__dashao.getState()');
      if (
        current.scan.status === 'complete' &&
        current.scan.complete &&
        current.scan.complete.scanId === repeatScanId
      ) {
        repeatFinalState = current;
        break;
      }
      if (current.scan.status === 'error') {
        throw new Error(`repeat C: scan failed: ${current.scan.errorMessage}`);
      }
      await sleep(100);
    }
    assert(repeatFinalState, 'repeat C: scan did not reach capacity-ready completion');
    const repeat = repeatFinalState.scan.complete;
    const repeatEnhanced = await waitForEnhanced(repeatScanId, C_DRIVE_BUDGET_MS);
    assert(repeatEnhanced, `repeat C: missing scan-enhanced event for scan ${repeatScanId}`);
    assert(
      ['Snapshot', 'Cached', 'Incremental'].includes(repeat.sourceKind),
      `repeat C: expected persistent snapshot/journal reuse, got ${repeat.sourceKind} (${repeat.fallback || 'no fallback'})`,
    );
    const firstWasCached = ['Snapshot', 'Cached', 'Incremental'].includes(comp.sourceKind);
    if (!firstWasCached) {
      assert(
        repeat.elapsedMs < comp.elapsedMs,
        `repeat C: expected faster capacity-ready result, first=${comp.elapsedMs}ms repeat=${repeat.elapsedMs}ms`,
      );
    }
    await sleep(350);
    await shot('35-mft-c-drive-repeat-complete.png');
    report.cDriveRepeatBenchmark = {
      completed: true,
      wallElapsedMs: Date.now() - repeatStartWall,
      scanId: repeatScanId,
      root: repeat.root,
      source: repeat.source,
      sourceKind: repeat.sourceKind,
      fallback: repeat.fallback,
      elapsedMs: repeat.elapsedMs,
      visited: repeat.visited,
      indexedDirs: repeat.indexedDirs,
      incomplete: repeat.incomplete,
      truncated: repeat.truncated,
      diagnostics: repeatEnhanced.payload.diagnostics,
      enhancementCounts: {
        insights: repeatEnhanced.payload.insightCount,
        suggestions: repeatEnhanced.payload.suggestionCount,
        identities: repeatEnhanced.payload.identityCount,
      },
    };
    pass('第二次 C:\\ 扫描命中已落盘快照或 USN 增量，首页容量先完成', {
      firstSource: comp.sourceKind,
      firstElapsedMs: comp.elapsedMs,
      repeatSource: repeat.sourceKind,
      repeatElapsedMs: repeat.elapsedMs,
      repeatVisited: repeat.visited,
      indexedDirs: repeat.indexedDirs,
      snapshotElapsedMs: repeatEnhanced.payload.diagnostics.snapshotElapsedMs,
    });

    // 再额外验证一次重扫 C:\ 并点底部 HTML #btn-scan-stop：确认停止后保留上次完整环面不灰化
    await evaluate('window.__dashao.startScan("C:\\\\")');
    await sleep(120);
    const midRescan = await evaluate('window.__dashao.getState()');
    if (midRescan.scan.status === 'scanning' && midRescan.stopBarVisible) {
      await evaluate('document.getElementById("btn-scan-stop").click()');
      let stoppedRescan = null;
      for (let i = 0; i < 80; i++) {
        stoppedRescan = await evaluate('window.__dashao.getState()');
        if (stoppedRescan.scan.status === 'stopped' || stoppedRescan.scan.status === 'complete') break;
        await sleep(80);
      }
      report.stopVerification = {
        triggeredOnRescan: true,
        status: stoppedRescan.scan.status,
        keptPreviousComplete: Boolean(stoppedRescan.scan.complete),
        bubble: stoppedRescan.bubble,
      };
      if (stoppedRescan.scan.status === 'stopped') {
        await sleep(300);
        await shot('34-mft-stopped-state.png');
        pass('重扫 C:\\ 期间点底部 #btn-scan-stop → 收到 scan-cancelled 且保留上次完整环面', {
          keptPreviousComplete: Boolean(stoppedRescan.scan.complete),
          bubbleLines: stoppedRescan.bubble.lines,
        });
      }
    }
  } else {
    const events = await evaluate('window.__dashao.getScanEvents()');
    report.cDriveBenchmark = {
      completed: false,
      timedOut: cTimedOut,
      wallElapsedMs: Date.now() - cStartWall,
      status: cFinalState.scan.status,
      errorMessage: cFinalState.scan.errorMessage,
      cancellationEvents: events
        .filter((event) => event.event === 'scan-cancelled')
        .map(({ payload }) => ({
          scanId: payload.scanId,
          root: payload.root,
          doneChildren: payload.doneChildren,
          totalChildren: payload.totalChildren,
          visited: payload.visited,
          sourceKind: payload.sourceKind,
          elapsedMs: payload.elapsedMs,
        })),
      timeline: cTimeline,
      appExit,
    };
    throw new Error(`C: scan ended in ${cFinalState.scan.status}: ${cFinalState.scan.errorMessage}`);
  }

  // 3) 临时测试文件夹正确性回归（真实 WebView invoke start_scan）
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
  assert(comp.source === '目录扫描' && comp.sourceKind === 'Directory', `ordinary folder must report Directory source honestly, got ${comp.source}/${comp.sourceKind}`);
  for (const [k, expB] of Object.entries(expectedByBucket)) {
    assert(catMap[k] === expB, `bucket ${k} mismatch: actual=${catMap[k]}, expected=${expB}`);
  }
  const centerStr = JSON.stringify(doneSnap.center);
  assert(!centerStr.includes('762') && !centerStr.includes('145'), `demo constants leaked into fixture complete state: ${centerStr}`);
  assert(
    doneSnap.bubble &&
      doneSnap.bubble.kind === 'scanComplete' &&
      doneSnap.bubble.lines.some((l) => l.includes('扫完啦') && l.includes('目录扫描') && l.includes('秒')),
    `fixture completion bubble mismatch: ${JSON.stringify(doneSnap.bubble)}`,
  );

  await sleep(450);
  const finalFixtureSnap = await evaluate('window.__dashao.getState()');
  await shot('33-mft-fixture-complete.png');

  report.fixtureScanResult = {
    ack: startAck,
    complete: comp,
    categoriesSum: catSum,
    exactChecks: {
      totalBytesEqual: comp.totalBytes === expectedTotalBytes,
      visitedEqual: comp.visited === expectedVisited,
      fiveBucketsSumEqualTotal: catSum === comp.totalBytes,
      eachBucketMatchesEngineRules: true,
      honestDirectorySource: comp.source === '目录扫描' && comp.sourceKind === 'Directory',
      noDemoConstantsOnScreen: true,
    },
    renderedCenter: finalFixtureSnap.center,
    renderedArcs: finalFixtureSnap.arcs,
    renderedBubble: finalFixtureSnap.bubble,
  };
  pass('临时测试文件夹正确性回归通过（totalBytes / visited / 五桶和=total / 真实目录扫描来源）', {
    totalBytes: comp.totalBytes,
    visited: comp.visited,
    source: comp.source,
    elapsedMs: comp.elapsedMs,
    categories: catMap,
    bubbleLine1: finalFixtureSnap.bubble.lines[0],
  });

  // 4) 窗口控制按钮不倒退（最大化/还原、最小化、关闭干净退出）
  await evaluate('document.getElementById("btn-win-max").click()');
  await sleep(300);
  const afterMax = await evaluate('window.__dashao.windowAction("isMaximized")');
  assert(afterMax.ok && afterMax.maximized === true, `maximize failed: ${JSON.stringify(afterMax)}`);
  await evaluate('document.getElementById("btn-win-max").click()');
  await sleep(300);
  const afterRestore = await evaluate('window.__dashao.windowAction("isMaximized")');
  assert(afterRestore.ok && afterRestore.maximized === false, `restore failed: ${JSON.stringify(afterRestore)}`);

  await evaluate('document.getElementById("btn-win-min").click()');
  await sleep(350);
  const afterMinWin32 = queryWin32WindowState(app.pid, winProbe.hwnd);
  assert(afterMinWin32.found && afterMinWin32.iconic === true, `minimize failed: ${JSON.stringify(afterMinWin32)}`);
  pass('标题栏窗口按钮不倒退（最大化/还原 + 最小化）', {
    maximized: afterMax.maximized,
    restored: !afterRestore.maximized,
    minimizedIconic: afterMinWin32.iconic,
  });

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
  pass('标题栏关闭按钮不倒退（进程干净退出 code=0）', exitInfo);

  report.exceptions = exceptions;
  report.appExit = appExit;
  assert(exceptions.length === 0, `Runtime exceptions: ${exceptions.join(' | ')}`);
  report.ok = true;
} catch (err) {
  report.ok = false;
  report.error = String(err && err.stack ? err.stack : err);
  console.error('MFT ENGINE VERIFY FAILED:', report.error);
} finally {
  writeFileSync(join(verifyDir, 'mft-engine-verify-report.json'), JSON.stringify(report, null, 2), 'utf8');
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
console.log('ALL MFT ENGINE VERIFY CHECKS PASSED');
