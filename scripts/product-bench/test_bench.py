import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import bench as b


class BenchTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name).resolve()
        self.run_dir = self.tmp / 'trial'
        self.profile = self.tmp / 'profile'
        self.profile.mkdir()
        src = self.tmp / 'src'
        src.mkdir()
        (src / 'file').write_text('original')
        b.init(self.run_dir, src, 'match', 10)
        self.plan = b.read(self.run_dir / 'plan.json')

    def cli(self, *args):
        return subprocess.run([sys.executable, '-B', b.__file__, 'start', self.run_dir, 'artifacts', *args],
                              capture_output=True, text=True)

    def fake(self, script):
        binary = self.tmp / 'fake'
        binary.write_text(f'#!{sys.executable}\n' + script)
        binary.chmod(0o700)
        return binary

    @unittest.skipUnless(os.name == 'posix', 'POSIX live runner')
    def test_opt_in_adapters_on_identical_copies(self):
        client = self.fake('''import sys, os, json, pathlib
args = sys.argv[1:]
assert args[args.index('--model') + 1] == 'match'
assert 'HIVE_CONVERSATION' not in os.environ and 'HIVE_HOME' not in os.environ
p = pathlib.Path('file')
assert p.read_text() == 'original'
p.write_text('modified')
if args[0] == 'harness':
    assert args[:3] == ['harness', 'run', '-C'] and args[3] == os.getcwd()
    assert not set(args) & {'--bare', '--read-only', '--no-subagents'}
    request = pathlib.Path(args[args.index('--task-file')+1]).read_text()
    trace = pathlib.Path(args[args.index('--steps-file')+1])
    with trace.open('w') as f:
        for phase in ['plan', 'delivery']:
            print(json.dumps(dict(event='step', kind='note', content=f'Product review ({phase}): test')), file=f)
        print(json.dumps(dict(event='finish')), file=f)
    print(json.dumps({'exit_status':'submitted', 'usage':{'cost':1.25}}))
else:
    assert len(args) == 4 and args[2] == '-p'
    request = args[3]
    print('done')
pathlib.Path('received').write_text(request)
''')
        flags = ['--binary', client, '--profile', self.profile]
        self.assertNotEqual(self.cli('baseline', *flags).returncode, 0)
        prompts = set()
        for arm in b.ARMS:
            p = self.cli(arm, '--live', *flags)
            self.assertEqual(p.returncode, 0, p.stderr)
            row = self.run_dir / 'artifacts' / arm
            prompts.add((row / 'work/received').read_text())
            r = b.read(row / 'record.json')
            self.assertEqual(r['status'], 'submitted')
            self.assertEqual(r.get('review_calls'), None if arm == 'copilot' else ['plan', 'delivery'])
            self.assertEqual(r['cost'], None if arm == 'copilot' else 1.25)
        self.assertEqual(prompts, {b.CASES[0]['request'] + b.BOUNDARY})
        self.assertNotIn(b.CASES[0]['check'], next(iter(prompts)))
        self.assertNotIn('plan.journey', next(iter(prompts)))
        self.assertEqual((self.run_dir / 'source/file').read_text(), 'original')
        self.assertNotEqual(self.cli('baseline').returncode, 0)

    @unittest.skipUnless(os.name == 'posix', 'POSIX live runner')
    def test_hive_limit_even_on_zero_exit_and_timeout(self):
        for arm, script, expected in [('candidate', '''print('{"exit_status":"step_limit"}')''', 'failed'),
                                      ('baseline', 'print("bad json")', 'failed'),
                                      ('copilot', 'import time; time.sleep(5)', 'timeout')]:
            p = b.start(self.run_dir, dict(self.plan, seconds=1), 'caption', arm, self.fake(script), self.profile)
            self.assertEqual(b.read(p / 'record.json')['status'], expected)

    def test_review_calls_need_a_complete_trace(self):
        path = self.tmp / 'steps.jsonl'
        self.assertIsNone(b.review_calls(path))
        path.write_text('{"event":"begin"}\n')
        self.assertIsNone(b.review_calls(path))
        path.write_text('{"event":"step","kind":"note","depth":1,"content":"Product review (plan): test"}\n'
                        '{"event":"finish"}\n')
        self.assertEqual(b.review_calls(path), [])

    def test_source_tamper(self):
        (self.run_dir / 'source/file').write_text('changed')
        with self.assertRaisesRegex(ValueError, 'source changed'):
            b.start(self.run_dir, self.plan, 'artifacts', 'baseline')

    def test_blind_then_reveal_with_failure_and_mismatch(self):
        root = self.run_dir
        blind = root / 'blind'
        with self.assertRaises(FileNotFoundError):
            b.pack(root, self.plan)
        self.assertFalse(blind.exists())
        for j in self.plan['jobs']:
            p = b.start(root, self.plan, j['case'], j['arm'])
            status = 'failed' if j['arm'] == 'baseline' and j['case'] == 'caption' else 'submitted'
            b.write(p / 'record.json', dict(b.read(p / 'record.json'), status=status, seconds=5, build='private',
                                           model='model-hidden-111' if j['arm'] == 'copilot' else 'match',
                                           interventions=0, corrections=0))
            (p / 'stdout').write_text('private')
            (p / 'proof/evidence.txt').write_text('observed')
        b.pack(root, self.plan)
        for p in blind.rglob('*'):
            if p.is_file():
                self.assertNotIn('private', p.read_text())
                self.assertNotIn('model-hidden-111', p.read_text())
        with self.assertRaises(ValueError):
            b.reveal(root, self.plan)
        grade = dict(dict.fromkeys(b.AXES, 4), first_accepted=True, reason='proof/evidence.txt')
        for g in blind.glob('*/*/grade.json'):
            b.write(g, grade)
        result = b.reveal(root, self.plan)
        self.assertFalse(result['matched_model'])
        self.assertEqual(result['summary']['all']['baseline']['score'], 90)
        self.assertEqual(result['summary']['all']['candidate']['first_accepted'], 1)
        self.assertEqual(result['summary']['control']['baseline']['failed'], 1)
        self.assertIsNone(result['summary']['all']['candidate']['mean_cost'])
        (g.parent / 'proof/evidence.txt').write_text('replaced')
        with self.assertRaisesRegex(ValueError, 'changed record or proof'):
            b.reveal(root, self.plan)

    def test_grades_strict(self):
        grade = dict(dict.fromkeys(b.AXES, 4), first_accepted=True, reason='test')
        for override in [dict(proof=True), dict(design=5), dict(first_accepted=1), dict(reason='')]:
            with self.assertRaises(ValueError):
                b.judge(dict(corrections=0, interventions=0), dict(grade, **override))
        with self.assertRaises(ValueError):
            b.judge(dict(corrections=1, interventions=0), grade)

    def test_demo(self):
        result = b.demo(self.tmp / 'fixture')
        self.assertTrue(result['demo'])
        self.assertEqual(len(result['rows']), 30)
        self.assertEqual(result['summary']['product']['candidate']['score'], 50)


if __name__ == '__main__':
    unittest.main()
