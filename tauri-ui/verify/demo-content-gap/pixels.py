from pathlib import Path
import json, math, collections
from PIL import Image,ImageChops,ImageDraw
base=Path(__file__).resolve().parent
d=json.loads((base/'measurements.json').read_text(encoding='utf8'))
def img(name):return Image.open(base/(d['gold'][name-1]['file'] if isinstance(name,int) else d['app'][name]['file'])).convert('RGB')
rows={}
for name in [31,'full-1200','sparse-1200','sparse-3200','control-3200','bottom-3200','before','files','recycle']:
    im=img(name); pose=(d['gold'][name-1] if isinstance(name,int) else d['app'][name])['pose'];cx,cy,s=(pose[k] for k in ['cx','cy','s']); px=im.load();rings={}
    for radius in [167,237]:
        colors=[px[round(cx+s*radius*math.cos(k*math.pi/1800)),round(cy+s*radius*math.sin(k*math.pi/1800))] for k in range(3600)]
        rings[radius]={'darkPct':round(sum(max(rgb)<100 for rgb in colors)/36,2),'residualExactPct':round(colors.count((227,222,210))/36,2),'common':{'#%02x%02x%02x'%rgb:n for rgb,n in collections.Counter(colors).most_common(5)}}
    rows[name]=rings
for name in ['files','recycle']:
    delta=ImageChops.difference(img('before'),img(name)).crop((0,100,1280,800));rows[name]['changedBelow100']=sum(c!=(0,0,0) for c in (delta.get_flattened_data() if hasattr(delta,'get_flattened_data') else delta.getdata()))

T,w=d['input']['T'],d['input']['w'];raw=360*w/T
rows['geometry']={'weightPct':100*w/T,'residualPct':100*(T-w)/T,'rawDeg':raw,'netDeg':raw*.75,'midlineCss':raw*.75*math.pi*167/180,'minDeg':1.1+32*180/(math.pi*167),'outsideGhostDeg':sum(a['a1']-a['a0'] for a in d['app']['sparse-1200']['arcs'] if a['ghost'])}
(base/'pixels.json').write_text(json.dumps(rows,indent=2),encoding='utf8')
for file,keys in [('compare',[31,'full-1200','sparse-3200','control-3200',45,'files',51,'recycle']),('sequence',[2,6,9,14,19,20,23,26,29,30,31,32,37,39,40,41,43,45,46,47,49,51,53,54,57,58,60,61,63,65])]:
    n=2 if file=='compare' else 5;w=640 if n==2 else 320;h=w*5//8
    sheet=Image.new('RGB',(n*w,((len(keys)+n-1)//n)*(h+20)),'#222222');draw=ImageDraw.Draw(sheet)
    for i,key in enumerate(keys):
        x=i%n*w;y=i//n*(h+20);sheet.paste(img(key).resize((w,h),Image.Resampling.LANCZOS),(x,y+20));draw.text((x+8,y+2),('gold #%02d   t0 %+.2f s'%(key,d['gold'][key-1]['dt'])) if isinstance(key,int) else 'app  /  '+str(key),fill='white')
    sheet.save(base/(file+'.png'))
