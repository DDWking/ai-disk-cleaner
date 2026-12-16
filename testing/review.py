"""Offline evidence replay. Only counts and snapshot digests cross the report boundary."""
from collections import Counter, defaultdict
import hashlib
import json
import ntpath
from pathlib import Path
import re

VOCAB = set((Path(__file__).parent/'ai/vocabulary.txt').read_text('utf8').split())
EXPECTED = {
    'Python 虚拟环境': ('python venv', '虚拟环境 venv'),
    'Python 运行环境': ('python', '运行环境 运行时 解释器 runtime'),
    'Python 已安装依赖': ('python site-packages', '依赖 库 包 site-packages'),
    'Steam 客户端': ('steam', '客户端 程序 安装'), 'Steam 游戏库': ('steam', '游戏库'),
    'Unity 应用组件': ('unity', '组件 资源 程序 引擎'), 'Unreal 引擎应用': ('unreal', '引擎 程序'),
    '.NET 运行环境': ('.net dotnet', '运行时 运行环境 runtime'),
    'Node.js 运行环境': ('node.js nodejs', '运行时 运行环境 runtime'),
    'VS Code 程序': ('vscode code', '程序 编辑器 安装'),
    'Chrome 程序': ('chrome', '程序 浏览器 安装'), 'Edge 程序': ('edge', '程序 浏览器 安装'),
    'JS 项目或包': ('js javascript node.js nodejs', '项目 工程 包 源码'),
    '.NET 项目': ('.net dotnet', '项目 工程 源码'),
    'Node.js 依赖': ('node.js nodejs node_modules', '依赖 包 node_modules'),
    'NuGet 已还原包': ('nuget', '依赖 包'), 'Java 运行环境': ('java jdk', '运行环境 运行时 runtime jdk'),
    'C++ 编译工具': ('c++', '编译'), 'Git 工具': ('git', '版本控制 程序'),
}
PRODUCTS = set('python steam unity unreal .net dotnet node.js nodejs chrome edge firefox nuget java npm pip nvidia direct3d git vscode'.split())


def key(path):
    clean = ntpath.normpath(path.removeprefix('\\\\?\\')).lower().rstrip('\\')
    return hashlib.sha256(clean.encode('utf8', 'surrogatepass')).hexdigest()[:32]


def checked(value):
    if not re.fullmatch('[0-9a-f]{32}', value):
        raise ValueError('id')
    return value


def lines(path, digest):
    with path.open('rb') as stream:
        for line in stream:
            digest.update(line)
            if line.strip():
                yield json.loads(line)


def uncertain(row):
    return any(row.get(k) for k in ('errors', 'links', 'excluded'))


def answer(row):
    if uncertain(row):
        return None
    if row.get('mark'):
        return EXPECTED.get(row['mark'])
    cache = row.get('cache', '')
    if cache.endswith('缓存'):
        product = cache.lower().split()[0]
        if product == 'vs':
            return 'code vscode', '缓存 cache'
        if product in VOCAB:
            return product, '缓存 cache'
    return None


def grade(words, expected):
    if not expected:
        return 'unknown'
    product, role = (set(group.split()) for group in expected)
    # The fixed substring vocabulary also matches "java" in "javascript".
    if 'javascript' in words:
        words = words - {'java'}
    if (words & PRODUCTS) - product or (words & {'缓存', 'cache', '视频', '音乐', '权重'} - role):
        return 'wrong'
    if words & product and words & role:
        return 'correct'
    return 'broad'


def score(rows, answers):
    counts = Counter(grade(words, answers.get(i)) for i, words in rows.items())
    n = len(rows) - counts['unknown']
    result = {k: counts[k] for k in ('correct', 'wrong', 'broad', 'unknown')}
    result.update(total=len(rows), scored=n)
    if n:
        result['pct'] = round(100 * counts['correct'] / n, 2)
    return result


def read_app(path):
    digest = hashlib.sha256()
    root, sub, sizes, excluded, partial = {}, {}, defaultdict(set), set(), set()
    predictions = {'local': {}, 'legacy_ai': {}}
    for row in lines(path, digest):
        if 'path' in row:
            p = ntpath.normpath(row['path'].removeprefix('\\\\?\\')).rstrip('\\')
            if not re.match(r'^[A-Za-z]:\\', p):
                raise ValueError('path')
            i = key(p)
            up = []
            while len(p) > 2:
                p = p.rsplit('\\', 1)[0]
                up.append(key(p))
        else:
            i = checked(row['id'])
            up = [checked(a) for a in row['up']]
        if row['scope'] not in ('root', 'subdir') or type(row['visible']) is not bool or type(row['complete']) is not bool:
            raise ValueError('scope')
        if type(row['bytes']) is not int or row['bytes'] < 0:
            raise ValueError('size')
        sizes[i].add(row['bytes'])
        if row.get('keep') or row.get('whitelisted') or '白名单' in row.get('reason', ''):
            excluded.add(i)
        if not row['complete']:
            partial.add(i)
        if row['visible'] and row['advice'] in ('clean', 'suggested'):
            bucket = root if row['scope'] == 'root' else sub
            if i not in bucket or row['advice'] == 'clean':
                bucket[i] = (up, row['advice'])
        source = row.get('source')
        if source in predictions and row.get('is_dir', True):
            words = row.get('words')
            if words is None:
                text = row['purpose'].lower()
                words = [w for w in VOCAB if w in text]
            predictions[source].setdefault(i, set(words) & VOCAB)
    if not sizes:
        raise ValueError('empty')
    return digest.hexdigest(), root, sub, sizes, excluded, partial, predictions


