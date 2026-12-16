"""Report contract, baseline and error path checks (no build, disk scan or network)."""
from copy import deepcopy
import json
from pathlib import Path
import re
import tempfile
import unittest

from dashboard import failure, publish, refresh
from run import REQUIRED, decode
import review
from run import Run
from types import SimpleNamespace
from unittest.mock import patch


class Replay(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.paths = [f'X:/private-fixture/{i}' for i in range(7)]
        self.ids = [review.key(p) for p in self.paths]
        refs = [dict(id=k, up=[], size=4, cache='pip 下载缓存', kind='pip 下载缓存') for k in self.ids]
        refs[1]['up'] = [self.ids[0]]
        refs[3]['errors'] = 1
        self.write('reference.json',dict(items=refs))
        self.lines('inventory.jsonl', refs)
        rows = [dict(path=p, bytes=4, complete=True, visible=True, advice='clean', scope='root', source='local',purpose='pip 下载缓存 private-fixture') for p in self.paths]
        rows[2].update(scope='subdir',source='legacy_ai')
        rows[4]['keep'] = True
        rows[5]['bytes'] = 5
        rows[6]['visible'] = False
        self.lines('app.jsonl',rows[:1]+rows[2:])

    def write(self,name,data):
        (self.folder/name).write_text(json.dumps(data), encoding='utf8')

    def lines(self,name,rows):
        (self.folder/name).write_text('\n'.join(map(json.dumps,rows)), encoding='utf8')

    def replay(self):
        run = Run.__new__(Run)
        run.args = SimpleNamespace(ci=False, review=self.folder,trace=self.folder/'trace.json')
        run.report = {'stages':[]}
        with patch.dict('os.environ',{'CI':''}):
            run.reviews()
        self.assertNotIn('private-fixture',json.dumps(run.report))
        self.assertNotIn(self.ids[0],json.dumps(run.report))
        return run.report['stages']

    def test_distinct_scopes_and_trace_sources(self):
        words = [['pip','缓存'], ['缓存'], ['steam'], ['pip'], ['pip','缓存']]
        self.write('trace.json',{'schema':'dev-recognition-v1','failed':0,'rows':{
            self.ids[j]:dict(words=w,cached=j==4) for j,w in enumerate(words)}})
        disk,ai = self.replay()
        for k,v in dict(direct=1,parent=1,subpage=1,excluded=1,incomparable=2,missing=1,eligible=4,legacy_ai_correct=1).items():
            self.assertEqual(disk['metrics'][k],v)
        for k,v in dict(fresh_scored=3,fresh_correct=1,fresh_wrong=1,fresh_broad=1,fresh_unknown=1,reused_correct=1).items():
            self.assertEqual(ai['metrics'][k],v)

    def test_missing_corrupt_unrelated(self):
        self.assertEqual(self.replay()[1]['status'],'skipped')
        self.write('trace.json',{'schema':'dev-recognition-v1','failed':0,'rows':{'0'*32:dict(words=['pip'],cached=False)}})
        self.assertNotIn('fresh_pct', self.replay()[1]['metrics'])
        self.write('trace.json',{'schema':'private-fixture'})
        self.assertEqual(self.replay()[1]['status'],'failed')
        self.lines('app.jsonl',[dict(id='0'*32,up=[],scope='root',bytes=1,complete=True,visible=True,advice='clean')])
        self.assertEqual(self.replay()[0]['status'],'failed')
        (self.folder/'app.jsonl').unlink()
        self.assertEqual([s['status'] for s in self.replay()],['skipped','skipped'])

    def test_collect_requires_local_opt_in_and_never_substitutes_old_results(self):
        run = Run.__new__(Run)
        run.args = SimpleNamespace(ci=True, review=self.folder, collect='demo', trace=None)
        run.report = {'stages': []}
        with patch.object(run, 'collect', side_effect=ValueError('private-fixture')) as collect:
            run.reviews()
            collect.assert_not_called()
            self.assertEqual([s['status'] for s in run.report['stages']], ['skipped', 'skipped'])
            run.args.ci = False
            run.report['stages'].clear()
            with patch.dict('os.environ', {'CI': ''}):
                run.reviews()
            collect.assert_called_once()
            self.assertEqual([s['status'] for s in run.report['stages']], ['failed', 'skipped', 'skipped'])
            self.assertNotIn('private-fixture', json.dumps(run.report))

    def test_replay_deduplicates_results_and_requires_same_evidence(self):
        product = self.folder/'another.jsonl'
        product.write_bytes((self.folder/'app.jsonl').read_bytes() + b'\n')
        for n in range(4):
            stage = dict(id='review', metrics={}, checks=[], status='passed')
            if n == 3:
                (self.folder/'inventory.jsonl').write_bytes((self.folder/'inventory.jsonl').read_bytes() + b'\n')
            review.compare(self.folder, stage, product if n == 2 else None, fresh=n == 0)
            self.assertEqual(stage['origin'], 'collected' if n == 0 else 'replay')
            report = dict(schema=1, run=str(n), mode='本机', live=False, passed=True, stages=[stage])
            folder = self.folder/'runs'/str(n)
            folder.mkdir(parents=True)
            publish(report, folder, self.folder)
            self.assertEqual(bool(stage['prior']), n == 2)

    def test_overlapping_product_names_are_not_contradictions(self):
        expected = review.answer({'mark':'JS 项目或包'})
        self.assertEqual(review.grade({'java','javascript','项目'}, expected), 'correct')
        self.assertEqual(review.grade({'vscode','缓存'}, review.answer({'cache':'VS Code 图形缓存'})), 'correct')


class Contracts(unittest.TestCase):
    def setUp(self):
        self.check = dict(id='disk.test', name='测试', passed=True, detail='样本')
        self.example = dict(checks=[self.check], metrics={'fixture_files':20, 'scan_median_ms':1.2})

    def test_missing_and_corrupt_results_fail_closed(self):
        for checks in ([], [self.check, self.check], [dict(self.check, passed='false')]):
            with self.assertRaises(ValueError):
                decode(dict(self.example, checks=checks))
        for bad in (None, float('inf'), float('nan'), True):
            with self.assertRaises(ValueError):
                decode(dict(self.example, metrics={'score':bad}))

    def test_missing_required_scenario_fails_even_when_remaining_checks_pass(self):
        for kind, missing in [('ui', 'ui.facets'), ('disk', 'safety.survivor'), ('ai', 'ai.guard')]:
            rows = [dict(self.check, id=key) for key in REQUIRED[kind] if key != missing]
            checks, _ = decode(dict(self.example, checks=rows), kind)
            self.assertEqual([c['id'] for c in checks if not c['passed']], [missing])

    def test_failure_priorities_and_reproduction(self):
        for key in ('safety.survivor', 'ui.protection', 'ui.initial', 'ui.preview', 'ai.guard'):
            item = failure(key.split('.')[0], key)
            self.assertTrue(item['severity'].startswith('P0'))
            self.assertIn(key, item['reproduce'])
            self.assertNotIn('-LiveAI', item['reproduce'])
        self.assertIn('-Visual', failure('visual', '')['reproduce'])
        self.assertIn('可能产生费用', failure('live', 'ai.outcomes')['reproduce'])

    def test_html_safety_and_matching_successful_baseline(self):
        with tempfile.TemporaryDirectory() as d:
            out = Path(d)
            def run(name, passed=True, mode='本机', files=20):
                folder = out / 'runs' / name
                folder.mkdir(parents=True)
                sample = deepcopy(self.example)
                sample['metrics']['fixture_files'] = files
                sample['checks'][0].update(passed=passed, detail='</script><script>unsafe()</script>')
                report = dict(schema=1,run=name,live=False,mode=mode,passed=passed,stages=[dict(id='disk',**sample)])
                publish(report, folder, out)
                self.assertNotIn('unsafe()</script>', (folder/'index.html').read_text('utf8'))
                return json.loads((out/'report.json').read_text('utf8'))
            self.assertIsNone(run('01')['baseline'])
            run('02',mode='CI')
            back = run('03',False)
            self.assertTrue(back['stages'][0]['checks'][0]['regression'])
            self.assertIn('disk.test', back['stages'][0]['checks'][0]['reproduce'])
            self.assertEqual(back['baseline'], '01')
            self.assertEqual(back['stages'][0]['prior']['scan_median_ms'], 1.2)
            shifted = run('04', files=40)
            self.assertEqual(shifted['baseline'], '01')
            self.assertEqual(shifted['stages'][0]['prior'], {})

    def test_refresh_keeps_failed_runs_without_rewriting_archives(self):
        with tempfile.TemporaryDirectory() as d:
            out = Path(d)
            with self.assertRaises(ValueError):
                refresh(out)
            for n in range(26):
                folder = out / 'runs' / f'{n:02}'
                folder.mkdir(parents=True)
                stage = dict(id='disk', status='failed', checks=[dict(self.check, passed=False,
                             detail='</script><script>unsafe()</script>')])
                report = dict(schema=1, mode='CI' if n == 20 else '本机', live=n == 21,
                              run=folder.name, passed=False, screenshot=True, stages=[stage],
                              history=[{'run': 'nested'}], baseline='saved-baseline')
                if n == 24:
                    stage['checks'] = [None]
                (folder/'report.json').write_text('{' if n == 25 else json.dumps(report), encoding='utf8')
            (out/'report.json').write_text('unchanged', encoding='utf8')
            original = {p: p.read_bytes() for p in out.rglob('report.json')}
            self.assertEqual(refresh(out), '23')
            self.assertEqual({p: p.read_bytes() for p in out.rglob('report.json')}, original)
            self.assertFalse(list((out/'runs').glob('*/index.html')))
            html = (out/'index.html').read_text(encoding='utf8')
            self.assertNotIn('unsafe()</script>', html)
            data = json.loads(re.search(r'<script [^>]*application/json[^>]*>(.*?)</script>', html, re.S)[1])
            self.assertEqual(data['baseline'], 'saved-baseline')
            self.assertFalse(data['screenshot'])
            history = data['history']
            self.assertEqual([r['run'] for r in history], [f'{n:02}' for n in range(2, 20)] + ['22', '23'])
            self.assertTrue(all('history' not in r and 'screenshot' not in r and not r['passed'] for r in history))
            self.assertIn('disk.test', history[0]['stages'][0]['checks'][0]['repro'])


if __name__ == '__main__':
    unittest.main()
