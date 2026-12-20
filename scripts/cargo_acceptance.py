#!/usr/bin/env python3
"""Build and test real Cargo projects with RustGM as the compiler (PA46, step 10).

The pinned Cargo plans and drives each project with `RUSTC` naming RustGM's
rustc interface, as a user would. Each project gets two runs:

- `cargo build --keep-going`, which builds every unit it can
- `cargo test --lib --bins --tests --no-fail-fast`, which runs every test
  executable but stops compiling at the first unit that fails

Both run with `--frozen` in the project's own folder, with Cargo's target
folder under obj/cargo-acceptance/NAME/target. The project is an input
only: `--frozen` keeps Cargo from writing its lock file, and for a Git
checkout the script compares `git status` before and after and reports any
change. A project without a `Cargo.lock` is refused.

The report gives one line per project and run, then every unit that failed
with Cargo's name for it and its first error, and every test executable
with its counts and the names of its failing tests. A closing table puts
the projects side by side. `summary.json` also lists every unit Cargo
compiled or found fresh. Results are measurements of programs outside the
repository, not fixtures. For a quick replay of one crate graph without
Cargo, use scripts/cargo_probe.py.

Use --compare-rustc for release acceptance. After a successful build and
completed test run, run the same test command with pinned rustc in a
separate target folder. Compare counts per executable and the names of
failing tests. Shared failures remain failures. An empty harness on both
sides is valid.

Layout under obj/cargo-acceptance/NAME/:
  target/              Cargo's target folder, kept as Cargo's cache
  build.log, test.log  Cargo's combined output for each run
  summary.json         the per-unit summary of the last run
  oracle.log           pinned Cargo test log with --compare-rustc

Usage:
  scripts/cargo_acceptance.py [--rustgm PATH] [--jobs N] [--compare-rustc] NAME=PATH...
  scripts/cargo_acceptance.py PATH...        (the folder name names it)
`make toolchain` lays out the sysroot RustGM finds beside itself.
"""
import argparse
from dataclasses import dataclass, field
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
PINNED = Path.home() / '.rustup/toolchains/1.98.0-x86_64-unknown-linux-gnu/bin'
OUTPUT = ROOT / 'obj/cargo-acceptance'
RUNNING = re.compile(r'^\s+Running (.+) \((.+)\)$')
RESULT = re.compile(r'^test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored;')
FAILING_TEST = re.compile(r'^    (\S+)$')
# Cargo's own report of a unit that failed: `could not compile `pkg` (lib test)`,
# or a build script that would not run.
COULD_NOT_COMPILE = re.compile(r'^error: could not compile `([^`]+)` \(([^)]+)\)')
BUILD_SCRIPT_RUN = re.compile(r'^error: failed to run custom build command for `([^ `]+)')
EXIT = re.compile(r"process didn't exit successfully: .*\((exit status: \d+|signal: [^)]+)\)$")
# Variables that would change what Cargo runs, or which compiler.
CLEARED = ('RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER', 'RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS',
           'RUSTDOCFLAGS', 'CARGO_BUILD_RUSTFLAGS', 'CARGO_TARGET_DIR', 'CARGO_BUILD_TARGET',
           'RUSTUP_TOOLCHAIN', 'CARGO_INCREMENTAL', 'CARGO_BUILD_INCREMENTAL')


@dataclass
class Unit:
    package: str
    description: str
    fresh: bool = False
    failed: bool = False
    error: str = ''

    @property
    def name(self):
        return f'{self.package} ({self.description})'


@dataclass
class Test:
    name: str
    executable: str
    result: dict = None
    failing: list = field(default_factory=list)


@dataclass
class Run:
    command: list
    status: int = 0
    seconds: float = 0.0
    units: dict = field(default_factory=dict)
    tests: list = field(default_factory=list)
    log: str = ''
    # The unit Cargo last named as failed, for its `Caused by:` status.
    last_failed: Unit = None
    failures: list = None
    # First errors by package and target, until Cargo names the failed unit:
    # a compiler message does not say whether its unit was a test build.
    errors: dict = field(default_factory=dict)

    def unit(self, package, description):
        key = (package, description)
        if key not in self.units:
            self.units[key] = Unit(package, description)
        return self.units[key]


