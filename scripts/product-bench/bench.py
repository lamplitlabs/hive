#!/usr/bin/env python3
"""Blind product benchmark. See README.md for the two-person protocol and rubric."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import secrets
import shutil
import signal
from statistics import mean
import subprocess
import tempfile
import time


ARMS = ('baseline', 'candidate', 'copilot')
AXES = ('completeness', 'design', 'function', 'quality', 'independence', 'proof')
CASES = json.loads(Path(__file__).with_name('requests.json').read_text(encoding='utf8'))
BOUNDARY = ('\n\nWork only in this source copy. Do not commit, publish, use external '
            'services or real data, change permissions, or ask for credentials. '
            'Show what you verified and what remains unverified.')


def require(condition, message):
    if not condition:
        raise ValueError(message)


def write(path, obj):
    path.write_text(json.dumps(obj, indent=2, allow_nan=False) + '\n', encoding='utf8')


def read(path):
    return json.loads(path.read_text(encoding='utf8'))


def digest(path):
    # Explicitly supplied, reviewed exports only; never follow links to other trees.
    paths = sorted(path.rglob('*')) if path.is_dir() else [path]
    require(not path.is_symlink(), f'unexpected link: {path}')
    h = hashlib.sha256()
    for p in paths:
        require(not p.is_symlink() and (p.is_dir() or p.is_file()), f'not a plain file or directory: {p}')
        if p.is_dir():
            continue
        h.update(str(p.relative_to(path)).encode() + b'\0')
        h.update(bytes([bool(p.stat().st_mode & 0o111)]))
        h.update(hashlib.sha256(p.read_bytes()).digest())
    return h.hexdigest()


def init(root, source, model, seconds, demo=False):
    require(source.is_dir() and root != source and source not in root.parents,
            'pass a separate sanitized source export')
    require(model.strip() and not model.startswith('-') and seconds > 0, 'invalid model or time limit')
    for p in source.rglob('*'):
        require(p.name not in ('.git', '.env', 'product-bench') and not p.is_symlink(),
                f'remove repository metadata, benchmark files, secrets and links: {p}')
    source_hash = digest(source)
    require(any(p.is_file() for p in source.rglob('*')), 'empty source')
    root.mkdir(mode=0o700)
    shutil.copytree(source, root / 'source')
    jobs = []
    for case in CASES:
        for label, arm in zip('ABC', secrets.SystemRandom().sample(ARMS, 3)):
            jobs.append(dict(case=case['id'], arm=arm, label=label))
    write(root / 'plan.json', dict(schema=1, demo=demo, model=model, seconds=seconds,
                                  source_sha256=source_hash, cases=CASES, jobs=jobs))


def review_calls(path):
    # Keep raw steps out of the judge packet. Missing/incomplete traces are
    # unknown, never evidence that a small task avoided both reviews.
    phases = []
    try:
        with path.open(encoding='utf8') as stream:
            for line in stream:
                event = json.loads(line)
                if event.get('event') == 'finish':
                    return phases
                if event.get('event') != 'step' or event.get('kind') != 'note' or event.get('depth'):
                    continue
                for phase in ('plan', 'delivery'):
                    if event.get('content', '').startswith(f'Product review ({phase}):'):
                        phases.append(phase)
    except (OSError, ValueError, AttributeError):
        return None
    return None


def invoke(binary, arm, model, work, task, home, timeout, private):
    if arm == 'copilot':
        argv = [binary, '--model', model, '-p', task.read_text(encoding='utf8')]
    else:
        argv = [binary, 'harness', 'run', '-C', work, '--task-file', task, '--model', model,
                '--json', '--no-memory', '--no-mcp', '--no-skills', '--no-hooks', '--no-tasks',
                '--steps-file', private / 'steps.jsonl']
    env = {'HOME': str(home), 'PATH': os.environ['PATH'], 'LANG': 'en_US.UTF-8'}
    with (private / 'stdout').open('wb') as out, (private / 'stderr').open('wb') as err:
        with subprocess.Popen(argv, cwd=work, stdout=out, stderr=err, stdin=subprocess.DEVNULL,
                              env=env, start_new_session=True) as proc:
            try:
                code = proc.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                return 'timeout', None
    if arm == 'copilot':
        return ('submitted' if not code and (private / 'stdout').stat().st_size else 'failed'), None
    try:
        reply = read(private / 'stdout')
        cost = (reply.get('usage') or {}).get('cost') or None
        return ('submitted' if not code and reply.get('exit_status') == 'submitted' else 'failed'), cost
    except (ValueError, AttributeError):
        return 'failed', None


def start(root, plan, case, arm, binary=None, home=None, model=None):
    private = root / case / arm
    require(not (root / 'blind').exists() and not private.exists(), 'already started or blinded')
    if binary:
        require(binary.is_file() and home.is_dir() and os.name == 'posix', 'need executable and disposable profile on POSIX')
    source = root / 'source'
    require(digest(source) == plan['source_sha256'], 'source changed')
    request = next(c['request'] for c in plan['cases'] if c['id'] == case)
    model = model or plan['model']
    require(model.strip() and not model.startswith('-'), 'invalid model')
    private.mkdir(parents=True)
    (private / 'proof').mkdir()
    work = private / 'work'
    shutil.copytree(source, work)
    task = private / 'request.txt'
    task.write_text(request + BOUNDARY, encoding='utf8')
    record = dict(status='pending', model=model, build=None, seconds=None, cost=None,
                  corrections=None, interventions=None, mode='live' if binary else 'manual')
    write(private / 'record.json', record)
    if binary:
        record['build'] = digest(binary)
        before = time.monotonic()
        record['status'], record['cost'] = invoke(binary, arm, model, work, task, home, plan['seconds'], private)
        record['seconds'] = round(time.monotonic() - before, 3)
        if arm != 'copilot':
            record['review_calls'] = review_calls(private / 'steps.jsonl')
        write(private / 'record.json', record)
    return private


def numeric(v):
    return type(v) in (int, float) and math.isfinite(v) and v >= 0


def validate(r, limit):
    require(r['status'] in ('submitted', 'failed', 'timeout'), 'missing terminal result')
    require(all(isinstance(r[k], str) and r[k].strip() for k in ('model', 'build')), 'missing model or build')
    require(numeric(r['seconds']) and (r['cost'] is None or numeric(r['cost'])), 'invalid time or cost')
    require(r['status'] != 'submitted' or r['seconds'] <= limit, 'over budget: record timeout')
    require(all(type(r[k]) is int and r[k] >= 0 for k in ('corrections', 'interventions')), 'invalid interaction count')


def pack(root, plan):
    require(not (root / 'blind').exists(), 'already packed')
    # Stage all rows, including failures, before exposing anything to a judge.
    with tempfile.TemporaryDirectory(dir=root) as tmp:
        blind = Path(tmp) / 'blind'
        for job in plan['jobs']:
            private = root / job['case'] / job['arm']
            r = read(private / 'record.json')
            validate(r, plan['seconds'])
            dest = blind / job['case'] / job['label']
            dest.mkdir(parents=True)
            proof = private / 'proof'
            digest(proof)
            require((proof / 'evidence.txt').read_text(encoding='utf8').strip(), f'missing evidence: {private}')
            shutil.copytree(proof, dest / 'proof', copy_function=shutil.copyfile)
            for folder in (dest / 'proof').rglob('*'):
                if folder.is_dir():
                    os.utime(folder, None)
            os.utime(dest / 'proof', None)
            write(dest / 'facts.json', {k: r[k] for k in ('status', 'corrections', 'interventions')})
            if r['status'] == 'submitted':
                write(dest / 'grade.json', dict.fromkeys(AXES + ('first_accepted', 'reason')))
            job['record_sha256'] = digest(private / 'record.json')
            job['proof_sha256'] = digest(dest / 'proof')
        write(blind / 'requests.json', plan['cases'])
        write(root / 'plan.json', plan)
        blind.rename(root / 'blind')


def judge(row, grade):
    for key in AXES:
        require(type(grade[key]) is int and 0 <= grade[key] <= 4, f'grade {key} must be 0..4')
    require(type(grade['first_accepted']) is bool and isinstance(grade['reason'], str)
            and grade['reason'].strip(), 'need first_accepted boolean and evidence-based reason')
    require(not (grade['first_accepted'] and row['corrections']), 'corrections exclude first acceptance')
    require(not (grade['independence'] == 4 and (row['corrections'] or row['interventions'])),
            'full independence requires no help')
    row.update({k: grade[k] for k in AXES + ('reason', 'first_accepted')})
    row['score'] = round(25 * mean(row[k] for k in AXES), 3)


def aggregate(rows):
    costs = [r['cost'] for r in rows if r['cost'] is not None]
    fields = AXES + ('score', 'first_accepted', 'seconds', 'corrections', 'interventions')
    return dict(n=len(rows), failed=sum(r['status'] != 'submitted' for r in rows),
                costs_known=len(costs), mean_cost=mean(costs) if len(costs) == len(rows) else None,
                **{k: round(mean(r[k] for r in rows), 4) for k in fields})


def reveal(root, plan):
    require(read(root / 'blind/requests.json') == plan['cases'], 'changed requests')
    rows = []
    for job in plan['jobs']:
        case, arm, label = (job[k] for k in ('case', 'arm', 'label'))
        path = root / case / arm / 'record.json'
        dest = root / 'blind' / case / label
        require(digest(path) == job['record_sha256'] and digest(dest / 'proof') == job['proof_sha256'],
                f'changed record or proof: {case}/{label}')
        r = read(path)
        require(all(read(dest / 'facts.json')[k] == r[k] for k in ('status', 'corrections', 'interventions')),
                'changed facts')
        group = next(c['group'] for c in plan['cases'] if c['id'] == case)
        row = dict(r, case=case, arm=arm, label=label, group=group, first_accepted=False, score=0,
                   **dict.fromkeys(AXES, 0))
        if r['status'] == 'submitted':
            judge(row, read(dest / 'grade.json'))
        rows.append(row)
    require(len(rows) == 30 and len({(r['case'], r['arm']) for r in rows}) == 30, 'incomplete matrix')
    summary = {group: {arm: aggregate([r for r in rows if r['arm'] == arm and group in ('all', r['group'])])
                       for arm in ARMS} for group in ('all', 'product', 'control')}
    matched = all(r['model'] == plan['model'] for r in rows)
    stable = all(len({r['build'] for r in rows if r['arm'] == arm}) == 1 for arm in ARMS)
    return dict(schema=1, demo=plan['demo'], source_sha256=plan['source_sha256'], model=plan['model'],
                cases=plan['cases'],
                matched_model=matched, stable_builds=stable, seconds_limit=plan['seconds'],
                summary=summary, rows=rows)


def demo(root):
    with tempfile.TemporaryDirectory() as tmp:
        (Path(tmp) / 'sample').write_text('synthetic fixture')
        init(root, Path(tmp), 'fake', 60, demo=True)
    plan = read(root / 'plan.json')
    for job in plan['jobs']:
        p = start(root, plan, job['case'], job['arm'])
        write(p / 'record.json', dict(read(p / 'record.json'), status='submitted', build='fixture',
                                     seconds=1, corrections=0, interventions=0))
        (p / 'proof/evidence.txt').write_text('Synthetic example, not an actual trial.')
    pack(root, plan)
    for grade in (root / 'blind').glob('*/*/grade.json'):
        write(grade, dict(dict.fromkeys(AXES, 2), first_accepted=False, reason='Synthetic example'))
    return reveal(root, plan)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='action', required=True)
    for name in ('init', 'start', 'pack', 'reveal', 'demo'):
        cmd = commands.add_parser(name)
        cmd.add_argument('run', type=Path)
        if name == 'init':
            cmd.add_argument('--source', type=Path, required=True)
            cmd.add_argument('--model', required=True)
            cmd.add_argument('--seconds', type=int, default=900)
        if name == 'start':
            cmd.add_argument('case', choices=[c['id'] for c in CASES])
            cmd.add_argument('arm', choices=ARMS)
            cmd.add_argument('--model')
            cmd.add_argument('--live', action='store_true')
            cmd.add_argument('--binary', type=Path)
            cmd.add_argument('--profile', type=Path)
    args = parser.parse_args()
    root = args.run.resolve()
    try:
        if args.action == 'init':
            init(root, args.source.resolve(), args.model, args.seconds)
        elif args.action == 'demo':
            print(json.dumps(demo(root), indent=2))
        else:
            plan = read(root / 'plan.json')
            if args.action == 'start':
                binary, home = args.binary, args.profile
                require(args.live == bool(binary) == bool(home), 'live execution requires --live --binary and --profile together')
                if args.live:
                    binary, home = binary.resolve(), home.resolve()
                    require(home != Path.home().resolve(), 'use a disposable profile, not your home directory')
                print(start(root, plan, args.case, args.arm, binary, home, args.model))
            elif args.action == 'pack':
                pack(root, plan)
            else:
                print(json.dumps(reveal(root, plan), indent=2))
    except (ValueError, OSError, TypeError, KeyError) as err:
        parser.error(str(err))


if __name__ == '__main__':
    main()
