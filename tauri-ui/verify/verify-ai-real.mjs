// Offline, event-driven desktop IPC double. Chrome uses a pipe and local files, without discovery polling.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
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
    event = { scanId, jobId:`job-${generation}`, generation, seq:++seq, type, payload:{ total:100, checked, cached:Math.min(checked,7),
      failed, checking, notStarted:Math.max(0, 100-checked-failed-checking), saved:checked, percent:Math.min(checked,95), requests:6, reportedRequests:5,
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
        generation++; seq=0; jobs('running',60,0,2); return event.jobId;
      }
      if (cmd==='ai_snapshot') return event;
      if (cmd==='ai_pause') { jobs('pausing',60,0,2); jobs('paused',62); }
      if (cmd==='ai_resume') { targets.push(event.type==='saveFailed'?[]:['unstarted',event.payload.notStarted]); jobs(event.type==='saveFailed'?'saving':'running',event.payload.checked,event.payload.failed); }
      if (cmd==='ai_retry_failed') { targets.push(event.payload.gaps.map(g=>g.objectId)); jobs('running',event.payload.checked,0,event.payload.failed); }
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
  window.notice=()=>document.getElementById('ai-notice');
  window.has=text=>panel().innerText.includes(text);
  window.noReidentify=()=>!panel().innerText.includes('重新识别') && !(state().bubble?.lines||[]).join(' ').includes('重新识别') && !(state().bubble?.buttons||[]).map(b=>b.label).join(' ').includes('重新识别');
  window.btn=(action,value)=>[...document.querySelectorAll('[data-action]')].find(b=>b.dataset.action===action && (value==null||b.dataset.value===value));
  window.mock = { calls,targets,jobs,receipt,
    rows, delayStartMs: 0, expireNextStart: false,
    count:cmd=>calls.filter(c=>c.cmd===cmd).length,
    config(model){Object.assign(settings,{saved:true,hasApiKey:true,apiKeyLen:14,configured:!!model,model});emit('ai-config-changed',settings);},
    finish(){
      emit('scan-complete',{scanId,root,totalBytes:640684032,visited:150,skipped:3,unreadable:3,elapsedMs:531,source:'目录扫描',sourceKind:'Directory',
        categories:buckets.map((id,i)=>({id,bytes:[104857600,209715200,104857600,209715200,11538432][i]})),children:[]});
      emit('scan-enhanced',{scanId,generation:scanId,evidenceReady:true});
    },
    click(key){const b=state().bubble?.buttons?.find(b=>b.key===key);if(!b)throw Error('missing bubble btn '+key+': '+JSON.stringify(state().bubble));__dashao.clickLogical(b.r.x+b.r.w/2,b.r.y+b.r.h/2);},
    clickBubbleBlank(){const b=state().bubble;if(!b)throw Error('missing bubble');__dashao.clickLogical(b.x+24,b.y+52);},
    blade(){const p=state().blade.centerLogical;__dashao.clickLogical(p.x,p.y);},
    staleEvents(){for(const delta of [{generation:90},{scanId:110},{jobId:'old'},{seq:1}])emit('ai-analysis-event',{...event,seq:seq+1,...delta,type:'published',payload:receipt});},
    skip(){seq++; jobs('incomplete',95,2);},
    publish(){jobs('published',100,0,0,{...receipt,percent:100});},
    progress(p){return state().center[0].B===String(p) && state().center[0].U==='%' && Math.abs(state().blade.ang-339.5-3.6*p)<.01;},
    point(){const {stageMetrics:m,arcs,ringPose:r}=state(),a=arcs.find(a=>a.cat==='cache');const t=(a.a0+a.a1)*Math.PI/360;
      return { x:m.stageX+(r.cx+165*Math.cos(t)*r.s)*m.viewScale, y:m.stageY+(r.cy+165*Math.sin(t)*r.s)*m.viewScale };},
  };
}
const timer=setTimeout(()=>{console.error('P3 timeout',errors);chrome.kill();process.exitCode=1;},55000);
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
async function viewport(width,height){
  await send('Emulation.setDeviceMetricsOverride',{width,height,deviceScaleFactor:1,mobile:false});
  await settle();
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
  const ringCxBeforeConfirm = await run(`state().ringPose.cx`);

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

  // 7) 明确点击「确认分析整个磁盘」并连点两次（launching 置位防连点）→ ai_start 恰 1 次，进 running
  await run(`mock.delayStartMs = 40; mock.click('start')`);
  await settle();
  await run(`mock.click('confirmOk'); mock.click('confirmOk');`);
  await run(`new Promise(r=>setTimeout(r,80))`);
  await settle();
  await run(`mock.delayStartMs = 0`);
  await check('double-click confirmOk issues ai_start exactly once; arc equals center',`mock.progress(60)&&has('已核对 60/100')&&has('缓存 7')&&has('2321 token')&&mock.count('ai_start')===1&&mock.count('ai_snapshot')===1&&noReidentify()`);
  await shot('running');
  await run('mock.staleEvents()');
  await check('old generation, scan, job and duplicate rejected',`mock.progress(60)&&!mock.count('ai_items')`);
  await press('pause');
  await check('paused: received responses saved, visual progress frozen',`mock.progress(60)&&has('已保存 62 项 · 未发布') && has('已暂停') && noReidentify()`);
  await shot('paused');
  await press('resume');

  // 8) 跳序号补同步 + 进入 incomplete（2 项失败）自动补第 1 轮（无用户点击）
  await run('mock.skip()');
  await settle();
  await check('incomplete auto-retries failed round 1 without user click',`mock.count('ai_snapshot')===2 && mock.count('ai_retry_failed')===1 && JSON.stringify(mock.targets.at(-1))==='["failed-0","failed-1"]' && state().analysis.autoRetry.roundsUsed===1 && !mock.count('ai_items') && noReidentify()`);
  await shot('gaps');

  // 第 1 轮后失败清零、仅剩 3 项未开始 → 允许继续未开始项，随后 95% 封顶、saveFailed、发布
  await run(`mock.jobs('incomplete',97)`);
  await settle();
  await check('zero failed after retry: continue only unstarted',`!btn('retry') && has('继续 3 项') && mock.progress(95) && noReidentify()`);
  await press('resume');
  await run(`mock.jobs('refining',99,0,1)`);
  await check('95% cap while refining',`mock.progress(95)&&has('正在补证')&&has('核对中 1')`);
  await shot('cap');
  await run(`mock.jobs('saveFailed',100)`);
  await check('local save failure blocks publication',`mock.progress(95)&&has('仅重试本机保存') && !mock.count('ai_items') && !has('建议整理')`);
  await shot('save-failed');
  await press('resume');
  await check('save retry has no model targets',`mock.targets.at(-1).length===0 && has('正在保存建议')`);
  await run('mock.publish()');
  await check('publication gates 100 and real counts without reidentify',`mock.progress(100)&&has('建议整理 33')&&has('待核对 34')&&has('已保护 32')&&has('依据不足 1')&&has('已选 0')&&noReidentify()&&!btn('prepare','refresh')`);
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
    await press('close');
  }
  await viewport(960,600);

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
  await check('pause freezes auto-retry chain without firing round 2 or abandon',`state().analysis.phase==='paused' && state().analysis.autoRetry.roundsUsed===1 && state().analysis.autoRetry.state==='paused' && mock.count('ai_retry_failed')===${retryPBase + 1} && mock.count('ai_abandon_failed')===${abandonPBase}`);
  await press('resume');
  await run(`mock.jobs('incomplete',98,2)`);
  await settle();
  await check('resume continues round count (round 2) without resetting',`mock.count('ai_retry_failed')===${retryPBase + 2} && state().analysis.autoRetry.roundsUsed===2`);
  await run(`mock.jobs('incomplete',98,2)`);
  await settle();
  await check('post-resume round 2 still failed -> auto abandon and publish',`mock.count('ai_abandon_failed')===${abandonPBase + 1} && state().analysis.phase==='summary' && has('依据不足 3')`);

  // 11) 暂停 + 取消终止自动链并丢弃草稿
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
  await press('ask','cancel');
  await press('cancel');
  await settle();
  await check('pause then cancel discards draft and terminates auto-retry chain',`panel().hidden && !state().analysis.active && mock.count('ai_retry_failed')===${retryCBase + 1} && mock.count('ai_abandon_failed')===${abandonCBase}`);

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

  // 15) 多视口画布确认冒泡 + 暂停/恢复/取消命中测试
  for(const [w,h] of [[720,450],[720,900],[1360,620]]){
    await viewport(w,h);
    await run('mock.click("start")');await settle();
    await check(`${w}x${h} confirming bubble hits without DOM panel`, `state().bubble?.kind==='confirming' && panel().hidden`);
    await run('mock.click("confirmOk")');await settle();
    await press('pause');
    await check(`${w}x${h} confirm/pause hits`, `mock.progress(60)&&has('已暂停')`);
    await press('resume');
    await check(`${w}x${h} resume hits`, `state().analysis.phase==='running'`);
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
  }
  assert.deepEqual(network,[]);
  assert.deepEqual(errors,[]);
  writeFileSync(new URL(p4 ? 'p4-report.json' : 'p3-report.json',import.meta.url),JSON.stringify({ok:true,checks,geometries,network,calls:await run('mock.calls'),targets:await run('mock.targets')},null,2));
} finally {
  clearTimeout(timer);
  if(chrome.exitCode===null){const exit=once(chrome,'exit');chrome.kill();await exit;}
  rmSync(profile,{force:true,recursive:true,maxRetries:3});
}
