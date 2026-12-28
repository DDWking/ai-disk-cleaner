"""Summarize desktop captures. python verify/smooth2-analyze.py <lab> [base1 A1 final1 ...]
The fixed rate movie resamples the measured DXGI timestamps, never the JS timeline.
"""
import csv, json, sys, subprocess
from pathlib import Path
import numpy as np
from PIL import Image, ImageDraw, ImageFont

lab = Path(sys.argv[1])
out = Path(__file__).resolve().parent
runs = sys.argv[2:] or [f'{k}{i}' for k in ('base','A','final') for i in range(1,4)] + ['dpi150','B1','B2','soft1','warm1','w2','n1','bg1','cache1']

def r(x): return round(float(x),3)
def dist(v):
    if not len(v): return None
    return dict(zip(('min','p50','p95','max'),map(r,np.percentile(v,[0,50,95,100]))),cv=r(np.std(v)/np.mean(v)) if np.mean(v) else None)

def analyze(n):
    js = json.loads((lab/(n+'.json')).read_text(encoding='utf-8'))
    samples=js['samples']
    assert (js['bytes'],js['visited'])==(640684032,15)
    rows = np.genfromtxt(lab/(n+'.csv'),delimiter=',',names=True)
    frames = np.memmap(lab/(n+'.raw'),np.uint8,'r').reshape(-1,320,512,4)
    assert len(rows)==len(frames)
    ids=rows['id'].astype(int)-1
    # After the dump, an extra home rAF can be displayed while the close IPC is pending.
    end=np.flatnonzero(ids>=len(samples))
    if end.size:
        assert ids[end[0]-1] >= len(samples)-4 and all(ids[end[0]:] >= len(samples))
        rows,frames,ids=rows[:end[0]],frames[:end[0]],ids[:end[0]]
    phases=np.array([s['phase'] for s in samples])[ids]
    i,j=np.flatnonzero(phases=='morph')[0],np.flatnonzero(phases=='home')[0]
    t=rows['time']-rows['time'][i]
    m=rows[i:j]; dt=np.diff(np.r_[m['time'][np.r_[True,np.diff(m['id'])!=0]],rows['time'][j]])
    changes=np.flatnonzero((np.diff(m['w'])!=0)|(np.diff(m['h'])!=0))+1
    steps=m[np.r_[0,changes]]
    # Window rect measured immediately after AcquireNextFrame; it can lead the image.
    cx=m['x']+m['w']/2;cy=m['y']+m['h']/2
    diag=np.hypot(m['dx'],m['dy'])
    morph=[s for s in samples if s['phase']=='morph']
    radius=[samples[k]['radius'] for k in ids[i:j]]
    first=[s for s in samples if s['phase']=='home'][0]
    timing=[s['now'] for s in morph]+[first['now']]
    ipc=[a for a in js['windowApiLog'] if a['fn']=='setWindowBoundsCentered'][1:]
    # Save paired camera/desktop samples with no file paths or scan names.
    with (out/f'smooth2-{n}.csv').open('w',newline='',encoding='utf-8') as file:
        writer=csv.writer(file); writer.writerow(['presentMs','accumulated','id','dx','dy','winLeft','winTop','winWidth','winHeight','leftExtent','stage','jsRafMs','paintMs','progress','radius','cy','viewScale','dpr','innerWidth','innerHeight','canvasWidth','alpha','arc'])
        for idx,a in enumerate(rows):
            s=samples[ids[idx]]
            writer.writerow([r(t[idx]),*map(int,tuple(a)[1:]),s['phase'],r(s['now']),r(s['ms']),r(s.get('open',1)),r(s['radius']),r(s['cy']),r(s['scale']),s['dpr'],s['width'],s['height'],s['canvas'],r(s['alpha']),r(s['arc'])])
    info=dict(visibleSweepMs=r(-t[0]),presentDurationMs=r(t[j]),rafDurationMs=r(timing[-1]-timing[0]),
              visibleIds=len(set(m['id'])),presentSamples=len(m),raf=len(morph),intervalMs=dist(dt),over12_5=int(sum(dt>12.5)),over34=int(sum(dt>34)),
              paintMs=dist([s['ms'] for s in morph]),longTasks=[v for v in js['longTasks'] if timing[0]<=v[0]<timing[-1]],
              maxAccumulated=int(m['acc'].max()),maxDx=r(abs(m['dx']).max()),maxDy=r(abs(m['dy']).max()),maxDistance=r(max(diag)),
              rectDrift=r(max(np.hypot(cx-960,cy-570))),steps=len(changes),stepMs=dist(np.diff(steps['time'])[1:]),
              stepWidth=dist(np.diff(steps['w'])),widthReversals=int(sum(np.diff(steps['w'])<0)),dispatch=len(ipc),dispatchMs=dist(np.diff([a['t'] for a in ipc])),
              radiusMax=r(max(radius)),radiusReversals=int(sum(np.diff(radius)<-0.0001)),
              poseDeltaY=r(max(s['cy']-400 for s in morph)*morph[0]['dpr']*morph[0]['scale']),
              canvasWidths=sorted(set(s['canvas'] for s in morph)),dpr=morph[0]['dpr'],home=[samples[-1]['width'],samples[-1]['height']],
              tailGapMs=r(max(np.diff(rows['time'][j:][np.r_[True,np.diff(rows['id'][j:])!=0]]))),
              tailDrift=r(max(np.hypot(rows['dx'][j:],rows['dy'][j:]))),firstArc=r(samples[ids[0]]['arc']),lastArc=r(samples[ids[i-1]]['arc']),
              ipcTrace=[[a['t'],a['args']['width'],a['args']['height']] for a in ipc])
    print(n,info['dispatch'],len(changes),info['visibleIds'],info['visibleSweepMs'],info['presentDurationMs'],*[info['intervalMs'][k] for k in ['p50','p95','max']],info['maxDistance'],info['tailGapMs'],info['tailDrift'], info['lastArc'])
    return info,(t,frames,rows)

