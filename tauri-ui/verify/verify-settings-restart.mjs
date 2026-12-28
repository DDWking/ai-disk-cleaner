// 真实 Tauri 进程重启持久化 + 真实 Rust 后端无 Key 测试连接 + 两处配置互通验收脚本
// 启动真实编译产物 dashao-huo-tauri.exe 两次（共享隔离临时配置目录 DASHAOHUO_TAURI_CONFIG_DIR，不污染本机 AppData）：
//   进程 #1：验证初始未配置 → 实测 Rust test_ai_connection 无 key 返回中文人话错误 → 保存配置落盘 → 验证 ai-config.json 落盘 → 正常退出；
//   进程 #2：重新启动应用进程 → 验证启动自动水合后设置页、快速配置栏与气泡模型名均保留原配置 → 正常退出并清理临时目录。
import { spawn, execSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const verifyDir = fileURLToPath(new URL('.', import.meta.url));
const uiRoot = resolve(verifyDir, '..');
const primaryExePath = join(uiRoot, 'src-tauri', 'target', 'debug', 'dashao-huo-tauri.exe');
const nonElevatedHostPath = join(uiRoot, 'src-tauri', 'target', 'debug', 'examples', 'tauri_settings_restart_host.exe');
let activeExePath = primaryExePath;
let exeMode = 'primary-debug-exe';
const configDir = mkdtempSync(join(tmpdir(), 'tauri-ai-config-restart-'));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function assert(cond, msg) {
  if (!cond) throw new Error('ASSERT FAILED: ' + msg);
}

async function launchTauriSession(cdpPort, tag, exeOverride = null) {
  const targetExe = exeOverride || activeExePath;
  const udfDir = mkdtempSync(join(tmpdir(), `tauri-restart-udf-${tag}-`));
  const app = spawn(targetExe, [], {
    cwd: join(uiRoot, 'src-tauri'),
    env: {
      ...process.env,
      DASHAOHUO_TAURI_CONFIG_DIR: configDir,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${cdpPort}`,
      WEBVIEW2_USER_DATA_FOLDER: udfDir,
    },
    stdio: 'ignore',
  });
  let ws = null;
  let spawnErr = null;
  app.on('error', (err) => {
    spawnErr = err;
  });

  const cleanup = async () => {
    try { if (ws) ws.close(); } catch {}
    if (app.pid) {
      try {
        execSync(`powershell -NoProfile -Command "Get-Process -Id ${app.pid} -ErrorAction SilentlyContinue | ForEach-Object { $_.CloseMainWindow() | Out-Null }"`, { stdio: 'ignore' });
      } catch {}
      await sleep(1400);
      try {
        if (app.exitCode === null) {
          execSync(`taskkill /PID ${app.pid} /T /F`, { stdio: 'ignore' });
        }
      } catch {}
      await sleep(400);
    }
    try { rmSync(udfDir, { recursive: true, force: true }); } catch {}
  };

  try {
    let targets = null;
    for (let i = 0; i < 80; i++) {
      if (spawnErr) throw spawnErr;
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
    if (!targets || !targets.length) {
      throw new Error(`Tauri WebView2 CDP target not found on port ${cdpPort}`);
    }
    const page = targets.find((t) => (t.url || '').includes('tauri.localhost')) || targets[0];
    ws = new WebSocket(page.webSocketDebuggerUrl);
    await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });

    let id = 0;
    const pending = new Map();
    const exceptions = [];
    ws.onmessage = (ev) => {
      const m = JSON.parse(typeof ev.data === 'string' ? ev.data : Buffer.from(ev.data).toString('utf8'));
      if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); }
      else if (m.method === 'Runtime.exceptionThrown') exceptions.push(JSON.stringify(m.params.exceptionDetails).slice(0, 400));
    };
    const send = (method, params = {}) => new Promise((res, rej) => {
      const i = ++id;
      pending.set(i, (m) => (m.error ? rej(new Error(JSON.stringify(m.error))) : res(m.result)));
      ws.send(JSON.stringify({ id: i, method, params }));
    });
    const evaluate = async (expression, awaitPromise = true) => {
      const r = await send('Runtime.evaluate', { expression, awaitPromise, returnByValue: true });
      if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails).slice(0, 800));
      return r.result.value;
    };

    await send('Page.enable');
    await send('Runtime.enable');
    for (let i = 0; i < 120; i++) {
      if (await evaluate('typeof window.__dashao !== "undefined"')) break;
      await sleep(100);
    }
    await evaluate('window.__dashao.ready.then(() => new Promise(r => setTimeout(r, 150))).then(() => true)');
    return { pid: app.pid, send, evaluate, exceptions, cleanup };
  } catch (err) {
    await cleanup();
    throw err;
  }
}

const report = { ok: false, primaryExePath, activeExePath: primaryExePath, exeMode, configDir, process1: {}, process2: {}, diskCheck: {} };

try {
  // ---- 进程 #1：优先拉起主 exe；若非提权 shell 因 requireAdministrator 返回 EACCES，则切换至同库非提权测试宿主（调用同一 dashao_huo_tauri_lib::run()）
  let s1;
  try {
    s1 = await launchTauriSession(9241, 'p1', primaryExePath);
  } catch (err) {
    if (err && err.code === 'EACCES' && existsSync(nonElevatedHostPath)) {
      activeExePath = nonElevatedHostPath;
      exeMode = 'non-elevated-lib-host (same dashao_huo_tauri_lib::run)';
      report.activeExePath = activeExePath;
      report.exeMode = exeMode;
      console.log('INFO: non-elevated shell hit EACCES on requireAdministrator exe; using identical dashao_huo_tauri_lib::run() host:', activeExePath);
      s1 = await launchTauriSession(9241, 'p1', nonElevatedHostPath);
    } else {
      throw err;
    }
  }
  try {
    const init = await s1.evaluate(`(async () => {
      const appInfo = await window.__TAURI__.core.invoke('get_app_info', {});
      const cfg = await window.__TAURI__.core.invoke('get_ai_config', {});
      const noKeyTest = await window.__TAURI__.core.invoke('test_ai_connection', {
        input: { provider: 'deepseek', model: 'deepseek-chat', baseUrl: '', apiKey: '', keepExistingKey: false }
      });
      return { appInfo, cfg, noKeyTest };
    })()`);
    assert(init.appInfo.name === '大扫货' && init.appInfo.version === '0.1.0' && init.appInfo.scanMethod === 'MFT 快速扫描',
      `unexpected appInfo: ${JSON.stringify(init.appInfo)}`);
    assert(init.cfg.saved === false && init.cfg.configured === false && init.cfg.hasApiKey === false && !('apiKey' in init.cfg),
      `initial config must be unconfigured & redacted: ${JSON.stringify(init.cfg)}`);
    assert(init.noKeyTest.ok === false && init.noKeyTest.statusCode === null && init.noKeyTest.message.includes('未配置') && init.noKeyTest.message.includes('密钥'),
      `real Rust test_ai_connection no-key error mismatch: ${JSON.stringify(init.noKeyTest)}`);

    // 切到首页交互态，打开设置页填值并保存（走真实 set_ai_config 落盘 + ai-config-changed 事件同步）
    const saved = await s1.evaluate(`(async () => {
      window.__dashao.frame('home');
      window.__dashao.openSettings('ai');
      for (let i = 0; i < 40; i++) window.__dashao.tickManual(1 / 60);
      const m = document.getElementById('settings-model-input');
      const k = document.getElementById('settings-key-input');
      m.value = 'deepseek-reasoner';
      m.dispatchEvent(new Event('input', { bubbles: true }));
      k.value = 'sk-restart-persist-2026';
      k.dispatchEvent(new Event('input', { bubbles: true }));
      const saveRes = await window.__dashao.saveSettings();
      await new Promise(r => setTimeout(r, 80));
      const st = window.__dashao.getState();
      return { saveResult: saveRes.result, aiConfig: st.aiConfig, localConfig: st.localConfig, settingsDraft: st.settings.draft };
    })()`);

    assert(saved.saveResult && saved.saveResult.ok && saved.saveResult.persisted === true, `save failed: ${JSON.stringify(saved.saveResult)}`);
    assert(saved.aiConfig.provider === 'deepseek' && saved.aiConfig.model === 'deepseek-reasoner' && saved.aiConfig.hasApiKey === true && saved.aiConfig.apiKeyLen === 23 && saved.aiConfig.configured === true,
      `aiConfig after save mismatch: ${JSON.stringify(saved.aiConfig)}`);
    assert(saved.localConfig.model === 'deepseek-reasoner' && saved.localConfig.hasApiKey === true && saved.localConfig.savedKeyLen === 23,
      `quick config did not sync in process 1: ${JSON.stringify(saved.localConfig)}`);
    assert(s1.exceptions.length === 0, `process 1 exceptions: ${s1.exceptions.join(';')}`);
    report.process1 = { pid: s1.pid, init, saved };
    console.log('PASS: 进程 #1 初始态 + 真实 Rust 无 Key 测试错误 + 保存落盘 + 同进程双入口同步通过');
  } finally {
    await s1.cleanup();
  }

  // 验证磁盘 JSON 文件确实写入配置目录
  const cfgFile = join(configDir, 'ai-config.json');
  assert(existsSync(cfgFile), `ai-config.json missing at ${cfgFile}`);
  const diskJson = JSON.parse(readFileSync(cfgFile, 'utf8'));
  assert(
    diskJson.provider === 'deepseek' &&
      diskJson.model === 'deepseek-reasoner' &&
      diskJson.baseUrl === 'https://api.deepseek.com/v1' &&
      diskJson.apiKey === 'sk-restart-persist-2026' &&
      diskJson.saved === true,
    `disk ai-config.json mismatch`,
  );
  report.diskCheck = {
    exists: true,
    provider: diskJson.provider,
    model: diskJson.model,
    baseUrl: diskJson.baseUrl,
    keyLen: diskJson.apiKey.length,
    saved: diskJson.saved,
  };
  console.log('PASS: 磁盘 ai-config.json 真实落盘校验通过');

  // ---- 进程 #2：重启全新 Tauri 进程，验证配置自动水合仍在（设置页 + 快速配置栏 + 气泡模型名 + 脱敏）
  const s2 = await launchTauriSession(9242, 'p2');
  try {
    const afterRestart = await s2.evaluate(`(async () => {
      const directCfg = await window.__TAURI__.core.invoke('get_ai_config', {});
      const st0 = window.__dashao.getState();
      // 扫描临时配置目录本身（单文件毫秒级扫完），切到真实 complete 态以验证完成气泡与开始分析气泡均显示持久化模型名
      await window.__dashao.startScan(${JSON.stringify(configDir)});
      for (let i = 0; i < 60; i++) {
        if (window.__dashao.getState().scan.status === 'complete') break;
        await new Promise(r => setTimeout(r, 50));
      }
      window.__dashao.frame('home');
      const stComplete = window.__dashao.getState();
      window.__dashao.openSettings('ai');
      for (let i = 0; i < 40; i++) window.__dashao.tickManual(1 / 60);
      const stSettings = window.__dashao.getState();
      window.__dashao.closeSettings();
      for (let i = 0; i < 40; i++) window.__dashao.tickManual(1 / 60);
      window.__dashao.frame('ready');
      const stReady = window.__dashao.getState();
      return {
        directCfg,
        bootAiConfig: st0.aiConfig,
        settingsDraft: stSettings.settings.draft,
        settingsOverlay: {
          modelValue: stSettings.settings.overlay.modelValue,
          keyType: stSettings.settings.overlay.keyType,
          keyLen: stSettings.settings.overlay.keyLen,
          urlValue: stSettings.settings.overlay.urlValue,
        },
        quickConfig: stSettings.localConfig,
        completeBubbleLines: stComplete.bubble ? stComplete.bubble.lines : [],
        readyBubbleLines: stReady.bubble ? stReady.bubble.lines : [],
      };
    })()`);

    assert(
      afterRestart.directCfg.saved === true &&
        afterRestart.directCfg.configured === true &&
        afterRestart.directCfg.provider === 'deepseek' &&
        afterRestart.directCfg.model === 'deepseek-reasoner' &&
        afterRestart.directCfg.hasApiKey === true &&
        afterRestart.directCfg.apiKeyLen === 23 &&
        !('apiKey' in afterRestart.directCfg),
      `process 2 direct get_ai_config failed: ${JSON.stringify(afterRestart.directCfg)}`,
    );
    assert(
      afterRestart.bootAiConfig.configured === true &&
        afterRestart.bootAiConfig.modelBadge === 'DeepSeek · deepseek-reasoner',
      `process 2 boot hydration failed: ${JSON.stringify(afterRestart.bootAiConfig)}`,
    );
    assert(
      afterRestart.settingsDraft.model === 'deepseek-reasoner' &&
        afterRestart.settingsDraft.hasSavedKey === true &&
        afterRestart.settingsDraft.savedKeyLen === 23 &&
        afterRestart.settingsOverlay.modelValue === 'deepseek-reasoner' &&
        afterRestart.settingsOverlay.keyType === 'password' &&
        afterRestart.settingsOverlay.keyLen === 0,
      `process 2 settings UI did not restore persisted config cleanly: ${JSON.stringify(afterRestart)}`,
    );
    assert(
      afterRestart.quickConfig.model === 'deepseek-reasoner' &&
        afterRestart.quickConfig.hasApiKey === true &&
        afterRestart.quickConfig.savedKeyLen === 23,
      `process 2 quick config did not restore persisted config: ${JSON.stringify(afterRestart.quickConfig)}`,
    );
    assert(
      afterRestart.completeBubbleLines.some((l) => l.includes('DeepSeek · deepseek-reasoner')),
      `process 2 scanComplete bubble missing persisted model badge: ${JSON.stringify(afterRestart.completeBubbleLines)}`,
    );
    assert(
      afterRestart.readyBubbleLines.some((l) => l.includes('DeepSeek · deepseek-reasoner')),
      `process 2 ready bubble missing persisted model badge: ${JSON.stringify(afterRestart.readyBubbleLines)}`,
    );
    assert(s2.exceptions.length === 0, `process 2 exceptions: ${s2.exceptions.join(';')}`);
    report.process2 = { pid: s2.pid, afterRestart };
    console.log('PASS: 进程 #2 重启后配置仍在（设置页/快速配置栏/气泡模型名全量自动恢复，且 IPC 永不回传明文密钥）');
  } finally {
    await s2.cleanup();
  }

  report.ok = true;
} catch (err) {
  report.ok = false;
  report.error = String(err && err.stack ? err.stack : err);
  console.error('RESTART PERSISTENCE VERIFY FAILED:', report.error);
} finally {
  writeFileSync(join(verifyDir, 'settings-restart-verify-report.json'), JSON.stringify(report, null, 2), 'utf8');
  try { rmSync(configDir, { recursive: true, force: true }); } catch {}
}
if (!report.ok) process.exit(1);
console.log('REAL TAURI RESTART PERSISTENCE VERIFY PASSED!');