def package_name(package_id):
    # `path+file:///x/name#0.1.0`, `registry+...#name@0.1.0` or the old
    # `name 0.1.0 (source)` form.
    if ' ' in package_id:
        return package_id.split(' ')[0]
    tail = package_id.rsplit('#', 1)[-1]
    if '@' in tail:
        return tail.split('@')[0]
    return package_id.rsplit('#', 1)[0].rstrip('/').rsplit('/', 1)[-1]


LIBRARY_KINDS = ('lib', 'rlib', 'dylib', 'cdylib', 'staticlib', 'proc-macro')


def description(message, test):
    """Cargo's name for a unit's target, as its `could not compile` line gives it."""
    target = message['target']
    kinds = target['kind']
    if 'custom-build' in kinds:
        return 'build script'
    if any(kind in LIBRARY_KINDS for kind in kinds):
        named = 'lib'
    else:
        named = f'{kinds[0]} "{target["name"]}"'
    if test and (kinds[0] in LIBRARY_KINDS or kinds[0] in ('bin', 'example')):
        named += ' test'
    return named


def git_state(project):
    if not (project / '.git').exists():
        return None
    result = subprocess.run(['git', '--no-optional-locks', 'status', '--porcelain=v1', '-z',
                             '--untracked-files=all'], cwd=project, capture_output=True,
                            check=False)
    if result.returncode != 0:
        return None
    return result.stdout


def cargo_environment(rustgm, target):
    environment = {name: value for name, value in os.environ.items() if name not in CLEARED}
    environment.update({
        'RUSTC': str(rustgm),
        'CARGO_TARGET_DIR': str(target),
        'CARGO_TERM_COLOR': 'never',
        'CARGO_TERM_PROGRESS_WHEN': 'never',
    })
    environment['PATH'] = f'{PINNED}{os.pathsep}{environment.get("PATH", "")}'
    return environment


def run_cargo(project, arguments, environment, log, timeout):
    command = [str(PINNED / 'cargo'), *arguments, '--frozen', '--message-format=json']
    run = Run(command=command, log=str(log))
    started = time.monotonic()
    with open(log, 'w', encoding='utf-8') as output:
        process = subprocess.Popen(command, cwd=project, env=environment, text=True,
                                   stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                   errors='replace')
        try:
            for line in process.stdout:
                output.write(line)
                read_line(run, line.rstrip('\n'))
            run.status = process.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
            run.status = 124
    run.seconds = round(time.monotonic() - started, 1)
    finish(run)
    return run


def read_line(run, line):
    if line.startswith('{'):
        try:
            message = json.loads(line)
        except json.JSONDecodeError:
            return
        read_message(run, message)
        return
    if match := RUNNING.match(line):
        run.tests.append(Test(match.group(1), match.group(2)))
        run.failures = None
    elif line == 'failures:':
        # libtest lists the failing tests' names after its last `failures:`.
        run.failures = []
    elif run.failures is not None and (match := FAILING_TEST.match(line)):
        run.failures.append(match.group(1))
    elif (match := RESULT.match(line)) and run.tests and run.tests[-1].result is None:
        test = run.tests[-1]
        test.result = {'outcome': match.group(1), 'passed': int(match.group(2)),
                       'failed': int(match.group(3)), 'ignored': int(match.group(4))}
        test.failing = run.failures or []
        run.failures = None
    elif match := COULD_NOT_COMPILE.match(line):
        named = re.sub(r' due to .*$', '', match.group(2))
        unit = failed_unit(run, match.group(1), named)
        unit.error = unit.error or run.errors.pop((unit.package, named.removesuffix(' test')), '')
        run.last_failed = unit
    elif match := BUILD_SCRIPT_RUN.match(line):
        run.last_failed = failed_unit(run, match.group(1), 'build script run')
    elif (match := EXIT.search(line)) and run.last_failed is not None:
        if not run.last_failed.error:
            run.last_failed.error = f'no error reported; {match.group(1)}'
        run.last_failed = None


def failed_unit(run, package, named):
    unit = run.unit(package, named)
    unit.failed = True
    return unit


def read_message(run, message):
    reason = message.get('reason')
    if reason == 'compiler-artifact':
        test = bool(message.get('profile', {}).get('test'))
        unit = run.unit(package_name(message['package_id']), description(message, test))
        unit.fresh = message.get('fresh', False)
    elif reason == 'compiler-message':
        diagnostic = message.get('message', {})
        if not str(diagnostic.get('level', '')).startswith('error'):
            return
        rendered = (diagnostic.get('rendered') or diagnostic.get('message', '')).strip()
        key = (package_name(message['package_id']), description(message, test=False))
        run.errors.setdefault(key, rendered.splitlines()[0] if rendered else '')


