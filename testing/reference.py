"""Read-only, independent, local metadata inventory. Run before importing app data."""
import argparse, os, re, time, json, hashlib, ctypes, collections, sys, ntpath
from pathlib import Path

M = 1048576
AT = int(time.time())
def norm(p):
    return ntpath.normpath(p.removeprefix('\\\\?\\')).lower().rstrip('\\')
def key(p):
    return hashlib.sha256(norm(p).encode('utf-8','surrogatepass')).hexdigest()[:32]
def parents(p):
    while len(p) > 2:
        p = p.rsplit('\\', 1)[0]
        yield key(p)
omit = set('system volume information|$recycle.bin|recovery|.ssh|.gnupg|.aws|.azure|.kube|.docker|.git|.config|.codex|.claude|.cursor|.gemini|.agents|.npmrc|.env|credentials|vault|protect|crypto|secrets|passwords|keys|keychains|wallet|keepass|1password|bitwarden|mail|outlook|messages|contacts|wechat files|xwechat_files|tencent files|wechat|weixin|wxwork|qq|telegram desktop|dingtalk|feishu|wecom|signal|whatsapp|discord|documents|pictures|videos|music|saved games|favorites|searches|desktop|network|local storage|session storage|indexeddb|sync data|login data|web data|cookies|password manager|history|bookmarks|ntuser.dat|sensitive|tokens|ssh|certificates|config|sam|security|systemprofile|serviceprofiles'.split('|'))
restricted = re.compile('onedrive|dropbox|icloud|google drive|baidusyncdisk|ali(yun)?drive|secret|credential|password|vault|authenticator|私密|隐私|密钥|密码|聊天记录|微信|企业微信|钉钉|腾讯文档|通讯录|飞书|网盘|thunderbird|telegram|whatsapp|wechat|tencent.qq|microsoft.windowscommunicationsapps|outlook|microsoft.windowsmail|\\.kdbx$|\\.pfx$|\\.pem$|\\.key$|\\.pst$|\\.ost$|^\\.env\\b')
archives = set('.7z .zip .rar .iso .tar .gz .xz .bz2'.split())
installers = set('.msi .msix .msixbundle .appx .appxbundle'.split())
binary = set('.exe .dll .pyd .sys .ocx .so .jar .node .msi .pak .vhd .vhdx .vmdk'.split())
personal = set('.doc .docx .xlsx .pptx .pdf .psd .mp4 .mkv .mov .jpg .png .webp .jpeg .wav .flac .mp3 .dwg .sqlite .db .bak .pst .vhdx .blend'.split())
source = set('.cs .cpp .rs .py .js .ts .java .go .sln .csproj .ipynb .vue .html .rb .sh .ps1'.split())
cacheblob = re.compile(r'^(?:[0-9a-f]{16}_[0-9s]|f_[0-9a-f]+|data_\d+|[0-9a-f]{32,}(?:\.body)?|[0-9a-f]{2,}\.nupkg\.dat)$')
installname = re.compile('setup|install(?!ed)|installer|安装包|安装程序')
scope = re.compile(r'\\(?:downloads?|下载|下载目录|安装包|软件安装包|迅雷下载|downloaded files)(?:\\|$)')
components = re.compile(r'\\(?:appdata|program files(?: \(x86\))?|programdata|windows|node_modules|site-packages|steamapps|\.nuget|\.venv|\.gradle|\.m2|\.cargo|\.rustup|\.vscode|\.nvm|\.pnpm-store|vendor|bin|lib|build|obj|dist|packages|cache|sdk|runtime)(?:\\|$)')
def anchor(p,n,names,c):
    if 'pyvenv.cfg' in names and ('scripts' in names or 'lib' in names): return 'Python 虚拟环境'
    if 'python.exe' in names and ('lib' in names or any(x.startswith('python3') and x.endswith('.dll') for x in names)): return 'Python 运行环境'
    if n=='site-packages' and any(x.endswith('.dist-info') for x in names): return 'Python 已安装依赖'
    if 'steamapps' in names and 'steam.exe' in names: return 'Steam 客户端'
    if n=='steamapps' and 'common' in names and any(x.endswith('.acf') for x in names): return 'Steam 游戏库'
    if (any(x.endswith('_data') for x in names) and 'unityplayer.dll' in names): return 'Unity 应用组件'
    if 'engine' in names and any(x.endswith('.exe') for x in names) and c['pak']: return 'Unreal 引擎应用'
    if 'dotnet.exe' in names and ('sdk' in names or 'shared' in names): return '.NET 运行环境'
    if 'node.exe' in names and ('npm.cmd' in names or 'node_modules' in names): return 'Node.js 运行环境'
    if 'code.exe' in names and 'resources' in names: return 'VS Code 程序'
    if 'chrome.exe' in names and any(re.match(r'\d+\.\d+',x) for x in names): return 'Chrome 程序'
    if 'msedge.exe' in names and any(re.match(r'\d+\.\d+',x) for x in names): return 'Edge 程序'
    if 'package.json' in names and ('node_modules' in names or 'package-lock.json' in names or 'pnpm-lock.yaml' in names): return 'JS 项目或包'
    if any(x.endswith('.sln') for x in names) and ('src' in names or 'tests' in names): return '.NET 项目'
    if n=='node_modules' and ('.bin' in names or '.pnpm' in names): return 'Node.js 依赖'
    if n=='packages' and p.endswith('\\.nuget\\packages') and c['nuget']: return 'NuGet 已还原包'
    if n=='bin' and 'java.exe' in names and ('javaw.exe' in names or 'javac.exe' in names): return 'Java 运行环境'
    if n=='bin' and 'cl.exe' in names and 'link.exe' in names: return 'C++ 编译工具'
    if n=='bin' and 'git.exe' in names and 'bash.exe' in names: return 'Git 工具'
    if n=='local' and 'temp' in names and p.endswith('\\appdata\\local'): return '本地应用数据'
    return ''