summary={}; videos={}
for name in runs:
    summary[name],recording=analyze(name)
    if name in ('base2','A2','final2'): videos[name]=recording
(out/'smooth2-metrics.json').write_text(json.dumps(summary,indent=2),encoding='utf-8')
if len(videos)!=3: sys.exit(0)

def pick(video,ms):
    times,images,rows=video; k=max(0,np.searchsorted(times,ms,side='right')-1)
    return Image.fromarray(images[k,:,:,2::-1]),rows[k]

font=ImageFont.truetype('segoeui.ttf',17)
labels=['Baseline  /  15 ms','A  /  no throttle','B  /  fixed client + cache']
colors=['#ffac78','#99c9ff','#7ee9c0']
strip=Image.new('RGB',(6*300,3*238+60),'#111925'); draw=ImageDraw.Draw(strip)
draw.text((16,16),'DWM   /   165 Hz     +0 ms = first visible morph frame      |      offsets measured on the physical desktop',font=font,fill='white')
for row,(video,label,fg) in enumerate(zip(videos.values(),labels,colors)):
    top=56+row*238
    draw.text((16,top),label,font=font,fill=fg)
    for col,ms in enumerate([-400,100,310,520,810,1220]):
        frame,s=pick(video,ms);x=col*300+6
        strip.paste(frame.resize((288,180),Image.Resampling.LANCZOS),(x,top+27))
        draw.text((x+8,top+209),f'{ms:+} ms    #{int(s["id"])}     dx {s["dx"]:+.0f}  dy {s["dy"]:+.0f}',font=font,fill='#d7e3f1')
strip.save(out/'smooth2-contact.png')
# 165 Hz trace played at 1/4 speed. Hold a frame whenever DWM did not show a newer one.
cmd=['ffmpeg','-v','error','-y','-f','rawvideo','-s','1536x368','-pix_fmt','rgb24','-r','165/4','-i','-','-an','-c:v','libx264','-pix_fmt','yuv420p','-crf','16','-movflags','+faststart',str(out/'smooth2-desktop.mp4')]
with subprocess.Popen(cmd,stdin=subprocess.PIPE) as encoder:
    for ms in np.arange(-880,1350,1000/165):
        canvas=Image.new('RGB',(1536,368),'#111925');draw=ImageDraw.Draw(canvas)
        for k,(video,label,fg) in enumerate(zip(videos.values(),labels,colors)):
            frame,s=pick(video,ms);x=k*512
            canvas.paste(frame,(x,48));draw.text((x+12,12),f'{label}    {ms:+.0f} ms    #{int(s["id"])}   dx {s["dx"]:+.0f}',font=font,fill=fg)
        encoder.stdin.write(canvas.tobytes())
    encoder.stdin.close()
    assert encoder.wait()==0

