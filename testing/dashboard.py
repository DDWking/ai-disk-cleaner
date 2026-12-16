"""Generate a self-contained report; model output and paths are always data, never HTML."""
import base64
import json
import math
from pathlib import Path


HISTORY_LIMIT = 20


def failure(stage, check_id):
    safety = check_id.startswith('safety.') or check_id in {
        'ui.initial', 'ui.protection', 'ui.select', 'ui.preview', 'ui.dismiss', 'ai.guard'
    }
    severity = 'P0 · 清理安全' if safety else ('P2 · 截图' if stage == 'visual' else 'P1 · 功能或构建')
    if stage == 'collect':
        reproduce = '请指定尚未使用的快照名和本机固定盘符，检查 Rust 离线环境后再采集。'
    elif stage in ('review', 'trace'):
        reproduce = '核对本地独立证据与扫描范围，使用 -Review 和 -Trace 指定相应输入后重跑。'
    elif stage == 'live':
        reproduce = '经授权后才可用 -LiveAI 复测，可能产生费用。'
    else:
        command = 'pwsh -NoProfile -File testing/run.ps1' + (' -Visual' if stage == 'visual' else '')
        reproduce = f'在仓库根目录运行 {command}，'
        reproduce += f'搜索 {check_id} 核对预期与实际。' if check_id else f'查看本次运行目录中的 {stage}.log。'
    return dict(severity=severity, reproduce=reproduce)


def read_report(path):
    """Ignore unreadable archives instead of breaking a new run or its baseline."""
    try:
        report = json.loads(path.read_text(encoding='utf-8-sig'))
        if (report['schema'] != 1 or type(report['live']) is not bool or type(report['passed']) is not bool
                or not all(isinstance(report[k], str) and report[k] for k in ('run', 'mode'))
                or not all(isinstance(report.get(k, ''), str) for k in ('date', 'branch', 'commit'))
                or not isinstance(report['stages'], list) or not report['stages']):
            return None
        for stage in report['stages']:
            if (not isinstance(stage['id'], str) or not isinstance(stage.get('checks', []), list)
                    or stage.get('status') not in (None, 'passed', 'failed', 'skipped')):
                return None
            for check in stage.get('checks', []):
                if not isinstance(check['id'], str) or type(check['passed']) is not bool:
                    return None
            for key in ('metrics', 'prior', 'tests'):
                values = stage.get(key, {})
                if not isinstance(values, dict) or not all(type(v) in (int, float) and math.isfinite(v) for v in values.values()):
                    return None
        json.dumps(report, allow_nan=False)
        return report
    except (ValueError, KeyError, TypeError, OSError, OverflowError, RecursionError):
        return None


def matching(report, out, explicit=None):
    paths = [explicit] if explicit else sorted((out/'runs').glob('*/report.json'), reverse=True)
    for path in paths:
        old = read_report(path)
        if (old and old['schema'] == report['schema'] and old['mode'] == report['mode'] and
                old['live'] == report['live'] and old['run'] != report['run']):
            yield old


def previous(report, out, explicit):
    return next((old for old in matching(report, out, explicit) if old['passed']), None)


def snapshot(report):
    """Build a display-only copy, including failure guidance missing in early archives."""
    keys = ('run', 'date', 'mode', 'live', 'branch', 'commit', 'dirty', 'passed', 'seconds',
            'baseline', 'baseline_note', 'binaries')
    item = {key: report[key] for key in keys if key in report}
    item['stages'] = []
    for source in report['stages']:
        stage = dict(name=source['id'], note='', metrics={}, prior={}, seconds=None, checks=[])
        stage.update(source)
        stage['checks'] = [dict(check) for check in stage['checks']]
        failed = [c for c in stage['checks'] if not c['passed']]
        if not failed and stage.get('status') == 'failed':
            failed = [stage]
        for issue in failed:
            guidance = failure(stage['id'], '' if issue is stage else issue['id'])
            issue.setdefault('severity', guidance['severity'])
            issue.setdefault('reproduce', issue.get('repro') or guidance['reproduce'])
            issue.setdefault('repro', issue['reproduce'])
        item['stages'].append(stage)
    return item


def render(report, folder, out):
    recent = [snapshot(report)]
    seen = {report['run']}
    for old in matching(report, out):
        if old['run'] in seen:
            continue
        seen.add(old['run'])
        recent.append(snapshot(old))
        if len(recent) == HISTORY_LIMIT:
            break
    data = dict(report, **recent[0], history=recent[::-1])
    image = ''
    if report.get('screenshot'):
        try:
            png = base64.b64encode((folder/'sample.png').read_bytes()).decode('ascii')
            image = f'<details><summary>查看样本窗口 · 人工验收</summary><img width="100%" alt="样本窗口" src="data:image/png;base64,{png}"></details>'
        except OSError:
            data['screenshot'] = False
    template = Path(__file__).with_name('report.html').read_text(encoding='utf8')
    if template.count('<!--REPORT_DATA-->') != 1:
        raise ValueError('看板模板缺少唯一的数据插槽，未生成报告。')
    # A serialized report can contain attacker-controlled folder names.
    raw = json.dumps(data, allow_nan=False, separators=(',', ':')).replace('<', r'\u003c')
    return template.replace('<!--SAMPLE_IMAGE-->', image).replace('<!--REPORT_DATA-->', raw)


def write(path, text):
    temp = path.with_suffix(path.suffix + '.tmp')
    temp.write_text(text, encoding='utf8')
    temp.replace(path)


def refresh(out):
    """Refresh only the top-level HTML using the newest valid run, including failures."""
    for path in sorted((out/'runs').glob('*/report.json'), reverse=True):
        report = read_report(path)
        if report:
            write(out/'index.html', render(report, path.parent, out))
            return report['run']
    raise ValueError('未找到可用的运行归档，请先运行 testing/run.ps1。')


def publish(report, folder, out, baseline=None):
    old = previous(report, out, baseline)
    report['baseline'] = old['run'] if old else None
    report['baseline_note'] = '指定基线无效或运行模式不同' if baseline and not old else ''
    rows = {stage['id']: stage for stage in old['stages']} if old else {}
    for stage in report['stages']:
        before = rows.get(stage['id'], {})
        stage['prior'] = before.get('metrics', {})
        if stage['id'] in ('review','trace') and (not stage.get('cohort') or stage['cohort'] != before.get('cohort')
                or stage.get('sample') == before.get('sample')):
            stage['prior'] = {}
        if stage['id'] == 'disk' and any(stage['prior'].get(k) != stage['metrics'].get(k) for k in ('fixture_files','scan_runs')):
            stage['prior'] = {}
        known = {c['id'] for c in before.get('checks', []) if c['passed']}
        for item in stage['checks']:
            item['regression'] = not item['passed'] and item['id'] in known
            if not item['passed']:
                item.update(failure(stage['id'], item['id']))
        if stage.get('status') == 'failed' and all(c['passed'] for c in stage['checks']):
            stage.update(failure(stage['id'], ''))
    raw = json.dumps(report, ensure_ascii=False, allow_nan=False, indent=2)
    html = render(report, folder, out)
    for dest in (folder, out):
        write(dest/'report.json', raw)
        write(dest/'index.html', html)


if __name__ == '__main__':
    output = Path(__file__).resolve().parents[1] / 'dist' / 'test-center'
    try:
        latest = refresh(output)
    except (ValueError, OSError) as exc:
        raise SystemExit(str(exc)) from exc
    print(f'已刷新看板：{output / "index.html"}（{latest}）')
