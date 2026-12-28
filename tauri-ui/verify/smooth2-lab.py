"""Build an isolated standard-user Tauri example, never alter production dist/manifest.
From tauri-ui with dist/rust-env.ps1 sourced: python verify/smooth2-lab.py NAME SOURCE LAB_DIR
SOURCE contains js/, src-tauri/, index.html and style.css. NAME=A removes the old 15ms gate.
"""
import json, os, shutil, subprocess, sys, tempfile
from pathlib import Path

root = Path(__file__).resolve().parents[1]
name, source, out = sys.argv[1:4]
source, out = Path(source).resolve(), Path(out).resolve()
out.mkdir(exist_ok=True, parents=True)
fixture = out / 'fixture'
for rel, size in [('Photos/2026/holiday_4k.mp4',160), ('Photos/notes.txt',0),
                  ('Steam/game_a/assets.pak',220), ('Temp/shader_dump.tmp',80), ('Temp/sub/old.log',1),
                  ('Windows/kernel_img.sys',90), ('Workspace/blob.bin',60)]:
    file = fixture / rel
    file.parent.mkdir(exist_ok=True, parents=True)
    if not file.exists():
        with file.open('xb') as f: f.truncate(size*1048576 or 4096)

def edit(file, before, after):
    text = file.read_text(encoding='utf-8')
    assert text.count(before)==1, before
    file.write_text(text.replace(before,after), encoding='utf-8')

# Encode a frame ID in the actual canvas, independent of the window RECT and rAF.
probe = '''
  const ms = performance.now()-startPaint;
  const s = flow.state.startup, S = lastFrame.S, m = stage.getMetrics();
  const id = samples.length + 1;
  samples.push({id, now, ms, phase: currentStartupStage(), open: s?.open, arc: lastFrame.frame.progress,
    width: innerWidth, height: innerHeight, alpha: m.backdropAlpha, dpr: m.dpr, radius: S.rOut,
    cx: S.poseC.cx, cy: S.poseC.cy, scale: m.viewScale, zoom: S.poseC.s, canvas: canvas.width});
  const ctx=canvas.getContext('2d');
  ctx.save(); ctx.resetTransform();
  const x = Math.round(canvas.width/2)-22, y = Math.round(canvas.height/2)+40;
  ctx.fillStyle = '#ff00ff'; ctx.fillRect(x,y,4,4);
  for(let i=0;i<10;i++) {ctx.fillStyle = id&(1<<i) ? '#00ffff' : '#000080';ctx.fillRect(x+4+i*4,y,4,4);}
  ctx.restore();
  if (!s && ++homeTicks===32) {
    const scan=realScan.state.complete;
    window.__TAURI__.core.invoke('smooth2_dump', {payload: JSON.stringify({samples, windowApiLog,
      bytes:scan?.totalBytes, visited:scan?.visited, longTasks})}).then(()=>winApi.close());
  }
'''
with tempfile.TemporaryDirectory(prefix='.smooth2-',dir=root) as tmp:
    lab = Path(tmp)
    src = source / 'src-tauri'
    for sub in ['src','capabilities','icons','permissions']:
        shutil.copytree(src/sub,lab/sub)
    for file in ['app.manifest','build.rs','Cargo.lock','Cargo.toml']:
        shutil.copy2(src/file,lab/file)
    # Give the build script its own OUT_DIR and ACL generation cache in the shared dependency target.
    for file in ['Cargo.toml', 'Cargo.lock']:
        edit(lab/file, 'name = "dashao-huo-tauri"', 'name = "smooth2-desktop-lab"')
    edit(lab/'Cargo.toml', 'name = "dashao_huo_tauri_lib"', 'name = "smooth2_desktop_lab_lib"')
    conf = json.loads((src/'tauri.conf.json').read_text(encoding='utf-8'))
    conf['identifier']='com.dashaohuo.motion-lab'
    conf['build']['frontendDist']='assets'
    conf['app']['windows'][0].update(title='smooth2-lab',alwaysOnTop=True)
    (lab/'tauri.conf.json').write_text(json.dumps(conf),encoding='utf-8')
    (lab/'examples').mkdir()
    shutil.copy2(src/'src/main.rs',lab/'examples/smooth2.rs')
    edit(lab/'examples/smooth2.rs', 'dashao_huo_tauri_lib::run()', 'smooth2_desktop_lab_lib::run()')
    assets = lab/'assets'
    shutil.copytree(source/'js',assets/'js')
    for file in ['index.html','style.css']: shutil.copy2(source/file,assets/file)
    app = assets/'js/app.js'
    if name.endswith('150'):
        # 1.25x native DPI with 1.5x WebView2 scaling: 1152x720 -> 1440x900 physical -> 960x600 CSS.
        edit(lab/'src/lib.rs','DEFAULT_WINDOW_WIDTH: f64 = 960.0;', 'DEFAULT_WINDOW_WIDTH: f64 = 1152.0;')
        edit(lab/'src/lib.rs','DEFAULT_WINDOW_HEIGHT: f64 = 600.0;', 'DEFAULT_WINDOW_HEIGHT: f64 = 720.0;')
    if name=='A': edit(app,'const MIN_WINDOW_MORPH_STEP_MS = 15;', 'const MIN_WINDOW_MORPH_STEP_MS = 0;')
    edit(app,'function tick(now) {', '''const samples=[], longTasks=[]; let homeTicks=0;
new PerformanceObserver(list=>{for(const t of list.getEntries())longTasks.push([t.startTime,t.duration])}).observe({type:'longtask'});
function tick(now) {''')
    edit(app,'  renderNow();\n  requestAnimationFrame(tick);','  const startPaint = performance.now();\n  renderNow();'+probe+'  requestAnimationFrame(tick);')
    lib = lab/'src/lib.rs'
    edit(lib,'scan::spawn_scan(app, manager.inner().clone(), path)', 'let _ = path; scan::spawn_scan(app, manager.inner().clone(), Some(std::env::current_dir().unwrap().join("fixture").to_string_lossy().to_string()))')
    edit(lib,'mod drives;', '''mod drives;
#[tauri::command]
fn smooth2_dump(payload: String) { std::fs::write("js.json", payload).unwrap(); }''')
    edit(lib,'            list_drives,','            smooth2_dump, list_drives,')
    edit(lab/'build.rs','                "list_drives",','                "smooth2_dump", "list_drives",')
    edit(lab/'capabilities/default.json','    "allow-list-drives",','    "allow-smooth2-dump", "allow-list-drives",')
    target = root/'src-tauri/target'
    subprocess.run(['cargo','build','--release','--locked','--example','smooth2','--target-dir',target],cwd=lab,check=True)
    shutil.copy2(target/'release/examples/smooth2.exe',out/(name+'.exe'))
    # Cargo examples have no Windows resource; they need Common Controls v6, as in the main binary.
    cc = (src/'app.manifest').read_text(encoding='utf-8').split('<trustInfo')[0] + '</assembly>'
    (out/'controls.manifest').write_text(cc,encoding='utf-8')
    subprocess.run(['mt.exe','-nologo','-manifest',out/'controls.manifest',f'-outputresource:{out / (name+".exe")};#1'],check=True)


