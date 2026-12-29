// From tauri-ui: node verify/measure-ai-drill-expansion.mjs <read-only gold project root>
// Offline. Share the existing CDP pipe and P4 IPC doubles, never execute their test bodies.
import { readFileSync, writeFileSync, mkdirSync, mkdtempSync, rmSync, realpathSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
const root = new URL('./',import.meta.url);
const get = f => readFileSync(new URL(f,root),'utf8').replaceAll('\r','');
function part(f,a,b) {
  const text=get(f), i=text.indexOf(a), j=text.indexOf(b,i+1);
  assert.ok(i>=0 && j>i,`harness changed: ${f} ${a}`);
  return text.slice(i,j);
}
const gold = resolve(process.argv[2] || process.env.AI_RUNNING_GOLD || '.');
const values=JSON.parse(readFileSync(join(gold,'document.json'),'utf8')).values;
const out=fileURLToPath(new URL('ai-drill-expansion/',root));
mkdirSync(out,{recursive:true});
const localFixture = part('verify-ai-real.mjs','function install()','const timer=');
const p4Fixture = part('verify-ai-review.mjs','function installReview()','export async function verifyReview');
const data={goldFrames:[],desktop:[],hashes:{},scale:[]};
for(const name of ['data','state','ui','aiBubble','ring','layout','kit','scene']) {
  const hash=s=>createHash('sha256').update(s.replaceAll('\r','')).digest('hex').slice(0,12);
  data.hashes[name]=[hash(readFileSync(join(gold,'src',name+'.js'),'utf8')),hash(get('../js/demo/'+name+'.js'))];
}
// Each run imports the external sources and repository mirror independently.
async function load(base,v) {
  const g=await import(base+'state.js'), gl=await import(base+'layout.js'), gs=await import(base+'scene.js');
  const m=await import('./js/demo/state.js'), ml=await import('./js/demo/layout.js');
  const r=document.createElement('div'), h=gs.default({root:r,width:1280,height:800,pixelRatio:1});
  const c=r.querySelector('canvas'), ctx=c.getContext('2d'), t0=v.initialHold+v.sweepDuration;
  const L=gl.buildLayout(ctx,1280,800,v.brandName), M=ml.buildLayout(ctx,1280,800,v.brandName);
  function geom(s){return [s.poseC,s.drillM,s.reformM1,s.reformM2,s.bladeAng,s.specC.arcs,s.photoArc,s.center,s.voices,s.items.map(i=>[i.labelA,i.expand,i.pop]),s.legendA,s.ai.publishA,s.aiBubble?.kind]}
  window.gFrame=t=>{
    const S=g.computeState(t+t0,t0,L,v), D=m.computeState(t+t0,t0,M,v);
    const left=geom(S),right=geom(D),diff=[];
    function compare(a,b,key){
      if(a===b)return;
      if(typeof a==='number'&&typeof b==='number'&&Math.abs(a-b)<1e-7)return;
      if(a&&b&&typeof a==='object'&&typeof b==='object'){
        for(const k of new Set([...Object.keys(a),...Object.keys(b)]))compare(a[k],b[k],key+'.'+k);
      }else diff.push([key,a,b]);
    }
    compare(left,right,'s');
    const arcs=S.specC.arcs.map(a=>[a.item??a.cat,a.a0,a.a1,a.r0,a.r1,a.hover||0,!!a.ghost,a.valA]);
    const b=S.aiBubble;
    return {t,diff,match:JSON.stringify(left)===JSON.stringify(right),scale:S.poseC.s,hero:S.heroMix,m:S.drillM,reset:[S.reformM1,S.reformM2],ov:S.ovLabelC,pub:S.ai.publishA,arcs,
      center:S.center.map(x=>[x.A,x.B,x.C,x.alpha]),angle:S.bladeAng,bubble:b?[b.kind,b.alpha]:null,
      voice:S.voices.map(x=>[x.s,x.alpha*S.voiceA]),legend:S.legendA,labels:S.items.map(x=>x.labelA),
      focus:S.items.map(x=>x.expand),selected:S.items.map(x=>x.incP),photo:[S.photoArc.r0,S.photoArc.r1,S.photoArc.alpha],
      flown:S.items.filter(x=>x.flyU>0).length,channel:S.channelA};
  };
  window.gShot=t=>{
    const text=[],circles=[],dotR=142*g.computeState(t+t0,t0,L,v).poseC.s;
    const orig=ctx.fillText,arc=ctx.arc;
    ctx.fillText=function(s,x,y,...args){if(this.globalAlpha>0.001)text.push([s,x,y,this.globalAlpha]);return orig.call(this,s,x,y,...args)};
    ctx.arc=function(x,y,rad,...args){const d=Math.hypot(x-640,y-gl.CY);if(Math.abs(d-dotR)<.2 && rad<9) circles.push([x,y,rad,this.globalAlpha]);return arc.call(this,x,y,rad,...args)};
    try {h.prepareFrame(t+t0,v)} finally {ctx.fillText=orig;ctx.arc=arc}
    return {text,circles,png:c.toDataURL().split(',')[1]};
  };
  return {t0,center:[gl.CX,gl.CY],ring:gl.RING,anchors:L.itemAnchor,mid:g.ITEM_MID,ov:g.SUB_OV,dr:g.SUB_DR};
}
function desktopProbe(){
  window.captureReview=()=>{
    const s=state(),a=s.analysis,p=mock.screenPose();
    return {cx:p.cx,cy:p.cy,R:p.radius,angle:s.bladeAng,arcs:s.arcs.map(x=>[x.cat,x.a0,x.a1]),center:s.center,
      view:a.view||a.phase,layout:a.layoutMode,bucket:a.bucket,selected:a.selected,bytes:a.bytes,bubble:s.bubble?.kind||null,
      orb:!orb().hidden,marks:[...document.querySelectorAll('.ai-sector-count:not([hidden])')].map(e=>[e.dataset.bucket,e.innerText]),
      items:mock.count('ai_items'),ask:mock.count('ai_ask'),plan:mock.count('ai_plan')};
  };
}
// Hold the first page to distinguish immediate layout changes from data availability.
async function main({send,run,shot,save,settle,viewport,navigate}){
  await navigate(localFixture+'\ninstall();');
  await run('(async()=>{await __dashao.ready;await document.fonts.ready;await __dashao.startScan();mock.finish()})()');
  await settle();
  await run(`(${p4Fixture})();(${desktopProbe})();`);
  await settle();
  const cmd=async s=>{await run(`(()=>{${s}})()`);await settle()};
  const capture=async key=>{const f=await run('({...captureReview(),panel:panel().innerText})');data.desktop.push({key,...f});console.log(key,f.view,f.cx,f.cy,f.angle,f.layout,f.selected,f.marks,f.items,f.bubble);await shot('desktop-'+key);return f};
  await cmd("mock.click('start');jump(25)");await cmd("mock.click('confirmOk')");await cmd('jump(80);mock.publish();jump(180)');
  const before=await capture('published');
  await cmd(`const invoke=__TAURI__.core.invoke;__TAURI__.core.invoke=async (name,args)=>{const p=invoke(name,args);if(name==='ai_items'&&!mock.hold){mock.hold=true;await new Promise(r=>mock.release=r)}return p};`);
  const pt=await run('mock.point()');
  for(const type of ['mouseMoved','mousePressed','mouseReleased'])await send('Input.dispatchMouseEvent',{type,...pt,button:'left',clickCount:1});
  await settle(); const start=await capture('loading');await cmd('mock.release()');const card=await capture('cards');
  data.desktopFrames=await run('Array.from({length:60},(_,i)=>{jump(1);const {cx,cy,angle,marks,arcs}=captureReview();return {i:i+1,cx,cy,angle,marks,arcs}})');
  await cmd("btn('select','1').click();btn('explain','why').click()");const why=await capture('why');
  await cmd("btn('follow').click()");await cmd("mock.reply('离线追问回执');jump(12)");const reply=await capture('reply');
  await cmd("btn('add').click()");await cmd('jump(60)');const added=await capture('selected');
  await cmd("btn('plan').click()");const plan=await capture('plan');await cmd("btn('remove').click()");await cmd('jump(45)');const removed=await capture('removed');
  await cmd("btn('close').click();btn('close').click()");const end=await capture('back');
  assert.ok(start.cx<before.cx-80 && start.layout==='lane' && card.arcs.length===5 && before.marks.length===0 && !card.selected);
  assert.ok(!why.ask && reply.ask===1 && added.selected===1 && added.marks.length===1 && plan.layout==='lane' && !removed.selected && before.cx===end.cx);
  data.demo=await run(`(${load})(${JSON.stringify(pathToFileURL(join(gold,'src')).href+'/')},${JSON.stringify(values)})`);
  data.shots={};
  const keys=[23.25,23.4,23.75,24.2,24.29,24.32,24.33,24.42,24.44,24.49,24.66,24.68,24.83,24.9,25,25.02,25.18,25.3,25.4,26.3,26.66,26.9,27.1,27.46,27.9,28.26,28.7,29.2,29.7,30,30.5,30.9,31.26,31.5,31.75,32.9,33.16,34,34.3,34.6,34.74,35.4];
  data.keys=await run(`${JSON.stringify(keys)}.map(gFrame)`);
  for(let n=0;n<=738;n+=60){data.goldFrames.push(...await run(`Array.from({length:${Math.min(60,739-n)}},(_,i)=>gFrame(23.2+(${n}+i)/60))`))}
  for(const t of [23.4,23.75,24.2,24.33,24.42,24.49,24.66,24.83,25,25.4,26.66,27.46,28.26,29.2,30.5,31.26,31.65,33.5,34.3,34.74,35.4]){
    const {png,...probe}=await run(`gShot(${t})`);data.shots[t]=probe;save('gold-'+t.toFixed(2),png);
  }
  console.log('diffs beyond 1e-7',data.goldFrames.filter(f=>f.diff.length>0).length, data.goldFrames.find(f=>f.diff.length)?.diff.slice(0,3));console.log('mirror',data.goldFrames.filter(x=>x.match).length,'of',data.goldFrames.length);
  const frames=data.goldFrames;
  data.stops=[26.3,27.1,27.9,28.7,31.5,31.75].map((t,i,starts)=>{
    const stop=starts[i+1]||32.98,angle=[...data.demo.mid.slice(0,4),data.demo.mid[5],319][i];
    const region=frames.filter(f=>f.t>=t-1e-7&&f.t<stop-1e-7);
    const err=a=>Math.abs(((a-angle+180)%360+360)%360-180);
    const settled=region.findLastIndex(f=>err(f.angle)>1)+1;
    const peak=Math.max(...region.slice(1).map((f,j)=>Math.abs(f.angle-region[j].angle)*60));
    return {t,stop,angle,peak,settled:region[settled]?.t??null,hold:region[settled]?stop-region[settled].t:0};
  });
  assert.ok(data.goldFrames.length===739 && data.keys.every(x=>x.center.length<=1));
  assert.equal(data.shots['23.75'].circles.length,10);assert.equal(data.shots['24.42'].circles.length,0);
  assert.equal(new Set(data.desktopFrames.map(x=>x.angle)).size,1);
  assert.equal(new Set(data.desktopFrames.map(x=>JSON.stringify(x.arcs))).size,1);
  assert.ok(data.shots['25.4'].text.some(x=>x[0]==='当前文件夹 · 其余 617 GB'));
  for (const n of [5,50,100,230]) for(const scale of [1,.75,.555]){
    const arc=2*Math.PI*167*scale/n,cap=Math.min(12,Math.floor(360/(1.1+32*180/(Math.PI*167*scale)))),min=1.1+32*180/(Math.PI*167*scale);
    // Projection stress: an item too small to hit remains available via its group/list.
    for(const kind of ['flat','skew','oneLarge']){
      const rows=Array.from({length:n},(_,id)=>({id,bytes:kind==='flat'?1:kind==='skew'?Math.ceil(1e6/(1+id)**1.5):id===0?1e6:1}));
      const total=rows.reduce((a,b)=>a+b.bytes,0),deg=x=>360*x.bytes/total;
      const head=rows.filter(x=>deg(x)>=min).slice(0,cap),rest=rows.slice(head.length);
      if(rest.length && head.length===cap)rest.unshift(head.pop());
      const tail=rest.reduce((a,b)=>a+b.bytes,0),tailDeg=tail*360/total;
      assert.equal(tail+head.reduce((a,b)=>a+b.bytes,0),total);
      assert.equal(new Set([...head,...rest].map(x=>x.id)).size,n);
      assert.ok(head.length+Number(tail>0)<=cap);
      data.scale.push({kind,n,scale,arc,cap,min,head:head.length,tail:rest.length,tailDeg,tailViaList:tail>0&&tailDeg<min,groups:Math.ceil(n/5)});
    }
  }
}
const profile = mkdtempSync(join(out, '.chrome-'));
const chrome = spawn(process.env.CHROME_PATH || join(process.env.ProgramFiles, 'Google/Chrome/Application/chrome.exe'), [
  '--headless=new', '--no-first-run', '--no-default-browser-check', '--disable-background-networking',
  '--disable-accelerated-2d-canvas', '--allow-file-access-from-files', '--remote-debugging-pipe',
  `--user-data-dir=${profile}`, 'about:blank',
], { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'], windowsHide: true });
const pending = new Map(), errors = [], network = [];
let id = 0, sessionId, buffer = '', loaded;
chrome.stdio[4].setEncoding('utf8').on('data', chunk => {
  const frames = (buffer + chunk).split('\0');
  buffer = frames.pop();
  for (const frame of frames) {
    const msg = JSON.parse(frame);
    if (msg.method === 'Network.requestWillBeSent' && /^(https?|wss?):/.test(msg.params.request.url)) network.push(msg.params.request.url);
    if (msg.method === 'Runtime.exceptionThrown') errors.push(msg.params.exceptionDetails.exception?.description);
    if (msg.method === 'Page.loadEventFired') loaded?.();
    const p = pending.get(msg.id);
    if (!p) continue;
    pending.delete(msg.id);
    if (msg.error) p.reject(Error(msg.error.message)); else p.resolve(msg.result);
  }
});
function send(method, params = {}) {
  return new Promise((resolve, reject) => {
    pending.set(++id, { resolve, reject });
    chrome.stdio[3].write(JSON.stringify({ id, method, params, sessionId }) + '\0');
  });
}
async function run(expression) {
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
  return r.result.value;
}
function save(name, data) {
  writeFileSync(join(out, name + '.png'), Buffer.from(data, 'base64'));
}
async function shot(name) {
  save(name, (await send('Page.captureScreenshot', { format: 'png' })).data);
}
const settle = () => run('new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(()=>done(true))))');
async function viewport(width, height, deviceScaleFactor = 1) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor, mobile: false });
  await settle();
}