def compare(folder, stage, product=None, *, fresh=False):
    raw = (folder/'reference.json').read_bytes()
    digest = hashlib.sha256(raw)
    refs = json.loads(raw)['items']
    items = {checked(r['id']): r for r in refs}
    if len(items) != len(refs):
        raise ValueError('duplicate')
    app, root, sub, sizes, excluded, partial, predictions = read_app(product or folder/'app.jsonl')
    evidence, answers, nested = {}, {}, set()
    common = 0
    for r in lines(folder/'inventory.jsonl', digest):
        i = checked(r['id'])
        if i in sizes:
            common += 1
            evidence[i] = r
        if r.get('mark'):
            nested.update(r.get('up', []))
        if expected := answer(r):
            answers[i] = expected
    if not common and not items.keys() & sizes.keys():
        raise ValueError('unrelated snapshots')
    cohort = digest.hexdigest()
    stage.update(cohort=cohort, sample=app, origin='collected' if fresh else 'replay')
    metrics = stage['metrics']
    metrics.update(reference=len(items), home=len(root), answers=len(answers))
    for i in list(answers):
        if i in partial or (i in evidence and sizes[i] != {evidence[i].get('size', 0)}):
            answers.pop(i)
    metrics['answers'] = len(answers)

    def comparable(i, r):
        return r is not None and i not in partial and not uncertain(r) and (i not in sizes or sizes[i] == {r.get('size', 0)})

    def valid(bucket):
        return {i for i, (up, _) in bucket.items() if not excluded.intersection([i, *up])
                and comparable(i, evidence.get(i, items.get(i)))}

    home, child = valid(root), valid(sub)
    below = {a for i in home for a in root[i][0]}
    deeper = {a for i in child for a in sub[i][0]}

    def coverage(i, r):
        up = set(r['up'])
        if excluded.intersection(up | {i}):
            return 'excluded'
        if not comparable(i, r) or (i in root and i not in home):
            return 'incomparable'
        if i in home:
            return 'direct'
        if home & up:
            return 'parent'
        if i in below:
            return 'partial'
        if i in child or child & up or i in deeper:
            return 'subpage'
        if (up & partial) or i not in sizes:
            return 'unverified'
        return 'missing'

    counts = Counter(coverage(i, r) for i, r in items.items())
    caches = Counter(coverage(i, r) for i,r in items.items() if 'cache' in r and not r['kind'].endswith('待核验'))
    metrics.update(cache_reference=sum(caches.values()), cache_direct=caches['direct'], cache_parent=caches['parent'],
                   cache_subpage=caches['subpage'], cache_eligible=sum(caches[k] for k in ('direct','parent','partial','subpage','missing')))
    for k in ('excluded', 'incomparable', 'direct', 'parent', 'partial', 'subpage', 'unverified', 'missing'):
        metrics[k] = counts[k]
    eligible = sum(counts[k] for k in ('direct','parent','partial','subpage','missing'))
    metrics['eligible'] = eligible
    if eligible:
        metrics['home_pct'] = round(100*(counts['direct']+counts['parent'])/eligible, 2)
    for advice in ('clean', 'suggested'):
        risk = Counter()
        for i, (up, kind) in root.items():
            if kind != advice:
                continue
            row = evidence.get(i, items.get(i, {}))
            if excluded.intersection([i, *up]):
                risk['excluded'] += 1
            elif i not in home:
                risk['incomparable'] += 1
            elif i in nested or any(row.get(k) for k in ('mark','active','personal','source','binary')):
                risk['risk'] += 1
            elif row.get('cache','').endswith('缓存'):
                risk['cache'] += 1
            else:
                risk['unknown'] += 1
        for label in ('risk','unknown','incomparable','cache','excluded'):
            metrics[f'{advice}_{label}'] = risk[label]
    for source, rows in predictions.items():
        metrics.update({f'{source}_{k}': v for k,v in score(rows, answers).items()})
    origin = '本轮采集' if fresh else '历史快照回放（不是当前构建的新扫描）'
    stage['note'] = f'{origin} · 导出 {app[:12]} · 独立证据 {cohort[:12]}。风险仅供复核。'
    return answers


def trace(path, stage, answers, cohort):
    raw = path.read_bytes()
    data = json.loads(raw)
    if data['schema'] != 'dev-recognition-v1' or type(data['failed']) is not int or data['failed'] < 0:
        raise ValueError('schema')
    predictions = {True: {}, False: {}}
    for i,row in data['rows'].items():
        if type(row['cached']) is not bool or not isinstance(row['words'], list) or not set(row['words']) <= VOCAB:
            raise ValueError('words')
        predictions[row['cached']][checked(i)] = set(row['words'])
    sample = hashlib.sha256(raw).hexdigest()
    stage.update(sample=sample, cohort=cohort)
    metrics = stage['metrics']
    metrics.update(answers=len(answers), failed_items=data['failed'])
    for cached, rows in predictions.items():
        prefix = 'reused' if cached else 'fresh'
        metrics.update({f'{prefix}_{k}': v for k,v in score(rows, answers).items()})
    stage['note'] = f'开发版追踪 {sample[:12]} · 仅这一轮，复用单列。准确率分母为有独立证据的识别项，过泛计入分母。'
    if not metrics['fresh_scored']:
        stage['note'] += ' 无可评分的新回复，未计算新版 AI 准确率。'
