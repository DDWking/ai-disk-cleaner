// node verify/verify-ai-real.mjs --p4. Reuse P3's file-only Chrome and IPC harness.
function installReview() {
  const kept = new Set(), selected = new Set();
  mock.resetReview = () => { kept.clear(); selected.clear(); };
  const rows = mock.rows;
  rows.splice(5);
  Object.assign(mock.receipt, {scopeTotal:5,summary:{suggested:3,protected:1,review:1,insufficient:0,selected:0}});
  for (const [i,row] of rows.entries()) {
    Object.assign(row, { displayName:['安装包归档','旧版工具包','下载缓存','个人作品','录音素材'][i],
      bytes:[54000000,12000000,24000000,65000000,63000000][i],shareBytes:undefined,attributionStatus:undefined,bucket:i===4?'data':'cache',
      source:['ai','cache','ai','local','ai'][i], refined:i===1, evidenceRefs:['name','markers'],
      purpose:i===3?'个人创作资料':'下载的安装文件', reason:i===3?'子层包含个人资料。':'名称和安装包标记与工具安装文件相符。',
      impact:i===3?'可能失去原始作品。':'离线重新安装时可能缺少安装文件。',
      verdict:i===3?'protected':i===4?'review':'suggested', allowedActions:i>=3?['keep','locate']:['keep','locate','add'] });
  }
  mock.review = (cmd,args) => {
    if (args.publicationId!==mock.receipt.publicationId && args.action!=='reset') throw '旧版仅可查看';
    if (cmd==='ai_ask') return new Promise((resolve,reject)=>{mock.reply=resolve;mock.fail=reject;});
    const id=args.objectId;
    let notice=null;
    if (args.action==='reset') {selected.clear();kept.clear();}
    if (args.action==='add') {
      if (mock.deny) notice='后端已拒绝纳入';
      else { if (id==='id0') selected.delete('id1'); selected.add(id); }
    }
    if (args.action==='remove') selected.delete(id);
    if (args.action==='keep') {kept.add(id);selected.delete(id);if(id==='id1')selected.delete('id0');}
    if (args.action==='unkeep') kept.delete(id);
    const items=rows.filter(r=>selected.has(r.objectId));
    return {items,bytes:items.reduce((a,r)=>a+r.bytes,0),kept:[...kept],blocked:kept.has('id1')?['id0']:[],covered:selected.has('id0')?['id1']:[],notice};
  };
  window.orb = () => document.querySelector('.ai-orb');
  window.mark = () => document.querySelector('.ai-sector-count[data-bucket="cache"]:not([hidden])');
  window.jump = n => {for(let i=0;i<n;i++)__dashao.tickManual(1/60);};
  __dashao.frame('home');
  mock.config('offline-model');
  jump(40);
}
export async function verifyReview({send,run,check,shot,press,clickAt,viewport,settle}) {
  await viewport(1280,900);
  await run(`(${installReview.toString()})()`);
  await settle();
  const p4ReadyPose = await run('mock.screenPose()');
  await run(`mock.click('start')`);
  await settle();
  await check('canvas confirming before P4 run', `state().bubble?.kind==='confirming' && panel().hidden`);
  await run(`mock.click('confirmOk')`);
  await settle();
  await check('running has only progress', `orb().hidden && !btn('add') && !btn('explain')`);
  await check('P4 running keeps ring centered', `(()=>{ const p=mock.screenPose(); return Math.abs(p.cx-${p4ReadyPose.cx})<0.01 && Math.abs(p.cy-${p4ReadyPose.cy})<0.01 && state().analysis.layoutMode==='overlay'; })()`);
  await run('mock.publish()');
  await check('P4 summary keeps ring centered before drill', `(()=>{ const p=mock.screenPose(); return Math.abs(p.cx-${p4ReadyPose.cx})<0.01 && Math.abs(p.cy-${p4ReadyPose.cy})<0.01 && state().analysis.layoutMode==='overlay'; })()`);
  await press('all');
  await run('jump(40)');
  await check('P4 drill during publish animation stays strictly queued until flash ends', `state().analysis.phase==='summary' && state().analysis.pendingIntent==='openBucket' && (state().analysis.finishing || state().analysis.flashActive)`);
  await run('jump(220)');
  await settle();
  await check('P4 queued cards enters split lane after full circle and 1.5s flash', `state().analysis.phase==='cards' && state().analysis.layoutMode==='lane' && mock.screenPose().cx < ${p4ReadyPose.cx} - 80`);
  await check('protected local item blocked, no preselection',`has('本地识别') && !btn('add') && has('这一项要保护') && !!btn('keep') && state().analysis.selected===0 && !orb().hidden`);
  await run(`(()=>{const b=btn('keep'); b.dataset.action='add'; b.click(); b.dataset.action='keep'})()`);
  await check('even a stale add event on a protected card cannot dispatch', `!mock.count('ai_plan') && !mock.count('ai_ask')`);
  await shot('protected');
  await press('select','2');
  await check('real source and evidence refs',`has('安装包归档') && has('实时 AI') && has('模型引用：目录名、标记')`);
  await press('explain','why');
  await check('local why',`has('来自本次分析') && panel().querySelector('.ai-qa').innerText.includes('安装包标记') && !mock.count('ai_ask')`);
  await shot('why');
  await press('explain','impact');
  await check('local impact, no request',`panel().querySelector('.ai-qa').innerText.includes('离线重新安装') && !mock.count('ai_ask')`);
  await shot('impact');
  await press('follow');
  await check('one explicit IPC and double rings', `mock.count('ai_ask')===1 && JSON.stringify(mock.calls.at(-1).args)==='{"publicationId":"ledger-7","objectId":"id0","questionId":"impact"}' && orb().classList.contains('waiting') && has('正在思考')`);
  await shot('waiting');
  await run(`mock.fail('请求超时')`); await settle();
  await check('inline retry',`has('请求超时') && has('重试询问') && !state().analysis.orb.pending`);
  await press('follow');
  await run(`mock.reply('若离线修复需要原安装包，可能无法继续。请先核对还有没有其他来源。')`); await settle();
  await check('inline answer, selection unchanged',`has('若离线修复') && state().analysis.selected===0 && mock.count('ai_ask')===2`);
  await shot('answer');
  await press('explain','why');await press('follow');
  await run(`mock.reply('<img src=x onerror=alert(1)>')`);await settle();
  await check('plain text only',`has('<img src=x')&&!panel().querySelector('img')`);
  await press('explain','impact');await press('follow');
  await press('select','4');
  await run(`mock.reply('上一项迟答')`);await settle();
  await check('late answer discarded on card switch',`has('缓存命中') && has('补证') && !has('上一项迟答') && !state().analysis.orb.pending && !panel().querySelector('.ai-answer')`);
  await press('keep'); await press('select','2');
  await check('kept child shields parent',`!btn('add') && has('含已保留') && !state().analysis.selected`);
  await shot('kept-child');
  await press('select','4');await press('unkeep');await press('select','2');
  await run('mock.deny=true');await press('add');
  await check('server rejection does not animate or select',`!state().analysis.selected && !btn('remove') && !mark() && document.getElementById('ai-notice').innerText.includes('后端')`);
  await run(`mock.deny=false;document.getElementById('ai-notice').hidden=true`);
  await press('add');await run('jump(12)');
  await check('card list sector and orb agree',`state().analysis.bytes===54000000 && orb().querySelector('strong').innerText==='1' && mark()?.innerText==='1' && btn('select','2').innerText.includes('已纳入') && btn('remove')!=null && state().analysis.orb.flight>0`);
  await check('badge on the selected sector',`(()=>{ const r=mark().getBoundingClientRect(), p=mock.point(); return Math.hypot(r.x+r.width/2-p.x,r.y+r.height/2-p.y)<40 })()`);
  await shot('absorb');await run('jump(43)');
  const pt=await run(`(()=>{const r=orb().getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2}})()`);
  await clickAt(pt);
  await run('jump(10)');
  await check('orb responds to pointer',`state().analysis.orb.hover>0`);
  await check('orb opens review-only plan',`has('已纳入清单 1 项') && has('安装包归档') && has('54,000,000 字节') && has('缓存与残留') && !has('已释放') && !has('回收') && !has('删除') && state().analysis.layoutMode==='lane' && mock.screenPose().cx < ${p4ReadyPose.cx} - 80`);
  await shot('plan');
  await press('remove');await run('jump(13)');
  await check('row removal ejects and clears total',`!mark() && !state().analysis.bytes && has('清单为空') && state().analysis.orb.flight>0`);
  await shot('eject');
  await press('close');await run('jump(60)');
  await check('plan from all returns to the selected card', `state().analysis.phase==='cards' && state().analysis.bucket==='all' && panel().querySelector('[aria-current=true]').dataset.objectId==='id0'`);
  await check('hover leave returns to zero',`state().analysis.orb.hover===0 && !btn('add').disabled`);
  await press('add');await press('remove');await run('jump(12)');await shot('withdraw');
  await press('add');await press('plan');await press('close');await press('close');
  await check('dock and summary agree',`orb().hidden && has('已选 1') && state().analysis.layoutMode==='overlay' && Math.abs(mock.screenPose().cx-${p4ReadyPose.cx})<0.01 && Math.abs(mock.screenPose().cy-${p4ReadyPose.cy})<0.01`);
  await press('plan');await press('close');
  await check('plan from summary returns directly to summary', `state().analysis.phase==='summary' && has('已选 1') && mark()?.innerText==='1' && !state().analysis.sources.length`);
  await clickAt(await run('mock.point()'));
  await check('reopen via sector enters in-place drill and keeps selection intact',`state().analysis.phase==='drill' && state().analysis.bucket==='cache' && state().analysis.selected===1 && state().analysis.bytes===54000000 && state().analysis.layoutMode!=='lane' && Math.abs(mock.screenPose().cx-${p4ReadyPose.cx})<0.01 && Math.abs(mock.screenPose().cy-${p4ReadyPose.cy})<0.01`);
  await press('close');
  await check('returning from sector drill preserves summary selection',`state().analysis.phase==='summary' && has('已选 1') && state().analysis.selected===1`);
  await run(`(async()=>{mock.resetReview();mock.rows[0].shareBytes=42000000;mock.rows[3].bytes=23000000;for(const r of mock.rows){if(r.shareBytes==null)r.shareBytes=r.bytes;r.attributionStatus='trusted';}mock.versions=[mock.receipt];await __dashao.startScan();mock.finish();})()`);await settle();
  await check('rescan restores no selections',`has('已选 0') && !state().analysis.selected && !mark()`);
  await clickAt(await run('mock.point()'));await run('jump(205)');
  await check('protected drill only allows keep',`state().analysis.drill.tour.objectId==='id3' && !btn('add') && !!btn('keep') && bar().innerText.includes('这一项要保护')`);
  await press('tour-next');await run('jump(90);window.savedTour=state().analysis.drill.tour;window.asks=mock.count("ai_ask")');
  await press('explain','why');await press('explain','impact');
  await check('drill local why and impact do not ask',`mock.count('ai_ask')===asks && bar().innerText.includes('离线重新安装') && state().analysis.phase==='drill'`);
  await press('follow');
  await check('explicit drill follow opens this P4 item and sends exactly one question', `mock.count('ai_ask')===asks+1 && JSON.stringify(mock.calls.at(-1).args)==='{"publicationId":"ledger-7","objectId":"id0","questionId":"impact"}' && has('正在思考')`);
  await press('close');await press('tour-next');await press('tour-details');
  await run(`mock.reply('另一个对象的迟答')`);await settle();
  await check('late drill answer cannot land in a different detail',`has('下载缓存') && !has('另一个对象的迟答') && !state().analysis.orb.pending && mock.count('ai_ask')===asks+1`);
  await press('close');await press('tour-prev');await run('jump(100)');
  await press('tour-details');await press('add');await press('plan');await press('close');
  await check('plan from bucket card returns to exact choice', `state().analysis.bucket==='cache' && btn('remove','id0') && panel().querySelector('[aria-current=true]').dataset.objectId==='id0' && state().analysis.selected===1 && mark()?.innerText==='1'`);
  await press('close');await run('jump(90)');
  await check('card to drill preserves focus and selected segment',`state().analysis.drill.tour.objectId===savedTour.objectId && state().analysis.drill.tour.bladeAng===savedTour.bladeAng && mark()?.dataset.segment===state().analysis.drill.focusedKey && orb().querySelector('strong').innerText==='1' && !!btn('remove','id0')`);
  await clickAt(await run(`(()=>{const r=orb().getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2}})()`));
  await check('drill orb opens current publication plan',`state().analysis.phase==='plan' && state().analysis.sources.at(-1).view==='drill' && has('54,000,000 字节')`);
  await press('remove');await press('close');await run('jump(100)');
  await check('plan to drill restores angle with no re-selection',`state().analysis.drill.tour.bladeAng===savedTour.bladeAng && !state().analysis.bytes && !mark() && !!btn('add','id0') && orb().querySelector('strong').innerText==='0'`);
  await press('close');await run('jump(50)');
  await viewport(720,450);await press('all');await run('jump(40)');await press('explain','why');
  await check('compact viewport fits question and orb',`panel().getBoundingClientRect().bottom<=innerHeight && orb().getBoundingClientRect().top>0 && panel().querySelector('article').scrollWidth<=panel().querySelector('article').clientWidth`);
  await shot('compact');
  await press('close');
  await run(`(async()=>{mock.versions=[mock.receipt,{...mock.receipt,publicationId:'prior',publishedAt:1798300190}];await __dashao.startScan();mock.finish();})()`);await settle();
  await press('all');await press('select','2');await press('add');await press('close');
  await run('panel().querySelector("details").open=true');await press('version','1');
  await check('switch version resets backend and UI choices',`state().analysis.publicationId==='prior' && !state().analysis.selected && mock.calls.at(-1).args.action==='reset'`);
  await press('all');await press('select','2');
  await check('history rejects even stale add/keep permissions', `!btn('add') && !btn('keep') && has('历史版本') && !state().analysis.selected`);
  await press('close');
  await viewport(1280,800);
  for (const n of [40,41,100]) {
    await run(`(async()=>{
      const base=mock.rows[0]; mock.rows.splice(0,mock.rows.length,...Array.from({length:${n}},(_,i)=>({...base,objectId:'page'+i,displayName:'分页'+i,bytes:1000,shareBytes:1000,attributionStatus:'trusted'})));
      mock.versions=[{...mock.receipt,scopeTotal:${n},summary:{suggested:${n},review:0,protected:0,insufficient:0}}];
      await __dashao.startScan();mock.finish(); window.pagesStart=mock.count('ai_items');
    })()`);await settle();
    await press('all');
    await run(`(()=>{for(let i=5;i<${n};i+=5) btn('select',String(i)).click(); btn('select','${n-1}').click()})()`);
    await check(`${n} objects: all pages and final P4 row`, `mock.count('ai_items')-pagesStart===${Math.ceil(n/40)} && has('${n}/${n}') && panel().querySelector('[aria-current=true]').dataset.objectId==='page${n-1}'`);
    await press('close');await clickAt(await run('mock.point()'));await run('jump(60)');
    await check(`${n} objects: bucket pages, unique IDs and batches`, `(()=>{const d=state().analysis.drill;return d.pagesLoaded===${Math.ceil(n/40)} && new Set(d.tour.queueIds).size===${n} && d.batchCount===${Math.ceil(n/5)} && mock.count('ai_items')-pagesStart===${2*Math.ceil(n/40)}})()`);
    await press('close');await run('jump(50)');
  }
}