def finish(run):
    """Errors whose unit Cargo never named as failed, such as after a timeout."""
    for (package, named), error in run.errors.items():
        unit = failed_unit(run, package, named)
        unit.error = unit.error or error
    run.errors.clear()


def summarize_run(run):
    units = sorted(run.units.values(), key=lambda unit: unit.name)
    return {
        'command': run.command,
        'status': run.status,
        'seconds': run.seconds,
        'log': run.log,
        'compiled': [unit.name for unit in units if not unit.failed and not unit.fresh],
        'fresh': [unit.name for unit in units if not unit.failed and unit.fresh],
        'failed': [{'unit': unit.name, 'error': unit.error}
                   for unit in units if unit.failed],
        'tests': [{'name': test.name, 'executable': test.executable,
                   'result': test.result, 'failing': test.failing}
                  for test in run.tests],
    }


def summarize(name, project, runs, changed):
    return {'project': name, 'path': str(project), 'changed_project': changed,
            'runs': {label: summarize_run(run) for label, run in runs.items()}}


def verdict(run):
    if run['status'] == 124:
        return 'TIMEOUT'
    return 'ok' if run['status'] == 0 else 'FAILED'


def test_totals(run):
    finished = [test['result'] for test in run['tests'] if test['result']]
    return (len(run['tests']), sum(result['passed'] for result in finished),
            sum(result['failed'] for result in finished),
            sum(result['ignored'] for result in finished),
            sum(test['result'] is None for test in run['tests']))


def test_inventory(run):
    """Cargo names library harnesses alike, so retain the executable stem too."""
    def entry(test):
        name = Path(test['executable']).name
        stem = re.sub(r'-[0-9a-f]{16}$', '', name)
        result = test['result']
        return (stem, test['name'], result['outcome'], result['passed'],
                result['failed'], result['ignored'], tuple(sorted(test['failing'])))

    return sorted(entry(test) for test in run['tests'] if test['result'])


def same_tests(candidate, oracle):
    return (all(run['status'] == 0 and all(test['result'] for test in run['tests'])
                for run in (candidate, oracle))
            and test_inventory(candidate) == test_inventory(oracle))


def completed_failure(run):
    """Compare ordinary libtest failures only when every harness reported."""
    return (run['status'] == 101 and not run['failed']
            and all(test['result'] and len(test['failing']) == test['result']['failed']
                    for test in run['tests'])
            and any(test['failing'] for test in run['tests']))


def same_failures(candidate, oracle):
    return (completed_failure(candidate) and completed_failure(oracle)
            and test_inventory(candidate) == test_inventory(oracle))


def passed(summary):
    runs = summary['runs']
    return (not summary['changed_project']
            and all(run['status'] == 0 for run in runs.values())
            and ('oracle' not in runs or same_tests(runs['test'], runs['oracle'])))


def report(summary):
    print(f'{summary["project"]}  {summary["path"]}')
    for label, run in summary['runs'].items():
        print(f'  {label:5} {verdict(run):7} status {run["status"]}, {run["seconds"]}s: '
              f'{len(run["compiled"])} units compiled, {len(run["fresh"])} fresh, '
              f'{len(run["failed"])} failed')
        for failed in run['failed']:
            print(f'    unit FAILED   {failed["unit"]}')
            if failed['error']:
                print(f'                  {failed["error"][:200]}')
        for test in run['tests']:
            result = test['result']
            if result is None:
                print(f'    test NO RESULT {test["name"]}')
                continue
            print(f'    test {result["outcome"]:9} {result["passed"]} passed, '
                  f'{result["failed"]} failed, {result["ignored"]} ignored  {test["name"]}')
            for name in test['failing']:
                print(f'                  failing: {name}')
    runs = summary['runs']
    if 'oracle' in runs and not same_tests(runs['test'], runs['oracle']):
        if same_failures(runs['test'], runs['oracle']):
            print('  FAILED: pinned Rust reports the same failing tests and counts')
        else:
            print('  ERROR: test results differ from pinned Rust or are incomplete')
    if summary['changed_project']:
        print('  ERROR: the project folder changed during the run')
    print()


