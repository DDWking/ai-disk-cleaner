// Offline research capture. Run from tauri-ui: node verify/demo-content-gap/capture.mjs <gold root>
// The imported check supplies only CDP transport and the synthetic bridge. No product writes.
import {readFileSync,writeFileSync,mkdtempSync,rmSync,realpathSync} from 'node:fs';
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {join,dirname,resolve} from 'node:path';
import {pathToFileURL,fileURLToPath} from 'node:url';
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
const out=new URL('./',import.meta.url),gold=resolve(process.argv[2]);
const v=JSON.parse(readFileSync(join(gold,'document.json'),'utf8')).values;
const source=readFileSync(new URL('../verify-ai-drill-expand.mjs',out),'utf8').replaceAll('\r','');
function part(a,b){const i=source.indexOf(a),j=source.indexOf(b,i+1);assert(i>=0&&j>i,a);return source.slice(i,j)}
const fixture=part('function installHarness()', 'async function measureTour(')
  .replace('...makeGoldRows().filter((r) => r.bucket !== bucket),', '...mock.extraRows,')
  .replace('byBucket: { cache: 5, app: 3, sys: 3, data: 3, other: 3 }','byBucket: Object.fromEntries(buckets.map(b=>[b,currentRows.filter(r=>r.bucket===b).length]))')
  .replace('currentTotal = currentCats.reduce((a, b) => a + b.bytes, 0);\n      currentRows = [', 'if(mock.nearBottom) currentCats=currentCats.map(c=>c.id===bucket?c:{...c,bytes:Math.round(({cache:6,sys:16,data:140,other:68.7})[c.id]*GIB)});currentTotal = currentCats.reduce((a,b)=>a+b.bytes,0);\n      currentRows = [');
const data={viewport:[1280,800],dpr:1,fixture:'offline synthetic IPC / product index.html',t0:v.initialHold+v.sweepDuration,hashes:{},gold:[],app:{}};
for(const f of ['data','layout','logoSplash','state','scene','ui','ring','kit','aiBubble']){
  const hash=buf=>createHash('sha256').update(buf.toString().replaceAll('\r','')).digest('hex').slice(0,12);
  data.hashes[f]=[hash(readFileSync(join(gold,'src',f+'.js'))),hash(readFileSync(new URL('../../js/demo/'+f+'.js',out)))];
}
const profile=mkdtempSync(fileURLToPath(new URL('.offline-',out)));
const transport=part('const chrome = spawn(', 'async function shot(name)')+part('const settle = () =>', 'function pass(name,');
const {send,run,clickAt,settle,chrome,errors,network,attach}=new Function('spawn','profile','process',transport+`
return {send,run,clickAt,settle,chrome,errors,network,attach:async (script,url)=>{
  const {targetId}=await send('Target.createTarget',{url:'about:blank'});
  ({ sessionId }=await send('Target.attachToTarget',{targetId,flatten:true}));
  for(const domain of ['Page','Runtime','Network'])await send(domain+'.enable');
  await send('Network.setBlockedURLs',{urls:['http://*','https://*','ws://*','wss://*']});
  await send('Emulation.setDeviceMetricsOverride',{width:1280,height:800,deviceScaleFactor:1,mobile:false});
  await send('Page.addScriptToEvaluateOnNewDocument',{source:script});
  const load=new Promise(r=>{loaded=r});await send('Page.navigate',{url});await load;
}}`)(spawn,profile,process);

