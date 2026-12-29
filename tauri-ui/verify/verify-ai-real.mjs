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
    displayPath:'X:\\'+ '多层路径\\'.repeat(30)+`样例目录 ${i}`, bytes:1234567 + i * 4567, bucket:buckets[i%5],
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
        if (mock.deferFirstPacket) {
          mock.deferFirstPacket = false;
          mock._pendingStartJobId = `job-${generation}`;
          mock._snapshotGate = new Promise(resolve => { mock._releaseSnapshot = resolve; });
          return mock._pendingStartJobId;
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
        if (args.publicationId!==receipt.publicationId || mock.stale) throw '本机版本已失效';
        const items=rows.filter(v=>args.bucket==='all'||v.bucket===args.bucket);
        const start=Number(args.cursor?.split(':').at(-1)||0);
        return {items:items.slice(start,start+40), nextCursor:items.length>start+40?`${receipt.publicationId}:${args.bucket}:${start+40}`:null};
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
    rows, delayStartMs: 0, expireNextStart: false, deferFirstPacket: false,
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
const timer=setTimeout(()=>{console.error('P3 timeout',errors);chrome.kill();process.exitCode=1;},90000);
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
  await run(`mock.advance(1.5, 60)`);
  await check('after smooth catch-up, arc equals center at 60%',`mock.progress(60) && hasBubble('已核对 60/100 · 其中缓存 7') && noReidentify()`);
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
  await run(`mock.advance(0.8, 60)`);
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
  await check('publication receipt enables summary & counts immediately before 95->100 tail finishes',`state().analysis.phase==='summary'&&has('建议整理 33')&&has('待核对 34')&&has('已保护 32')&&has('依据不足 1')&&has('已选 0')&&btn('all')!=null&&noReidentify()&&!btn('prepare','refresh')`);
  await run(`mock.advance(0.25, 60)`);
  await check('publication gates 100 and real counts without reidentify',`mock.progress(100)&&has('建议整理 33')&&has('待核对 34')&&has('已保护 32')&&has('依据不足 1')&&has('已选 0')&&noReidentify()&&!btn('prepare','refresh')`);
  ringLockMeasurements.states960.summary = await assertRingLocked('summary', readyPose960);
  await shot('published');

  for(const [w,h] of [[960,600],[720,450],[720,900],[1360,620]]){
    await viewport(w,h);
    await clickAt(await run('mock.point()'));
    await check(`${w}x${h} sector and card`, `state().analysis.bucket==='cache'&&has('工具资源')&&has('移除后')&&!has('多层路径')&&has('本机证据线索')`);
    const g=await run(`(()=>{const p=panel().getBoundingClientRect(),m=state().stageMetrics,r=state().ringPose;return {w:innerWidth,h:innerHeight,right:p.right,bottom:p.bottom,clearance:p.left-m.stageX-(r.cx+330*r.s)*m.viewScale};})()`);
    geometries.push(g);
    assert(g.clearance>=0&&g.right<=w&&g.bottom<=h,JSON.stringify(g));
    await shot(`card-${w}x${h}`);
    await press('path');
    await check('path opt-in and wraps',`has('多层路径') && panel().querySelector('article').scrollWidth<=panel().querySelector('article').clientWidth`);
    await run(`window.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowRight'}))`);
    await check('keyboard switches and collapses path',`has('2/20')&&!has('多层路径')`);
    await run(`window.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape'}))`);
    await press('all');
    await check(`${w}x${h} all pages sorted globally`, `has('样例目录 98') && has('1/99') && mock.calls.at(-1).args.cursor==='ledger-7:all:80'`);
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
    await run('mock.advance(1.5, 60)');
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

  // 18) 棒 B：AI 进度每帧平滑追赶 + 首尾短入轨/回位逐帧实测（确定性手动时钟）
  await viewport(1280, 800, 1);
  await run(`(async()=>{mock.recovery=null;mock.versions=[];mock.stale=false;mock.empty=false;await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await settle();
  const smoothReport = {};

  // 18A) 入轨（319° -> 339.5°，0.24s）：入轨中环心无 % 且显示阶段字样，入轨步进受限（≤216°/s），完成后同帧 % 与角度同源；未知总数仍只报阶段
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
      centerA: s.center[0].A,
      centerB: s.center[0].B,
      centerU: s.center[0].U,
      centerC: s.center[0].C,
    });
    frames.push(sample(state(), 0));
    for (let i = 1; i <= 16; i++) {
      frames.push(sample(__dashao.tickManual(dt), i * dt * 1000));
    }
    // 未知总数（total=0）仍只报阶段、无 %
    mock.releaseFirstPacket(0, 0, 2, { total: 0, percent: 0 });
    for (let k = 0; k < 10 && !state().analysis.seq; k++) await Promise.resolve();
    const unknownTotalSample = sample(__dashao.tickManual(dt), 17 * dt * 1000);
    // 收到首个已知总数包（0/230, 0%）：同采样帧核对 % 与角度同源
    mock.jobs('running', 0, 0, 12, { total: 230, percent: 0 });
    const firstKnownSample = sample(__dashao.tickManual(dt), 18 * dt * 1000);
    return { frames, unknownTotalSample, firstKnownSample };
  })()`);
  {
    const f = entryData.frames;
    assert.ok(Math.abs(f[0].bladeAng - 319) < 0.05, `entry must start at 319°, got ${f[0].bladeAng}`);
    assert.equal(f[0].displayPhase, 'entering');
    let maxStepDeg = 0, maxDegPerSec = 0, enteringCount = 0;
    for (let i = 0; i < f.length; i++) {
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
    assert.ok(enteringCount >= 10, `expected smooth multi-frame entry, got ${enteringCount} entering frames`);
    assert.ok(maxStepDeg <= 3.6 + 1e-3, `entry step exceeded 3.6°: ${maxStepDeg}`);
    assert.ok(maxDegPerSec <= 216 + 1e-2, `entry speed exceeded 216°/s: ${maxDegPerSec}`);
    assert.ok(Math.abs(f.at(-1).bladeAng - 339.5) < 0.01, `entry did not reach SEAM 339.5°: ${f.at(-1).bladeAng}`);
    assert.equal(entryData.unknownTotalSample.centerU, '', 'unknown total must not show %');
    assert.equal(entryData.firstKnownSample.centerB, '0');
    assert.equal(entryData.firstKnownSample.centerU, '%');
    assert.ok(Math.abs(entryData.firstKnownSample.bladeAng - 339.5) < 0.01, 'first 0% frame angle mismatch');
    smoothReport.entry = {
      startAng: f[0].bladeAng,
      endAng: f.at(-1).bladeAng,
      enteringFrames: enteringCount,
      maxStepDeg: Number(maxStepDeg.toFixed(4)),
      maxDegPerSec: Number(maxDegPerSec.toFixed(2)),
      frames: f,
    };
    checks.push('smooth:entry-319-to-339.5');
    console.log('PASS', 'smooth:entry-319-to-339.5', `maxStep=${maxStepDeg.toFixed(3)}°`, `maxSpeed=${maxDegPerSec.toFixed(1)}°/s`);
  }

  // 18B) 复刻差距报告孤立 +5pp（49/230=21% -> 61/230=26%，60Hz 手动时钟）+ 同百分比重复事件不重启缓动
  const isolated60 = await run(`(() => {
    mock.jobs('running', 49, 0, 12, { total: 230 });
    mock.advance(1.0, 60);
    const dt = 1 / 60;
    const sample = (s, ms) => ({
      ms: Number(ms.toFixed(2)),
      target: s.analysis.percent,
      displayPercent: s.analysis.displayPercent,
      displayVel: s.analysis.displayVel,
      bladeAng: Number(s.bladeAng.toFixed(4)),
      centerB: s.center[0].B,
      centerU: s.center[0].U,
      centerC: s.center[0].C,
    });
    const frames = [];
    frames.push(sample(state(), 0));
    mock.jobs('running', 61, 59, 12, { total: 230 });
    const beforeTick = sample(state(), 0);
    const bubbleTextImmediate = bubbleText();
    for (let i = 1; i <= 14; i++) {
      if (i === 3) {
        // 同百分比重复事件（62/230 仍为 floor(6200/230)=26%）：不得重置速度或重启缓动
        mock.jobs('running', 62, 59, 12, { total: 230 });
      }
      frames.push(sample(__dashao.tickManual(dt), i * dt * 1000));
    }
    return { beforeTick, bubbleTextImmediate, frames };
  })()`);
  {
    const { beforeTick, bubbleTextImmediate, frames } = isolated60;
    assert.equal(beforeTick.target, 26, 'authoritative target must update immediately on packet');
    assert.ok(bubbleTextImmediate.includes('已核对 61/230'), 'running bubble counts must update immediately');
    assert.ok(Math.abs(beforeTick.bladeAng - frames[0].bladeAng) < 1e-4, `event arrival must not jump angle before tick: ${beforeTick.bladeAng} vs ${frames[0].bladeAng}`);
    assert.equal(beforeTick.centerB, '21', 'center % must stay synced with display before tick');
    const targetAng = 339.5 + 3.6 * 26;
    let maxStepDeg = 0, settleMs = null;
    for (let i = 1; i < frames.length; i++) {
      const step = frames[i].bladeAng - frames[i - 1].bladeAng;
      assert.ok(step >= -1e-6, `isolated +5pp went backward at frame ${i}: ${step}`);
      assert.ok(frames[i].bladeAng <= targetAng + 1e-4, `isolated +5pp overshot target at frame ${i}: ${frames[i].bladeAng}`);
      const expectedCenter = String(Math.min(95, Math.floor((frames[i].bladeAng - 339.5) / 3.6 + 1e-6)));
      assert.equal(frames[i].centerB, expectedCenter, `center % diverged from angle at frame ${i}: ${JSON.stringify(frames[i])}`);
      assert.equal(frames[i].centerU, '%');
      maxStepDeg = Math.max(maxStepDeg, step);
      if (settleMs === null && Math.abs(targetAng - frames[i].bladeAng) <= 0.05) settleMs = frames[i].ms;
    }
    // 核对第 3 帧重复 26% 事件未重启缓动（第 4 帧步进仍正常推进，未回落到 0 起步）
    const step3 = frames[3].bladeAng - frames[2].bladeAng;
    const step4 = frames[4].bladeAng - frames[3].bladeAng;
    assert.ok(step4 >= step3 * 0.8, `duplicate same-percent event restarted easing: step3=${step3}, step4=${step4}`);
    assert.ok(maxStepDeg <= 3.2, `isolated +5pp 60Hz peak step exceeded 3.2°: ${maxStepDeg}`);
    assert.ok(settleMs !== null && settleMs >= 120 && settleMs <= 180, `isolated +5pp settle time out of [120,180]ms: ${settleMs}`);
    assert.ok(Math.abs(frames.at(-1).bladeAng - targetAng) <= 0.01, `isolated +5pp final error too large`);
    smoothReport.isolated60 = {
      beforeTick,
      maxStepDeg: Number(maxStepDeg.toFixed(4)),
      maxDegPerSec: Number((maxStepDeg * 60).toFixed(2)),
      settleMs,
      frames,
    };
    checks.push('smooth:isolated-+5pp-60Hz');
    console.log('PASS', 'smooth:isolated-+5pp-60Hz', `maxStep=${maxStepDeg.toFixed(3)}°`, `settleMs=${settleMs}`);
  }

  // 18C) 30Hz / 60Hz / 120Hz 按 dt 归一速度与落定断言（非固定步数）
  const multiHz = await run(`(() => {
    const out = {};
    const pairs = [[30, 72], [60, 83], [120, 95]]; // +5pp each: 26->31, 31->36, 36->41 (total=230)
    for (const [hz, nextChecked] of pairs) {
      const dt = 1 / hz;
      const startAng = state().bladeAng;
      mock.jobs('running', nextChecked, 20, 10, { total: 230 });
      const targetPct = state().analysis.percent;
      const targetAng = 339.5 + 3.6 * targetPct;
      let prev = startAng, maxDegPerSec = 0, maxStep = 0, settleMs = null, minStep = Infinity, maxOver = 0;
      const totalSteps = Math.ceil(0.25 * hz);
      for (let i = 1; i <= totalSteps; i++) {
        const s = __dashao.tickManual(dt);
        const step = s.bladeAng - prev;
        minStep = Math.min(minStep, step);
        maxStep = Math.max(maxStep, step);
        maxDegPerSec = Math.max(maxDegPerSec, step / dt);
        maxOver = Math.max(maxOver, s.bladeAng - targetAng);
        if (settleMs === null && Math.abs(targetAng - s.bladeAng) <= 0.05) settleMs = Number((i * dt * 1000).toFixed(2));
        prev = s.bladeAng;
      }
      out[hz] = { targetPct, maxStepDeg: Number(maxStep.toFixed(4)), maxDegPerSec: Number(maxDegPerSec.toFixed(2)), settleMs, minStep: Number(minStep.toFixed(6)), maxOver: Number(maxOver.toFixed(6)) };
    }
    return out;
  })()`);
  for (const hz of [30, 60, 120]) {
    const r = multiHz[hz];
    assert.ok(r.minStep >= -1e-6, `${hz}Hz backward step: ${r.minStep}`);
    assert.ok(r.maxOver <= 1e-4, `${hz}Hz overshoot: ${r.maxOver}`);
    assert.ok(r.maxDegPerSec <= 192 && r.maxDegPerSec <= 216, `${hz}Hz speed too high: ${r.maxDegPerSec}`);
    assert.ok(r.settleMs !== null && r.settleMs >= 120 && r.settleMs <= 180, `${hz}Hz settleMs out of [120,180]: ${r.settleMs}`);
  }
  smoothReport.multiHz = multiHz;
  checks.push('smooth:30-60-120Hz-dt-normalized');
  console.log('PASS', 'smooth:30-60-120Hz-dt-normalized', JSON.stringify(multiHz));

  // 18D) 连续来包单调接续（不得每包清零速度），角速度 ≤216°/s（60Hz & 30Hz & 120Hz 检验）
  const continuous = await run(`(() => {
    const dt = 1 / 60;
    const startPct = state().analysis.percent; // 41
    const frames = [];
    const packetCheckpoints = [];
    let nextChecked = 102; // ~44%, then +7 items (~+3pp) every 3 frames (50ms) for 8 packets -> ~65%
    let maxDegPerSec = 0, minStep = Infinity, maxOver = 0;
    let prevAng = state().bladeAng;
    for (let i = 1; i <= 54; i++) {
      if (i <= 24 && (i - 1) % 3 === 0) {
        const velBefore = state().analysis.displayVel;
        mock.jobs('running', nextChecked, 10, 10, { total: 230 });
        const velAfter = state().analysis.displayVel;
        packetCheckpoints.push({ frame: i, target: state().analysis.percent, velBefore, velAfter });
        nextChecked += 7;
      }
      const s = __dashao.tickManual(dt);
      const step = s.bladeAng - prevAng;
      const degPerSec = step / dt;
      minStep = Math.min(minStep, step);
      maxDegPerSec = Math.max(maxDegPerSec, degPerSec);
      const targetAng = 339.5 + 3.6 * s.analysis.percent;
      maxOver = Math.max(maxOver, s.bladeAng - targetAng);
      const expectedCenter = String(Math.min(95, Math.floor((s.bladeAng - 339.5) / 3.6 + 1e-6)));
      frames.push({
        ms: Number((i * dt * 1000).toFixed(2)),
        target: s.analysis.percent,
        displayPercent: Number(s.analysis.displayPercent.toFixed(3)),
        velDegPerSec: Number((s.analysis.displayVel * 3.6).toFixed(2)),
        bladeAng: Number(s.bladeAng.toFixed(4)),
        stepDeg: Number(step.toFixed(4)),
        centerB: s.center[0].B,
        centerMatch: s.center[0].B === expectedCenter && s.center[0].U === '%',
      });
      prevAng = s.bladeAng;
    }
    return { startPct, finalTarget: state().analysis.percent, finalDisplay: state().analysis.displayPercent, maxDegPerSec: Number(maxDegPerSec.toFixed(2)), minStep: Number(minStep.toFixed(6)), maxOver: Number(maxOver.toFixed(6)), packetCheckpoints, frames };
  })()`);
  {
    assert.ok(continuous.minStep >= -1e-6, `continuous stream went backward: ${continuous.minStep}`);
    assert.ok(continuous.maxOver <= 1e-4, `continuous stream overshot: ${continuous.maxOver}`);
    assert.ok(continuous.maxDegPerSec <= 216 + 1e-2, `continuous stream exceeded 216°/s: ${continuous.maxDegPerSec}`);
    assert.ok(continuous.frames.every(x => x.centerMatch), 'continuous stream center % diverged from blade angle');
    // 第 2..8 个连续包到达时，速度均 > 0 且未在来包时被清零
    for (const cp of continuous.packetCheckpoints.slice(1)) {
      assert.ok(cp.velBefore > 1 && cp.velAfter === cp.velBefore, `continuous packet reset velocity: ${JSON.stringify(cp)}`);
    }
    assert.ok(Math.abs(continuous.finalDisplay - continuous.finalTarget) < 0.01, `continuous stream failed to settle`);
    smoothReport.continuous = {
      startPct: continuous.startPct,
      finalTarget: continuous.finalTarget,
      maxDegPerSec: continuous.maxDegPerSec,
      packetCheckpoints: continuous.packetCheckpoints,
      frames: continuous.frames.slice(0, 30),
    };
    checks.push('smooth:continuous-packets-monotonic-capped');
    console.log('PASS', 'smooth:continuous-packets-monotonic-capped', `maxSpeed=${continuous.maxDegPerSec}°/s`);
  }

  // 18E) 暂停中途冻结显示值（计数继续按包更新）+ 恢复从冻结值接续
  const pauseResume = await run(`(async () => {
    const dt = 1 / 60;
    // 推送新目标（151 -> 196, ~65% -> 85%），追 4 帧后中途点暂停
    mock.jobs('running', 196, 5, 10, { total: 230 });
    for (let i = 0; i < 4; i++) __dashao.tickManual(dt);
    const beforePause = state();
    // 直接触发暂停按钮
    btn('pause').click();
    await Promise.resolve();
    const atPause = state();
    // 在途回包增加已保存计数（202/230）
    mock.jobs('paused', 202, 5, 0, { total: 230, saved: 202 });
    const pausedFrames = [];
    for (let i = 1; i <= 12; i++) {
      const s = __dashao.tickManual(dt);
      pausedFrames.push({ ms: Number((i * dt * 1000).toFixed(2)), bladeAng: Number(s.bladeAng.toFixed(4)), displayPercent: s.analysis.displayPercent, centerB: s.center[0].B, centerC: s.center[0].C });
    }
    const pausedBubbleText = bubbleText();
    // 点击静态暂停气泡「继续」并推进，核对从冻结值单调接续到目标
    mock.click('resume');
    await Promise.resolve();
    const resumeFrames = [];
    let prev = state().bladeAng, maxDegPerSec = 0, minStep = Infinity;
    for (let i = 1; i <= 40; i++) {
      const s = __dashao.tickManual(dt);
      const step = s.bladeAng - prev;
      minStep = Math.min(minStep, step);
      maxDegPerSec = Math.max(maxDegPerSec, step / dt);
      resumeFrames.push({ ms: Number((i * dt * 1000).toFixed(2)), bladeAng: Number(s.bladeAng.toFixed(4)), displayPercent: Number(s.analysis.displayPercent.toFixed(3)), centerB: s.center[0].B });
      prev = s.bladeAng;
    }
    return {
      frozenDisplay: beforePause.analysis.displayPercent,
      frozenAng: Number(beforePause.bladeAng.toFixed(4)),
      atPauseFrozen: atPause.analysis.displayFrozen,
      atPauseAng: Number(atPause.bladeAng.toFixed(4)),
      pausedBubbleText,
      pausedFrames,
      resumeFrames: resumeFrames.slice(0, 15),
      finalDisplay: state().analysis.displayPercent,
      finalTarget: state().analysis.percent,
      resumeMaxDegPerSec: Number(maxDegPerSec.toFixed(2)),
      resumeMinStep: Number(minStep.toFixed(6)),
    };
  })()`);
  {
    assert.ok(pauseResume.frozenDisplay > 65.5 && pauseResume.frozenDisplay < 84, `expected mid-flight pause display, got ${pauseResume.frozenDisplay}`);
    assert.equal(pauseResume.atPauseFrozen, true);
    assert.ok(Math.abs(pauseResume.atPauseAng - pauseResume.frozenAng) < 1e-4, 'pause click jumped angle');
    assert.ok(pauseResume.pausedBubbleText.includes('已保存 202 项 · 未发布'), 'in-flight saved count must update in paused bubble');
    for (const pf of pauseResume.pausedFrames) {
      assert.ok(Math.abs(pf.bladeAng - pauseResume.frozenAng) < 1e-4, `paused display drifted: ${JSON.stringify(pf)}`);
      assert.ok(pf.centerC.includes('202 / 230'), 'center count subtitle should reflect in-flight count');
    }
    assert.ok(pauseResume.resumeMinStep >= -1e-6, `resume went backward: ${pauseResume.resumeMinStep}`);
    assert.ok(pauseResume.resumeMaxDegPerSec <= 216 + 1e-2, `resume exceeded 216°/s: ${pauseResume.resumeMaxDegPerSec}`);
    assert.ok(Math.abs(pauseResume.finalDisplay - pauseResume.finalTarget) < 0.01, 'resume failed to settle at target');
    smoothReport.pauseResume = pauseResume;
    checks.push('smooth:mid-flight-pause-freeze-and-resume');
    console.log('PASS', 'smooth:mid-flight-pause-freeze-and-resume', `frozenAt=${pauseResume.frozenDisplay.toFixed(2)}%`, `resumeMaxSpeed=${pauseResume.resumeMaxDegPerSec}°/s`);
  }

  // 18E2) incomplete + 自动重试链延续同一显示轨迹（不重置、只进不退）
  const retryContinuity = await run(`(async () => {
    const beforeDisplay = state().analysis.displayPercent;
    const beforeAng = state().bladeAng;
    const retriesBefore = mock.count('ai_retry_failed');
    mock.jobs('incomplete', 207, 3, 0, { total: 230 }); // 90%
    await new Promise(r => setTimeout(r, 10));
    const afterAutoRetry = state();
    let prev = beforeAng, minStep = Infinity;
    for (let i = 0; i < 30; i++) {
      const s = __dashao.tickManual(1 / 60);
      minStep = Math.min(minStep, s.bladeAng - prev);
      prev = s.bladeAng;
    }
    return {
      beforeDisplay,
      afterDisplay: afterAutoRetry.analysis.displayPercent,
      afterTarget: afterAutoRetry.analysis.percent,
      finalDisplay: state().analysis.displayPercent,
      retryFired: mock.count('ai_retry_failed') === retriesBefore + 1,
      minStep: Number(minStep.toFixed(6)),
    };
  })()`);
  {
    assert.equal(retryContinuity.retryFired, true, 'auto-retry should fire on incomplete with failed items');
    assert.ok(retryContinuity.afterDisplay >= retryContinuity.beforeDisplay - 1e-6, 'auto-retry reset displayPercent');
    assert.ok(retryContinuity.minStep >= -1e-6, `auto-retry display went backward: ${retryContinuity.minStep}`);
    assert.ok(Math.abs(retryContinuity.finalDisplay - retryContinuity.afterTarget) < 0.01);
    smoothReport.retryContinuity = retryContinuity;
    checks.push('smooth:incomplete-auto-retry-continuity');
    console.log('PASS', 'smooth:incomplete-auto-retry-continuity', `${retryContinuity.beforeDisplay.toFixed(1)}% -> ${retryContinuity.finalDisplay.toFixed(1)}%`);
  }

  // 18F) 95% 封顶 -> saveFailed 仍封顶 -> 有效回执打开 95->100 末段 -> 动画未完下钻即刻可用 -> 100% 闪现结束短回位 319°
  const publishTail = await run(`(() => {
    const dt = 1 / 60;
    mock.jobs('running', 225, 0, 5, { total: 230 }); // 95% cap
    mock.advance(0.6, 60);
    const atCap = { target: state().analysis.percent, display: state().analysis.displayPercent, bladeAng: Number(state().bladeAng.toFixed(4)) };
    mock.jobs('saveFailed', 230, 0, 0, { total: 230 });
    mock.advance(0.2, 60);
    const atSaveFailed = { target: state().analysis.percent, display: state().analysis.displayPercent, bladeAng: Number(state().bladeAng.toFixed(4)) };
    // 有效回执到达
    mock.jobs('published', 230, 0, 0, { ...mock.receipt, total: 230, percent: 100 });
    const immediate = {
      phase: state().analysis.phase,
      busy: state().analysis.busy,
      displayPercent: state().analysis.displayPercent,
      bladeAng: Number(state().bladeAng.toFixed(4)),
      hasSummary: panel().innerText.includes('建议整理 33'),
      canDrillNow: Boolean(btn('all') && !btn('all').disabled),
    };
    const tailFrames = [];
    let prev = state().bladeAng, tailMaxStep = 0, tailSettleMs = null;
    for (let i = 1; i <= 15; i++) {
      const s = __dashao.tickManual(dt);
      const step = s.bladeAng - prev;
      tailMaxStep = Math.max(tailMaxStep, step);
      if (tailSettleMs === null && Math.abs(699.5 - s.bladeAng) <= 0.05) tailSettleMs = Number((i * dt * 1000).toFixed(2));
      tailFrames.push({
        ms: Number((i * dt * 1000).toFixed(2)),
        displayPercent: Number(s.analysis.displayPercent.toFixed(3)),
        bladeAng: Number(s.bladeAng.toFixed(4)),
        stepDeg: Number(step.toFixed(4)),
        centerB: s.center[0].B,
        centerU: s.center[0].U,
        flashActive: s.analysis.flashActive,
      });
      prev = s.bladeAng;
    }
    // 推进至 1.5s 闪现结束并采集回位 339.5° -> 319° 逐帧
    const returnFrames = [];
    let returnMaxStep = 0, flashEndMs = null;
    let prevReturn = state().bladeAng;
    for (let i = 16; i <= 150; i++) {
      const s = __dashao.tickManual(dt);
      const ms = Number((i * dt * 1000).toFixed(2));
      if (flashEndMs === null && !s.analysis.flashActive) flashEndMs = ms;
      // 模 360 等价最小角差核对无硬跳
      const rawDiff = s.bladeAng - prevReturn;
      const modDiff = ((((rawDiff % 360) + 540) % 360) - 180);
      if (flashEndMs !== null) {
        returnMaxStep = Math.max(returnMaxStep, Math.abs(modDiff));
        if (returnFrames.length < 36) {
          returnFrames.push({ ms, bladeAng: Number(s.bladeAng.toFixed(4)), stepDeg: Number(modDiff.toFixed(4)), centerB: s.center[0].B, centerU: s.center[0].U });
        }
      }
      prevReturn = s.bladeAng;
    }
    return { atCap, atSaveFailed, immediate, tailMaxStep: Number(tailMaxStep.toFixed(4)), tailSettleMs, tailFrames, flashEndMs, returnMaxStep: Number(returnMaxStep.toFixed(4)), finalReturnAng: Number(state().bladeAng.toFixed(4)), returnFrames };
  })()`);
  {
    assert.equal(publishTail.atCap.target, 95);
    assert.ok(Math.abs(publishTail.atCap.bladeAng - 681.5) < 0.01);
    assert.equal(publishTail.atSaveFailed.target, 95);
    assert.ok(Math.abs(publishTail.atSaveFailed.bladeAng - 681.5) < 0.01, 'saveFailed broke 95% cap');
    assert.equal(publishTail.immediate.phase, 'summary');
    assert.equal(publishTail.immediate.busy, false);
    assert.equal(publishTail.immediate.hasSummary, true);
    assert.equal(publishTail.immediate.canDrillNow, true);
    assert.ok(Math.abs(publishTail.immediate.bladeAng - 681.5) < 0.01, 'publish jumped immediately to 100% before tick');
    assert.ok(publishTail.tailMaxStep <= 3.2, `publish 95->100 peak step exceeded 3.2°: ${publishTail.tailMaxStep}`);
    assert.ok(publishTail.tailSettleMs !== null && publishTail.tailSettleMs >= 120 && publishTail.tailSettleMs <= 180, `publish tail settleMs out of [120,180]: ${publishTail.tailSettleMs}`);
    assert.ok(publishTail.flashEndMs !== null && publishTail.flashEndMs >= 1480 && publishTail.flashEndMs <= 1560, `flash end timing unexpected: ${publishTail.flashEndMs}`);
    assert.ok(publishTail.returnMaxStep <= 3.6 + 1e-3, `post-flash return step exceeded 3.6°: ${publishTail.returnMaxStep}`);
    assert.ok(Math.abs(publishTail.finalReturnAng - 319) < 0.05, `post-flash return did not settle at 319°: ${publishTail.finalReturnAng}`);
    smoothReport.publishTail = publishTail;
    checks.push('smooth:95-cap-publish-tail-and-return-319');
    console.log('PASS', 'smooth:95-cap-publish-tail-and-return-319', `tailMax=${publishTail.tailMaxStep}°`, `tailSettle=${publishTail.tailSettleMs}ms`, `retMax=${publishTail.returnMaxStep}°`);
  }

  // 18G) 末段动画未播完时，summary 下钻立即可用（不等动画结束）
  await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await run(`mock.click('start')`);
  await settle();
  await run(`mock.click('confirmOk')`);
  await settle();
  await run(`mock.jobs('running', 95, 0, 5); mock.advance(1.6, 60); mock.publish();`);
  const drillBeforeTailDone = await run(`state().analysis.flashActive && state().analysis.displayPercent < 99 && state().analysis.phase === 'summary'`);
  assert.equal(drillBeforeTailDone, true, 'expected publish tail still in progress right after publish');
  await press('all');
  await check('drill opens immediately before publish tail finishes', `state().analysis.phase==='cards' && state().analysis.bucket==='all' && has('样例目录 98')`);

  // 18H) 取消当场清显示状态并沿现有归位路径短程回位 319°（步进受限 ≤216°/s，无瞬移）
  await run(`(async()=>{mock.recovery=null;mock.versions=[];await __dashao.startScan();mock.finish();mock.advance(1.0, 60);})()`);
  await run(`mock.click('start')`);
  await settle();
  await run(`mock.click('confirmOk')`);
  await settle();
  await run(`mock.advance(1.5, 60)`); // settled at 60% (555.5°, equiv 195.5°)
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
    };
    const initialModJump = Math.abs(((((immediateAfterCancel.bladeAng - beforeCancelAng) % 360) + 540) % 360) - 180);
    let prev = immediateAfterCancel.bladeAng, maxStep = 0, maxDegPerSec = 0;
    const frames = [{ ms: 0, bladeAng: immediateAfterCancel.bladeAng, stepDeg: 0 }];
    for (let i = 1; i <= 95; i++) {
      const s = __dashao.tickManual(dt);
      const step = Math.abs(s.bladeAng - prev);
      maxStep = Math.max(maxStep, step);
      maxDegPerSec = Math.max(maxDegPerSec, step / dt);
      if (i <= 25 || i === 95) frames.push({ ms: Number((i * dt * 1000).toFixed(2)), bladeAng: Number(s.bladeAng.toFixed(4)), stepDeg: Number(step.toFixed(4)) });
      prev = s.bladeAng;
    }
    return { beforeCancelAng: Number(beforeCancelAng.toFixed(4)), immediateAfterCancel, initialModJump: Number(initialModJump.toFixed(6)), maxStep: Number(maxStep.toFixed(4)), maxDegPerSec: Number(maxDegPerSec.toFixed(2)), finalAng: Number(state().bladeAng.toFixed(4)), frames };
  })()`);
  {
    assert.equal(cancelReturn.immediateAfterCancel.displayPhase, 'idle');
    assert.equal(cancelReturn.immediateAfterCancel.active, false);
    assert.equal(cancelReturn.immediateAfterCancel.panelHidden, true);
    assert.ok(cancelReturn.initialModJump < 0.01, `cancel teleported blade: ${JSON.stringify(cancelReturn)}`);
    assert.ok(cancelReturn.maxStep <= 3.6 + 1e-3, `cancel return step exceeded 3.6°: ${cancelReturn.maxStep}`);
    assert.ok(cancelReturn.maxDegPerSec <= 216 + 1e-2, `cancel return speed exceeded 216°/s: ${cancelReturn.maxDegPerSec}`);
    assert.ok(Math.abs(cancelReturn.finalAng - 319) < 0.05, `cancel return did not settle at 319°: ${cancelReturn.finalAng}`);
    smoothReport.cancelReturn = cancelReturn;
    checks.push('smooth:cancel-clears-display-and-rate-limited-return');
    console.log('PASS', 'smooth:cancel-clears-display-and-rate-limited-return', `from=${cancelReturn.immediateAfterCancel.bladeAng}°`, `maxStep=${cancelReturn.maxStep}°`, `final=${cancelReturn.finalAng}°`);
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