const result=data,url=new URL('../index.html?noscan=1',root).href;
const timer=setTimeout(()=>chrome.kill(),55000);
try {
  const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
  ({ sessionId } = await send('Target.attachToTarget', { targetId, flatten: true }));
  result.browser = (await send('Browser.getVersion')).product;
  for (const name of ['Page', 'Runtime', 'Network']) await send(name + '.enable');
  await send('Network.setBlockedURLs', { urls: ['http://*', 'https://*', 'ws://*', 'wss://*'] });
  await viewport(1280, 800);

  const navigate=async source=>{
    await send('Page.addScriptToEvaluateOnNewDocument',{source});
    const ready=new Promise(r=>{loaded=r});await send('Page.navigate',{url});await ready;
  };
  await main({send,run,shot,save,settle,viewport,navigate});
  result.errors=errors;result.network=network;assert.deepEqual(errors,[]);assert.deepEqual(network,[]);
  writeFileSync(join(out,'frames.json'),JSON.stringify(result,(k,v)=>typeof v==='number'?+v.toFixed(6):v));
} finally {clearTimeout(timer);
  if (chrome.exitCode === null) { const exit = once(chrome, 'exit'); chrome.kill(); await exit; }
  const target = realpathSync(profile);
  assert.ok(dirname(target) === realpathSync(out) && /^\.chrome-\w+$/.test(basename(target)));
  rmSync(target, { force: true, recursive: true, maxRetries: 3 });}