def reason(p,n,names,c):
    if c['size']<M or c['files']<2: return ''
    if n=='_cacache' and 'content-v2' in names and 'index-v5' in names: return 'npm 内容索引缓存'
    if n in ('http-v2','http') and p.endswith('\\pip\\cache\\'+n) and c['body'] and c['blob']>=2: return 'pip 下载缓存'
    if n=='v3-cache' and p.endswith('\\nuget\\v3-cache') and c['dat']>=2: return 'NuGet HTTP 缓存'
    if n=='cache2' and 'entries' in names and 'index' in names and 'mozilla\\firefox\\profiles\\' in p and c['blob']>=2: return 'Firefox HTTP 缓存'
    if n in ('cache_data','gpucache','grshadercache','shadercache','dawncache','dawngraphitecache','dawnwebgpucache','js','wasm','cache') and 'index' in names and c['blob']>=2 and ('index-dir' in names or 'data_0' in names):
        if n in ('js','wasm') and not p.endswith('\\code cache\\'+n): return ''
        product = ('Chrome' if '\\google\\chrome\\user data\\' in p else 'Edge' if '\\microsoft\\edge\\user data\\' in p else 'VS Code' if '\\roaming\\code\\' in p else 'Chromium 格式')
        return product + (' HTTP 缓存' if n in ('cache','cache_data') else ' 编译缓存' if n in ('js','wasm') else ' 图形缓存')
    if n=='d3dscache' and p.endswith('\\appdata\\local\\d3dscache') and c['bin']>=2: return 'Direct3D 着色器缓存'
    if n in ('glcache','dxcache','dxcache2') and '\\nvidia\\' in p and c['bin']>=2: return 'NVIDIA 图形缓存'
    if n=='__pycache__' and c['pyc']==c['files'] and not components.search(p) and c['pyc']>=4: return 'Python 字节码待核验'
    return ''

