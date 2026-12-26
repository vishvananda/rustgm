#!/usr/bin/env python3
"""Grade PA45, Cargo builds: the candidate compiler in place of rustc 1.98.0.

`pa45/tests/outcomes.json` declares every case and its outcome before any
oracle exists. The pinned rustc, and its Cargo for workspaces, runs each case
first: its results are the oracle, and they must meet the declaration. They
are recorded under `obj/oracle-cache/pa45` by the hash of everything they
depend on (the pinned tools, this grader and the case's inputs), so a
repeated grade asks rustc again only after one of those changes. The
candidate runs every time, from a sysroot laid out beside it as
`scripts/rustgm_toolchain.py` lays out `obj/toolchain`. The families:

- **options:** a rustc command line in a fresh folder: the exit status, the
  standard output of a query (each compiler's sysroot written `SYSROOT`,
  without rustc's `LLVM version` line) or the names of the files left. A
  documented difference declares the candidate's own status and the option
  its error must name.
- **direct:** command lines a person types: each step's status, the files
  left and the programs run, whose status, standard output and standard error
  must equal the rustc-built program's. A `--test` harness runs with
  libtest's options, and its declared test counts must be what rustc's
  harness reports. Output is compared without thread ids, test timings and
  the `RUST_BACKTRACE` note, which the hosted std's missing `backtrace`
  feature omits (a documented difference).
- **diagnostics:** a failing compile in the human, short or JSON format. The
  wording is the candidate's; the format, the error code when one is given
  and the file the primary span names must be rustc's.
- **workspaces** and **real-graphs:** `cargo build --offline --locked` with
  `RUSTC` set to each compiler, then every program run. Under `cargo test`
  the test programs' output must equal rustc's, and rustc's must show the
  declared counts. A real graph builds
  crates.io packages from a directory source of their verified original
  archives, attributed in `third_party/sources.json`.
- **rebuilds:** a second build compiles nothing, and touching one file
  rebuilds exactly the units rustc's build rebuilds.
- **failures:** a broken workspace fails with Cargo's status 101 in the same
  units, and Cargo reads the primary span of each error from the candidate's
  JSON diagnostics.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))

import assignment_checks  # noqa: E402
from resource_runner import quiet_crash_reports  # noqa: E402

NAME = 'pa45'
STAGE = ROOT / NAME
TESTS = STAGE / 'tests'
FAMILIES = ('options', 'direct', 'diagnostics', 'workspaces', 'real-graphs', 'rebuilds', 'failures')
CACHE = ROOT / 'obj/oracle-cache' / NAME
TOOLCHAIN = ROOT / 'obj' / NAME / 'toolchain'
# The hosted configurations a laid-out sysroot holds; an older layout is laid out again.
LAYOUT = ('hosted-abort.args', 'hosted-unwind.args', 'hosted-unwind-test.args')
COMPILE_TIMEOUT = 900
RUN_TIMEOUT = 60
ELAPSED = re.compile(r'finished in \d+\.\d+s')
TEST_RESULT = re.compile(r'test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored;')
ANSI = re.compile(r'\x1b\[[0-9;]*m')
THREAD_ID = re.compile(r"thread '([^']*)' \(\d+\)")
BACKTRACE_NOTE = 'note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n'
HUMAN_HEADER = re.compile(r'^(error|warning)(\[(E\d{4})\])?: \S')
ARROW = re.compile(r'^ +--> (.+):(\d+):(\d+)$')
SHORT_LINE = re.compile(r'^(.+):(\d+):(\d+): (error|warning)(\[(E\d{4})\])?: \S')
# The variables a compile may not inherit: they would change either build.
HOST_VARIABLES = ('RUSTFLAGS', 'RUSTC', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER', 'RUSTDOC',
                  'RUSTC_BOOTSTRAP', 'RUST_BACKTRACE', 'RUST_LOG', 'CARGO_TARGET_DIR',
                  'CARGO_BUILD_TARGET', 'CARGO_ENCODED_RUSTFLAGS', 'CARGO_HOME',
                  'CARGO_INCREMENTAL', 'CARGO_BUILD_RUSTC', 'CARGO_BUILD_RUSTC_WRAPPER')
JSON_KEYS = ('$message_type', 'message', 'code', 'level', 'spans', 'children', 'rendered')
# The other messages `--json` selects: artifact notices and future-incompatibility reports.
OTHER_MESSAGES = {'artifact': ('artifact', 'emit'), 'future_incompat': ('future_incompat_report',)}
SPAN_KEYS = ('file_name', 'byte_start', 'byte_end', 'line_start', 'line_end', 'column_start',
             'column_end', 'is_primary', 'text')


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def pinned_tools():
    """The pinned rustc and Cargo, from one toolchain folder."""
    rustc = subprocess.check_output(['rustup', 'which', '--toolchain', '1.98.0', 'rustc'],
                                    text=True, timeout=60).strip()
    folder = Path(rustc).resolve(strict=True).parent
    return folder / 'rustc', (folder / 'cargo').resolve(strict=True)


def load():
    """The suite and its declared outcomes; every file under tests/ is declared."""
    suite = json.loads((TESTS / 'suite.json').read_text())
    if (suite.get('schema') != 1 or suite.get('kind') != 'cargo' or suite.get('stage') != NAME
            or not suite.get('families') or not set(suite['families']) <= set(FAMILIES)):
        raise ValueError(f'{NAME}: malformed suite.json')
    outcomes = json.loads((STAGE / suite['outcomes']).read_text())
    if outcomes.get('schema') != 1 or outcomes.get('stage') != NAME:
        raise ValueError(f'{NAME}: malformed outcomes')
    declared = {'tests/README.md', 'tests/suite.json', suite['outcomes']}
    names = set()
    for family in ('options', 'direct', 'diagnostics'):
        for case in outcomes[family]:
            check_name(names, family, case['name'])
            base = case.get('base', family)
            for relative in case.get('files', []):
                declared.add(f'tests/{base}/{relative}')
            if 'stdin' in case:
                declared.add(f'tests/{base}/{case["stdin"]}')
            for step in steps(case):
                if not set(step.get('remove', ())) <= set(case.get('files', ())):
                    raise ValueError(f'{NAME}: only declared source copies can be removed')
                if not isinstance(step.get('status'), int) or not isinstance(step.get('args'), list):
                    raise ValueError(f'{NAME}: {family}/{case["name"]}: each step declares args and status')
            for program in runs(case):
                if not isinstance(program.get('status'), int) or not program.get('program'):
                    raise ValueError(f'{NAME}: {family}/{case["name"]}: each run declares a program and status')
    workspaces = {}
    for case in outcomes['workspaces']:
        family = 'real-graphs' if case.get('registry') else 'workspaces'
        check_name(names, family, case['name'])
        folder = TESTS / case['path']
        if not folder.is_dir():
            raise ValueError(f'{NAME}: missing workspace {case["path"]}')
        declared.update(path.relative_to(STAGE).as_posix() for path in folder.rglob('*') if path.is_file())
        workspaces[case['name']] = case
        if case.get('rebuilds'):
            check_name(names, 'rebuilds', case['name'])
    for case in outcomes['failures']:
        check_name(names, 'failures', case['name'])
        if case['workspace'] not in workspaces or case['status'] != 101:
            raise ValueError(f'{NAME}: failure {case["name"]} needs a declared workspace and status 101')
        declared.update(f'tests/{path}' for path in case['replace'].values())
    present = {path.relative_to(STAGE).as_posix() for path in TESTS.rglob('*') if path.is_file()}
    if present != declared:
        raise ValueError(f'{NAME}: declared and present inputs differ: {sorted(present ^ declared)}')
    for family in FAMILIES:
        if any(name.startswith(f'{family}/') for name in names) != (family in suite['families']):
            raise ValueError(f'{NAME}: the {family} family must be listed exactly when it has cases')
    return suite, outcomes


def check_name(names, family, name):
    if not re.fullmatch(r'[a-z0-9]+(?:-[a-z0-9]+)*', name) or f'{family}/{name}' in names:
        raise ValueError(f'{NAME}: invalid or duplicate case {family}/{name}')
    names.add(f'{family}/{name}')


def expected_rows(outcomes):
    """Every case identity a full grade reports."""
    rows = [f'{family}/{case["name"]}' for family in ('options', 'direct', 'diagnostics')
            for case in outcomes[family]]
    for case in outcomes['workspaces']:
        rows.append(f'{"real-graphs" if case.get("registry") else "workspaces"}/{case["name"]}')
        if case.get('rebuilds'):
            rows.append(f'rebuilds/{case["name"]}')
    rows += [f'failures/{case["name"]}' for case in outcomes['failures']]
    return sorted(rows)


def runs(case):
    """The programs a direct case runs: `runs`, or its one `run`."""
    return case.get('runs') or ([case['run']] if 'run' in case else [])


def steps(case):
    """A case's command lines: `steps`, or its one `args` and `status`."""
    if 'steps' in case:
        return case['steps']
    return [{'args': case['args'], 'status': case['status']}]


