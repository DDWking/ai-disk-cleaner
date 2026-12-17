"""Orchestrate isolated Windows checks. A skipped/failed stage never becomes a pass."""
import argparse
from datetime import datetime
import hashlib
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import time

from dashboard import publish
import review

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
RUST = ROOT / 'rust-ui'
OUT = ROOT / 'dist' / 'test-center'
TARGET = 'x86_64-pc-windows-msvc'
FLAGS = ['--locked', '--release', '--target', TARGET]
MARKER = b'--automation-smoke'
AI_CHECKS = {'ai.exchange', 'ai.outcomes', 'ai.guard', 'ai.usage'}
REQUIRED = {
    'disk': {'disk.rollup', 'disk.invalidate', 'disk.logs', 'disk.python', 'disk.cached',
             'safety.mixed', 'safety.runtime', 'safety.component', 'safety.duplicates',
             'safety.survivor', 'safety.keep', 'safety.recheck',
             'safety.vm', 'safety.vhd', 'safety.sdk', 'safety.component-root',
             'safety.saves', 'safety.database', 'safety.model', 'safety.codex',
             'safety.qclaw', 'safety.antigravity', 'safety.wechat', 'safety.jianying',
             'safety.uv', 'safety.cache-sources', 'safety.historical', 'disk.scope',
             'disk.aggregate', 'disk.trace', 'safety.aggregate'},
    'ai': AI_CHECKS,
    'live': AI_CHECKS,
    'ui': {'ui.initial', 'ui.filter', 'ui.group', 'ui.history', 'ui.search', 'ui.drives',
           'ui.facets', 'ui.protection', 'ui.select', 'ui.preview', 'ui.dismiss'},
}


def git(*args):
    result = subprocess.run(['git', *args], cwd=ROOT, capture_output=True, encoding='utf8', errors='replace')
    return result.stdout.strip() if result.returncode == 0 else 'unknown'


def decode(payload, kind=None):
    """The example and the dev EXE use the same strict contract."""
    rows = payload['checks']
    if not isinstance(rows, list) or not rows:
        raise ValueError('没有返回检查项')
    seen = set()
    for item in rows:
        if not isinstance(item, dict) or not isinstance(item.get('passed'), bool):
            raise ValueError('缺少布尔检查结果')
        for key in ('id', 'name', 'detail'):
            if not isinstance(item.get(key), str) or (key != 'detail' and not item[key].strip()):
                raise ValueError(f'检查项缺少文本字段 {key}')
        if item['id'] in seen:
            raise ValueError('重复检查编号：' + item['id'])
        seen.add(item['id'])
    if kind:
        for missing in sorted(REQUIRED[kind] - seen):
            rows.append(dict(id=missing, name='缺少必需检查：' + missing, passed=False,
                             detail='专项结果未返回此编号，请检查场景是否中断或被移除。'))
    metrics = payload['metrics']
    if not isinstance(metrics, dict) or any(type(v) not in (float, int) or not math.isfinite(v) for v in metrics.values()):
        raise ValueError('性能数据格式错误')
    return rows, metrics


def atomic(path, data):
    path.parent.mkdir(exist_ok=True, parents=True)
    temp = path.with_suffix('.tmp')
    temp.write_bytes(data)
    temp.replace(path)


def install_binary(source, label, developer):
    data = source.read_bytes()
    if data[:2] != b'MZ' or (MARKER in data) != developer or (b'dev-recognition-v1' in data) != developer:
        raise ValueError(f'{label} 缺少可执行文件头，或自动化入口标记与目标构建不符')
    dest = OUT / label / ('DashaoHuo-Dev.exe' if developer else 'DashaoHuo.exe')
    atomic(dest, data)
    return dest, hashlib.sha256(data).hexdigest()


