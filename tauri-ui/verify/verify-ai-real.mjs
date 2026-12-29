// Offline, event-driven desktop IPC double. Chrome uses a pipe and local files, without discovery polling.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const p4 = process.argv.includes('--p4');
const profile = mkdtempSync(join(tmpdir(), 'tauri-ai-real-'));
const chrome = spawn(process.env.CHROME_PATH || 'C:/Program Files/Google/Chrome/Application/chrome.exe', [
  '--headless=new', '--no-first-run', '--no-default-browser-check', '--disable-background-networking',
  '--disable-accelerated-2d-canvas', '--allow-file-access-from-files', '--remote-debugging-pipe', `--user-data-dir=${profile}`, 'about:blank',
], { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'], windowsHide: true });
let seq = 0, sessionId, buffer = '', loaded;
const pending = new Map(), errors = [], checks = [];
chrome.stdio[4].setEncoding('utf8').on('data', chunk => {
  const frames = (buffer + chunk).split('\0');
  buffer = frames.pop();
  for (const frame of frames) {
    const m = JSON.parse(frame);
    if (m.method === 'Network.requestWillBeSent' && /^(https?|wss?):/.test(m.params.request.url)) network.push(m.params.request.url);
    if (m.method === 'Page.loadEventFired') loaded?.();
    if (m.method === 'Runtime.exceptionThrown') errors.push(m.params.exceptionDetails.exception?.description);
    const p = pending.get(m.id);
    if (!p) continue;
    pending.delete(m.id);
    if (m.error) p.reject(new Error(m.error.message)); else p.resolve(m.result);
  }
});
function send(method, params = {}) {
  return new Promise((resolve, reject) => {
    const id = ++seq;
    pending.set(id, { resolve, reject });
    chrome.stdio[3].write(JSON.stringify({ id, method, params, sessionId }) + '\0');
  });
}
async function run(expression) {
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
  return r.result.value;
}
async function check(name, expression) {
  const value = await run(expression);
  assert.equal(value, true, `${name}: ${JSON.stringify(await run('[state().stage,state().bubble,state().analysis,panel().innerText, document.getElementById("ai-notice").textContent, mock.calls.slice(-5)]'))}`);
  checks.push(name);
  console.log('PASS', name);
}
async function shot(name) {
  const { data } = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(new URL(`${p4 ? 'p4' : 'p3'}-${name}.png`, import.meta.url), Buffer.from(data, 'base64'));
}
const ringLockDir = new URL('./ai-running-gap/ring-lock/', import.meta.url);
async function shotRingLock(name) {
  mkdirSync(ringLockDir, { recursive: true });
  const { data } = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(new URL(`${name}.png`, ringLockDir), Buffer.from(data, 'base64'));
}
function install() {
  const handlers = new Map();
  const emit = (name, payload) => handlers.get(name)?.forEach(fn => fn({ payload }));
  const drives = ['C','D'].map(key => ({ key, letter: key + ':', root: key + ':\\', label: '固定盘', totalBytes: 8000000000, freeBytes: 4000000000 }));
  let scanId = 0, root, event, generation = 0, seq = 0, ticket = 0;
  const calls = [], targets = [], buckets = ['cache', 'app', 'sys', 'data', 'other'];
  const settings = { provider:'deepseek', model:'offline-model', baseUrl:'https://example.invalid/v1', saved:false, hasApiKey:false, apiKeyLen:0, configured:false };
  const receipt = { publicationId:'ledger-7', publishedAt:1798340390, scopeTotal:100,
    summary:{suggested:33, review:34, protected:32, insufficient:1, selected:0} };
  const rows = Array.from({length:99}, (_,i) => ({ objectId:`id${i}`, displayName:`样例目录 ${i}`,
    displayPath:'X:\\'+ '多层路径\\'.repeat(30)+`样例目录 ${i}`, bytes:1234567 + i * 4567,
    shareBytes:1234567 + i * 4567, attributionStatus:'trusted', bucket:buckets[i%5],
    source:'ai', purpose:`离线工具资源 ${i}`, reason:'本层发现安装包与下载缓存。', impact:'移除后可能需要重新下载。',
    verdict:i<33?'suggested':i<67?'review':'protected', facts:['完整目录','本层 安装包：4','环境：应用目录'], selected:false,
    allowedActions:i<33?['locate','keep','add']:['locate','keep'] }));
  const jobs = (type, checked, failed = 0, checking = 0, extra = {}) => {
    const total = extra.total ?? 100;
    const pct = extra.percent ?? (total > 0 ? Math.min(95, Math.floor(checked * 100 / total)) : 0);
    event = { scanId, jobId:`job-${generation}`, generation, seq:++seq, type, payload:{ total, checked, cached:Math.min(checked,7),
      failed, checking, notStarted:Math.max(0, total-checked-failed-checking), saved:checked, percent:pct, requests:6, reportedRequests:5,
      totalTokens:2321, promptTokens:1222, completionTokens:1099, gaps:Array.from({length:failed},(_,i)=>({objectId:`failed-${i}`, displayName:`未响应目录 ${i}`, reason:'缺少影响说明'})), ...extra } };
    emit('ai-analysis-event', event);
  };
  window.__TAURI__ = {
    event:{listen:async (name,fn)=>{ handlers.set(name,[...(handlers.get(name)||[]),fn]); return ()=>{}; }},
    core:{invoke:async (cmd,args)=>{
      if (cmd==='get_ai_config') return settings;
      if (cmd==='list_drives') return drives;
      if (cmd==='start_scan') { root=args.path||drives[0].root; return {scanId:++scanId,root}; }
      if (!cmd.startsWith('ai_')) return null;
      calls.push({cmd,args});
      if (cmd==='ai_prepare') return { configured:true,provider:'离线服务', model:settings.model, scope:{scanId,generation:scanId,total:mock.empty?0:100,
        byBucket:{cache:20,app:20,sys:20,data:20,other:20}}, evidenceReady:true, ticket:mock.empty?null:`ticket-${++ticket}`,
        evidenceTypes:['请求内编号','过滤后目录名','固定环境标签','本层类型计数'], scanGaps:{skipped:3,incomplete:true,needsIndex:false,truncated:false},
        exclusions:{missingOrLink:3}, recovery:mock.recovery, publications:mock.versions||[],refreshBillingNotice:'重新识别会跳过响应缓存，重新请求全部目录并产生费用。' };
      if (cmd==='ai_start'||cmd==='ai_reidentify') {
        if (mock.delayStartMs > 0) await new Promise(r => setTimeout(r, mock.delayStartMs));
        if (mock.expireNextStart) { mock.expireNextStart = false; throw '确认票据已过期，请重新确认'; }
        if (args.ticket!==`ticket-${ticket}`) throw '确认票据不匹配或已失效';
        generation++; seq=0;
        if (mock.instantSnapshotPublish) {
          mock.instantSnapshotPublish = false;
          jobs('published', 230, 0, 0, { ...receipt, total: 230, percent: 100 });
          return event.jobId;
        }
        if (mock.deferFirstPacket) {
          mock.deferFirstPacket = false;
          mock._pendingStartJobId = `job-${generation}`;
          mock._snapshotGate = new Promise(resolve => { mock._releaseSnapshot = resolve; });
          return mock._pendingStartJobId;
        }
        if (mock.initialZero) {
          mock.initialZero = false;
          jobs('running', 0, 0, 12, { total: 230, percent: 0 });
          return event.jobId;
        }
        jobs('running',60,0,2); return event.jobId;
      }
      if (cmd==='ai_snapshot') {
        if (mock._snapshotGate) {
          const gate = mock._snapshotGate;
          mock._snapshotGate = null;
          await gate;
        }
        return event;
      }
      if (cmd==='ai_pause') {
        if (event?.payload?.total && event.payload.total !== 100) {
          jobs('pausing', event.payload.checked, event.payload.failed, event.payload.checking, { total: event.payload.total });
          jobs('paused', event.payload.checked, event.payload.failed, 0, { total: event.payload.total });
        } else {
          jobs('pausing',60,0,2); jobs('paused',62);
        }
      }
      if (cmd==='ai_resume') { targets.push(event.type==='saveFailed'?[]:['unstarted',event.payload.notStarted]); jobs(event.type==='saveFailed'?'saving':'running',event.payload.checked,event.payload.failed,0,{total:event.payload.total}); }
      if (cmd==='ai_retry_failed') { targets.push(event.payload.gaps.map(g=>g.objectId)); jobs('running',event.payload.checked,0,event.payload.failed,{total:event.payload.total}); }
      if (cmd==='ai_abandon_failed') {
        if (event.type!=='incomplete') throw '当前任务状态不允许此操作或没有对应目标';
        const abandoned = (event.payload.failed||0) + (event.payload.notStarted||0) + (event.payload.checking||0);
        const nextReceipt = { ...receipt, summary: { ...receipt.summary, insufficient: (receipt.summary.insufficient||0) + abandoned } };
        jobs('saving', event.payload.total, 0, 0);
        jobs('published', event.payload.total, 0, 0, { ...nextReceipt, percent: 100 });
        return null;
      }
      if (cmd==='ai_cancel') jobs('cancelled',60);
      if (cmd==='ai_clear_checkpoints') mock.recovery=null;
      if (mock.review && ['ai_ask','ai_plan'].includes(cmd)) return mock.review(cmd,args,rows);
      if (cmd==='ai_items') {
        if ((args.publicationId!==receipt.publicationId && !mock.versions?.some(v=>v.publicationId===args.publicationId)) || mock.stale) throw '本机版本已失效';
        const items=rows.filter(v=>args.bucket==='all'||v.bucket===args.bucket);
        const start=Number(args.cursor?.split(':').at(-1)||0);
        return {items:items.slice(start,start+40), nextCursor:items.length>start+40?`${args.publicationId}:${args.bucket}:${start+40}`:null};
      }
      return null;
    }},
  };
  window.state=()=>__dashao.getState();
  window.panel=()=>document.getElementById('ai-result');
  window.bar=()=>document.getElementById('ai-control');
  window.notice=()=>document.getElementById('ai-notice');
  window.has=text=>panel().innerText.includes(text);
  window.bubbleText=()=>(state().bubble?.lines||[]).join(' | ');
  window.hasBubble=text=>bubbleText().includes(text);
  window.hasBubbleBtn=(key,label)=>(state().bubble?.buttons||[]).some(b=>b.key===key && (!label || b.label.includes(label)));
  window.noReidentify=()=>!panel().innerText.includes('重新识别') && !(state().bubble?.lines||[]).join(' ').includes('重新识别') && !(state().bubble?.buttons||[]).map(b=>b.label).join(' ').includes('重新识别');
  window.btn=(action,value)=>[...document.querySelectorAll('[data-action]')].find(b=>b.dataset.action===action && (value==null||b.dataset.value===value));
  window.mock = { calls,targets,jobs,receipt,
    rows, delayStartMs: 0, expireNextStart: false, deferFirstPacket: false, instantSnapshotPublish: false, initialZero: false,
    _snapshotGate: null, _releaseSnapshot: null, _pendingStartJobId: null,
    releaseFirstPacket(checked = 60, failed = 0, checking = 2, extra = {}) {
      jobs('running', checked, failed, checking, extra);
      if (mock._releaseSnapshot) {
        const fn = mock._releaseSnapshot;
        mock._releaseSnapshot = null;
        fn();
      }
    },
    advance(sec, hz = 60) {
      const steps = Math.max(1, Math.ceil(sec * hz));
      const dt = 1 / hz;
      let s = state();
      for (let i = 0; i < steps; i++) s = __dashao.tickManual(dt);
      return s;
    },
    count:cmd=>calls.filter(c=>c.cmd===cmd).length,
    config(model){Object.assign(settings,{saved:true,hasApiKey:true,apiKeyLen:14,configured:!!model,model});emit('ai-config-changed',settings);},
    finish(){
      emit('scan-complete',{scanId,root,totalBytes:640684032,visited:150,skipped:3,unreadable:3,elapsedMs:531,source:'目录扫描',sourceKind:'Directory',
        categories:buckets.map((id,i)=>({id,bytes:[104857600,209715200,104857600,209715200,11538432][i]})),children:[]});
      emit('scan-enhanced',{scanId,generation:scanId,evidenceReady:true});
    },
    click(key){const b=state().bubble?.buttons?.find(b=>b.key===key);if(!b)throw Error('missing bubble btn '+key+': '+JSON.stringify(state().bubble));__dashao.clickLogical(b.r.x+b.r.w/2,b.r.y+b.r.h/2);},
    clickBubbleBlank(){const b=state().bubble;if(!b)throw Error('missing bubble');__dashao.clickLogical(b.x+20,b.y+20);},
    blade(){const p=state().blade.centerLogical;__dashao.clickLogical(p.x,p.y);},
    staleEvents(){for(const delta of [{generation:90},{scanId:110},{jobId:'old'},{seq:1}])emit('ai-analysis-event',{...event,seq:seq+1,...delta,type:'published',payload:receipt});},
    skip(){seq++; jobs('incomplete',95,2);},
    invalidPublish(){emit('ai-analysis-event',{...event,seq:seq+1,type:'published',payload:{total:230,checked:230,percent:100,publicationId:'bad-receipt'}});},
    publish(){jobs('published',100,0,0,{...receipt,percent:100});},
    progress(p){return state().center[0].B===String(p) && state().center[0].U==='%' && Math.abs(state().blade.ang-339.5-3.6*p)<.01;},
    screenPose(){
      const {stageMetrics:m, ringPose:r} = state();
      return {
        cx: m.stageX + r.cx * m.viewScale,
        cy: m.stageY + r.cy * m.viewScale,
        radius: 208 * m.viewScale * r.s,
        logicalCx: r.cx,
        logicalCy: r.cy,
        s: r.s,
        scale: m.viewScale,
        vpW: m.vpW,
        vpH: m.vpH,
      };
    },
    measureSceneBounds(){
      const canvas = document.getElementById('stage');
      const ctx = canvas.getContext('2d');
      const dpr = window.devicePixelRatio || 1;
      const labels = [];
      const origFillText = ctx.fillText;
      ctx.fillText = function(text, x, y, ...rest) {
        if (['系统', '其他', '缓存与残留', '应用与游戏', '个人数据'].includes(text)) {
          const mt = ctx.measureText(text);
          const tf = ctx.getTransform();
          const lx0 = x - mt.actualBoundingBoxLeft;
          const ly0 = y - mt.actualBoundingBoxAscent;
          const lx1 = x + mt.actualBoundingBoxRight;
          const ly1 = y + mt.actualBoundingBoxDescent;
          const p0x = (tf.a * lx0 + tf.c * ly0 + tf.e) / dpr;
          const p0y = (tf.b * lx0 + tf.d * ly0 + tf.f) / dpr;
          const p1x = (tf.a * lx1 + tf.c * ly1 + tf.e) / dpr;
          const p1y = (tf.b * lx1 + tf.d * ly1 + tf.f) / dpr;
          labels.push({
            name: text,
            left: Math.min(p0x, p1x),
            top: Math.min(p0y, p1y),
            right: Math.max(p0x, p1x),
            bottom: Math.max(p0y, p1y),
          });
        }
        return origFillText.call(this, text, x, y, ...rest);
      };
      try { __dashao.tickManual(0); } finally { ctx.fillText = origFillText; }
      const pEl = panel();
      const bEl = document.getElementById('ai-control');
      const toRect = el => {
        if (!el || el.hidden) return null;
        const r = el.getBoundingClientRect();
        return { left: r.left, top: r.top, right: r.right, bottom: r.bottom, width: r.width, height: r.height };
      };
      const pRect = toRect(pEl);
      const bRect = toRect(bEl);
      const pose = mock.screenPose();
      const { stageMetrics: m } = state();
      const circleClearance = (rect, cx, cy, rad) => {
        if (!rect) return null;
        const nearX = Math.max(rect.left, Math.min(cx, rect.right));
        const nearY = Math.max(rect.top, Math.min(cy, rect.bottom));
        return Math.hypot(nearX - cx, nearY - cy) - rad;
      };
      const rectsOverlap = (a, b) => Boolean(a && b && a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top);
      const topbarRect = {
        left: m.stageX + 34 * m.viewScale,
        top: m.headerTopY + 34 * m.viewScale,
        right: m.stageX + 448 * m.viewScale,
        bottom: m.headerTopY + 80 * m.viewScale,
      };
      const article = pEl.querySelector('article');
      return {
        pose,
        layout: pEl.dataset.layout || null,
        compact: pEl.dataset.compact === '1',
        hasCompactDetails: Boolean(pEl.querySelector('.ai-compact-details')),
        panel: pRect,
        bar: bRect,
        labels,
        ringClearance: circleClearance(pRect, pose.cx, pose.cy, 208 * pose.scale * pose.s),
        bladeClearance: circleClearance(pRect, pose.cx, pose.cy, 252 * pose.scale * pose.s),
        labelOverlaps: labels.filter(l => rectsOverlap(pRect, l)).map(l => l.name),
        barOverlap: rectsOverlap(pRect, bRect),
        topbarOverlap: rectsOverlap(pRect, topbarRect),
        articleOverflow: article ? article.scrollWidth - article.clientWidth : 0,
      };
    },
    point(){const {stageMetrics:m,arcs,ringPose:r}=state(),a=arcs.find(a=>a.cat==='cache');const t=(a.a0+a.a1)*Math.PI/360;
      return { x:m.stageX+(r.cx+165*Math.cos(t)*r.s)*m.viewScale, y:m.stageY+(r.cy+165*Math.sin(t)*r.s)*m.viewScale };},
  };
}
const timer=setTimeout(()=>{console.error('P3 timeout',errors);chrome.kill();process.exitCode=1;},120000);
const geometries=[],network=[];

const settle=()=>run('new Promise(done=>setTimeout(()=>requestAnimationFrame(()=>requestAnimationFrame(()=>done(true))),25))');
async function clickAt({x,y}) {
  for (const type of ['mouseMoved','mousePressed','mouseReleased']) await send('Input.dispatchMouseEvent',{type,x,y,button:'left',clickCount:1});
  await settle();
}
async function press(action,value=null) {
  const p=await run(`(()=>{const b=btn(${JSON.stringify(action)},${JSON.stringify(value)});if(!b||b.disabled)throw Error('missing ${action}: '+panel().innerText);b.scrollIntoView({block:'nearest'}); const r=b.getBoundingClientRect(); const x=r.x+r.width/2,y=r.y+r.height/2;return {x,y,hit:b.contains(document.elementFromPoint(x,y))};})()`);
  assert.equal(p.hit,true,`${action} ${JSON.stringify(p)}`);
  await clickAt(p);
}
async function viewport(width,height,deviceScaleFactor=1){
  await send('Emulation.setDeviceMetricsOverride',{width,height,deviceScaleFactor,mobile:false});
  await settle();
}
const ringLockMeasurements = { states960: {}, viewports: [], laneTransitions: {} };
async function assertRingLocked(label, basePose) {
  const p = await run('mock.screenPose()');
  const dcx = p.cx - basePose.cx;
  const dcy = p.cy - basePose.cy;
  const dr = p.radius - basePose.radius;
  assert.ok(Math.abs(dcx) < 0.01 && Math.abs(dcy) < 0.01 && Math.abs(dr) < 0.01,
    `ring lock failed at ${label}: dcx=${dcx}, dcy=${dcy}, dr=${dr}, cur=${JSON.stringify(p)}, base=${JSON.stringify(basePose)}`);
  checks.push(`ring-lock:${label}`);
  console.log('PASS', `ring-lock:${label}`);
  return { ...p, dcx, dcy, dr };
}
try {
  const {targetId}=await send('Target.createTarget',{url:'about:blank'});
  ({sessionId}=await send('Target.attachToTarget',{targetId,flatten:true}));
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Network.enable');
  await send('Network.setBlockedURLs',{urls:['http://*','https://*','ws://*','wss://*']});
  await send('Emulation.setDeviceMetricsOverride',{width:960,height:600,deviceScaleFactor:1,mobile:false});
  await send('Page.addScriptToEvaluateOnNewDocument',{source:`(${install.toString()})()`});
  const load=new Promise(resolve=>{loaded=resolve;});
  await send('Page.navigate',{url:new URL('../dist/index.html?noscan=1',import.meta.url).href});
  await load;
  await run('(async()=>{await __dashao.ready;await document.fonts.ready;await __dashao.startScan();mock.finish()})()');
  if (p4) {
    const { verifyReview } = await import('./verify-ai-review.mjs');
    await verifyReview({send,run,check,shot,press,clickAt,viewport,settle});
  } else {
  await check('missing key guides without request',`(()=>{mock.click('go');return !mock.calls.length && panel().hidden && !notice().hidden})()`);
  await run(`__dashao.frame('home');mock.config('');__dashao.action('start')`);
  await check('missing model',`!mock.calls.length && panel().hidden`);
  await run(`__dashao.closeSettings();mock.config('offline-model');for(let i=0;i<40;i++)__dashao.tickManual(1/60)`);
  await settle();
  const readyPose960 = await run(`mock.screenPose()`);
  const ringCxBeforeConfirm = readyPose960.logicalCx;
  ringLockMeasurements.states960.ready = { ...readyPose960, dcx: 0, dcy: 0, dr: 0 };

  // 1) 画布冒泡 confirming 契约：同气泡原地变高、不弹 DOM 面板、不挤压圆环、文案全来自同一次 prepare
  await run(`mock.click('start')`);
  await settle();
  await check('canvas confirming bubble replaces DOM confirm panel with real prepare values',`(()=>{
    const s = state(), b = s.bubble, t = (b?.lines||[]).join(' | ');
    const btns = (b?.buttons||[]).map(x => x.key + ':' + x.label);
    return b?.kind==='confirming' && panel().hidden && Math.abs(s.ringPose.cx - ${ringCxBeforeConfirm}) < 0.01
      && btns.includes('cancelConfirm:取消') && btns.includes('confirmOk:确认分析整个磁盘')
      && t.includes('我想分析整个磁盘') && t.includes('C:') && t.includes('0.6 GB') && t.includes('5 类')
      && t.includes('100 个目录') && t.includes('离线服务') && t.includes('offline-model')
      && t.includes('脱敏') && t.includes('默认 0 勾选') && t.includes('仅给建议') && t.includes('可能分多次请求计费')
      && noReidentify() && mock.count('ai_start')===0;
  })()`);
  await shot('confirm');
  ringLockMeasurements.states960.confirming = await assertRingLocked('confirming', readyPose960);

  // 2) 空白区点击 + 橙色拨片泛化点击 + 未聚焦回车均不得静默触发付费启动
  await run(`mock.clickBubbleBlank(); mock.blade(); window.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter'}));`);
  await settle();
  await check('blank bubble, blade click and unfocused Enter never start paid analysis',`state().bubble?.kind==='confirming' && mock.count('ai_start')===0 && panel().hidden`);

  // 3) 点击「取消」收回 ready，零 ai_start
  await run(`mock.click('cancelConfirm')`);
  await settle();
  await check('cancel confirming button: returns to ready with zero paid request',`state().bubble?.kind==='scanComplete' && mock.count('ai_start')===0 && mock.count('ai_reidentify')===0 && panel().hidden`);

  // 4) 停靠拨片打开 confirming 后按 Esc 等于取消，零 ai_start
  await run(`mock.blade()`);
  await settle();
  await check('blade on ready opens canvas confirming',`state().bubble?.kind==='confirming' && panel().hidden && mock.count('ai_start')===0`);
  await run(`window.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape'}))`);
  await settle();
  await check('Esc cancels confirming with zero paid request',`state().bubble?.kind==='scanComplete' && mock.count('ai_start')===0 && panel().hidden`);

  // 5) 票过期（TTL 到期）作废回 ready，绝不自动补发
  await run(`mock.click('start')`);
  await settle();
  const prepBeforeExpire = await run(`mock.count('ai_prepare')`);
  await run(`for(let i=0;i<605;i++) __dashao.tickManual(0.5);`);
  await settle();
  await check('ticket TTL expiry invalidates confirming without auto-reissue',`state().bubble?.kind==='scanComplete' && mock.count('ai_start')===0 && mock.count('ai_prepare')===${prepBeforeExpire} && notice().textContent.includes('过期')`);

  // 6) 配置变化时 confirming 作废回 ready 并刷新文案，绝不自动补发
  await run(`mock.click('start')`);
  await settle();
  await run(`mock.config('offline-model-v2')`);
  await settle();
  await check('config change invalidates confirming and refreshes model text without auto-start',`state().bubble?.kind==='scanComplete' && state().bubble.lines.join(' ').includes('offline-model-v2') && mock.count('ai_start')===0`);
  await run(`mock.config('offline-model')`);
  await settle();

  // 7) 明确点击「确认分析整个磁盘」并连点两次（launching 置位防连点）→ ai_start 恰 1 次，先查首包前(preparing)再放行首包进 running
  await run(`mock.delayStartMs = 40; mock.deferFirstPacket = true; mock.click('start')`);
  await settle();
  await run(`mock.click('confirmOk'); mock.click('confirmOk');`);
  await run(`new Promise(r=>setTimeout(r,80))`);
  await settle();
  await run(`mock.delayStartMs = 0`);
  await check('pre-first-packet (preparing) keeps ring locked with running bubble and hidden DOM panel/bar',`state().analysis.phase==='preparing' && panel().hidden && bar().hidden && state().bubble?.kind==='running' && state().bubble.buttons.length===0 && hasBubble('正在准备')`);
  ringLockMeasurements.states960.prePacket = await assertRingLocked('pre-first-packet', readyPose960);
  await run(`mock.releaseFirstPacket(60, 0, 2)`);
  await settle();
  await check('double-click confirmOk issues ai_start once; running bubble and bottom bar update immediately',`state().analysis.percent===60 && panel().hidden && !bar().hidden && state().bubble?.kind==='running' && state().bubble.buttons.length===0 && hasBubble('已核对 60/100 · 其中缓存 7') && hasBubble('失败 0 · 未开始 38 · 核对中 2') && bar().innerText.includes('分析中') && btn('details')!=null && btn('pause')!=null && mock.count('ai_start')===1 && mock.count('ai_snapshot')===1 && noReidentify()`);
  await run(`mock.advance(4.2, 60)`);
  await check('after smooth cruise catch-up, arc equals center at 60%',`mock.progress(60) && hasBubble('已核对 60/100 · 其中缓存 7') && noReidentify()`);
  // 点「详情」展开查看用量与保存状态，再关闭回运行气泡态
  await press('details');
  await check('details overlay shows token usage and saved status without shifting ring',`!panel().hidden && state().analysis.detailsOpen && has('2321 token') && has('已保存 60 项 · 未发布') && !state().bubble`);
  await press('details');
  await check('closing details restores running bubble',`panel().hidden && !state().analysis.detailsOpen && state().bubble?.kind==='running'`);
  ringLockMeasurements.states960.running = await assertRingLocked('running', readyPose960);
  await shot('running');
  await run('mock.staleEvents()');
  await check('old generation, scan, job and duplicate rejected',`mock.progress(60)&&!mock.count('ai_items')`);
  await press('pause');
  await check('paused: bottom bar collapses, static bubble shows saved count and resume/cancel, visual progress frozen',`mock.progress(60) && bar().hidden && panel().hidden && state().bubble?.kind==='paused' && hasBubble('已暂停') && hasBubble('已保存 62 项 · 未发布') && hasBubbleBtn('resume','继续') && hasBubbleBtn('cancel','取消') && noReidentify()`);
  ringLockMeasurements.states960.paused = await assertRingLocked('paused', readyPose960);
  await shot('paused');
  await run(`mock.click('resume')`);
  await settle();

  // 8) 跳序号补同步 + 进入 incomplete（2 项失败）自动补第 1 轮（无用户点击）
  await run('mock.skip()');
  await settle();
  await check('incomplete auto-retries failed round 1 without user click',`mock.count('ai_snapshot')===2 && mock.count('ai_retry_failed')===1 && JSON.stringify(mock.targets.at(-1))==='["failed-0","failed-1"]' && state().analysis.autoRetry.roundsUsed===1 && !mock.count('ai_items') && noReidentify()`);
  await shot('gaps');

  // 第 1 轮后失败清零、仅剩 3 项未开始 → 静态 incomplete 气泡允许继续未开始项，随后 95% 封顶、saveFailed、发布
  await run(`mock.jobs('incomplete',97)`);
  await settle();
  await check('zero failed after retry: target 95 and static incomplete bubble offers continue-unstarted',`bar().hidden && panel().hidden && state().bubble?.kind==='incomplete' && !hasBubbleBtn('retry') && hasBubbleBtn('resume','继续未开始') && hasBubbleBtn('cancel','取消') && state().analysis.percent===95 && noReidentify()`);
  await run(`mock.advance(3.6, 60)`);
  await check('zero failed after retry: display settles at 95% cap',`!hasBubbleBtn('retry') && hasBubbleBtn('resume','继续未开始') && mock.progress(95) && noReidentify()`);
  ringLockMeasurements.states960.incomplete = await assertRingLocked('incomplete', readyPose960);
  await run(`mock.click('resume')`);
  await settle();
  await run(`mock.jobs('refining',99,0,1)`);
  await check('95% cap while refining',`mock.progress(95) && state().bubble?.kind==='running' && hasBubble('核对中 1')`);
  await shot('cap');
  await run(`mock.jobs('saveFailed',100)`);
  await check('local save failure visible without opening details and blocks publication',`mock.progress(95) && bar().hidden && panel().hidden && state().bubble?.kind==='saveFailed' && hasBubble('本机保存失败') && hasBubbleBtn('resume','仅重试本机保存') && !notice().hidden && !mock.count('ai_items')`);
  await shot('save-failed');
  await run(`mock.click('resume')`);
  await settle();
  await check('save retry has no model targets',`mock.targets.at(-1).length===0 && state().analysis.phase==='saving'`);
  ringLockMeasurements.states960.saving = await assertRingLocked('saving', readyPose960);
  await run('mock.publish()');
  await check('publication receipt enables summary & counts immediately before 95->100 tail finishes',`state().analysis.phase==='summary'&&state().analysis.finishing&&!state().analysis.flashActive&&state().center[0].A==='分析完成'&&state().center[0].B==='95'&&state().center[0].U==='%'&&has('建议整理 33')&&has('待核对 34')&&has('已保护 32')&&has('依据不足 1')&&has('已选 0')&&btn('all')!=null&&noReidentify()&&!btn('prepare','refresh')`);
  await run(`mock.advance(0.25, 60)`);
  await check('publication gates 100 and real counts without reidentify',`mock.progress(100)&&state().analysis.flashActive&&state().center[0].A==='已发布'&&has('建议整理 33')&&has('待核对 34')&&has('已保护 32')&&has('依据不足 1')&&has('已选 0')&&noReidentify()&&!btn('prepare','refresh')`);
  ringLockMeasurements.states960.summary = await assertRingLocked('summary', readyPose960);
  await shot('published');
  // 完整播完 1.5s 发布闪现交接后再进入多视口扇区下钻几何验收（排队下钻契约由 18G 专项检验）
  await run(`mock.advance(1.6, 60)`);
  await check('1.5s flash completes and hands off before multi-viewport drill suite',`!state().analysis.flashActive && state().analysis.displayPhase==='done'`);

  for(const [w,h] of [[960,600],[720,450],[720,900],[1360,620]]){
    await viewport(w,h);
    const vpBasePose = await run('mock.screenPose()');
    await clickAt(await run('mock.point()'));
    await run(`mock.advance(0.85, 60)`);
    await settle();
    await check(`${w}x${h} sector enters in-place drill without lane shift`, `(()=>{ const s=state(), p=mock.screenPose(); return s.analysis.phase==='drill' && s.analysis.bucket==='cache' && s.analysis.drill?.phase==='active' && s.analysis.layoutMode!=='lane' && panel().hidden && !bar().hidden && s.arcs.some(a=>a.drillSegment) && Math.abs(p.cx-${vpBasePose.cx})<0.01 && Math.abs(p.cy-${vpBasePose.cy})<0.01 && Math.abs(p.radius-${vpBasePose.radius})<0.01; })()`);
    await press('tour-next');
    await run(`mock.advance(1.6); window.beforeDetails=state().analysis.drill.tour; window.beforePages=mock.count('ai_items')`);
    await check(`${w}x${h} item and plan controls fit the drill strip`, `(()=>{
      const strip=bar().getBoundingClientRect();
      return [...bar().querySelectorAll('button'),document.querySelector('.ai-orb')].every(b=>{
        const r=b.getBoundingClientRect(); return r.left>=strip.left && r.right<=strip.right && r.top>=strip.top && r.bottom<=strip.bottom
        && b.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));
      });
    })()`);
    await press('tour-details');
    await check(`${w}x${h} explicit bucket detail scrolls to focused ID in clear lane`, `(()=>{
      const a=state().analysis, row=panel().querySelector('.ai-row[aria-current=true]'), r=row.getBoundingClientRect(),
        body=panel().querySelector('article').getBoundingClientRect(), m=state().stageMetrics, pose=state().ringPose;
      return a.phase==='cards' && a.bucket==='cache' && a.layoutMode==='lane' && beforePages===mock.count('ai_items')
        && row.dataset.objectId===beforeDetails.objectId && r.top>=body.top-1 && r.bottom<=body.bottom+1
        && panel().getBoundingClientRect().left>=m.stageX+(pose.cx+330*pose.s)*m.viewScale;
    })()`);
    await run(`mock.advance(2)`);
    await press('close');
    await check(`${w}x${h} details return to same drill and blade`, `(()=>{const t=state().analysis.drill.tour; return panel().hidden && t.objectId===beforeDetails.objectId && t.batchIndex===beforeDetails.batchIndex && t.bladeAng===beforeDetails.bladeAng && !t.autoPending;})()`);
    await run(`window.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape'}))`);
    await run(`mock.advance(0.75, 60)`);
    await settle();
    await check(`${w}x${h} drill Esc returns cleanly to summary`, `state().analysis.phase==='summary' && !panel().hidden && state().analysis.layoutMode!=='lane'`);
    await press('all');
    await check(`${w}x${h} all pages sorted globally`, `has('样例目录 98') && has('1/99') && has('工具资源') && has('移除后') && !has('多层路径') && has('本机证据线索') && mock.calls.at(-1).args.cursor==='ledger-7:all:80'`);
    const g=await run(`(()=>{const p=panel().getBoundingClientRect(),m=state().stageMetrics,r=state().ringPose;return {w:innerWidth,h:innerHeight,right:p.right,bottom:p.bottom,clearance:p.left-m.stageX-(r.cx+330*r.s)*m.viewScale};})()`);
    geometries.push(g);
    assert(g.clearance>=0&&g.right<=w&&g.bottom<=h,JSON.stringify(g));
    await shot(`card-${w}x${h}`);
    await press('path');
    await check('path opt-in and wraps',`has('多层路径') && panel().querySelector('article').scrollWidth<=panel().querySelector('article').clientWidth`);
    await run(`window.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowRight'}))`);
    await check('keyboard switches and collapses path',`has('2/99')&&!has('多层路径')`);
    await press('sort','size');
    await press('select','5');
    await check('list and card share identity',`has('6/99')&&has('离线工具资源 93')`);
    await run(`panel().querySelector('article').scrollTop=10000`);
    if(w===960)await shot('list');
    if (w === 960) {
      const cardsPose = await run('mock.screenPose()');
      assert.ok(cardsPose.cx < readyPose960.cx - 40, `expected cards split lane shift, got ${JSON.stringify(cardsPose)} vs ${JSON.stringify(readyPose960)}`);
      await press('plan');
      await check('plan view keeps split lane active', `state().analysis.phase==='plan' && state().analysis.layoutMode==='lane' && has('核对清单')`);
      const planPose = await run('mock.screenPose()');
      assert.ok(planPose.cx < readyPose960.cx - 40, `expected plan split lane shift, got ${JSON.stringify(planPose)}`);
      ringLockMeasurements.laneTransitions = { cardsCx: cardsPose.cx, planCx: planPose.cx };
      await press('close');
      await check('closing plan returns to cards in split lane', `state().analysis.phase==='cards' && state().analysis.layoutMode==='lane'`);
    }
    await press('close');
    if (w === 960) {
      const backSummaryPose = await assertRingLocked('after-close-cards-to-summary', readyPose960);
      ringLockMeasurements.laneTransitions.afterCloseCardsSummaryCx = backSummaryPose.cx;
      await check('closing cards clears lane layout back to overlay', `state().analysis.phase==='summary' && state().analysis.layoutMode==='overlay' && panel().dataset.layout==='overlay'`);
    }
  }
  await viewport(960,600);
  // 关闭摘要后保持原位锁心、零旧 lane 残留
  await press('close');
  await check('closing summary hides panel and restores ready bubble without lane residue', `panel().hidden && state().analysis.layoutMode==='none' && state().bubble?.kind==='scanComplete'`);
  ringLockMeasurements.states960.afterCloseSummary = await assertRingLocked('after-close-summary', readyPose960);

  // 9) 完整不完整自动链：2 项失败 → 自动第 1 轮 → 再失败自动第 2 轮 → 仍失败自动放弃跳过 → 发布摘要含依据不足计数（全程零用户点击、零 ai_reidentify）
  await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish()})()`);
  await settle();
  await run(`mock.click('start')`);
  await settle();
  // 通过键盘显式导航到 confirmOk 并按 Enter 授权启动（验证键盘按钮激活语义）
  await run(`window.dispatchEvent(new KeyboardEvent('keydown',{key:'Tab'}));window.dispatchEvent(new KeyboardEvent('keydown',{key:'Tab'}));window.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter'}));`);
  await settle();
  const retryBase = await run(`mock.count('ai_retry_failed')`);
  const abandonBase = await run(`mock.count('ai_abandon_failed')`);
  await run(`mock.jobs('incomplete',98,2)`);
  await settle();
  await check('auto-retry chain round 1 fires without click',`mock.count('ai_retry_failed')===${retryBase + 1} && mock.count('ai_abandon_failed')===${abandonBase} && state().analysis.autoRetry.roundsUsed===1 && noReidentify()`);
  await run(`mock.jobs('incomplete',98,2)`);
  await settle();
  await check('auto-retry chain round 2 fires without click',`mock.count('ai_retry_failed')===${retryBase + 2} && mock.count('ai_abandon_failed')===${abandonBase} && state().analysis.autoRetry.roundsUsed===2 && noReidentify()`);
  await run(`mock.jobs('incomplete',98,2)`);
  await settle();
  await check('auto-retry exhausted -> auto abandon & publish with insufficient count',`mock.count('ai_retry_failed')===${retryBase + 2} && mock.count('ai_abandon_failed')===${abandonBase + 1} && state().analysis.phase==='summary' && has('依据不足 3') && noReidentify()`);

  // 10) 暂停 + 恢复打断自动链：暂停期间停链，恢复后保留已用轮次继续计到第 2 轮后放弃发布
  await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish()})()`);
  await settle();
  await run(`mock.click('start')`);
  await settle();
  await run(`mock.click('confirmOk')`);
  await settle();
  const retryPBase = await run(`mock.count('ai_retry_failed')`);
  const abandonPBase = await run(`mock.count('ai_abandon_failed')`);
  await run(`mock.jobs('incomplete',98,2)`);
  await settle();
  assert.equal(await run(`mock.count('ai_retry_failed')`), retryPBase + 1);
  await press('pause');
  await settle();
  await check('pause freezes auto-retry chain without firing round 2 or abandon',`state().analysis.phase==='paused' && bar().hidden && state().bubble?.kind==='paused' && state().analysis.autoRetry.roundsUsed===1 && state().analysis.autoRetry.state==='paused' && mock.count('ai_retry_failed')===${retryPBase + 1} && mock.count('ai_abandon_failed')===${abandonPBase}`);
  await run(`mock.click('resume')`);
  await settle();
  await run(`mock.jobs('incomplete',98,2)`);
  await settle();
  await check('resume continues round count (round 2) without resetting',`mock.count('ai_retry_failed')===${retryPBase + 2} && state().analysis.autoRetry.roundsUsed===2`);
  await run(`mock.jobs('incomplete',98,2)`);
  await settle();
  await check('post-resume round 2 still failed -> auto abandon and publish',`mock.count('ai_abandon_failed')===${abandonPBase + 1} && state().analysis.phase==='summary' && has('依据不足 3')`);

  // 11) 暂停 + 静态气泡取消 -> 丢稿确认 -> 终止自动链并丢弃草稿
  await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish()})()`);
  await settle();
  await run(`mock.click('start')`);
  await settle();
  await run(`mock.click('confirmOk')`);
  await settle();
  const retryCBase = await run(`mock.count('ai_retry_failed')`);
  const abandonCBase = await run(`mock.count('ai_abandon_failed')`);
  await run(`mock.jobs('incomplete',98,2)`);
  await settle();
  await press('pause');
  await run(`mock.click('cancel')`);
  await settle();
  await check('paused bubble cancel routes to discard confirmation before ai_cancel', `!panel().hidden && has('丢弃本轮草稿') && bar().hidden`);
  await press('cancel');
  await settle();
  await check('pause then cancel discards draft and terminates auto-retry chain',`panel().hidden && bar().hidden && !state().analysis.active && mock.count('ai_retry_failed')===${retryCBase + 1} && mock.count('ai_abandon_failed')===${abandonCBase}`);

  // 12) 断点恢复保持现有二级确认语义（不借此自动付费，无重新识别按钮）
  await run(`(async()=>{mock.recovery={checked:60,failed:5,notStarted:35,checking:0,refresh:false};mock.versions=[mock.receipt];await __dashao.startScan();mock.finish()})()`);
  await settle();
  const startsBeforeRecovery = await run(`mock.count('ai_start')`);
  await check('simulated restart: independent checkpoint and dated version without reidentify',`has('已保存 60 项 · 缺口 40 项') && has('100 个目录') && has('2026') && mock.count('ai_start')===${startsBeforeRecovery} && noReidentify() && !btn('prepare','refresh')`);
  await shot('recovery');
  await press('prepare','resume');
  await check('resume checkpoint asks explicit confirmation before start',`has('确认续跑') && mock.count('ai_start')===${startsBeforeRecovery} && noReidentify()`);
  await press('launch');
  await check('resume only on confirmation',`mock.calls.filter(c=>c.cmd==='ai_start').at(-1).args.mode==='resume'`);

  // 13) 0 候选目录不弹 confirming、零付费请求
  await run(`(async()=>{mock.recovery=null;mock.versions=[];mock.empty=true;await __dashao.startScan();mock.finish()})()`);
  await settle();
  const startsBeforeEmpty = await run(`mock.count('ai_start')`);
  await run('mock.click("start")');await settle();
  await check('zero candidates blocks confirming with notice and zero start',`notice().textContent.includes('没有符合条件') && state().bubble?.kind==='scanComplete' && panel().hidden && mock.count('ai_start')===${startsBeforeEmpty} && !mock.count('ai_analyze')`);

  // 14) 清除全部断点需二次确认
  await run(`(async()=>{mock.empty=false;mock.recovery={checked:60,failed:5,notStarted:35,checking:0};await __dashao.startScan();mock.finish()})()`);
  await settle();
  await press('ask','clear');
  await check('clear requires confirmation',`has('全部磁盘')&&!mock.count('ai_clear_checkpoints')`);
  await press('clear');
  await check('clear all checkpoints',`panel().hidden && mock.count('ai_clear_checkpoints')===1`);

  // 15) 多视口画布确认冒泡 + 底部暂停/详情 + 静态气泡恢复/取消命中测试
  for(const [w,h] of [[720,450],[720,900],[1360,620]]){
    await viewport(w,h);
    await run('mock.click("start")');await settle();
    await check(`${w}x${h} confirming bubble hits without DOM panel`, `state().bubble?.kind==='confirming' && panel().hidden`);
    await run('mock.click("confirmOk")');await settle();
    await run('mock.advance(4.2, 60)');
    await press('pause');
    await check(`${w}x${h} confirm/pause hits`, `mock.progress(60) && bar().hidden && state().bubble?.kind==='paused' && hasBubble('已暂停')`);
    await run('mock.click("resume")');await settle();
    await check(`${w}x${h} resume hits`, `state().analysis.phase==='running' && !bar().hidden && state().bubble?.kind==='running'`);
    await press('details');
    await press('ask','cancel');await press('cancel');
    await settle();
  }

  // 16) 失效历史版本 & 全依据不足空态 & 全程零 ai_reidentify
  await run(`(async()=>{mock.versions=[mock.receipt];mock.stale=true;await __dashao.startScan();mock.finish()})()`);
  await settle();await press('all');
  await check('invalid version never shows actions or cards',`has('本机版本已失效')&&!btn('path')&&!btn('select')`);
  await run(`(async()=>{mock.versions=[{...mock.receipt,summary:{suggested:0,protected:0,review:0,insufficient:100,selected:0}}];await __dashao.startScan();mock.finish()})()`);
  await settle();
  await check('all insufficient empty state and zero ai_reidentify across entire run',`has('没有可用建议')&&!btn('all')&&mock.count('ai_reidentify')===0&&noReidentify()`);

  // 17) 六视口（1280×800、960×600、720×450、720×900、1360×620、854×533@1.5）环心同坐标与非遮挡量测 + 1280×800 六态对照截图
  await run(`(async()=>{mock.recovery=null;mock.versions=[];mock.stale=false;mock.empty=false;await __dashao.startScan();mock.finish()})()`);
  await viewport(1280, 800, 1);
  await run(`for(let i=0;i<20;i++)__dashao.tickManual(1/60)`);
  await settle();
  const base1280 = await run('mock.screenPose()');
  await shotRingLock('1280x800-ready');
  await run(`mock.click('start')`);
  await run(`for(let i=0;i<36;i++)__dashao.tickManual(1/60)`);
  await settle();
  await assertRingLocked('1280x800-confirming', base1280);
  await shotRingLock('1280x800-confirming');
  await run(`mock.deferFirstPacket = true; mock.click('confirmOk')`);
  await settle();
  await assertRingLocked('1280x800-pre-packet', base1280);
  await shotRingLock('1280x800-pre-packet');
  await run(`mock.releaseFirstPacket(26, 18, 12)`);
  await settle();
  await run(`mock.advance(0.9, 60)`);
  await assertRingLocked('1280x800-running', base1280);
  await shotRingLock('1280x800-running');
  await press('pause');
  await assertRingLocked('1280x800-paused', base1280);
  await shotRingLock('1280x800-paused');
  await run(`mock.click('resume')`);
  await settle();
  await run(`mock.jobs('running', 64, 18, 12)`);
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 8, y: 8 });
  await settle();

  const sixViewports = [
    [1280, 800, 1],
    [960, 600, 1],
    [720, 450, 1],
    [720, 900, 1],
    [1360, 620, 1],
    [854, 533, 1.5],
  ];
  for (const [vw, vh, dpr] of sixViewports) {
    await viewport(vw, vh, dpr);
    // 先验运行气泡 + 底部条（默认无 DOM 大卡）
    const defaultBounds = await run('mock.measureSceneBounds()');
    const expectedCx = await run(`(() => { const m = state().stageMetrics; return m.stageX + 640 * m.viewScale; })()`);
    const expectedCy = await run(`(() => { const m = state().stageMetrics; return m.stageY + 400 * m.viewScale; })()`);
    const expectedR = await run(`(() => 208 * state().stageMetrics.viewScale)()`);
    const dcx = defaultBounds.pose.cx - expectedCx;
    const dcy = defaultBounds.pose.cy - expectedCy;
    const dr = defaultBounds.pose.radius - expectedR;
    assert.ok(Math.abs(dcx) < 0.01 && Math.abs(dcy) < 0.01 && Math.abs(dr) < 0.01,
      `viewport ${vw}x${vh}@${dpr} ring center drift: dcx=${dcx}, dcy=${dcy}, dr=${dr}`);
    assert.equal(defaultBounds.panel, null, `viewport ${vw}x${vh}@${dpr} default running must hide DOM panel`);
    assert.ok(defaultBounds.bar && defaultBounds.bar.left >= 0 && defaultBounds.bar.right <= vw && defaultBounds.bar.top >= 0 && defaultBounds.bar.bottom <= vh,
      `viewport ${vw}x${vh}@${dpr} bottom bar out of bounds: ${JSON.stringify(defaultBounds.bar)}`);
    // 再展开详情验证环心不移、不挡底条与环心读数、无横向溢出
    await press('details');
    const runBounds = await run('mock.measureSceneBounds()');
    assert.ok(Math.abs(runBounds.pose.cx - expectedCx) < 0.01 && Math.abs(runBounds.pose.cy - expectedCy) < 0.01 && Math.abs(runBounds.pose.radius - expectedR) < 0.01,
      `viewport ${vw}x${vh}@${dpr} details open shifted ring center`);
    assert.ok(runBounds.panel && runBounds.panel.left >= 0 && runBounds.panel.right <= vw && runBounds.panel.top >= 26 && runBounds.panel.bottom <= vh,
      `viewport ${vw}x${vh}@${dpr} details panel out of bounds: ${JSON.stringify(runBounds.panel)}`);
    assert.equal(runBounds.barOverlap, false, `viewport ${vw}x${vh}@${dpr} details panel overlaps bottom bar: ${JSON.stringify(runBounds)}`);
    assert.ok(runBounds.articleOverflow <= 0, `viewport ${vw}x${vh}@${dpr} article horizontal overflow: ${runBounds.articleOverflow}`);
    if (runBounds.layout === 'overlay-band') {
      const discTop = expectedCy - 116 * (expectedR / 208);
      assert.ok(runBounds.panel.bottom <= discTop + 1, `viewport ${vw}x${vh}@${dpr} overlay-band overlapped ring center disc: bottom=${runBounds.panel.bottom} > discTop=${discTop}`);
    } else {
      assert.ok(runBounds.ringClearance >= 0, `viewport ${vw}x${vh}@${dpr} details panel overlaps ring: ${runBounds.ringClearance}`);
      assert.ok(runBounds.bladeClearance >= 0, `viewport ${vw}x${vh}@${dpr} details panel overlaps blade zone: ${runBounds.bladeClearance}`);
      assert.deepEqual(runBounds.labelOverlaps, [], `viewport ${vw}x${vh}@${dpr} details panel overlaps labels: ${JSON.stringify(runBounds)}`);
      assert.equal(runBounds.topbarOverlap, false, `viewport ${vw}x${vh}@${dpr} details panel overlaps topbar: ${JSON.stringify(runBounds)}`);
    }
    await press('details');
    const tag = `vp-${vw}x${vh}${dpr > 1 ? `@${dpr}` : ''}`;
    await shotRingLock(tag);
    ringLockMeasurements.viewports.push({
      viewport: `${vw}x${vh}@${dpr}`,
      screenshot: `ai-running-gap/ring-lock/${tag}.png`,
      dcx, dcy, dr,
      bar: defaultBounds.bar,
      details: runBounds,
    });
    checks.push(`six-vp:${vw}x${vh}@${dpr}`);
    console.log('PASS', `six-vp:${vw}x${vh}@${dpr}`, `cx=${runBounds.pose.cx.toFixed(2)}`, `detailsLayout=${runBounds.layout}`, `panelW=${runBounds.panel.width.toFixed(1)}`);
  }

  // 1280×800 发布摘要 + 显式打开 cards/plan 分栏 + 关闭回中对照截图
  await viewport(1280, 800, 1);
  await run(`mock.publish()`);
  await settle();
  await assertRingLocked('1280x800-summary', base1280);
  await shotRingLock('1280x800-summary');
  await press('all');
  await run(`mock.advance(3.6, 60)`);
  await settle();
  const cards1280 = await run('mock.screenPose()');
  assert.ok(cards1280.cx < base1280.cx - 100, `1280x800 cards should split lane: ${cards1280.cx}`);
  await shotRingLock('1280x800-cards-lane');
  await press('close');
  await assertRingLocked('1280x800-after-close-cards', base1280);
  await shotRingLock('1280x800-after-close-cards');
  await press('close');
  await assertRingLocked('1280x800-after-close-summary', base1280);
  writeFileSync(new URL('measurements.json', ringLockDir), JSON.stringify(ringLockMeasurements, null, 2));

  // 18) 距离巡航控制（180°/s 硬上限 + 完整 360° + 真正到 100% 才计 1.5s 闪现 + 严格排队下钻）
  await viewport(1280, 800, 1);
  await run(`(async()=>{mock.recovery=null;mock.versions=[];mock.stale=false;mock.empty=false;await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await settle();
  const smoothReport = {};

  // 18A) 入轨（319° -> 339.5°，0.24s，限速 ≤180°/s）+ 入轨中途暂停与恢复（不补暂停时长）+ 未知总数只报阶段
  await run(`mock.click('start')`);
  await settle();
  const entryData = await run(`(async () => {
    mock.deferFirstPacket = true;
    mock.click('confirmOk');
    for (let k = 0; k < 20 && state().analysis.phase !== 'preparing'; k++) await Promise.resolve();
    const dt = 1 / 60;
    const frames = [];
    const sample = (s, ms) => ({
      ms: Number(ms.toFixed(2)),
      displayPhase: s.analysis.displayPhase,
      bladeAng: Number(s.bladeAng.toFixed(4)),
      renderedAng: s.blade.ang,
      centerA: s.center[0].A,
      centerB: s.center[0].B,
      centerU: s.center[0].U,
      centerC: s.center[0].C,
    });
    frames.push(sample(state(), 0));
    for (let i = 1; i <= 16; i++) {
      frames.push(sample(__dashao.tickManual(dt), i * dt * 1000));
    }
    mock.releaseFirstPacket(0, 0, 2, { total: 0, percent: 0 });
    for (let k = 0; k < 10 && !state().analysis.seq; k++) await Promise.resolve();
    const unknownTotalSample = sample(__dashao.tickManual(dt), 17 * dt * 1000);
    mock.jobs('running', 0, 0, 12, { total: 230, percent: 0 });
    const firstKnownSample = sample(__dashao.tickManual(dt), 18 * dt * 1000);
    return { frames, unknownTotalSample, firstKnownSample };
  })()`);
  {
    const f = entryData.frames;
    assert.ok(Math.abs(f[0].bladeAng - 319) < 0.05 && Math.abs(f[0].renderedAng - 319) < 0.05, `entry must start at 319°, got ${JSON.stringify(f[0])}`);
    assert.equal(f[0].displayPhase, 'entering');
    let maxStepDeg = 0, maxDegPerSec = 0, enteringCount = 0;
    for (let i = 0; i < f.length; i++) {
      assert.ok(Math.abs(f[i].renderedAng - Number(f[i].bladeAng.toFixed(2))) <= 0.015, `entry renderedAng mismatch: ${JSON.stringify(f[i])}`);
      if (f[i].displayPhase === 'entering') {
        enteringCount++;
        assert.equal(f[i].centerU, '', `entry frame ${i} must not show %: ${JSON.stringify(f[i])}`);
        assert.ok(!f[i].centerB.includes('%'), `entry frame ${i} B must not contain %`);
        assert.ok(f[i].centerC.includes('正在准备'), `entry frame ${i} should show phase text: ${JSON.stringify(f[i])}`);
      }
      if (i > 0) {
        const step = f[i].bladeAng - f[i - 1].bladeAng;
        assert.ok(step >= -1e-6, `entry went backward at frame ${i}: ${step}`);
        maxStepDeg = Math.max(maxStepDeg, step);
        maxDegPerSec = Math.max(maxDegPerSec, step * 60);
      }
    }
    assert.ok(enteringCount >= 10, `expected smooth multi-frame entry, got ${enteringCount}`);
    assert.ok(maxStepDeg <= 3.0 + 1e-4, `entry step exceeded 180/60=3.0°: ${maxStepDeg}`);
    assert.ok(maxDegPerSec <= 180 + 1e-2, `entry speed exceeded 180°/s: ${maxDegPerSec}`);
    assert.ok(Math.abs(f.at(-1).bladeAng - 339.5) < 0.01 && Math.abs(f.at(-1).renderedAng - 339.5) < 0.02, `entry did not reach 339.5°`);
    assert.equal(entryData.unknownTotalSample.centerU, '', 'unknown total must not show %');
    assert.equal(entryData.firstKnownSample.centerB, '0');
    assert.equal(entryData.firstKnownSample.centerU, '%');
    assert.ok(Math.abs(entryData.firstKnownSample.renderedAng - 339.5) < 0.02, 'first 0% frame s.blade.ang mismatch');
    smoothReport.entry = { startAng: f[0].bladeAng, endAng: f.at(-1).bladeAng, enteringFrames: enteringCount, maxStepDeg: +maxStepDeg.toFixed(4), maxDegPerSec: +maxDegPerSec.toFixed(2) };
    checks.push('cruise:entry-319-to-339.5-cap-180');
    console.log('PASS', 'cruise:entry-319-to-339.5-cap-180', `maxStep=${maxStepDeg.toFixed(3)}°`, `maxSpeed=${maxDegPerSec.toFixed(1)}°/s`);
  }

  // 18A2) 入轨中途暂停与恢复（冻结入轨相位、不补暂停时长、恢复后平滑到 339.5° 再进 tracking）
  await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await run(`mock.click('start')`);
  await settle();
  const entryPause = await run(`(async () => {
    mock.initialZero = true;
    mock.click('confirmOk');
    for (let k = 0; k < 20 && !state().analysis.seq; k++) await Promise.resolve();
    const dt = 1 / 60;
    for (let i = 0; i < 6; i++) __dashao.tickManual(dt);
    const before = state();
    btn('pause').click();
    await Promise.resolve();
    mock.jobs('paused', 12, 0, 0, { total: 230, saved: 12 });
    const frozenAngs = [];
    for (let i = 0; i < 12; i++) frozenAngs.push(__dashao.tickManual(dt).blade.ang);
    mock.click('resume');
    await Promise.resolve();
    mock.jobs('running', 23, 0, 12, { total: 230 }); // 10%
    let prev = state().bladeAng, maxStep = 0, minStep = Infinity, reachedTrack = false;
    for (let i = 0; i < 30; i++) {
      const s = __dashao.tickManual(dt);
      const step = s.bladeAng - prev;
      minStep = Math.min(minStep, step);
      maxStep = Math.max(maxStep, step);
      if (s.analysis.displayPhase === 'tracking') reachedTrack = true;
      prev = s.bladeAng;
    }
    return { beforePhase: before.analysis.displayPhase, beforeAng: before.blade.ang, frozenAngs, minStep, maxStep, reachedTrack, finalAng: state().blade.ang };
  })()`);
  assert.equal(entryPause.beforePhase, 'entering');
  assert.ok(entryPause.beforeAng > 320 && entryPause.beforeAng < 338, `expected mid-entry ang, got ${entryPause.beforeAng}`);
  assert.ok(entryPause.frozenAngs.every(a => Math.abs(a - entryPause.beforeAng) <= 0.02), `entry drifted while paused: ${JSON.stringify(entryPause.frozenAngs)}`);
  assert.ok(entryPause.minStep >= -1e-6 && entryPause.maxStep <= 3.0 + 1e-4, `entry resume step violation: min=${entryPause.minStep}, max=${entryPause.maxStep}`);
  assert.equal(entryPause.reachedTrack, true);
  assert.ok(entryPause.finalAng >= 339.5, `entry resume did not enter tracking past 339.5°: ${entryPause.finalAng}`);
  smoothReport.entryPause = entryPause;
  checks.push('cruise:entry-mid-pause-freeze-and-resume');
  console.log('PASS', 'cruise:entry-mid-pause-freeze-and-resume', `frozenAt=${entryPause.beforeAng}°`, `maxStep=${entryPause.maxStep.toFixed(3)}°`);

  // 18B) 距离巡航孤立 +5pp（21% -> 26%，60Hz）+ 同值重复事件不重启 + 0<g<=0.40 平稳收口不越界
  await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await run(`mock.click('start')`);
  await settle();
  await run(`mock.initialZero = true; mock.click('confirmOk')`);
  await settle();
  const isolated60 = await run(`(() => {
    mock.advance(0.3, 60); // finish entry
    mock.jobs('running', 49, 0, 12, { total: 230 }); // 21%
    mock.advance(3.2, 60); // settled at 21%
    const dt = 1 / 60;
    const sample = (s, ms) => ({
      ms: Number(ms.toFixed(2)),
      target: s.analysis.percent,
      displayPercent: s.analysis.displayPercent,
      displayVel: s.analysis.displayVel,
      bladeAng: Number(s.bladeAng.toFixed(5)),
      renderedAng: s.blade.ang,
      centerB: s.center[0].B,
      centerU: s.center[0].U,
    });
    const frames = [sample(state(), 0)];
    mock.jobs('running', 61, 59, 12, { total: 230 }); // 26%
    const beforeTick = sample(state(), 0);
    let bubbleAfterFirstFrame = '';
    for (let i = 1; i <= 150; i++) {
      if (i === 3) {
        // 同百分比重复事件（62/230 仍为 26%）：不得重置速度或重启巡航
        mock.jobs('running', 62, 59, 12, { total: 230 });
      }
      const s = __dashao.tickManual(dt);
      if (i === 1) bubbleAfterFirstFrame = bubbleText();
      frames.push(sample(s, i * dt * 1000));
    }
    return { beforeTick, bubbleAfterFirstFrame, frames };
  })()`);
  {
    const { beforeTick, bubbleAfterFirstFrame, frames } = isolated60;
    assert.equal(beforeTick.target, 26, 'authoritative target must update immediately on packet');
    assert.ok(bubbleAfterFirstFrame.includes('已核对 61/230'), 'running bubble counts must reflect latest packet on rAF');
    assert.ok(Math.abs(beforeTick.bladeAng - frames[0].bladeAng) < 1e-4, 'event arrival must not jump angle before tick');
    assert.equal(beforeTick.centerB, '21', 'center % must stay synced before tick');
    const targetAng = 339.5 + 3.6 * 26;
    let maxStepDeg = 0;
    for (let i = 1; i < frames.length; i++) {
      const step = frames[i].bladeAng - frames[i - 1].bladeAng;
      assert.ok(step >= -1e-6 && step <= 3.0 + 1e-4, `isolated +5pp step out of [0,3°] at frame ${i}: ${step}`);
      assert.ok(frames[i].bladeAng <= targetAng + 1e-4, `isolated +5pp overshot at frame ${i}: ${frames[i].bladeAng}`);
      assert.ok(Math.abs(frames[i].renderedAng - Number(frames[i].bladeAng.toFixed(2))) <= 0.015, `s.blade.ang mismatch at frame ${i}`);
      const expectedCenter = String(Math.min(95, Math.floor((frames[i].bladeAng - 339.5) / 3.6 + 1e-6)));
      assert.equal(frames[i].centerB, expectedCenter, `center B diverged at frame ${i}: ${JSON.stringify(frames[i])}`);
      assert.equal(frames[i].centerU, '%');
      maxStepDeg = Math.max(maxStepDeg, step);
    }
    const step3 = frames[3].bladeAng - frames[2].bladeAng;
    const step4 = frames[4].bladeAng - frames[3].bladeAng;
    assert.ok(step4 >= step3 * 0.85, `duplicate same-percent event interrupted cruise: step3=${step3}, step4=${step4}`);
    assert.ok(Math.abs(frames.at(-1).bladeAng - targetAng) <= 1e-4 && Math.abs(frames.at(-1).renderedAng - Number(targetAng.toFixed(2))) <= 0.015, `isolated +5pp did not land cleanly at 26%: ${JSON.stringify(frames.at(-1))}`);
    assert.equal(frames.at(-1).displayVel, 0, 'settled velocity must be 0');
    smoothReport.isolated60 = { maxStepDeg: +maxStepDeg.toFixed(4), finalAng: frames.at(-1).renderedAng, finalCenterB: frames.at(-1).centerB };
    checks.push('cruise:isolated-+5pp-60Hz-and-land');
    console.log('PASS', 'cruise:isolated-+5pp-60Hz-and-land', `maxStep=${maxStepDeg.toFixed(3)}°`, `final=${frames.at(-1).renderedAng}°`);
  }

  // 18C) 30Hz / 60Hz / 120Hz 与抖动时钟循环 [16.67,16.67,33.33,50,100,16.67,16.67] 实页瞬发回执验收（非固定步数）
  const clockResults = {};
  for (const [label, clockMs, minLap, maxLap, maxPeak, minFlashFrames] of [
    ['30Hz', [1000 / 30], 2099, 2101, 6.0001, 45],
    ['60Hz', [1000 / 60], 2082, 2085, 3.0001, 90],
    ['120Hz', [1000 / 120], 2082, 2085, 1.5001, 180],
    ['jank', [16.67, 16.67, 33.33, 50, 100, 16.67, 16.67], 3100, 3140, 6.0001, 30],
  ]) {
    await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
    await run(`mock.click('start')`);
    await settle();
    await run(`mock.initialZero = true; mock.click('confirmOk')`);
    await settle();
    const res = await run(`(() => {
      mock.advance(0.3, 60); // finish entry at 0%
      const clock = ${JSON.stringify(clockMs)};
      const angBeforePub = state().bladeAng;
      mock.jobs('published', 230, 0, 0, { ...mock.receipt, total: 230, percent: 100 });
      const eventJump = Math.abs(state().bladeAng - angBeforePub);
      let t = 0, prev = state().bladeAng, maxStep = 0, minStep = Infinity, speedBad = 0, angMismatch = 0, premature = 0;
      let first100 = null, flashEnd = null, flashFrames = 0, totalDeg = 0;
      for (let i = 0; i < 800; i++) {
        const ms = clock[i % clock.length], dt = ms / 1000, h = Math.min(dt, 1 / 30);
        const s = __dashao.tickManual(dt);
        t += ms;
        if (s.analysis.displayPhase === 'done') { flashEnd = t; break; }
        const step = s.bladeAng - prev;
        minStep = Math.min(minStep, step);
        if (step > 180 * h + 1e-4) speedBad++;
        if (Math.abs(s.blade.ang - Number(s.bladeAng.toFixed(2))) > 0.015) angMismatch++;
        if (!s.analysis.flashActive) {
          maxStep = Math.max(maxStep, step);
          totalDeg += step;
          if (s.center[0].A === '已发布' || (s.center[0].B === '100' && s.center[0].U === '%')) premature++;
        } else {
          if (first100 === null) { first100 = t; totalDeg += step; maxStep = Math.max(maxStep, step); }
          if (s.center[0].B === '100' && s.center[0].U === '%' && s.center[0].A === '已发布') flashFrames++;
        }
        prev = s.bladeAng;
      }
      return { eventJump, lapMs: +first100.toFixed(2), totalDeg: +totalDeg.toFixed(4), flashMs: +(flashEnd - first100).toFixed(2), flashFrames, maxStep: +maxStep.toFixed(4), minStep: +minStep.toFixed(6), speedBad, angMismatch, premature };
    })()`);
    assert.equal(res.eventJump, 0, `${label} event jumped angle`);
    assert.ok(res.minStep >= -1e-6 && res.speedBad === 0 && res.angMismatch === 0 && res.premature === 0, `${label} violations: ${JSON.stringify(res)}`);
    assert.ok(res.lapMs >= minLap && res.lapMs <= maxLap && res.lapMs >= 2000, `${label} lapMs=${res.lapMs}`);
    assert.ok(Math.abs(res.totalDeg - 360) < 0.01, `${label} totalDeg=${res.totalDeg}`);
    assert.ok(res.maxStep <= maxPeak, `${label} maxStep=${res.maxStep} > ${maxPeak}`);
    assert.ok(res.flashMs >= 1500 - 1e-2 && res.flashFrames >= minFlashFrames, `${label} flash=${res.flashMs}ms/${res.flashFrames}f`);
    clockResults[label] = res;
  }
  smoothReport.multiHzAndJank = clockResults;
  checks.push('cruise:30-60-120Hz-and-jank-instant-lap-and-flash');
  console.log('PASS', 'cruise:30-60-120Hz-and-jank-instant-lap-and-flash', JSON.stringify(clockResults));

  // 18D) 真实页面三组合成回放（mixed/network/uniform 60Hz）+ 长断包 stall 压测 + 连续流速度保留
  const pageReplays = {};
  const replayDefs = {
    mixed: (() => {
      const ts = [1280, 1320, 2110, 2200, 3240, 3300, 3960, 3980, 5260, 5400, 6170, 6260];
      let n = 96; const evs = [{ ms: 0, n, phase: 'running' }];
      for (let i = 0; i < ts.length; i++) {
        if (i % 2 === 0) { const send = i ? ts[i - 1] + 10 : 10; evs.push({ ms: send, n, phase: 'running' }, { ms: send + 5, n, phase: 'running' }); }
        n = Math.min(230, n + 12); evs.push({ ms: ts[i], n, phase: 'running' });
      }
      return [...evs, { ms: ts.at(-1) + 30, n: 230, phase: 'saving' }, { ms: 6600, n: 230, phase: 'published' }];
    })(),
    network: (() => {
      const ts = [620, 680, 1660, 1700, 2400, 2480, 3380, 3420, 4620, 4820, 5310, 5370, 6050, 6170, 7200, 7220, 7860, 7890, 8810, 8920];
      let n = 0; const evs = [{ ms: 0, n, phase: 'running' }];
      for (let i = 0; i < ts.length; i++) {
        if (i % 2 === 0) { const send = i ? ts[i - 1] + 10 : 10; evs.push({ ms: send, n, phase: 'running' }, { ms: send + 5, n, phase: 'running' }); }
        n = Math.min(230, n + 12); evs.push({ ms: ts[i], n, phase: 'running' });
      }
      return [...evs, { ms: ts.at(-1) + 30, n: 230, phase: 'saving' }, { ms: 9120, n: 230, phase: 'published' }];
    })(),
    uniform: [...Array.from({ length: 230 }, (_, i) => ({ ms: i * 25, n: i + 1, phase: 'running' })), { ms: 5800, n: 230, phase: 'saving' }, { ms: 6000, n: 230, phase: 'published' }],
    stall: [{ ms: 0, n: 96, phase: 'running' }, { ms: 4000, n: 230, phase: 'saving' }, { ms: 8000, n: 230, phase: 'saveFailed' }, { ms: 9000, n: 230, phase: 'published' }],
  };
  const baselineVarB = { mixed: 7359.9705, network: 5891.9293 };
  for (const [key, events] of Object.entries(replayDefs)) {
    await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
    await run(`mock.click('start')`);
    await settle();
    await run(`mock.initialZero = true; mock.click('confirmOk')`);
    await settle();
    const res = await run(`(() => {
      mock.advance(0.3, 60); // finish entry
      const evs = ${JSON.stringify(events)};
      const dt = 1 / 60, msStep = 1000 / 60;
      let idx = 0, t = 0, start = null, receipt = null, first100 = null, flashEnd = null, flashFrames = 0;
      let prev = state().bladeAng, maxStep = 0, speedBad = 0, backBad = 0, overBad = 0, evJump = 0, angBad = 0, premature = 0;
      let peakLag = 0, maxAfter4sPreReceipt = 0;
      const moving = [];
      for (let k = 0; k < 1400; k++) {
        if (state().analysis.displayPhase === 'done') break;
        while (idx < evs.length && evs[idx].ms <= t + 1e-6) {
          const e = evs[idx++];
          const before = state().bladeAng;
          if (e.phase === 'published') {
            receipt = t;
            mock.jobs('published', 230, 0, 0, { ...mock.receipt, total: 230, percent: 100 });
          } else {
            mock.jobs(e.phase, e.n, 0, e.phase === 'running' ? Math.min(230 - e.n, 24) : 0, { total: 230 });
            if (start === null && Math.floor(e.n * 100 / 230) > 0) start = t;
          }
          if (Math.abs(state().bladeAng - before) > 1e-6) evJump++;
        }
        const s = __dashao.tickManual(dt);
        t += msStep;
        if (s.analysis.displayPhase === 'done') { flashEnd = t; break; }
        const step = s.bladeAng - prev;
        const speed = step / dt;
        const target = s.analysis.displayTarget ?? 0;
        const x = s.analysis.displayPercent ?? 0;
        if (step < -1e-6) backBad++;
        if (step > 3.0 + 1e-4) speedBad++;
        if (x > target + 1e-6) overBad++;
        if (Math.abs(s.blade.ang - Number(s.bladeAng.toFixed(2))) > 0.015) angBad++;
        if (receipt === null) {
          peakLag = Math.max(peakLag, target - (x - step / 3.6));
          maxAfter4sPreReceipt = Math.max(maxAfter4sPreReceipt, x);
        }
        if (!s.analysis.flashActive) {
          maxStep = Math.max(maxStep, step);
          if (s.center[0].A === '已发布' || (s.center[0].B === '100' && s.center[0].U === '%')) premature++;
          if (start !== null && t > start + 1e-6) moving.push([msStep, step, speed]);
        } else {
          if (first100 === null) {
            first100 = t;
            maxStep = Math.max(maxStep, step);
            if (start !== null) moving.push([msStep, step, speed]);
          }
          if (s.center[0].B === '100' && s.center[0].U === '%' && s.center[0].A === '已发布') flashFrames++;
        }
        prev = s.bladeAng;
      }
      const activeMs = moving.reduce((a, r) => a + r[0], 0);
      const totalDeg = moving.reduce((a, r) => a + r[1], 0);
      const mean = totalDeg * 1000 / activeMs;
      const variance = moving.reduce((a, r) => a + r[0] * (r[2] - mean) ** 2, 0) / activeMs;
      const ep = lim => { let l = 0, out = []; for (const r of moving) { if (r[2] <= lim) l += r[0]; else { if (l >= 100 - 1e-6) out.push(l); l = 0; } } if (l >= 100 - 1e-6) out.push(l); return { count: out.length, totalMs: +out.reduce((a, b) => a + b, 0).toFixed(2) }; };
      return { activeMs: +activeMs.toFixed(2), totalDeg: +totalDeg.toFixed(4), postMs: +(first100 - receipt).toFixed(2), flashMs: +(flashEnd - first100).toFixed(2), flashFrames, maxStep: +maxStep.toFixed(4), variance: +variance.toFixed(2), stops: ep(1), slow: ep(5), peakLag: +peakLag.toFixed(4), maxPreReceipt: +maxAfter4sPreReceipt.toFixed(4), bad: { speedBad, backBad, overBad, evJump, angBad, premature } };
    })()`);
    for (const [bk, bv] of Object.entries(res.bad)) assert.equal(bv, 0, `${key} bad ${bk}=${bv}`);
    assert.ok(res.activeMs >= 2000 - 1e-2 && Math.abs(res.totalDeg - 360) < 0.01, `${key} lap=${res.activeMs}/${res.totalDeg}`);
    assert.ok(res.maxStep <= 3.0 + 1e-4, `${key} maxStep=${res.maxStep}`);
    assert.ok(res.flashMs >= 1500 - 1e-2 && res.flashFrames >= 90, `${key} flash=${res.flashMs}ms/${res.flashFrames}f`);
    if (key !== 'stall') assert.equal(res.stops.count, 0, `${key} expected 0 stops, got ${JSON.stringify(res.stops)}`);
    else assert.ok(res.maxPreReceipt <= 95 + 1e-6, `stall exceeded 95 before receipt: ${res.maxPreReceipt}`);
    if (baselineVarB[key]) assert.ok(res.variance <= 0.30 * baselineVarB[key], `${key} variance ${res.variance} > 30% of B ${baselineVarB[key]}`);
    pageReplays[key] = res;
  }
  smoothReport.pageReplays = pageReplays;
  checks.push('cruise:page-replays-mixed-network-uniform-stall');
  console.log('PASS', 'cruise:page-replays-mixed-network-uniform-stall', JSON.stringify(Object.fromEntries(Object.entries(pageReplays).map(([k, v]) => [k, { maxStep: v.maxStep, variance: v.variance, stops: v.stops.count, lag: v.peakLag, flashF: v.flashFrames }]))));

  // 18E) 暂停冻结（含 mixed [500,1500] 精准压力用例 x=19.73279 / 恢复首步 0.422°）+ 自动重试延续 + 旧代迟包拦截
  await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await run(`mock.click('start')`);
  await settle();
  await run(`mock.initialZero = true; mock.click('confirmOk')`);
  await settle();
  const pauseResume = await run(`(async () => {
    mock.advance(0.3, 60); // finish entry
    const dt = 1 / 60;
    mock.jobs('running', 96, 0, 24, { total: 230 }); // 41%
    for (let i = 0; i < 30; i++) __dashao.tickManual(dt); // 500ms -> x=19.73279
    const beforePause = state();
    btn('pause').click();
    await Promise.resolve();
    mock.jobs('paused', 120, 5, 0, { total: 230, saved: 120 }); // in-flight count increases while paused
    const pausedFrames = [];
    for (let i = 1; i <= 60; i++) {
      const s = __dashao.tickManual(dt);
      pausedFrames.push({ bladeAng: Number(s.bladeAng.toFixed(5)), renderedAng: s.blade.ang, centerB: s.center[0].B, centerC: s.center[0].C });
    }
    const pausedBubbleText = bubbleText();
    // Stale old-gen packet during pause must be ignored
    mock.staleEvents();
    mock.click('resume');
    await Promise.resolve();
    mock.jobs('running', 120, 5, 12, { total: 230 }); // 52%
    const prev = state().bladeAng;
    const firstResume = __dashao.tickManual(dt);
    const resumeFirstStep = firstResume.bladeAng - prev;
    let p = firstResume.bladeAng, maxDegPerSec = resumeFirstStep / dt, minStep = resumeFirstStep;
    for (let i = 1; i < 200; i++) {
      const s = __dashao.tickManual(dt);
      const step = s.bladeAng - p;
      minStep = Math.min(minStep, step);
      maxDegPerSec = Math.max(maxDegPerSec, step / dt);
      p = s.bladeAng;
    }
    // incomplete + auto-retry continuity
    const beforeRetryDisp = state().analysis.displayPercent;
    const retriesBefore = mock.count('ai_retry_failed');
    mock.jobs('incomplete', 207, 3, 0, { total: 230 }); // 90%
    await new Promise(r => setTimeout(r, 10));
    let rp = state().bladeAng, retryMinStep = Infinity;
    for (let i = 0; i < 30; i++) {
      const s = __dashao.tickManual(dt);
      retryMinStep = Math.min(retryMinStep, s.bladeAng - rp);
      rp = s.bladeAng;
    }
    return {
      frozenDisplay: beforePause.analysis.displayPercent,
      frozenAng: beforePause.bladeAng,
      frozenCount: pausedFrames.length,
      pausedMaxDrift: Math.max(...pausedFrames.map(f => Math.abs(f.bladeAng - beforePause.bladeAng))),
      pausedCountUpdated: pausedFrames.every(f => f.centerC.includes('120 / 230')) && pausedBubbleText.includes('已保存 120 项 · 未发布'),
      resumeFirstStep: +resumeFirstStep.toFixed(5),
      resumeMaxDegPerSec: +maxDegPerSec.toFixed(2),
      resumeMinStep: +minStep.toFixed(6),
      retryFired: mock.count('ai_retry_failed') === retriesBefore + 1,
      retryContinuous: state().analysis.displayPercent >= beforeRetryDisp && retryMinStep >= -1e-6,
    };
  })()`);
  assert.ok(Math.abs(pauseResume.frozenDisplay - 19.73279) < 0.01, `expected hold ~19.73279, got ${pauseResume.frozenDisplay}`);
  assert.equal(pauseResume.frozenCount, 60);
  assert.ok(pauseResume.pausedMaxDrift < 1e-5, `paused drifted: ${pauseResume.pausedMaxDrift}`);
  assert.equal(pauseResume.pausedCountUpdated, true);
  assert.ok(Math.abs(pauseResume.resumeFirstStep - 0.4218) < 0.01, `expected resume step ~0.422°, got ${pauseResume.resumeFirstStep}`);
  assert.ok(pauseResume.resumeMinStep >= -1e-6 && pauseResume.resumeMaxDegPerSec <= 180 + 1e-2);
  assert.equal(pauseResume.retryFired, true);
  assert.equal(pauseResume.retryContinuous, true);
  smoothReport.pauseResume = pauseResume;
  checks.push('cruise:pause-freeze-resume-retry-and-stale-reject');
  console.log('PASS', 'cruise:pause-freeze-resume-retry-and-stale-reject', `hold=${pauseResume.frozenDisplay.toFixed(5)}%`, `resume1st=${pauseResume.resumeFirstStep}°`);

  // 18F) 发布链四入口（95→回执、入轨中→回执、0%→回执、跟踪中途→回执）+ saveFailed/无效回执封顶 + 隐藏暂停闪现计时 + handoff 180°/s 一次性限幅
  const publishChain = {};
  // 18F-1: 95 静止 -> saveFailed/无效回执不越 95 -> 有效回执 -> 250ms 收尾（中性文案）-> ≥90 帧 100% 闪现（含隐藏/恢复不补帧测试）-> handoff ≤180°/s & ≤1/30s 限幅回位 319°
  await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await run(`mock.click('start')`);
  await settle();
  await run(`mock.initialZero = true; mock.click('confirmOk')`);
  await settle();
  publishChain.from95 = await run(`(() => {
    const dt = 1 / 60;
    mock.advance(0.3, 60);
    mock.jobs('running', 225, 0, 5, { total: 230 }); // 95% cap
    mock.advance(4.2, 60);
    const atCap = { target: state().analysis.percent, display: state().analysis.displayPercent, ang: state().blade.ang };
    mock.jobs('saveFailed', 230, 0, 0, { total: 230 });
    mock.advance(0.2, 60);
    const atSaveFailed = { target: state().analysis.percent, display: state().analysis.displayPercent, ang: state().blade.ang };
    // 无效回执（缺 summary）不得放开 95%
    mock.invalidPublish();
    mock.advance(0.2, 60);
    const afterInvalid = { phase: state().analysis.phase, target: state().analysis.percent, ang: state().blade.ang };
    // 有效回执
    mock.jobs('published', 230, 0, 0, { ...mock.receipt, total: 230, percent: 100 });
    const immediate = { phase: state().analysis.phase, finishing: state().analysis.finishing, flashActive: state().analysis.flashActive, centerA: state().center[0].A, centerB: state().center[0].B, centerC: state().center[0].C, ang: state().blade.ang, hasSummary: panel().innerText.includes('建议整理 33') };
    let prev = state().bladeAng, tailMaxStep = 0, tailMs = null, premature = 0;
    for (let i = 1; i <= 20; i++) {
      const s = __dashao.tickManual(dt);
      const step = s.bladeAng - prev;
      tailMaxStep = Math.max(tailMaxStep, step);
      prev = s.bladeAng;
      if (s.analysis.flashActive) { tailMs = +(i * dt * 1000).toFixed(2); break; }
      if (s.center[0].A === '已发布' || (s.center[0].B === '100' && s.center[0].U === '%')) premature++;
    }
    // 闪现可见 30 帧 (0.5s) -> 模拟隐藏 60 帧 (1.0s) 不消耗 -> 恢复首帧 0.5s 不补帧 -> 再可见 60 帧 (1.0s) 结束
    let visFrames = 1; // frame where flashActive became true
    for (let i = 0; i < 30; i++) {
      const s = __dashao.tickManual(dt);
      if (s.analysis.flashActive && s.center[0].B === '100' && s.center[0].U === '%') visFrames++;
    }
    const elapsedBeforeHide = state().analysis.flashElapsed;
    Object.defineProperty(document, 'hidden', { configurable: true, get: () => true });
    document.dispatchEvent(new Event('visibilitychange'));
    for (let i = 0; i < 60; i++) __dashao.tickManual(dt);
    const duringHide = { flashActive: state().analysis.flashActive, elapsed: state().analysis.flashElapsed };
    Object.defineProperty(document, 'hidden', { configurable: true, get: () => false });
    document.dispatchEvent(new Event('visibilitychange'));
    // 恢复首帧给一个 0.5s 大步长，不得补扣隐藏耗时
    __dashao.tickManual(0.5);
    const afterResumeFirst = { flashActive: state().analysis.flashActive, elapsed: state().analysis.flashElapsed };
    delete document.hidden;
    let handoffDone = false;
    for (let i = 0; i < 70; i++) {
      const s = __dashao.tickManual(dt);
      if (s.analysis.displayPhase === 'done') { handoffDone = true; break; }
      if (s.analysis.flashActive && s.center[0].B === '100' && s.center[0].U === '%') visFrames++;
    }
    // 检验 handoff 一次性 180°/s + 1/30s 限幅（含 0.1s 抖动帧步进 ≤ 6.0°）与归位 319°
    let retPrev = state().bladeAng, retMaxStep60 = 0, retJankStep = 0;
    const jankS = __dashao.tickManual(0.1);
    retJankStep = Math.abs((((jankS.bladeAng - retPrev) % 360) + 540) % 360 - 180);
    retPrev = jankS.bladeAng;
    for (let i = 0; i < 90; i++) {
      const s = __dashao.tickManual(dt);
      const diff = Math.abs((((s.bladeAng - retPrev) % 360) + 540) % 360 - 180);
      retMaxStep60 = Math.max(retMaxStep60, diff);
      retPrev = s.bladeAng;
    }
    return { atCap, atSaveFailed, afterInvalid, immediate, tailMaxStep: +tailMaxStep.toFixed(4), tailMs, premature, visFrames, elapsedBeforeHide, duringHide, afterResumeFirst, handoffDone, retJankStep: +retJankStep.toFixed(4), retMaxStep60: +retMaxStep60.toFixed(4), finalRetAng: state().blade.ang };
  })()`);
  assert.equal(publishChain.from95.atCap.ang, 681.5);
  assert.equal(publishChain.from95.atSaveFailed.ang, 681.5, 'saveFailed broke 95% cap');
  assert.equal(publishChain.from95.afterInvalid.ang, 681.5, 'invalid receipt broke 95% cap');
  assert.equal(publishChain.from95.immediate.phase, 'summary');
  assert.equal(publishChain.from95.immediate.finishing, true);
  assert.equal(publishChain.from95.immediate.flashActive, false);
  assert.equal(publishChain.from95.immediate.centerA, '分析完成');
  assert.equal(publishChain.from95.immediate.centerB, '95');
  assert.equal(publishChain.from95.immediate.hasSummary, true);
  assert.equal(publishChain.from95.premature, 0);
  assert.ok(publishChain.from95.tailMs >= 240 && publishChain.from95.tailMs <= 260, `95->100 tailMs=${publishChain.from95.tailMs}`);
  assert.ok(publishChain.from95.tailMaxStep <= 1.95, `95->100 peak=${publishChain.from95.tailMaxStep}`);
  assert.equal(publishChain.from95.duringHide.flashActive, true, 'hidden time wrongly consumed flash');
  assert.ok(Math.abs(publishChain.from95.duringHide.elapsed - publishChain.from95.elapsedBeforeHide) < 1e-5, 'flashElapsed moved while hidden');
  assert.equal(publishChain.from95.afterResumeFirst.flashActive, true, 'resume frame wrongly caught up flash');
  assert.ok(Math.abs(publishChain.from95.afterResumeFirst.elapsed - publishChain.from95.elapsedBeforeHide) < 1e-5, 'resume frame added hidden dt to flashElapsed');
  assert.equal(publishChain.from95.handoffDone, true);
  assert.ok(publishChain.from95.visFrames >= 90, `expected >=90 visible 100% frames, got ${publishChain.from95.visFrames}`);
  assert.ok(publishChain.from95.retJankStep <= 6.0 + 1e-4, `handoff jank step > 6°: ${publishChain.from95.retJankStep}`);
  assert.ok(publishChain.from95.retMaxStep60 <= 3.0 + 1e-4, `handoff 60Hz step > 3°: ${publishChain.from95.retMaxStep60}`);
  assert.ok(Math.abs(publishChain.from95.finalRetAng - 319) < 0.05, `handoff did not settle at 319°: ${publishChain.from95.finalRetAng}`);

  // 18F-2: 入轨中（首快照直接回执）-> 先走完入轨 -> 0..100 完整圈 -> ≥90 帧 100% 闪现
  await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await run(`mock.click('start')`);
  await settle();
  publishChain.fromEntry = await run(`(async () => {
    mock.instantSnapshotPublish = true;
    mock.click('confirmOk');
    for (let k = 0; k < 20 && state().analysis.phase !== 'summary'; k++) await Promise.resolve();
    const imm = { phase: state().analysis.phase, displayPhase: state().analysis.displayPhase, finishing: state().analysis.finishing, flashActive: state().analysis.flashActive, centerA: state().center[0].A, centerU: state().center[0].U };
    let entryF = 0, finishF = 0, flashF = 0, premature = 0, maxStep = 0, prev = state().bladeAng;
    for (let i = 1; i <= 260; i++) {
      const s = __dashao.tickManual(1 / 60);
      if (s.analysis.displayPhase === 'done') break;
      maxStep = Math.max(maxStep, s.bladeAng - prev);
      prev = s.bladeAng;
      if (s.analysis.displayPhase === 'entering') { entryF++; if (s.center[0].A === '已发布' || s.center[0].U === '%') premature++; }
      else if (s.analysis.finishing) { finishF++; if (s.center[0].A === '已发布' || s.center[0].B === '100') premature++; }
      else if (s.analysis.flashActive && s.center[0].B === '100' && s.center[0].U === '%') flashF++;
    }
    return { imm, entryF, finishF, flashF, premature, maxStep: +maxStep.toFixed(4) };
  })()`);
  assert.equal(publishChain.fromEntry.imm.phase, 'summary');
  assert.equal(publishChain.fromEntry.imm.displayPhase, 'entering');
  assert.equal(publishChain.fromEntry.premature, 0);
  assert.ok(publishChain.fromEntry.entryF >= 10 && publishChain.fromEntry.finishF >= 120 && publishChain.fromEntry.flashF >= 90 && publishChain.fromEntry.maxStep <= 3.0001);

  // 18F-3: 跟踪中途（~45%）-> 有效回执：连续直收 100（不在 95 跳或再刹）+ ≥90 帧 100% 闪现
  await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await run(`mock.click('start')`);
  await settle();
  await run(`mock.initialZero = true; mock.click('confirmOk')`);
  await settle();
  publishChain.fromMid = await run(`(() => {
    mock.advance(0.3, 60);
    mock.jobs('running', 184, 0, 12, { total: 230 }); // 80%
    mock.advance(1.0, 60); // cruising mid-flight around ~45%
    const midStart = state().analysis.displayPercent;
    const midVel = state().analysis.displayVel;
    mock.jobs('published', 230, 0, 0, { ...mock.receipt, total: 230, percent: 100 });
    let prev = state().bladeAng, maxStep = 0, minStepNear95 = Infinity, flashF = 0, premature = 0;
    for (let i = 1; i <= 260; i++) {
      const s = __dashao.tickManual(1 / 60);
      if (s.analysis.displayPhase === 'done') break;
      const step = s.bladeAng - prev;
      maxStep = Math.max(maxStep, step);
      if (s.analysis.displayPercent >= 93 && s.analysis.displayPercent <= 97) minStepNear95 = Math.min(minStepNear95, step);
      prev = s.bladeAng;
      if (s.analysis.flashActive && s.center[0].B === '100' && s.center[0].U === '%') flashF++;
      else if (s.center[0].A === '已发布' || s.center[0].B === '100') premature++;
    }
    return { midStart: +midStart.toFixed(2), midVel: +midVel.toFixed(2), maxStep: +maxStep.toFixed(4), minStepNear95: +minStepNear95.toFixed(4), flashF, premature };
  })()`);
  assert.ok(publishChain.fromMid.midStart > 30 && publishChain.fromMid.midStart < 65 && publishChain.fromMid.midVel > 10);
  assert.equal(publishChain.fromMid.premature, 0);
  assert.ok(publishChain.fromMid.maxStep <= 3.0001 && publishChain.fromMid.minStepNear95 > 2.5, `mid->100 braked at 95%: ${JSON.stringify(publishChain.fromMid)}`);
  assert.ok(publishChain.fromMid.flashF >= 90);
  smoothReport.publishChain = publishChain;
  checks.push('cruise:publish-chain-4-entries-visibility-and-handoff-180');
  console.log('PASS', 'cruise:publish-chain-4-entries-visibility-and-handoff-180', JSON.stringify({ from95TailMs: publishChain.from95.tailMs, from95VisF: publishChain.from95.visFrames, fromEntryFlashF: publishChain.fromEntry.flashF, fromMidNear95: publishChain.fromMid.minStepNear95 }));

  // 18G) 严格排队语义：finishing/flash 期间点下钻/关摘要/切版本只登记最后意图、绝不提前切视图，播完交接后执行；取消/失效立即生效并丢弃队列
  // 18G-1: 排队下钻 + 多次点击只执行最后一个（all -> close -> cache）
  await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await run(`mock.click('start')`);
  await settle();
  await run(`mock.click('confirmOk')`);
  await settle();
  await run(`mock.jobs('running', 95, 0, 5); mock.advance(3.6, 60); mock.publish();`);
  await check('18G-1 finishing active right after publish', `state().analysis.finishing && !state().analysis.flashActive && state().analysis.phase === 'summary'`);
  // Click 'all' during finishing -> queued, must NOT enter cards yet
  await press('all');
  await check('18G-1 drill click during finishing is queued without premature view switch', `state().analysis.phase==='summary' && state().analysis.pendingIntent==='openBucket' && !state().analysis.bucket`);
  // Click close during finishing -> overwrites queue with 'close'
  await press('close');
  await check('18G-1 close click overwrites pendingIntent to close while staying in summary', `state().analysis.phase==='summary' && !panel().hidden && state().analysis.pendingIntent==='close'`);
  // Advance into flash (100%): still stays in summary, then click cache sector -> overwrites last intent to openBucket('cache')
  await run(`mock.advance(0.4, 60)`);
  await check('18G-1 mid-flash still holds summary with 100% flash active', `state().analysis.phase==='summary' && state().analysis.flashActive && state().center[0].B==='100' && state().center[0].U==='%'`);
  await clickAt(await run('mock.point()'));
  await check('18G-1 sector click mid-flash overwrites queue to openBucket(cache) without early switch', `state().analysis.phase==='summary' && state().analysis.flashActive && state().analysis.pendingIntent==='openBucket' && !state().analysis.bucket`);
  // Advance past end of 1.5s flash -> hands off and executes LAST queued intent (cache in-place drill)
  await run(`mock.advance(1.5, 60)`);
  await settle();
  await run(`mock.advance(0.85, 60)`);
  await settle();
  await check('18G-1 after flash & handoff, executes last queued intent (cache in-place drill) with zero old flash', `state().analysis.phase==='drill' && state().analysis.bucket==='cache' && state().analysis.drill?.phase==='active' && state().analysis.layoutMode!=='lane' && !state().analysis.flashActive && !state().analysis.finishing && state().analysis.displayPhase==='done' && state().analysis.pendingIntent===null && state().arcs.some(a=>a.drillSegment)`);

  // 18G-2: 排队关摘要
  await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await run(`mock.click('start')`);
  await settle();
  await run(`mock.click('confirmOk')`);
  await settle();
  await run(`mock.jobs('running', 95, 0, 5); mock.advance(3.6, 60); mock.publish();`);
  await press('close');
  await check('18G-2 close queued during finishing keeps summary open', `state().analysis.phase==='summary' && !panel().hidden && state().analysis.pendingIntent==='close'`);
  await run(`mock.advance(1.9, 60)`);
  await settle();
  await check('18G-2 queued close executes after flash & handoff', `panel().hidden && state().bubble?.kind==='scanComplete' && state().analysis.displayPhase==='done' && state().analysis.pendingIntent===null`);

  // 18G-3: 排队切版本（summary 上含历史版本）
  await run(`(async()=>{mock.versions=[{...mock.receipt,publicationId:'prior-v1',publishedAt:1798300190}];mock.recovery={checked:60,failed:0,notStarted:40,checking:0};await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await settle();
  await press('prepare', 'resume');
  await press('launch');
  await settle();
  await run(`mock.jobs('running', 95, 0, 5); mock.advance(3.6, 60); mock.publish();`);
  await run(`panel().querySelector('details[data-detail="versions"]').open = true`);
  await press('version', '1');
  await check('18G-3 version switch queued during finishing keeps new receipt', `state().analysis.publicationId==='ledger-7' && state().analysis.pendingIntent==='switchVersion' && state().analysis.finishing`);
  await run(`mock.advance(1.9, 60)`);
  await settle();
  await check('18G-3 queued version switch executes after flash & handoff without old flash', `state().analysis.publicationId==='prior-v1' && !state().analysis.flashActive && !state().analysis.finishing && state().analysis.displayPhase==='done'`);

  // 18G-4: 失效/重扫立即打断并丢弃排队意图（不演成功动画、不开 cards）
  await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await run(`mock.click('start')`);
  await settle();
  await run(`mock.click('confirmOk')`);
  await settle();
  await run(`mock.jobs('running', 95, 0, 5); mock.advance(3.6, 60); mock.publish();`);
  await press('all');
  await check('18G-4 drill queued before invalidation', `state().analysis.pendingIntent==='openBucket' && state().analysis.finishing`);
  await run(`mock.config('offline-model-v3'); mock.advance(2.5, 60);`);
  await settle();
  await check('18G-4 invalidation drops queued drill immediately and plays no success flash', `panel().hidden && state().analysis.phase==='idle' && state().analysis.displayPhase==='idle' && state().analysis.pendingIntent===null && !state().analysis.bucket`);
  await run(`mock.config('offline-model')`);
  await settle();

  // 18H) 取消当场清显示状态并沿最短弧归位 319°（AI handoff 一次性限幅 ≤180°/s & ≤1/30s，到位清除）
  await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await run(`mock.click('start')`);
  await settle();
  await run(`mock.click('confirmOk')`);
  await settle();
  await run(`mock.advance(4.2, 60)`); // settled at 60% (555.5°, equiv 195.5°)
  const cancelReturn = await run(`(async () => {
    const dt = 1 / 60;
    const beforeCancelAng = state().bladeAng;
    btn('details').click();
    btn('ask', 'cancel').click();
    btn('cancel').click();
    await Promise.resolve();
    const immediateAfterCancel = {
      displayPhase: state().analysis.displayPhase,
      active: state().analysis.active,
      panelHidden: panel().hidden,
      bladeAng: Number(state().bladeAng.toFixed(4)),
      renderedAng: state().blade.ang,
    };
    const initialModJump = Math.abs(((((immediateAfterCancel.bladeAng - beforeCancelAng) % 360) + 540) % 360) - 180);
    // 先测一个 0.1s 抖动帧，确认 AI handoff 一次性 1/30s 限幅生效（步进 ≤ 6.0°）
    const jankS = __dashao.tickManual(0.1);
    const jankStep = Math.abs(jankS.bladeAng - immediateAfterCancel.bladeAng);
    let prev = jankS.bladeAng, maxStep = 0, maxDegPerSec = 0;
    const frames = [{ ms: 0, bladeAng: immediateAfterCancel.bladeAng, stepDeg: 0 }];
    for (let i = 1; i <= 110; i++) {
      const s = __dashao.tickManual(dt);
      const step = Math.abs(s.bladeAng - prev);
      maxStep = Math.max(maxStep, step);
      maxDegPerSec = Math.max(maxDegPerSec, step / dt);
      if (i <= 25 || i === 110) frames.push({ ms: Number((i * dt * 1000).toFixed(2)), bladeAng: Number(s.bladeAng.toFixed(4)), renderedAng: s.blade.ang, stepDeg: Number(step.toFixed(4)) });
      prev = s.bladeAng;
    }
    return { beforeCancelAng: Number(beforeCancelAng.toFixed(4)), immediateAfterCancel, initialModJump: Number(initialModJump.toFixed(6)), jankStep: Number(jankStep.toFixed(4)), maxStep: Number(maxStep.toFixed(4)), maxDegPerSec: Number(maxDegPerSec.toFixed(2)), finalAng: state().blade.ang, frames };
  })()`);
  {
    assert.equal(cancelReturn.immediateAfterCancel.displayPhase, 'idle');
    assert.equal(cancelReturn.immediateAfterCancel.active, false);
    assert.equal(cancelReturn.immediateAfterCancel.panelHidden, true);
    assert.ok(cancelReturn.initialModJump < 0.01, `cancel teleported blade: ${JSON.stringify(cancelReturn)}`);
    assert.ok(cancelReturn.jankStep <= 6.0 + 1e-4, `cancel return 0.1s jank step exceeded 6°: ${cancelReturn.jankStep}`);
    assert.ok(cancelReturn.maxStep <= 3.0 + 1e-4, `cancel return 60Hz step exceeded 3.0°: ${cancelReturn.maxStep}`);
    assert.ok(cancelReturn.maxDegPerSec <= 180 + 1e-2, `cancel return speed exceeded 180°/s: ${cancelReturn.maxDegPerSec}`);
    assert.ok(Math.abs(cancelReturn.finalAng - 319) < 0.05, `cancel return did not settle at 319°: ${cancelReturn.finalAng}`);
    smoothReport.cancelReturn = cancelReturn;
    checks.push('cruise:cancel-clears-display-and-180-rate-limited-return');
    console.log('PASS', 'cruise:cancel-clears-display-and-180-rate-limited-return', `from=${cancelReturn.immediateAfterCancel.renderedAng}°`, `jank=${cancelReturn.jankStep}°`, `maxStep=${cancelReturn.maxStep}°`, `final=${cancelReturn.finalAng}°`);
  }

  writeFileSync(new URL('./ai-running-gap/smooth-measurements.json', import.meta.url), JSON.stringify(smoothReport, null, 2));

  // 19) 棒 D：运行小气泡 + 底部固定条 + 详情覆盖层 + 暂停静态气泡路由 + 键盘可达 + 橙色暂停 hover 修复验收
  const bubbleDir = new URL('./ai-running-gap/bubble/', import.meta.url);
  mkdirSync(bubbleDir, { recursive: true });
  const shotBubble = async (name) => {
    const { data } = await send('Page.captureScreenshot', { format: 'png' });
    writeFileSync(new URL(`${name}.png`, bubbleDir), Buffer.from(data, 'base64'));
  };
  const bubbleReport = { packets: [], viewports: [], details: {}, pauseRouting: {}, keyboard: {}, hoverFix: {} };

  await viewport(1280, 800, 1);
  await run(`(async()=>{mock.recovery=null;mock.versions=[];mock.stale=false;mock.empty=false;await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await settle();
  const baseD1280 = await run('mock.screenPose()');

  // 19A) 运行气泡：total 未知只报阶段、0%、59 失败、长计数三位数、逐包锚点漂移 ≤1px、宽度零重排、零按钮、空白点击零触发
  await run(`mock.deferFirstPacket = true; mock.click('start')`);
  await settle();
  await run(`mock.click('confirmOk')`);
  await settle();
  await run(`mock.advance(0.4, 60)`);
  const sampleBubble = () => run(`(() => {
    const s = state(), b = s.bubble;
    const br = bar().hidden ? null : bar().getBoundingClientRect();
    return {
      phase: s.analysis.phase,
      panelHidden: panel().hidden,
      barHidden: bar().hidden,
      barText: bar().hidden ? '' : bar().innerText,
      barRect: br ? { left: Number(br.left.toFixed(2)), top: Number(br.top.toFixed(2)), width: Number(br.width.toFixed(2)), height: Number(br.height.toFixed(2)), cx: Number((br.left + br.width / 2).toFixed(2)) } : null,
      bubble: b ? { kind: b.kind, x: b.x, y: b.y, w: b.w, h: b.h, lines: b.lines, btnCount: b.buttons.length, buttons: b.buttons.map(x => ({ key: x.key, label: x.label, disabled: x.disabled })) } : null,
    };
  })()`);

  const preFirst = await sampleBubble();
  assert.equal(preFirst.panelHidden, true);
  assert.equal(preFirst.barHidden, true, 'pre-first-packet preparing must keep bottom bar unmounted');
  assert.equal(preFirst.bubble.kind, 'running');
  assert.equal(preFirst.bubble.x, 900);
  assert.equal(preFirst.bubble.y, 176);
  assert.equal(preFirst.bubble.h, 64);
  assert.equal(preFirst.bubble.btnCount, 0);
  assert.ok(preFirst.bubble.lines[0].includes('正在准备') && !preFirst.bubble.lines.join(' ').includes('0/0'));
  bubbleReport.packets.push({ tag: 'preparing-no-packet', ...preFirst.bubble });

  // total 未知（total: 0）只报阶段文字
  await run(`mock.releaseFirstPacket(0, 0, 2, { total: 0, percent: 0 })`);
  await settle();
  const unknownTotal = await sampleBubble();
  assert.equal(unknownTotal.bubble.kind, 'running');
  assert.equal(unknownTotal.bubble.h, 64);
  assert.equal(unknownTotal.bubble.btnCount, 0);
  assert.ok(unknownTotal.bubble.lines[0].includes('正在核对') && !unknownTotal.bubble.lines.join(' ').includes('/') && !unknownTotal.bubble.lines.join(' ').includes('%'));
  bubbleReport.packets.push({ tag: 'unknown-total', ...unknownTotal.bubble });

  // 0%（0/230）
  await run(`mock.jobs('running', 0, 0, 12, { total: 230, cached: 0, percent: 0 })`);
  await settle();
  const pkt0 = await sampleBubble();
  assert.equal(pkt0.bubble.lines[0], '已核对 0/230 · 其中缓存 0');
  assert.equal(pkt0.bubble.lines[1], '失败 0 · 未开始 218 · 核对中 12');
  bubbleReport.packets.push({ tag: '0pct', ...pkt0.bubble });

  // 59 失败（61/230, 缓存 12, 失败 59, 未开始 98, 核对中 12, 部分 token 上报）
  await run(`mock.jobs('running', 61, 59, 12, { total: 230, cached: 12, saved: 61, requests: 10, reportedRequests: 7, totalTokens: 11450 })`);
  await run(`mock.advance(0.8, 60)`);
  await settle();
  const pkt59 = await sampleBubble();
  assert.equal(pkt59.bubble.lines[0], '已核对 61/230 · 其中缓存 12');
  assert.equal(pkt59.bubble.lines[1], '失败 59 · 未开始 98 · 核对中 12');
  assert.equal(pkt59.bubble.btnCount, 0);
  await shotBubble('1280x800-running-bubble');
  bubbleReport.packets.push({ tag: '59-failed', ...pkt59.bubble });

  // 长计数三位数（333/999, 缓存 123, 失败 111, 未开始 222, 核对中 333）
  await run(`mock.jobs('running', 333, 111, 333, { total: 999, cached: 123, notStarted: 222, saved: 333, requests: 28, reportedRequests: 20, totalTokens: 48200 })`);
  await settle();
  const pkt3Digit = await sampleBubble();
  assert.equal(pkt3Digit.bubble.lines[0], '已核对 333/999 · 其中缓存 123');
  assert.equal(pkt3Digit.bubble.lines[1], '失败 111 · 未开始 222 · 核对中 333');
  bubbleReport.packets.push({ tag: '3-digit-counts', ...pkt3Digit.bubble });

  // 切回 59 失败态继续后续验证
  await run(`mock.jobs('running', 61, 59, 12, { total: 230, cached: 12, saved: 61, requests: 10, reportedRequests: 7, totalTokens: 11450 })`);
  await settle();
  const pktRestore = await sampleBubble();
  bubbleReport.packets.push({ tag: 'back-to-59-failed', ...pktRestore.bubble });

  // 逐包锚点漂移 ≤ 1 逻辑 px & 宽度零重排断言
  const refW = preFirst.bubble.w;
  let maxDriftX = 0, maxDriftY = 0, maxDriftW = 0;
  for (const pk of bubbleReport.packets) {
    maxDriftX = Math.max(maxDriftX, Math.abs(pk.x - 900));
    maxDriftY = Math.max(maxDriftY, Math.abs(pk.y - 176));
    maxDriftW = Math.max(maxDriftW, Math.abs(pk.w - refW));
    assert.equal(pk.h, 64, `running bubble height must be 64: ${JSON.stringify(pk)}`);
    assert.equal(pk.btnCount, 0, `running bubble must have 0 buttons: ${JSON.stringify(pk)}`);
  }
  assert.ok(maxDriftX <= 1 && maxDriftY <= 1 && maxDriftW === 0,
    `running bubble drifted or reflowed: dx=${maxDriftX}, dy=${maxDriftY}, dw=${maxDriftW}`);
  // 点击运行气泡空白处：零触发
  const callsBeforeRunBlank = await run('mock.calls.length');
  await run(`mock.clickBubbleBlank()`);
  await settle();
  assert.equal(await run('mock.calls.length'), callsBeforeRunBlank, 'clicking blank running bubble triggered IPC');
  assert.equal(await run('state().analysis.detailsOpen'), false);
  checks.push('bubble:running-anchor-width-lines-zero-buttons');
  console.log('PASS', 'bubble:running-anchor-width-lines-zero-buttons', `w=${refW}`, `drift=(${maxDriftX},${maxDriftY})`, `dw=${maxDriftW}`);

  // 19B) 底部固定条 1280×800 几何（cx=640, top=706, h=46）+ 暂停橙色 hover 样式修复 + 多视口无裁切/完整命中
  assert.ok(Math.abs(pkt59.barRect.cx - 640) <= 0.6, `1280x800 bar center x expected 640, got ${pkt59.barRect.cx}`);
  assert.ok(Math.abs(pkt59.barRect.top - 706) <= 0.6, `1280x800 bar top y expected 706, got ${pkt59.barRect.top}`);
  assert.ok(Math.abs(pkt59.barRect.height - 46) <= 0.6, `1280x800 bar height expected 46, got ${pkt59.barRect.height}`);
  assert.ok(pkt59.barText.includes('分析中') && pkt59.barText.includes('详情') && pkt59.barText.includes('暂停'));

  // 悬停底部橙色「暂停」按钮，验证 CSS 修复：橙底白字可读（不再被米色 #f4ebdc 覆盖）
  const pauseHoverInfo = await run(`(() => {
    const b = btn('pause');
    const r = b.getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  })()`);
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: pauseHoverInfo.x, y: pauseHoverInfo.y, button: 'none' });
  await settle();
  const hoverStyles = await run(`(() => {
    const b = btn('pause');
    const cs = getComputedStyle(b);
    return { matchesHover: b.matches(':hover'), bg: cs.backgroundColor, color: cs.color };
  })()`);
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 8, y: 8, button: 'none' });
  const parseRgb = (str) => (str.match(/\d+/g) || []).map(Number);
  const [bgR, bgG, bgB] = parseRgb(hoverStyles.bg);
  const [fgR, fgG, fgB] = parseRgb(hoverStyles.color);
  assert.equal(hoverStyles.matchesHover, true, 'pause button did not enter :hover');
  assert.ok(bgR >= 210 && bgG <= 130 && bgB <= 60, `pause hover background lost orange: ${hoverStyles.bg}`);
  assert.ok(fgR >= 240 && fgG >= 240 && fgB >= 240, `pause hover text lost white: ${hoverStyles.color}`);
  bubbleReport.hoverFix = hoverStyles;
  checks.push('bubble:bar-demo-geometry-and-orange-pause-hover');
  console.log('PASS', 'bubble:bar-demo-geometry-and-orange-pause-hover', `bar=${JSON.stringify(pkt59.barRect)}`, `hover=${JSON.stringify(hoverStyles)}`);

  // 19C) 详情展开/关闭、失败列表滚动与展开态逐包保留、部分 token、取消丢稿确认、环心 Δ=0、窄视口 overlay-band/overlay-top
  await press('details');
  await assertRingLocked('1280x800-details-open', baseD1280);
  await check('details open shows 59 gaps, partial tokens, saved status, cancel and keeps bar usable', `
    !panel().hidden && state().analysis.detailsOpen && !state().bubble && !bar().hidden
    && has('查看失败原因 · 59') && has('未响应目录 0') && has('未响应目录 58')
    && has('10 次请求 · 11450 token（部分上报）') && has('已保存 61 项 · 未发布')
    && btn('ask','cancel')!=null && btn('pause')!=null && !btn('pause').disabled
  `);
  await shotBubble('1280x800-details-open');

  // 滚动失败列表 + 发新进度包 -> 展开态与滚动位置保留；再手动折叠失败列表 + 发包 -> 折叠态也保留
  const scrollBefore = await run(`(() => {
    const gl = panel().querySelector('.ai-gap-list');
    gl.scrollTop = 180;
    return { scrollTop: gl.scrollTop, scrollHeight: gl.scrollHeight, clientHeight: gl.clientHeight };
  })()`);
  assert.ok(scrollBefore.scrollHeight > scrollBefore.clientHeight && scrollBefore.scrollTop > 0, `gap list not scrollable: ${JSON.stringify(scrollBefore)}`);
  await run(`mock.jobs('running', 65, 59, 8, { total: 230, cached: 12, saved: 65, requests: 11, reportedRequests: 8, totalTokens: 12100 })`);
  await settle();
  const scrollAfter = await run(`(() => {
    const gl = panel().querySelector('.ai-gap-list');
    const det = panel().querySelector('details[data-detail="gaps"]');
    return { open: det?.open, scrollTop: gl?.scrollTop, detailsOpen: state().analysis.detailsOpen, text: panel().innerText };
  })()`);
  assert.equal(scrollAfter.detailsOpen, true);
  assert.equal(scrollAfter.open, true);
  assert.ok(Math.abs(scrollAfter.scrollTop - scrollBefore.scrollTop) <= 2, `gap list scroll reset on packet: ${scrollBefore.scrollTop} -> ${scrollAfter.scrollTop}`);
  assert.ok(scrollAfter.text.includes('12100 token（部分上报）') && scrollAfter.text.includes('已保存 65 项 · 未发布'));

  // 手动收起失败列表后收新包，收起态也应保留
  await run(`panel().querySelector('details[data-detail="gaps"]').open = false`);
  await run(`mock.jobs('running', 66, 59, 7, { total: 230, cached: 12, saved: 66, requests: 12, reportedRequests: 8, totalTokens: 12400 })`);
  await settle();
  assert.equal(await run(`panel().querySelector('details[data-detail="gaps"]').open`), false, 'closed gap details reopened on packet');
  await run(`panel().querySelector('details[data-detail="gaps"]').open = true`);

  // 多视口详情展开布局核对（含 720×450 & 854×533@1.5 overlay-band 不挡底条与环心，720×900 overlay-top）
  for (const [vw, vh, dpr, expectLayout] of [
    [1280, 800, 1, 'overlay'],
    [960, 600, 1, 'overlay'],
    [720, 900, 1, 'overlay-top'],
    [720, 450, 1, 'overlay-band'],
    [1360, 620, 1, 'overlay'],
    [854, 533, 1.5, 'overlay-band'],
  ]) {
    await viewport(vw, vh, dpr);
    const b = await run(`(() => {
      const m = mock.measureSceneBounds();
      const pb = btn('pause').getBoundingClientRect();
      const db = btn('details').getBoundingClientRect();
      const px = pb.left + pb.width / 2, py = pb.top + pb.height / 2;
      const dx = db.left + db.width / 2, dy = db.top + db.height / 2;
      return {
        ...m,
        pauseHit: btn('pause').contains(document.elementFromPoint(px, py)),
        detailHit: btn('details').contains(document.elementFromPoint(dx, dy)),
        pauseRect: { left: pb.left, top: pb.top, right: pb.right, bottom: pb.bottom, width: pb.width, height: pb.height },
      };
    })()`);
    assert.equal(b.layout, expectLayout, `viewport ${vw}x${vh}@${dpr} expected ${expectLayout}, got ${b.layout}`);
    assert.equal(b.barOverlap, false, `viewport ${vw}x${vh}@${dpr} details overlapped bottom bar`);
    assert.equal(b.pauseHit, true, `viewport ${vw}x${vh}@${dpr} pause button occluded`);
    assert.equal(b.detailHit, true, `viewport ${vw}x${vh}@${dpr} detail button occluded`);
    assert.ok(b.bar.left >= 0 && b.bar.right <= vw && b.bar.bottom <= vh, `viewport ${vw}x${vh}@${dpr} bar clipped`);
    if (vw === 720 && vh === 450) await shotBubble('720x450-details-band');
    if (vw === 720 && vh === 900) await shotBubble('720x900-details-top');
    bubbleReport.viewports.push({ viewport: `${vw}x${vh}@${dpr}`, layout: b.layout, panel: b.panel, bar: b.bar, pauseHit: b.pauseHit, detailHit: b.detailHit });
  }

  await viewport(1280, 800, 1);
  // 详情内点取消本轮 -> 丢稿确认 -> 返回回详情 -> Esc 关详情回运行气泡
  await press('ask', 'cancel');
  await check('details cancel routes to discard confirmation', `!panel().hidden && has('丢弃本轮草稿') && bar().hidden`);
  await assertRingLocked('1280x800-cancel-confirm', baseD1280);
  await press('close');
  await check('returning from cancel confirm restores details overlay', `!panel().hidden && state().analysis.detailsOpen && !bar().hidden`);
  await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))`);
  await settle();
  await check('Esc closes details back to running bubble', `panel().hidden && !state().analysis.detailsOpen && state().bubble?.kind==='running' && !bar().hidden`);
  bubbleReport.details = { scrollBefore, scrollAfter: { open: scrollAfter.open, scrollTop: scrollAfter.scrollTop } };
  checks.push('bubble:details-scroll-persist-narrow-and-cancel-flow');
  console.log('PASS', 'bubble:details-scroll-persist-narrow-and-cancel-flow');

  // 19D) storageWarning 硬错误不折叠进详情 + 暂停切换静态气泡 + 空白点击零触发 + 重试/继续/saveFailed 路由
  await run(`mock.jobs('running', 70, 2, 4, { total: 230, cached: 12, saved: 70, storageWarning: '磁盘只读无法落盘' })`);
  await settle();
  await check('storageWarning visible in running bubble and notice without opening details', `
    panel().hidden && state().bubble?.kind==='running'
    && hasBubble('磁盘只读无法落盘') && !notice().hidden && notice().textContent.includes('磁盘只读无法落盘')
  `);
  await run(`mock.jobs('running', 72, 2, 4, { total: 230, cached: 12, saved: 72, storageWarning: null })`);
  await settle();

  // 19E) 键盘可达：底条「详情」/「暂停」真实 CDP 键盘聚焦与激活 + 静态气泡 Tab/方向键 + Enter/Space 显式激活 + 空白点击零触发
  await run(`btn('details').focus()`);
  assert.equal(await run(`document.activeElement === btn('details')`), true, 'details button not keyboard focusable');
  await send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Enter', code: 'Enter', text: '\r', unmodifiedText: '\r', windowsVirtualKeyCode: 13 });
  await send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13 });
  await settle();
  assert.equal(await run('state().analysis.detailsOpen'), true, 'Enter on focused details button did not open details');
  await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))`);
  await settle();

  // 聚焦底条「暂停」并按 Enter（原生按钮通过 CDP Input.dispatchKeyEvent 真实激活）
  await run(`btn('pause').focus()`);
  assert.equal(await run(`document.activeElement === btn('pause')`), true, 'pause button not keyboard focusable');
  await send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Enter', code: 'Enter', text: '\r', unmodifiedText: '\r', windowsVirtualKeyCode: 13 });
  await send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13 });
  await settle();
  await check('keyboard Enter on bottom pause collapses bar and shows paused static bubble near blade', `
    state().analysis.phase==='paused' && bar().hidden && panel().hidden
    && state().bubble?.kind==='paused' && hasBubble('已暂停')
    && hasBubbleBtn('resume','继续') && hasBubbleBtn('retry','重试失败项') && hasBubbleBtn('cancel','取消')
  `);
  await assertRingLocked('1280x800-paused-static-bubble', baseD1280);
  await shotBubble('1280x800-paused-static-bubble');

  // 暂停静态气泡空白点击 + 未聚焦 Enter/Space：零触发
  const callsBeforePauseBlank = await run('mock.calls.length');
  await run(`mock.clickBubbleBlank(); window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' })); window.dispatchEvent(new KeyboardEvent('keydown', { key: ' ' }));`);
  await settle();
  assert.equal(await run('mock.calls.length'), callsBeforePauseBlank, 'blank paused bubble click or unfocused key triggered action');
  assert.equal(await run('panel().hidden'), true, 'unfocused key opened confirm panel');

  // 键盘 Tab / ArrowRight / ArrowLeft 遍历 paused 静态气泡按钮（resume -> retry -> cancel -> resume）并显式激活 cancel -> 返回 -> 激活 retry -> 真实 ai_retry_failed
  await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab' }))`);
  assert.equal(await run('state().analysis.bubbleFocusKey'), 'resume');
  await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight' }))`);
  assert.equal(await run('state().analysis.bubbleFocusKey'), 'retry');
  await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight' }))`);
  assert.equal(await run('state().analysis.bubbleFocusKey'), 'cancel');
  await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft' }))`);
  assert.equal(await run('state().analysis.bubbleFocusKey'), 'retry');
  // 切回 cancel 并按 Space 显式打开丢稿确认，再 Esc 返回 paused 气泡
  await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight' }))`);
  await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: ' ' }))`);
  await settle();
  await check('keyboard Space on paused bubble cancel opens discard confirmation', `!panel().hidden && has('丢弃本轮草稿') && bar().hidden`);
  await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))`);
  await settle();
  assert.equal(await run('state().bubble?.kind'), 'paused');

  // 通过键盘导航到 retry 并按 Enter 触发真实 ai_retry_failed
  const retriesBeforeKb = await run(`mock.count('ai_retry_failed')`);
  await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab' })); window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab' })); window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));`);
  await settle();
  assert.equal(await run(`mock.count('ai_retry_failed')`), retriesBeforeKb + 1, 'keyboard Enter on paused bubble retry did not route to ai_retry_failed');
  assert.equal(await run('!bar().hidden && state().bubble?.kind==="running"'), true);

  // saveFailed 可见不折叠 + 键盘 Enter 激活「仅重试本机保存」-> ai_resume targets=[]
  await run(`mock.jobs('saveFailed', 230, 0, 0, { total: 230, error: 'SQLite 写入被拒绝' })`);
  await settle();
  await check('saveFailed visible in static bubble and notice without opening details', `
    panel().hidden && bar().hidden && state().bubble?.kind==='saveFailed'
    && hasBubble('本机保存失败') && hasBubble('SQLite 写入被拒绝')
    && hasBubbleBtn('resume','仅重试本机保存') && hasBubbleBtn('cancel','取消')
    && !notice().hidden && notice().textContent.includes('SQLite 写入被拒绝')
  `);
  await shotBubble('1280x800-save-failed');
  await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab' })); window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));`);
  await settle();
  assert.equal(await run('mock.targets.at(-1).length === 0 && state().analysis.phase === "saving"'), true, 'saveFailed static bubble retry did not invoke local-only ai_resume');

  // 最终通过 paused 气泡 cancel -> 确认取消收尾
  await press('pause');
  await run(`mock.click('cancel')`);
  await settle();
  await press('cancel');
  await settle();
  assert.equal(await run('!state().analysis.active && panel().hidden && bar().hidden'), true);

  bubbleReport.pauseRouting = { pauseBarCollapsed: true, blankClickZeroAction: true, saveFailedVisibleWithoutDetails: true, kbRetryRouted: true, kbSaveRetryRouted: true };
  bubbleReport.keyboard = { barDetailFocusable: true, barPauseEnterActivated: true, staticBubbleTabArrowCycle: true, staticBubbleSpaceCancel: true, staticBubbleEnterRetry: true };
  writeFileSync(new URL('bubble-measurements.json', bubbleDir), JSON.stringify(bubbleReport, null, 2));
  checks.push('bubble:pause-routing-saveFailed-and-keyboard');
  console.log('PASS', 'bubble:pause-routing-saveFailed-and-keyboard');
  }
  assert.deepEqual(network,[]);
  assert.deepEqual(errors,[]);
  writeFileSync(new URL(p4 ? 'p4-report.json' : 'p3-report.json',import.meta.url),JSON.stringify({ok:true,checks,geometries,network,calls:await run('mock.calls'),targets:await run('mock.targets')},null,2));
} finally {
  clearTimeout(timer);
  if(chrome.exitCode===null){const exit=once(chrome,'exit');chrome.kill();await exit;}
  rmSync(profile,{force:true,recursive:true,maxRetries:3});
}