def clean_environment(extra=None):
    environment = {key: value for key, value in os.environ.items() if key not in HOST_VARIABLES}
    environment.update(extra or {})
    return environment


def run(command, folder, *, stdin=b'', environment=None, timeout=COMPILE_TIMEOUT):
    try:
        return subprocess.run([str(part) for part in command], cwd=folder, input=stdin,
                              capture_output=True, env=environment or clean_environment(),
                              timeout=timeout, check=False)
    except subprocess.TimeoutExpired as error:
        raise ValueError(f'timed out after {timeout}s: {command[0]}') from error


def fresh(folder):
    if folder.exists():
        shutil.rmtree(folder)
    folder.mkdir(parents=True)
    return folder


def installed_only(compiler, folder):
    """Project the installed sysroot without library or macro server source.

    The argument files name the original source locations absolutely. Point
    those names at the absent copy too. Leave the shared toolchain untouched.
    """
    original = compiler.parent.parent
    mirror = folder / 'installed'
    rustlib = mirror / 'lib/rustlib'
    rustlib.mkdir(parents=True)
    for entry in (original / 'lib/rustlib').iterdir():
        if entry.name not in ('src', 'rustgm'):
            (rustlib / entry.name).symlink_to(entry)
    options = rustlib / 'rustgm'
    options.mkdir()
    for entry in (original / 'lib/rustlib/rustgm').iterdir():
        if entry.name == 'proc-macro-server':
            continue
        if entry.name in LAYOUT:
            (options / entry.name).write_text(entry.read_text().replace(str(original), str(mirror)))
        else:
            (options / entry.name).symlink_to(entry)
    return mirror