def table(summaries):
    rows = [('project', 'build', 'test units', 'tests')]
    for summary in summaries:
        build = summary['runs']['build']
        test = summary['runs']['test']
        executables, passed, failed, ignored, crashed = test_totals(test)
        rows.append((
            summary['project'] + (' (CHANGED)' if summary['changed_project'] else ''),
            f'{verdict(build)}: {len(build["compiled"]) + len(build["fresh"])} units'
            + (f', {len(build["failed"])} failed' if build['failed'] else ''),
            f'{len(test["compiled"]) + len(test["fresh"])} units'
            + (f', {len(test["failed"])} failed' if test['failed'] else ''),
            f'{verdict(test)}: {executables} executables, {passed} passed, {failed} failed, '
            f'{ignored} ignored' + (f', {crashed} without a result' if crashed else ''),
        ))
    widths = [max(len(row[column]) for row in rows) for column in range(len(rows[0]) - 1)]
    for row in rows:
        print('  '.join(cell.ljust(width) for cell, width in zip(row, widths)) + '  ' + row[-1])


def accept(name, project, rustgm, jobs, timeout, compare_rustc=False):
    folder = OUTPUT / name
    folder.mkdir(parents=True, exist_ok=True)
    environment = cargo_environment(rustgm, folder / 'target')
    before = git_state(project)
    job_arguments = ['-j', str(jobs)] if jobs else []
    test_command = ['test', '--lib', '--bins', '--tests', '--no-fail-fast', *job_arguments]
    runs = {
        'build': run_cargo(project, ['build', '--keep-going', *job_arguments], environment,
                           folder / 'build.log', timeout),
        'test': run_cargo(project, test_command, environment, folder / 'test.log', timeout),
    }
    if compare_rustc and runs['build'].status == 0 and (
            runs['test'].status == 0
            or completed_failure(summarize_run(runs['test']))):
        oracle = cargo_environment(PINNED / 'rustc', folder / 'oracle-target')
        runs['oracle'] = run_cargo(project, test_command, oracle, folder / 'oracle.log', timeout)
    changed = before is not None and git_state(project) != before
    summary = summarize(name, project, runs, changed)
    (folder / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')
    report(summary)
    return summary


def parse_project(text):
    name, separator, path = text.partition('=')
    if not separator:
        path = text
        name = Path(text).expanduser().resolve().name
    project = Path(path).expanduser().resolve()
    if not re.fullmatch(r'[A-Za-z0-9_.-]+', name):
        raise argparse.ArgumentTypeError(f'invalid project name {name!r}')
    if not (project / 'Cargo.toml').is_file():
        raise argparse.ArgumentTypeError(f'{project} has no Cargo.toml')
    if not (project / 'Cargo.lock').is_file():
        raise argparse.ArgumentTypeError(
            f'{project} has no Cargo.lock; `--frozen` would refuse, and writing one '
            'would change the project')
    return name, project


def main():
    parser = argparse.ArgumentParser(description=__doc__.split('\n', 1)[0])
    parser.add_argument('projects', nargs='+', type=parse_project, metavar='[NAME=]PATH')
    parser.add_argument('--rustgm', type=Path, default=ROOT / 'obj/toolchain/bin/rustgm')
    parser.add_argument('--jobs', type=int, default=2,
                        help="Cargo's job count (default 2; 0 leaves Cargo's default)")
    parser.add_argument('--timeout', type=int, default=4 * 3600,
                        help='seconds allowed for each Cargo command')
    parser.add_argument('--compare-rustc', action='store_true',
                        help='compare counts and failing test names per executable with pinned rustc')
    arguments = parser.parse_args()
    rustgm = arguments.rustgm.resolve()
    if not rustgm.is_file():
        parser.error(f'{rustgm} is missing; run `make toolchain`')
    names = [name for name, _ in arguments.projects]
    if len(set(names)) != len(names):
        parser.error('project names must be distinct')
    summaries = [accept(name, project, rustgm, arguments.jobs, arguments.timeout,
                        arguments.compare_rustc)
                 for name, project in arguments.projects]
    table(summaries)
    results = [passed(summary) for summary in summaries]
    print(f'{sum(results)}/{len(results)} projects built and passed their tests')
    return 0 if all(results) else 1


if __name__ == '__main__':
    sys.exit(main())