class Run:
    def __init__(self, args):
        self.args = args
        now = datetime.now().astimezone()
        self.folder = OUT / 'runs' / now.strftime('%Y%m%d-%H%M%S-%f')
        self.folder.mkdir(parents=True)
        self.start = time.monotonic()
        self.report = dict(schema=1, run=self.folder.name, date=now.isoformat(timespec='seconds'),
                           branch=git('branch', '--show-current') or 'HEAD', commit=git('rev-parse', '--short=12', 'HEAD'),
                           dirty=bool(git('status', '--porcelain', '--', 'rust-ui', 'testing', '.github/workflows/rust-build.yml')),
                           mode='CI' if args.ci else '本机', live=args.live_ai, stages=[], binaries={})
        self.bin = RUST / 'target' / TARGET / 'release'
        self.dev = None

    def command(self, args, *, timeout=1500, private=False):
        label = self.stage['id']
        print(f'  {Path(args[0]).name} ' + ' '.join(map(str, args[1:]))[:155], flush=True)
        # Windows GUI executables need an explicit wait, even when stdout is empty.
        try:
            result = subprocess.run(args, cwd=RUST, encoding='utf-8', errors='replace',
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=timeout)
        except subprocess.TimeoutExpired as exc:
            raise RuntimeError(f'{label} 超时（{timeout} 秒）') from exc
        if not private:
            with (self.folder / f'{label}.log').open('a', encoding='utf8') as log:
                log.write(result.stdout)
        if result.returncode and not private:
            print(result.stdout[-1600:], flush=True)
        return result

    def require(self, cmd, **options):
        p = self.command(cmd, **options)
        if p.returncode:
            raise RuntimeError(f'{Path(cmd[0]).name} 退出码 {p.returncode}，查看本次 {self.stage["id"]}.log')
        return p.stdout

    def record(self, key, name, operation, skip=None):
        print(f'[{key}] {name}', flush=True)
        self.stage = dict(id=key, name=name, status='failed', checks=[], metrics={}, note='')
        self.report['stages'].append(self.stage)
        begin = time.monotonic()
        if skip:
            self.stage.update(status='skipped', note=skip)
        else:
            try:
                operation()
                if all(c['passed'] for c in self.stage['checks']):
                    self.stage['status'] = 'passed'
            except Exception as exc:
                if key in ('review','trace','collect'):
                    self.stage.update(metrics={}, note='本地快照无效或不匹配，请检查导出范围、文件格式与版本。')
                else:
                    self.stage['note'] = str(exc) if key != 'live' else '在线评测未完成。请检查本机配置、服务状态及预算。'
                print('  ' + self.stage['note'], flush=True)
        self.stage['seconds'] = round(time.monotonic() - begin, 2)
        print(f"  {self.stage['status']} · {self.stage['seconds']} s", flush=True)
        return self.stage['status'] == 'passed'

    def selftest(self):
        self.require([sys.executable, '-X', 'utf8', HERE / 'test_runner.py'], timeout=30)
        self.stage['note'] = '检查报告格式、失败处理和基线选择。'

    def developer(self):
        meta = json.loads(self.require(['cargo', 'metadata', '--format-version', '1', '--no-deps', '--locked']))
        self.bin = Path(meta['target_directory']) / TARGET / 'release'
        developer = [*FLAGS, '--features', 'automation', '--example', 'gpui_qa']
        self.require(['cargo', 'clippy', *developer, '--', '-D', 'warnings'])
        self.require(['cargo', 'test', *developer, 'recognition::trace::tests'])
        self.require(['cargo', 'build', *developer])
        self.dev, digest = install_binary(self.bin / 'examples' / 'gpui_qa.exe', 'Developer', True)
        self.report['binaries']['Developer'] = digest
        self.stage['note'] = '已检查开发版自动化入口标记。'

    def official(self):
        p = self.command(['pwsh', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', 'check.ps1'], timeout=2400)
        counts = re.findall(r'test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored', p.stdout)
        self.stage['tests'] = dict(zip(('passed', 'failed', 'ignored'), [sum(int(c[i]) for c in counts) for i in range(3)]))
        if p.returncode or not self.stage['tests']['passed'] or 'CHECK PASS' not in p.stdout:
            failures = re.findall(r'^test (\S+) \.\.\. FAILED', p.stdout, flags=re.M)
            raise RuntimeError('常规检查失败，请查看 release.log。' + '、'.join(failures[:8]))
        _, digest = install_binary(self.bin / 'dashao-huo.exe', 'Release', False)
        self.report['binaries']['Release'] = digest
        self.stage['note'] = '格式、静态检查、单元测试、构建通过；正式版未检出自动化入口标记。'

    def visual(self):
        image = self.folder / 'sample.png'
        text = self.require(['pwsh','-NoProfile','-ExecutionPolicy','Bypass','-File', HERE / 'capture.ps1',
                             '-Exe', OUT / 'Release' / 'DashaoHuo.exe', '-Output', image], timeout=50)
        if not image.read_bytes().startswith(b'\x89PNG\r\n\x1a\n'):
            raise ValueError('样本窗口截图格式异常')
        self.stage['metrics']['window_ms'] = int(text.strip().splitlines()[-1])
        self.stage['note'] = '正式版样本窗口已捕获，排版仍需人工验收。'
        self.report['screenshot'] = True

    def scenario(self, kind):
        output = None
        if kind == 'ui':
            output = self.folder / 'ui.json'
            args = [self.dev, MARKER.decode(), output]
        else:
            example = 'disk_qa' if kind == 'disk' else 'ai_qa'
            if kind != 'live':
                self.require(['cargo', 'build', *FLAGS, '--example', example])
            args = [self.bin / 'examples' / (example + '.exe')]
            if kind == 'live':
                args.append('--live')
        p = self.command(args, timeout=300 if kind == 'live' else 120, private=kind=='live')
        if output and not output.is_file():
            raise RuntimeError(f'开发版未生成交互结果，退出码 {p.returncode}。请检查当前桌面和 ui.log。')
        lines = (output.read_text(encoding='utf8') if output else p.stdout).strip()
        if not lines:
            raise RuntimeError(f'未返回数据，退出码 {p.returncode}')
        checks, metrics = decode(json.loads(lines if output else lines.splitlines()[-1]), kind)
        self.stage.update(checks=checks, metrics=metrics)
        if p.returncode:
            raise RuntimeError(f'场景退出码 {p.returncode}，请检查下方失败详情。')

    def collect(self):
        # Under the same run lock as the build. Never trust or run files in a snapshot.
        name = self.args.collect
        if (OUT/name).exists():
            raise ValueError('snapshot exists')
        self.require([sys.executable, '-X', 'utf8', HERE/'reference.py', name, self.args.drive],
                     timeout=3600, private=True)
        self.require(['cargo', 'run', '--offline', *FLAGS, '--example', 'review_export', '--', name],
                     timeout=3600, private=True)
        self.stage['note'] = '本轮已先采集独立证据，再导出首页与抽查子页。'

    def reviews(self):
        ci = self.args.ci or os.getenv('CI')
        folder = self.args.review or OUT/'real-review'
        product = getattr(self.args, 'product', None) or folder/'app.jsonl'
        fresh = bool(getattr(self.args, 'collect', None))
        skip = 'CI 不读取本机快照' if ci else None
        if not skip and fresh and not self.record('collect', '实盘 · 本轮采集', self.collect):
            self.stage['note'] = '采集失败。请使用未占用的快照名、本机固定盘并检查离线工具链。'
            skip = '本轮采集失败，未使用历史数据替代。'
        if not skip and not (product.is_file() and (folder/'inventory.jsonl').is_file() and (folder/'reference.json').is_file()):
            skip = '缺少扫描导出或独立证据快照。用 -Review 指定快照目录，或 -Collect 新名称 -Drive X 显式采集。'
        def replay():
            self.answers = review.compare(folder, self.stage, product, fresh=fresh)
        ok = self.record('review', '实盘 · 本轮采集复核' if fresh else '实盘 · 历史快照复核', replay, skip)
        cohort = self.stage.get('cohort')
        path = None
        if ok:
            path = self.args.trace or max((OUT/'Developer/traces').glob('*.json'), default=None)
            if not path or not path.is_file():
                skip = '没有开发版真实识别追踪。请用 -Trace 指定开发版识别后生成的 JSON；合成回放不计分。'
        self.record('trace', '真实 AI · 独立证据复核',
                    lambda: review.trace(path, self.stage, self.answers, cohort),
                    skip or (None if ok else '独立证据不可用'))

    def run(self):
        # The automation example never writes the main binary's release path.
        self.record('platform', '平台 · 报告自检', self.selftest)
        dev = self.record('dev', '开发版 · 接口隔离', self.developer)
        release = self.record('release', '正式版 · 构建与回归', self.official)
        self.record('disk', '模拟磁盘 · 清理安全与性能', lambda: self.scenario('disk'))
        ai = self.record('ai', '用途识别 · 离线评测', lambda: self.scenario('ai'))
        self.reviews()
        self.record('ui', 'GPUI · 界面交互', lambda: self.scenario('ui'),
                    '开发版构建失败，未运行' if not dev else None)
        self.record('visual', '正式版 · 样本窗口截图', self.visual,
                    '可在交互桌面使用 -Visual 采集' if not self.args.visual else ('正式版构建失败' if not release else None))
        self.record('live', '用途识别 · 在线评测', lambda: self.scenario('live'),
                    '默认离线，未调用付费服务' if not self.args.live_ai else ('离线评测未通过' if not ai else None))
        self.report['seconds'] = round(time.monotonic() - self.start, 2)
        self.report['passed'] = not any(s['status']=='failed' for s in self.report['stages'])
        publish(self.report, self.folder, OUT, self.args.baseline)
        page = self.folder / 'index.html'
        print('报告：', page, flush=True)
        if self.args.open and not (self.args.ci or os.getenv('CI')):
            try:
                os.startfile(page)
            except OSError as exc:
                print(f'无法自动打开本次报告：{exc}', file=sys.stderr)
        return 0 if self.report['passed'] else 1


def main():
    parser = argparse.ArgumentParser(description='大扫货 Test Center')
    parser.add_argument('--ci', action='store_true')
    parser.add_argument('--visual', action='store_true')
    parser.add_argument('--open', action='store_true')
    parser.add_argument('--live-ai', action='store_true')
    parser.add_argument('--baseline', type=Path)
    parser.add_argument('--review', type=Path)
    parser.add_argument('--product', type=Path)
    parser.add_argument('--collect')
    parser.add_argument('--drive')
    parser.add_argument('--trace', type=Path)
    opts = parser.parse_args()
    if opts.collect is not None or opts.drive is not None:
        if opts.ci or os.getenv('CI') or opts.review or opts.product or opts.live_ai:
            parser.error('实盘采集仅用于本机，不能与已有快照或在线评测合用')
        if not re.fullmatch('[a-zA-Z0-9_-]{1,48}', opts.collect or '') or not re.fullmatch('[a-zA-Z]', opts.drive or ''):
            parser.error('请同时指定 -Collect 新快照名 -Drive 单个盘符（如 X）')
        opts.review = OUT/opts.collect
        if opts.review.exists():
            parser.error('快照目录已存在，请使用新名称；已有数据请用 -Review 回放')
    if (opts.live_ai or opts.visual) and (opts.ci or os.getenv('CI')):
        parser.error('CI 禁止在线评测和桌面截图')
    if sys.platform != 'win32':
        parser.error('请在 Windows 上运行')
    import msvcrt
    OUT.mkdir(parents=True, exist_ok=True)
    with (OUT / 'run.lock').open('a+b') as lock:
        try:
            msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
        except OSError:
            parser.error('同一工作区已有测试运行，请等待完成')
        return Run(opts).run()


if __name__ == '__main__':
    sys.exit(main())