function track(){
  window.ipc=[];
  const invoke=__TAURI__.core.invoke;
  __TAURI__.core.invoke=async(cmd,args)=>{ipc.push(cmd);return invoke(cmd,args)};
  window.snap=()=>{
    const s=state(),a=s.analysis;
    return {hit:s.topbar.lastClickTarget,phase:a.phase,selected:a.selected,pose:mock.screenPose(),center:s.center,arcs:s.arcs,drill:a.drill,overlay:a.drillOverlay,markers:a.publishMarkers,body:document.body.innerText.slice(0,550)};
  };
}
async function prepGold(base,v){
  const g=await import(base+'state.js'),layout=await import(base+'layout.js'),scene=await import(base+'scene.js');
  const m=await import('./js/demo/state.js'),ml=await import('./js/demo/layout.js');
  const root=document.createElement('div'),h=scene.default({root,width:1280,height:800,pixelRatio:1});
  const c=root.querySelector('canvas'),ctx=c.getContext('2d'),t0=v.initialHold+v.sweepDuration;
  const L=layout.buildLayout(ctx,1280,800,v.brandName),M=ml.buildLayout(ctx,1280,800,v.brandName);
  window.goldShot=dt=>{
    const t=t0+dt,s=g.computeState(t,t0,L,v),mirror=m.computeState(t,t0,M,v);
    const texts=[],orig=ctx.fillText;
    ctx.fillText=function(str,x,y,...args){if(this.globalAlpha>.15)texts.push(String(str));return orig.call(this,str,x,y,...args)};
    try{h.prepareFrame(t,v)}finally{ctx.fillText=orig}
    const sample=x=>[x.drillM,x.poseC,x.specC.arcs,x.center,x.filesA,x.recA,x.files?.query,x.files?.selN,x.rec?.restored,x.aiBubble?.kind];
    return {dt,t,matched:JSON.stringify(sample(s))===JSON.stringify(sample(mirror)),pose:s.poseC,drill:s.drillM,center:s.center,arcs:s.specC.arcs.map(a=>[a.cat??a.item,a.a0,a.a1,a.r0,a.r1,!!a.ghost]),
      bubble:s.aiBubble?.kind,legend:s.legendA,files:s.filesA,rec:s.recA,query:s.files?.query,selected:s.files?.selN,restored:s.rec?.restored,txt:[...new Set(texts)],png:c.toDataURL().split(',')[1]};
  };
  return {ring:layout.RING,center:[layout.CX,layout.CY],mid:g.ITEM_MID,page:layout.PAGE};
}
function specialCase(withProtection,nearBottom){
  mock.nearBottom=nearBottom;mock.extraRows=withProtection?['sys','data'].map(bucket=>({bucket,objectId:bucket,displayName:bucket,bytes:8*2**20,shareBytes:8*2**20,verdict:'protected',selected:false,source:'local',allowedActions:['locate','keep']})):[];
  const T=Math.round(79.3*2**30),w=32.5*2**20;
  const rows=[{bucket:'app',objectId:'workshop',displayName:'workshop',bytes:w,shareBytes:w,verdict:'review',selected:false,source:'ai',allowedActions:['locate','keep'],purpose:'离线样本',reason:'待核对'}];
  const app={suggested:0,review:1,protected:0,insufficient:0,protectedBytes:0,dots:[{verdict:'review',shareBytes:w,count:1}]};
  const bucketOverview={app};
  if(withProtection)for(const id of ['data','sys'])bucketOverview[id]={suggested:0,review:0,protected:1,insufficient:0,protectedBytes:8*2**20,dots:[]};
  const summary={suggested:0,review:1,protected:withProtection?2:0,insufficient:0,selected:0};
  mock.setCustomBucket('app',T,rows,{summary,bucketOverview});
  return {T,w};
}
const png=(file,b64)=>writeFileSync(new URL(file,out),Buffer.from(b64,'base64'));
async function capture(name,extra={}){
  await settle();const s=await run('snap()');const file='app-'+name+'.png';
  png(file,(await send('Page.captureScreenshot',{format:'png'})).data);
  data.app[name]={file,...extra,...s};console.log(name,s.hit,s.phase,s.pose.cx,s.pose.cy,s.center.map(x=>x.B),s.drill?.phase,s.drill?.tour?.objectId);
}
const timer=setTimeout(()=>chrome.kill(),45000);
try{
  await attach('('+fixture+')();('+track.toString()+')()',new URL('../../index.html?noscan=1',out).href);
  await run('(async()=>{await __dashao.ready;await document.fonts.ready;})()');
  await run('mock.bootUnpublished()');await run('mock.advance(1)');await capture('before');
  for(const [i,name] of [[1,'files'],[2,'recycle']]){
    const rect=await run('state().topbar.nav['+i+'].hitScreen');const n=await run('ipc.length');
    await clickAt({x:rect.x+rect.w/2,y:rect.y+rect.h/2});await run('mock.advance(1.6)');
    await capture(name,{rect,calls:await run('ipc.slice('+n+')')});
    assert.equal(data.app[name].hit,'nav:'+i);
  }
  await send('Input.dispatchMouseEvent',{type:'mouseMoved',x:35,y:535,button:'none'});
  for(const [name,bucket] of [['full','cache'],['sparse','app'],['control','app'],['bottom','app']]){
    if(name==='full')await run('mock.resetGoldWithOverview()');
    else data.input=await run('('+specialCase.toString()+')('+(name!=='control')+','+(name==='bottom')+')');
    await run('mock.bootPublished()');await run('mock.advance(1.25)');
    if(name==='sparse')await capture('published');
    await run('(()=>{const p=mock.pointForBucket('+JSON.stringify(bucket)+');__dashao.clickLogical(p.lx,p.ly)})()');await settle();
    let last=0;
    for(const ms of (['control','bottom'].includes(name)?[3200]:[460,1200,3200])){
      await run('mock.advance('+((ms-last)/1000)+',.01)');last=ms;
      await capture(name+'-'+ms);
    }
  }
  data.layout=await run('('+prepGold.toString()+')('+JSON.stringify(pathToFileURL(join(gold,'src')).href+'/')+','+JSON.stringify(v)+')');
  for(const dt of [-2.08,-1,-.01,.42,1.32,2.38,3.38,5.02,5.54,6.4,7.75,8.38,9.14,10.82,11.4,11.9,12.52,13.35,14.42,15.98,16.8,17.47,18.52,19.4,20.6,21.7,22.63,23.16,23.82,24.66,25.4,26.66,27.46,28.26,29.45,29.92,30.52,30.8,31.33,32.42,33.55,34.29,35.68,37.74,39.12,40.78,41.83,43.09,44.82,46.83,48.6,50.35,51.9,53.8,55.12,56.1,57.72,59.92,61.2,62.53,65.6,67.61,68.9,70.41,72.5,74.04,19.98,24.26,25.0,34.74,36.96,39.9,43.7,50.96,52.75,58.18]){
    const {png:bytes,...s}=await run('goldShot('+dt+')');const file='gold-'+String(data.gold.length+1).padStart(2,'0')+'-'+dt.toFixed(2)+'.png';
    png(file,bytes);data.gold.push({...s,file});
  }
  data.shareFallback=await run(`(async()=>{const {computeDrillProjection:f}=await import('./js/aiDrill.js');return [null,0,1,110].map(w=>{const p=f([{objectId:'a',bytes:30,...(w==null?{}:{shareBytes:w})}],100);return [w,p.status,p.weightSum,p.residualBytes]})})()`);
  data.network=network;data.errors=errors;
  writeFileSync(new URL('measurements.json',out),JSON.stringify(data,null,2));
  console.log('gold',data.gold.length,data.gold.filter(x=>x.matched).length,'net',network.length,'errors',errors);
  assert.equal(data.app['sparse-3200'].drill.tour.objectId,'workshop');assert.deepEqual(network,[]);assert.deepEqual(errors,[]);
}finally{
  clearTimeout(timer);
  if(chrome.exitCode===null){const exit=once(chrome,'exit');chrome.kill();await exit}
  const resolved=realpathSync(profile);
  if(dirname(resolved)===realpathSync(fileURLToPath(out))&&resolved===profile)rmSync(resolved,{recursive:true,force:true,maxRetries:3});
}
