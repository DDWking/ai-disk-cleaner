// node tauri-ui/verify/measure-ai-blade-replay.mjs | offline, no browser or backend.
// Reference planner from the agreed base commit; this survives subsequent product edits.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
const here = fileURLToPath(new URL('.',import.meta.url));
const read = name => readFileSync(new URL(name,import.meta.url),'utf8');
const render = JSON.parse(read('ai-blade-render.json'));
const source = execFileSync('git',['show','142ca1c:tauri-ui/js/aiAnalysis.js'],{cwd:here,encoding:'utf8'});
const piece = (a,b) => {const i=source.indexOf(a),j=source.indexOf(b,i); assert(i>=0 && j>i); return source.slice(i,j);};
const {plan,at} = Function('clamp01',piece('const CATCHUP_NOMINAL_DUR =','const ENTRY_DUR_SEC =') + piece('function smoothstep01(', 'function createDisplayState(') + '\nreturn {plan:makeCatchupPlan,at:evalCatchupPlan}') (x=>Math.max(0,Math.min(1,x)));
const data = read('../js/demo/data.js');
const gb = [...data.slice(data.indexOf('export const CATS_C'),data.indexOf('export const CATS_D')).matchAll(/gb:\s*([\d.]+)/g)].map(m=>+m[1]);
assert.equal(gb.length,5);
const demo = ['batch1','batch2','batch3a','batch3b','batch4','batch5','aiRetryFill'].map((name,k)=>{
  const [,a,b] = data.match(new RegExp(name+': *\\[([\\d.]+), *([\\d.]+)\\]'));
  const angle=360*gb[[0,1,2,2,3,4,3][k]]*[1,1,.45,.55,.88,1,.12][k]/gb.reduce((s,x)=>s+x,0);
  return {name,a:+a,b:+b,angle,peak:angle*Math.PI/(2*(b-a))};
});
const cap=50, tau=.55, tv=.11, cutoff=.4, land=.60, end=.24;
const round = x => +x.toFixed(4);
const ev=(ms,n,phase='running')=>({ms,n,phase,p:phase==='published'?100:Math.min(95,Math.floor(100*n/230))});
const pub=t=>ev(t,230,'published');
function waves(cached,ts,receipt) {
  let n=cached;
  const events=[ev(0,n)];
  for (let i=0;i<ts.length;i++) {
    if(i%2===0) { const send=i?ts[i-1]+10:10; events.push(ev(send,n),ev(send+5,n)); }
    n=Math.min(230,n+12); events.push(ev(ts[i],n));
  }
  assert.equal(n,230);
  return [...events,ev(ts.at(-1)+30,n,'saving'),pub(receipt)];
}
const cases={
  instant:[ev(0,230),ev(0,230,'saving'),pub(0)],
  mixed:waves(96,[1280,1320,2110,2200,3240,3300,3960,3980,5260,5400,6170,6260],6600),
  network:waves(0,[620,680,1660,1700,2400,2480,3380,3420,4620,4820,5310,5370,6050,6170,7200,7220,7860,7890,8810,8920],9120),
  uniform:[...Array.from({length:230},(_,i)=>ev(i*25,i+1)),ev(5800,230,'saving'),pub(6000)],
  stall:[ev(0,96),ev(4000,230,'saving'),ev(8000,230,'saveFailed'),pub(9000)]
};
function gaps(events) {
  const seq=events.filter((e,i)=>e.phase==='running' && e.n>(events[i-1]?.n||0) && (i>0 || e.n===1));
  const ms=seq.slice(1).map((e,i)=>e.ms-seq[i].ms).sort((a,b)=>a-b);
  return {events:events.length,batches:seq.length,firstMs:seq[0]?.ms,min:ms[0],median:ms.length?(ms[ms.length>>1]+ms[(ms.length-1)>>1])/2:null,p95:ms[Math.ceil(.95*ms.length)-1],max:ms.at(-1)};
}
function episode(rows,limit) {
  let len=0;const all=[];
  function stop(){if(len>=100-1e-6)all.push(round(len));len=0;}
  for (const f of rows) {if(f[5]<=limit)len+=f[1];else stop();}stop();
  return {count:all.length,totalMs:round(all.reduce((s,x)=>s+x,0)),longestMs:Math.max(0,...all),ms:all};
}
// Each event is admitted at the first frame boundary >= its timestamp, before the next step.
// All models start at the seam. The 240ms entry and return do not contribute to the lap.
function simulate(events,model,clock=[1000/60],pause=null) {
  const baseline=model==='B', cruise=model==='cruise', free=model==='free';
  const vmax=baseline?60:cap;
  let i=0,t=0,x=0,v=0,y=0,p=null,from=0,receipt=null,frozen=false,start=null,peakLag=0,lead=0,checked=0;
  const frames=[];
  const aim=(target,duration)=>{from=x;p=plan(target-x,duration,v,vmax);};
  const prime=()=>{
    if(receipt!==null) aim(100,baseline ? .15:end);
    else if(free) aim(95,end);
    else if(!cruise) aim(y,baseline ? .15:.60);
    else p=null;
  };
  if(free)prime(); // Starts at tracking time even without a result.
  while(x<100-1e-10 || p) {
    assert(t<30000,'simulation did not settle');
    const paused=pause && t>=pause[0]-1e-6 && t<pause[1]-1e-6;
    if (!!paused!==frozen) {frozen=!!paused;v=0;p=null;if(!frozen)prime();}
    while(i<events.length && events[i].ms<=t+1e-6) {
      const e=events[i++];checked=e.n;
      if(e.phase==='published')receipt=t;
      if(e.p>y){y=e.p;if(start===null)start=t;if(!frozen&&(!free||receipt!==null))prime();}
    }
    const ms=clock[frames.length%clock.length],h=Math.min(ms/1000,baseline ? .05:1/30),prev=x;
    peakLag=Math.max(peakLag,y-x);lead=Math.max(lead,x-y);
    if(!frozen) {
      if(cruise && !p && y>x && y-x<=cutoff)aim(y,land);
      if(p) {
        p.elapsed+=h;const z=at(p,p.elapsed);x=from+z.dist;v=z.v;if(z.done)p=null;
      } else if(cruise && y>x) {
        const wanted=Math.min(cap,(y-x)/tau);
        v+=(wanted-v)*(-Math.expm1(-h/tv)); x=Math.min(y,x+v*h);
      }
    }
    const step=3.6*(x-prev),speed=1000*step/ms;t+=ms;
    assert(step>=-1e-8 && step<=3.6*vmax*h+1e-7);
    if(!free)assert(x<=y+1e-8);
    if(frozen)assert.equal(step,0);
    lead=Math.max(lead,x-y);
    frames.push([t,ms,y,x,step,speed,3.6*v,checked,+frozen]);
  }
  const moving=frames.filter(f=>f[0]>start+1e-6&&!f[8]);
  const total=moving.reduce((s,f)=>s+f[1],0);
  const mean=moving.reduce((s,f)=>s+f[4],0)*1000/total;
  const variance=moving.reduce((s,f)=>s+f[1]*(f[5]-mean)**2,0)/total;
  const stops=episode(moving,1),slow=episode(moving,5);
  const stats={model,lapMs:t,postMs:t-receipt,peakStep:Math.max(...frames.map(f=>f[4])),peakSpeed:Math.max(...frames.map(f=>f[5])),mean,variance,sd:Math.sqrt(variance),stops:stops.count,stopMs:stops.totalMs,slowMs:slow.totalMs,peakLag,lead};
  if(cruise){assert(total>=2000-1e-6);assert(receipt!==null);assert(Math.abs(x-100)<1e-6);assert.equal(lead,0);}
  return {stats:Object.fromEntries(Object.entries(stats).map(([k,z])=>[k,typeof z==='number'?round(z):z])),stops,slow,frames};
}
const results={demo,params:{cap,tau,tv,cutoff,land,end},columns:['ms','dtMs','target','display','stepDeg','degPerSec','vEndDegPerSec','checked','paused'],cases:{},checks:{}};
console.log('Demo peaks',demo.map(d=>round(d.peak)));
for(const [key,events] of Object.entries(cases)) {
  const runs={};
  for(const m of ['B','long','cruise','free'])runs[m]=simulate(events,m);
  results.cases[key]={events,gaps:gaps(events),runs};
  console.log(key,gaps(events));console.log(Object.values(runs).map(({stats:s})=>[s.model,s.variance,s.stopMs,s.peakLag,s.lead]));
}
const trace=results.cases.mixed.runs.B.frames;
console.log('mixed before next',results.cases.mixed.runs.cruise.frames[76].map(round));
const base=results.cases.instant.runs.B.frames;
const real=render.instant.frames;
// Snapshot rounds to six decimals and the browser artifact to five.
const maxError=Math.max(...base.map((f,i)=>Math.abs(f[3]-real[i+1][0])));
console.log('baseline frames, max rounded error (pp)',base.length,maxError);
assert(maxError<=5.51e-6);
results.checks.match={frames:base.length,maxError};
assert.equal(render.instant.count100,0);
const extra=results.checks;
for(const hz of [30,60,120])extra[hz]=simulate(cases.instant,'cruise',[1000/hz]).stats;
extra.jank=simulate(cases.instant,'cruise',[16.67,16.67,33.33,50,100,16.67,16.67]).stats;
extra.chrome=simulate(cases.instant,'cruise',render.runs.at(-1).frames.map(f=>f[1])).stats;
const pause=simulate(cases.mixed,'cruise',[1000/60],[500,1500]);
assert.equal(pause.frames.filter(f=>f[8]).length,60);
extra.pause={...pause.stats,hold:pause.frames[30][3],resumeStep:pause.frames[90][4]};
const held=results.cases.stall.runs.cruise.frames;
assert(held.filter(f=>f[0]<=9000+1e-6).every(f=>f[3]<=95));
extra.tail=held.filter(f=>f[0]>8990&&f[0]<9300).map(f=>[f[0],f[3],f[4]]);
console.log('extra',Object.values(extra).filter(f=>f.model).map(f=>[f.lapMs,f.peakStep,f.hold,f.resumeStep]));console.log('tail',extra.tail.map(f=>f.map(round)));
console.log('jank source',render.runs.at(-1).frames.filter(f=>f[1]>25));
console.log('B/long/cruise pauses',...['mixed','network','uniform'].map(k=>[k,...['B','long','cruise'].map(m=>results.cases[k].runs[m].stops)]));
for (const k of ['mixed','network','uniform','instant']) {
  const r=results.cases[k].runs;
  assert.equal(r.cruise.stops.count,0);
  if(k==='mixed'||k==='network')assert(r.cruise.stats.variance < .3*r.B.stats.variance);
  console.log('published pre-step, max filtered lag before receipt',k,r.cruise.frames.filter(f=>f[2]!==100).at(-1)?.map(round),Math.max(0,...r.cruise.frames.filter(f=>f[2]!==100).map(f=>f[2]-f[3]+f[4]/3.6)));
}
for(const hz of [30,60,120])assert(extra[hz].peakStep <= 180/hz + 1e-5);
assert.equal(extra.tail.at(-1)[1],100);
assert(extra.jank.peakStep<=6.0001);
writeFileSync(new URL('ai-blade-replay.json', import.meta.url),JSON.stringify(results,(_,v)=>typeof v==='number'?+v.toFixed(6):v)+'\n');