def program_output(result):
    return [result.returncode, normalized_output(result.stdout), normalized_output(result.stderr)]


def normalized_output(data):
    """A program's output without thread ids, test timings and the `RUST_BACKTRACE` note."""
    text = THREAD_ID.sub(r"thread '\1'", data.decode(errors='replace'))
    return ELAPSED.sub('finished in T', text).replace(BACKTRACE_NOTE, '')


def test_results(text):
    """Each test program's `passed`, `failed` and `ignored` counts, in order."""
    return [[int(count) for count in match.groups()] for match in TEST_RESULT.finditer(text)]


def check_results(declared, text):
    """The pinned toolchain's test results must be the declared ones."""
    if declared is not None and test_results(text) != declared:
        raise ValueError(f'rustc test results {test_results(text)}, declared {declared}')


class Oracle:
    """The pinned toolchain's results, recorded by the hash of their inputs."""

    def __init__(self, rustc, cargo, refresh):
        digest = hashlib.sha256()
        for command in ([rustc, '-vV'], [cargo, '-vV'], ['cc', '--version']):
            digest.update(subprocess.run(command, capture_output=True, check=True, timeout=60).stdout)
        digest.update(Path(__file__).read_bytes())
        self.identity = digest.hexdigest()
        self.refresh = refresh
        self.hits = 0

    def key(self, family, case, inputs):
        digest = hashlib.sha256(self.identity.encode())
        digest.update(json.dumps([family, case], sort_keys=True).encode())
        for path in sorted(inputs):
            data = path.read_bytes()
            digest.update(f'\0{path.relative_to(ROOT)}\0{len(data)}\0'.encode())
            digest.update(data)
        return digest.hexdigest()

    def get(self, key, compute):
        path = CACHE / key[:2] / f'{key}.json'
        if not self.refresh:
            try:
                value = json.loads(path.read_text())
                self.hits += 1
                return value
            except (OSError, ValueError):
                pass
        value = compute()
        path.parent.mkdir(parents=True, exist_ok=True)
        partial = path.with_name(f'.{key}.{os.getpid()}.{threading.get_ident()}')
        partial.write_text(json.dumps(value, sort_keys=True))
        partial.replace(path)
        return value


def toolchain(app):
    """The candidate inside a sysroot laid out as rustc's."""
    app = Path(app).resolve(strict=True)
    configuration = app.parent.parent / 'lib/rustlib/rustgm'
    if all((configuration / name).is_file() for name in LAYOUT):
        return app
    import rustgm_toolchain
    return rustgm_toolchain.lay_out(TOOLCHAIN, app) / 'bin/rustgm'