def scan(folder, drives):
    if sys.platform!='win32': raise SystemExit('Requires local Windows')
    stats = {}
    findings = []
    mybase = norm(str(folder))
    folder.mkdir(parents=True, exist_ok=False)
    with (folder/'inventory.jsonl').open('x',encoding='utf8') as out:
        for drive in drives:
            root = drive+':\\'
            if ctypes.windll.kernel32.GetDriveTypeW(root)!=3: raise SystemExit('Not a fixed local volume')
            counters = collections.Counter()
            def walk(path):
                p = path[4:].lower().rstrip('\\')
                n = p.rsplit('\\',1)[-1]
                names, folders = set(), []
                c = collections.Counter()
                latest = 0
                try:
                    with os.scandir(path) as it:
                        for item in it:
                            name = item.name.lower()
                            full = p+'\\'+name
                            if name in omit or restricted.search(name) or full==mybase or (p==drive.lower()+':\\users' and full!=norm(os.environ['USERPROFILE'])):
                                counters['excluded']+=1
                                c['excluded']+=1
                                continue
                            try: s = item.stat(follow_symlinks=False)
                            except OSError as e:
                                counters['error_'+str(e.winerror)]+=1
                                c['errors']+=1
                                continue
                            if s.st_file_attributes & (0x400|0x1000|0x4000|0x40000|0x400000):
                                counters['link_or_offline']+=1
                                c['links']+=1
                                continue
                            names.add(name)
                            if s.st_file_attributes & 16:
                                folders.append(item.path)
                                continue
                            z = s.st_size
                            t = int(s.st_mtime)
                            latest = max(latest,t)
                            ext = ntpath.splitext(name)[1]
                            c['size']+=z
                            c['files']+=1
                            for k,match in [('binary',ext in binary),('personal',ext in personal),('source',ext in source),('blob',cacheblob.match(name)),('body',ext=='.body'),('dat',ext=='.dat'),('bin',ext in ('.bin','.toc','.nvph','.nvbin')),('nuget',ext=='.nupkg'),('pak',ext=='.pak'),('pyc',ext=='.pyc'),('active',name in ('lock','singletonlock') or ext in ('.lock','.crdownload','.part','.partial','.download'))]:
                                if match: c[k]+=1
                            if z < 32*M: continue
                            old = 0<t<=AT-90*86400
                            inside = bool(components.search(full))
                            area = bool(scope.search(p)) or len(p)==2
                            kind = ''
                            if old and not inside and area:
                                if ext in installers or (ext=='.exe' and installname.search(name)): kind='旧安装包线索'
                                elif ext in archives: kind='旧归档线索'
                            if not kind and z>=1024*M and not inside and name not in ('pagefile.sys','swapfile.sys','hiberfil.sys','memory.dmp') and ext not in binary:
                                kind='大文件待核验'
                            if kind:
                                findings.append(dict(id=key(full),up=list(parents(full)),drive=drive,kind=kind,size=z,latest=t,files=1,ext=ext if ext in archives|installers|personal|{'.exe'} else '其他',area='下载区' if scope.search(p) else '盘根' if len(p)==2 else '其他'))
                    counters['dirs']+=1
                except OSError as e:
                    counters['error_'+str(e.winerror)]+=1
                    c['errors']+=1
                for child in folders:
                    sub,t = walk(child)
                    c.update(sub)
                    latest = max(latest,t)
                typ = reason(p,n,names,c)
                mark = anchor(p,n,names,c)
                row=dict(id=key(p),latest=latest,**c)
                if typ: row['cache']=typ
                if mark: row['mark']=mark
                if typ or mark:
                    row['up']=list(parents(p))
                    row['drive']=drive
                if typ:
                    findings.append({**row,'kind':typ})
                out.write(json.dumps(row,ensure_ascii=False,separators=(',',':'))+'\n')
                return c,latest
            agg,_=walk('\\\\?\\'+root)
            stats[drive]={**counters,'files':agg['files'],'size':agg['size']}
            print(drive, stats[drive],flush=True)
    unique=[]
    roots={f['id'] for f in findings if 'cache' in f}
    for f in findings:
        if not roots.intersection(f['up']): unique.append(f)
    data=dict(start=AT,end=int(time.time()),stats=stats,items=unique)
    (folder/'reference.json').write_text(json.dumps(data,ensure_ascii=False,indent=1),encoding='utf8')
    print(collections.Counter(f['kind'] for f in unique))
    print('sha256',hashlib.sha256((folder/'reference.json').read_bytes()).hexdigest())

if __name__=='__main__':
    parser = argparse.ArgumentParser(description='仅显式指定的本机固定盘；只采集元数据')
    parser.add_argument('name', help='新快照名')
    parser.add_argument('drives', nargs='+', type=str.upper, choices=list('ABCDEFGHIJKLMNOPQRSTUVWXYZ'))
    args = parser.parse_args()
    if not re.fullmatch('[a-zA-Z0-9_-]{1,48}', args.name):
        parser.error('快照名仅限字母、数字、下划线和短横线')
    scan(Path(__file__).resolve().parents[1]/'dist/test-center'/args.name, sorted(set(args.drives)))