class Grader:
    def __init__(self, app, outcomes, work, jobs, refresh):
        self.rustc, self.cargo_tool = pinned_tools()
        # The candidate as given, and the same compiler inside a sysroot.
        import rustgm_toolchain
        self.app = rustgm_toolchain.executable(app)
        self.rustgm = toolchain(self.app)
        self.outcomes = outcomes
        self.work = work
        self.jobs = jobs
        self.oracle = Oracle(self.rustc, self.cargo_tool, refresh)
        self.sysroots = {}
        self.rows = []
        self.lock = threading.Lock()

    def sysroot(self, compiler):
        if compiler not in self.sysroots:
            result = run([compiler, '--print', 'sysroot'], self.work)
            if result.returncode != 0:
                raise ValueError(f'{compiler} --print sysroot failed')
            self.sysroots[compiler] = result.stdout.decode().strip()
        return self.sysroots[compiler]

    def record(self, family, name, errors, seconds, **details):
        row = {'family': family, 'name': name, 'passed': not errors, 'errors': errors,
               'seconds': round(seconds, 3), **details}
        with self.lock:
            self.rows.append(row)
            status = 'PASS' if not errors else 'FAIL'
            print(f'{NAME}/{family}/{name}: {status} ({seconds:.1f}s)', flush=True)
            for error in errors:
                print(f'  {error}', flush=True)

    # Compiler command lines: options, direct and diagnostics.

    def inputs(self, family, case):
        base = TESTS / case.get('base', family)
        files = [base / relative for relative in case.get('files', [])]
        if 'stdin' in case:
            files.append(base / case['stdin'])
        return base, files

    def compile_case(self, family, case, compiler, folder):
        """Run each step of `case` with `compiler` in a fresh folder."""
        base, _ = self.inputs(family, case)
        fresh(folder)
        for relative in case.get('files', []):
            target = folder / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(base / relative, target)
        for directory in case.get('directories', []):
            (folder / directory).mkdir(parents=True, exist_ok=True)
        extra = []
        if case.get('installed_only') and compiler == self.rustgm:
            extra = ['--sysroot', str(installed_only(compiler, folder))]
        before = {path for path in folder.rglob('*') if path.is_file()}
        stdin = (base / case['stdin']).read_bytes() if 'stdin' in case else b''
        environment = clean_environment(case.get('environment'))
        observed = {'steps': []}
        for step in steps(case):
            for relative in step.get('remove', ()):
                (folder / relative).unlink()
            result = run([compiler, *extra, *step['args']], folder, stdin=stdin, environment=environment)
            stdout = result.stdout.decode(errors='replace')
            sysroot = self.sysroot(compiler)
            lines = [line.replace(sysroot, 'SYSROOT') for line in stdout.splitlines()
                     if not line.startswith('LLVM version: ')]
            observed['steps'].append({'status': result.returncode, 'stdout': lines,
                                      'stderr': result.stderr.decode(errors='replace')})
            if result.returncode != 0:
                break
        observed['files'] = sorted(path.relative_to(folder).as_posix()
                                   for path in folder.rglob('*') if path.is_file() and path not in before)
        if all(step['status'] == 0 for step in observed['steps']) and len(
                observed['steps']) == len(steps(case)):
            observed['runs'] = [program_output(run(
                [folder / program['program'], *program.get('args', [])], folder,
                environment=clean_environment(program.get('environment')), timeout=RUN_TIMEOUT))
                for program in runs(case)]
        return observed

    def reference(self, family, case):
        _, files = self.inputs(family, case)
        key = self.oracle.key(family, case, files)
        return self.oracle.get(key, lambda: self.compile_case(
            family, case, self.rustc, self.work / 'rustc' / family / case['name']))

    def command_case(self, family, case):
        started = time.monotonic()
        errors = []
        try:
            expected = self.reference(family, case)
            actual = self.compile_case(family, case, self.rustgm,
                                       self.work / 'rustgm' / family / case['name'])
            check = {'options': self.check_option, 'direct': self.check_direct,
                     'diagnostics': self.check_diagnostic}[family]
            check(case, expected, actual, errors)
        except (OSError, ValueError, KeyError, IndexError, subprocess.SubprocessError) as error:
            errors.append(str(error))
        self.record(family, case['name'], errors, time.monotonic() - started)

    def check_statuses(self, case, observed, who, errors, *, declared=None):
        statuses = [step['status'] for step in observed['steps']]
        wanted = declared if declared is not None else [step['status'] for step in steps(case)]
        if statuses != wanted:
            stderr = observed['steps'][-1]['stderr'][-1500:] if observed['steps'] else ''
            errors.append(f'{who}: statuses {statuses}, declared {wanted}: {stderr}')
            return False
        return True

    def check_option(self, case, expected, actual, errors):
        difference = case.get('difference')
        if not self.check_statuses(case, expected, 'rustc', errors):
            return
        if difference:
            # A documented difference: the candidate's own outcome, and the
            # option its error names.
            if not self.check_statuses(case, actual, 'rustgm', errors, declared=[difference['status']]):
                return
            if difference['names'] not in actual['steps'][-1]['stderr']:
                errors.append(f'rustgm: the error does not name {difference["names"]}: '
                              f'{actual["steps"][-1]["stderr"][-500:]}')
            return
        if not self.check_statuses(case, actual, 'rustgm', errors):
            return
        compare = case.get('compare', 'status')
        if compare == 'stdout' and expected['steps'][-1]['stdout'] != actual['steps'][-1]['stdout']:
            errors.append(f'standard output differs: rustc {expected["steps"][-1]["stdout"]}, '
                          f'rustgm {actual["steps"][-1]["stdout"]}')
        if compare == 'files' and expected['files'] != actual['files']:
            errors.append(f'files differ: rustc {expected["files"]}, rustgm {actual["files"]}')

    def check_direct(self, case, expected, actual, errors):
        if not (self.check_statuses(case, expected, 'rustc', errors)
                and self.check_statuses(case, actual, 'rustgm', errors)):
            return
        actual_set = set(actual['files'])
        actual_files = [
            name for name in actual['files']
            if not (name.endswith(('.so.host', '.so.interface'))
                    and name.rsplit('.', 1)[0] in actual_set)
        ]
        if expected['files'] != actual_files:
            errors.append(f'files differ: rustc {expected["files"]}, rustgm {actual_files}')
        for index, program in enumerate(runs(case)):
            wanted, found = expected['runs'][index], actual['runs'][index]
            label = ' '.join([program['program'], *program.get('args', [])])
            if wanted[0] != program['status']:
                raise ValueError(f'rustc {label}: {wanted}, declared status {program["status"]}')
            check_results(program.get('results'), wanted[1])
            if wanted != found:
                errors.append(f'{label} differs: rustc {wanted}, rustgm {found}')

    def check_diagnostic(self, case, expected, actual, errors):
        if not (self.check_statuses(case, expected, 'rustc', errors)
                and self.check_statuses(case, actual, 'rustgm', errors)):
            return
        level = case.get('level', 'error')
        reader = {'human': human_diagnostics, 'short': short_diagnostics,
                  'json': json_diagnostics}[case['format']]
        try:
            wanted = reader(expected['steps'][-1]['stderr'])
            found = reader(actual['steps'][-1]['stderr'])
        except ValueError as error:
            errors.append(f'malformed {case["format"]} diagnostics: {error}')
            return
        wanted = [entry for entry in wanted if entry['level'] == level]
        found = [entry for entry in found if entry['level'] == level]
        if not wanted:
            errors.append(f'rustc reported no {level}')
            return
        if not found:
            errors.append(f'rustgm reported no {level}: {actual["steps"][-1]["stderr"][-1000:]}')
            return
        first, mine = wanted[0], found[0]
        if 'position' in case:
            if first.get('position') != case['position']:
                raise ValueError(f"rustc reported {first}, declared position {case['position']}")
            if mine.get('position') != case['position']:
                errors.append(f"expected {case['position']}, reported {mine.get('position')}")
        elif mine['file'] != first['file']:
            errors.append(f'the primary span names {mine["file"]!r}; rustc names {first["file"]!r}')
        if mine['code'] is not None and mine['code'] != first['code']:
            errors.append(f'code {mine["code"]} differs from rustc\'s {first["code"]}')
        if 'code' in case and mine['code'] != case['code']:
            errors.append(f'code {mine["code"]}, declared {case["code"]}')
        if level == 'error' and not summary_closes(actual['steps'][-1]['stderr'], case['format']):
            errors.append('no closing `aborting due to` summary')

    # Workspaces, rebuilds and failures.

    def vendor(self, case):
        """A directory source of the workspace's locked registry packages."""
        lock = locked_packages(TESTS / case['path'] / 'Cargo.lock')
        attributed = {(entry['name'], entry['version']): entry['sha256']
                      for entry in json.loads((ROOT / 'third_party/sources.json').read_text())
                      .get('crates', []) if entry.get('owning_assignment') == NAME}
        for name, version, checksum in lock:
            if attributed.get((name, version)) != checksum:
                raise ValueError(f'{name} {version} is not attributed in third_party/sources.json '
                                 'with its locked checksum')
        import setup_rust_src
        verified = setup_rust_src.ensure_vendor_crates(ROOT, crates=lock)
        digest = sha256(json.dumps(sorted(lock)).encode())[:16]
        directory = ROOT / 'obj' / NAME / 'vendor' / digest
        with self.lock:
            if not (directory / '.complete').is_file():
                fresh(directory)
                for name, version, checksum in lock:
                    source = verified / f'{name}-{version}'
                    target = directory / f'{name}-{version}'
                    files = {}
                    for path in sorted(source.rglob('*')):
                        relative = path.relative_to(source).as_posix()
                        if not path.is_file() or relative == '.rustgm-verified-sha256':
                            continue
                        destination = target / relative
                        destination.parent.mkdir(parents=True, exist_ok=True)
                        shutil.copyfile(path, destination)
                        files[relative] = sha256(path.read_bytes())
                    (target / '.cargo-checksum.json').write_text(
                        json.dumps({'files': files, 'package': checksum}, sort_keys=True))
                (directory / '.complete').write_text('\n')
        return directory

    def cargo(self, compiler, workspace, target, home, arguments, registry, sysroot):
        environment = clean_environment({
            'RUSTC': str(compiler), 'CARGO_TARGET_DIR': str(target), 'CARGO_HOME': str(home),
            'CARGO_TERM_COLOR': 'never', 'CARGO_BUILD_JOBS': str(max(1, 8 // self.jobs))})
        if sysroot is not None:
            environment['CARGO_ENCODED_RUSTFLAGS'] = f'--sysroot={sysroot}'
        # Cargo's own options go before a `--` that passes the rest to test programs.
        split = arguments.index('--') if '--' in arguments else len(arguments)
        command = [self.cargo_tool, *arguments[:split], '--offline', '--locked',
                   '--message-format=json']
        if registry is not None:
            command += ['--config', 'source.crates-io.replace-with="pa45-vendor"',
                        '--config', f'source.pa45-vendor.directory="{registry}"']
        command += arguments[split:]
        result = run(command, workspace, environment=environment)
        # Cargo's messages, and the rest of its standard output: what test
        # programs print under `cargo test`.
        messages, text = [], []
        for line in result.stdout.splitlines(keepends=True):
            try:
                message = json.loads(line) if line.startswith(b'{') else None
            except ValueError:
                message = None
            if isinstance(message, dict) and 'reason' in message:
                messages.append(message)
            else:
                text.append(line)
        return result, messages, normalized_output(b''.join(text))

    def build(self, case, compiler, folder, registry, replace=None):
        """Build the workspace, run its programs and touch the declared files."""
        fresh(folder)
        workspace = folder / 'workspace'
        shutil.copytree(TESTS / case['path'], workspace)
        for relative, source in (replace or {}).items():
            shutil.copyfile(TESTS / source, workspace / relative)
        target, home = folder / 'target', fresh(folder / 'cargo-home')
        command = case.get('command', ['build'])
        sysroot = (installed_only(compiler, folder)
                   if case.get('installed_only') and compiler == self.rustgm else None)
        result, messages, text = self.cargo(compiler, workspace, target, home, command, registry, sysroot)
        rendered = ''.join(ANSI.sub('', message['message'].get('rendered') or '')
                           for message in messages if message.get('reason') == 'compiler-message')
        observed = {'status': result.returncode,
                    'stderr': rendered[-3000:] + result.stderr.decode(errors='replace')[-1500:],
                    'units': sorted(unit_name(message) for message in messages
                                    if message.get('reason') == 'compiler-artifact'),
                    'errors': error_spans(messages)}
        if command[0] == 'test':
            observed['tests'] = text
        if result.returncode != 0 or replace:
            return observed
        observed['programs'] = {}
        for program in case.get('programs', []):
            executable = target / 'debug' / program['name']
            observed['programs'][program['name']] = program_output(
                run([executable], workspace, timeout=RUN_TIMEOUT))
        if case.get('rebuilds'):
            again, messages, _ = self.cargo(compiler, workspace, target, home, command, registry, sysroot)
            observed['second'] = [again.returncode, rebuilt(messages)]
            observed['touched'] = []
            for touch in case['rebuilds']:
                bump(workspace / touch['touch'], target)
                after, messages, _ = self.cargo(compiler, workspace, target, home, command, registry, sysroot)
                observed['touched'].append([after.returncode, rebuilt(messages)])
        return observed

    def workspace_reference(self, case, registry, failure=None):
        files = [path for path in (TESTS / case['path']).rglob('*') if path.is_file()]
        if failure:
            files += [TESTS / path for path in failure['replace'].values()]
        key = self.oracle.key('workspace', [case, failure], files)
        name = failure['name'] if failure else case['name']
        return self.oracle.get(key, lambda: self.build(
            case, self.rustc, self.work / 'rustc' / 'workspaces' / name, registry,
            failure and failure['replace']))

    def workspace_case(self, case):
        family = 'real-graphs' if case.get('registry') else 'workspaces'
        started = time.monotonic()
        errors, rebuild_errors = [], []
        try:
            registry = self.vendor(case) if case.get('registry') else None
            expected = self.workspace_reference(case, registry)
            if expected['status'] != case['status']:
                raise ValueError(f'rustc build: status {expected["status"]}, declared {case["status"]}: '
                                 f'{expected["stderr"][-1500:]}')
            actual = self.build(case, self.rustgm, self.work / 'rustgm' / 'workspaces' / case['name'],
                                registry)
            if actual['status'] != case['status']:
                errors.append(f'build status {actual["status"]}: {actual["stderr"]}')
            else:
                if actual['units'] != expected['units']:
                    errors.append(f'units differ: rustc {expected["units"]}, rustgm {actual["units"]}')
                for program in case.get('programs', []):
                    wanted = expected['programs'][program['name']]
                    if wanted[0] != program['status']:
                        errors.append(f'rustc program {program["name"]}: {wanted}, '
                                      f'declared status {program["status"]}')
                    elif actual['programs'][program['name']] != wanted:
                        errors.append(f'program {program["name"]} differs: rustc {wanted}, '
                                      f'rustgm {actual["programs"][program["name"]]}')
                check_tests(case, expected, actual, errors)
                if case.get('rebuilds'):
                    try:
                        check_rebuilds(case, expected, actual, rebuild_errors)
                    except ValueError as error:
                        rebuild_errors.append(str(error))
        except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
            errors.append(str(error))
        seconds = time.monotonic() - started
        self.record(family, case['name'], errors, seconds)
        if case.get('rebuilds'):
            self.record('rebuilds', case['name'], errors and ['the build failed'] or rebuild_errors, 0)

    def failure_case(self, failure):
        started = time.monotonic()
        errors = []
        try:
            case = next(case for case in self.outcomes['workspaces']
                        if case['name'] == failure['workspace'])
            case = {**case, 'command': failure.get('command', case.get('command', ['build']))}
            registry = self.vendor(case) if case.get('registry') else None
            expected = self.workspace_reference(case, registry, failure)
            actual = self.build(case, self.rustgm, self.work / 'rustgm' / 'failures' / failure['name'],
                                registry, failure['replace'])
            if expected['status'] != failure['status']:
                raise ValueError(f'rustc: status {expected["status"]}, declared {failure["status"]}')
            if actual['status'] != failure['status']:
                errors.append(f'status {actual["status"]}, declared {failure["status"]}: '
                              f'{actual["stderr"][-2000:]}')
            failing = sorted({entry[0] for entry in expected['errors']})
            if failing != failure['failing']:
                raise ValueError(f'rustc failed in {failing}, declared {failure["failing"]}')
            if sorted({entry[0] for entry in actual['errors']}) != failing:
                errors.append(f'errors in units {actual["errors"]}; rustc\'s in {expected["errors"]}')
            elif {tuple(entry) for entry in actual['errors'][:1]} - {tuple(entry) for entry in expected['errors']}:
                errors.append(f'primary spans {actual["errors"]}; rustc\'s {expected["errors"]}')
            for unit in failing:
                if f'could not compile `{unit}`' not in actual['stderr']:
                    errors.append(f'Cargo did not report the failed unit {unit}')
            check_tests(failure, expected, actual, errors)
        except (OSError, ValueError, KeyError, StopIteration, subprocess.SubprocessError) as error:
            errors.append(str(error))
        self.record('failures', failure['name'], errors, time.monotonic() - started)


def unit_name(message):
    target = message['target']
    return f'{package_name(message["package_id"])}:{target["name"]}:{",".join(target["kind"])}'


def package_name(package_id):
    """A package's name from Cargo's package id: `…#name@version` or `…/name#version`."""
    location, _, fragment = package_id.rpartition('#')
    if '@' in fragment:
        return fragment.split('@', 1)[0]
    return location.rstrip('/').rsplit('/', 1)[-1]


def rebuilt(messages):
    return sorted({package_name(message['package_id']) for message in messages
                   if message.get('reason') == 'compiler-artifact' and not message.get('fresh')})


def error_spans(messages):
    """Each error Cargo read from the compiler: its package and primary file."""
    found = []
    for message in messages:
        if message.get('reason') != 'compiler-message':
            continue
        diagnostic = message.get('message', {})
        if diagnostic.get('level') != 'error' or str(diagnostic.get('message', '')).startswith('aborting'):
            continue
        primary = [span['file_name'] for span in diagnostic.get('spans', []) if span.get('is_primary')]
        found.append([package_name(message['package_id']), primary[0] if primary else None])
    return found


def bump(path, target):
    """Make `path` newer than every output of the build so far.

    The time is the present, never the future: a source newer than the
    outputs of the next build would leave its unit stale for good."""
    newest = max((child.stat().st_mtime for child in target.rglob('*') if child.is_file()),
                 default=0)
    while time.time() <= newest + 1:
        time.sleep(0.25)
    os.utime(path)


def check_tests(case, expected, actual, errors):
    """Under `cargo test`, the test programs print what rustc's print."""
    if 'tests' not in expected:
        return
    check_results(case.get('results'), expected['tests'])
    if actual.get('tests') != expected['tests']:
        errors.append(f'test output differs: rustc {expected["tests"][-2000:]!r}, '
                      f'rustgm {str(actual.get("tests"))[-2000:]!r}')


def check_rebuilds(case, expected, actual, errors):
    if expected['second'] != [0, []]:
        raise ValueError(f'rustc rebuilt on a second build: {expected["second"]}')
    if actual['second'] != [0, []]:
        errors.append(f'a second build rebuilt {actual["second"]}')
    for touch, wanted, found in zip(case['rebuilds'], expected['touched'], actual['touched']):
        if wanted != [0, sorted(touch['rebuilt'])]:
            raise ValueError(f'rustc after touching {touch["touch"]}: {wanted}, declared {touch["rebuilt"]}')
        if found != wanted:
            errors.append(f'after touching {touch["touch"]}: rebuilt {found}; rustc rebuilt {wanted}')


def locked_packages(lock):
    """The registry packages of a Cargo.lock: name, version and archive checksum."""
    import tomllib
    packages = []
    for package in tomllib.loads(lock.read_text()).get('package', []):
        if package.get('source', '').startswith('registry+'):
            packages.append((package['name'], package['version'], package['checksum']))
    return packages


def human_diagnostics(stderr):
    """The header, code and primary position of each human diagnostic."""
    found = []
    lines = stderr.splitlines()
    for index, line in enumerate(lines):
        header = HUMAN_HEADER.match(line)
        if not header:
            continue
        arrow = ARROW.match(lines[index + 1]) if index + 1 < len(lines) else None
        if line.startswith('error: aborting due to') or 'warning emitted' in line or 'warnings emitted' in line:
            continue
        found.append({'level': header[1], 'code': header[3], 'file': arrow[1] if arrow else None,
                      'position': ':'.join(arrow.groups()) if arrow else None})
    return found


def short_diagnostics(stderr):
    found = []
    for line in stderr.splitlines():
        match = SHORT_LINE.match(line)
        if match:
            found.append({'level': match[4], 'code': match[6], 'file': match[1]})
    return found


def json_diagnostics(stderr):
    """rustc's message objects: every line one well-formed object."""
    found = []
    for line in stderr.splitlines():
        message = json.loads(line)
        kind = message.get('$message_type') if isinstance(message, dict) else None
        if kind in OTHER_MESSAGES:
            if any(key not in message for key in OTHER_MESSAGES[kind]):
                raise ValueError(f'missing keys in {line[:200]}')
            continue
        if kind != 'diagnostic' or any(key not in message for key in JSON_KEYS):
            raise ValueError(f'missing keys in {line[:200]}')
        if not isinstance(message['rendered'], str) or not isinstance(message['spans'], list):
            raise ValueError(f'malformed message {line[:200]}')
        for span in message['spans']:
            if any(key not in span for key in SPAN_KEYS) or span['line_start'] < 1 or span['column_start'] < 1:
                raise ValueError(f'malformed span {span}')
        text = message['message']
        if text.startswith('aborting due to') or text.endswith(('warning emitted', 'warnings emitted')):
            continue
        if message['level'] not in ('error', 'warning'):
            continue
        primary = [span['file_name'] for span in message['spans'] if span['is_primary']]
        code = message['code']['code'] if message['code'] else None
        found.append({'level': message['level'], 'code': code if code and code.startswith('E') else None,
                      'file': primary[0] if primary else None})
    return found


def summary_closes(stderr, format_name):
    if format_name == 'json':
        return any(json.loads(line).get('message', '').startswith('aborting due to')
                   for line in stderr.splitlines())
    return any(line.startswith('error: aborting due to') for line in stderr.splitlines())


def main(argv=None):
    quiet_crash_reports()
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--app', default=str(ROOT / 'dev/rustgm'),
                        help='the candidate; a sysroot is laid out beside it unless it has one')
    parser.add_argument('--jobs', type=int, default=int(os.environ.get('RUSTGM_TEST_JOBS', '2')))
    parser.add_argument('--family', action='append', choices=FAMILIES, help='run only these families')
    parser.add_argument('--case', action='append', help='run only these cases, by name')
    parser.add_argument('--fresh-oracle', action='store_true',
                        help='ask the pinned toolchain again instead of its recorded results')
    parser.add_argument('--evidence-root', type=Path, default=ROOT / 'obj/tests')
    args = parser.parse_args(argv)
    try:
        if args.jobs < 1:
            raise ValueError('jobs must be positive')
        suite, outcomes = load()
        expected = expected_rows(outcomes)
        families = set(args.family or suite['families'])
        selected = set(args.case or ())
        work = (args.evidence_root / NAME / str(time.time_ns())).resolve()
        work.mkdir(parents=True)
        refresh = args.fresh_oracle or os.environ.get('RUSTGM_RUSTC_ORACLE') == 'fresh'
        grader = Grader(args.app, outcomes, work, args.jobs, refresh)
        app_sha = sha256(grader.app.read_bytes())
        if sha256(grader.rustgm.read_bytes()) != app_sha:
            raise ValueError(f'{grader.rustgm} is not the candidate {grader.app}')
        started = time.monotonic()

        def wanted(family, case):
            return family in families and (not selected or case['name'] in selected)

        tasks = []
        for case in outcomes['workspaces']:
            family = 'real-graphs' if case.get('registry') else 'workspaces'
            if wanted(family, case) or (case.get('rebuilds') and wanted('rebuilds', case)):
                tasks.append((grader.workspace_case, case))
        tasks += [(grader.failure_case, case) for case in outcomes['failures'] if wanted('failures', case)]
        for family in ('options', 'direct', 'diagnostics'):
            tasks += [(lambda case, family=family: grader.command_case(family, case), case)
                      for case in outcomes[family] if wanted(family, case)]
        if not tasks:
            raise ValueError('no case selected')
        with ThreadPoolExecutor(max_workers=args.jobs) as pool:
            list(pool.map(lambda task: task[0](task[1]), tasks))
        filtered = bool(args.family or args.case)
        actual = sorted(assignment_checks.case_id('cargo', row) for row in grader.rows)
        passed = sum(row['passed'] for row in grader.rows)
        complete = bool(actual) and len(actual) == len(set(actual)) and (filtered or actual == expected)
        ok = complete and passed == len(grader.rows) and sha256(grader.app.read_bytes()) == app_sha
        result = {'schema': 1, 'stage': NAME, 'app': str(grader.app), 'app_sha256': app_sha,
                  'families': sorted(families), 'scope': 'filtered' if filtered else 'full',
                  'passed': ok, 'expected_rows': expected, 'oracle_hits': grader.oracle.hits,
                  'failed': [assignment_checks.case_id('cargo', row) for row in grader.rows
                             if not row['passed']],
                  'seconds': round(time.monotonic() - started, 3),
                  'rows': sorted(grader.rows, key=lambda row: (row['family'], row['name']))}
        (work / 'results.json').write_text(json.dumps(result, indent=2) + '\n')
        if ok:
            for child in work.iterdir():
                if child.is_dir():
                    shutil.rmtree(child)
        print(f'{NAME}: {passed}/{len(grader.rows)} in {result["seconds"]:.1f}s '
              f'({grader.oracle.hits} recorded rustc results)')
        print(f'Evidence: {work}')
        return 0 if ok else 1
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        print(f'{NAME} grading error: {error}', file=sys.stderr)
        return 2


if __name__ == '__main__':
    sys.exit(main())
