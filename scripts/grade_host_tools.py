#!/usr/bin/env python3
"""Grade a host-tools stage (PA36, PA38, PA39): build scripts and procedural-macro
hosts compiled by RustGM, and the expansions and programs that use them.

`STAGE/tests/outcomes.json` declares every case before any reference exists.
`scripts/host_tools_oracle.py` then records the pinned rustc's results as the
references, under `STAGE/tests/oracles/`, and their hashes in
`STAGE/tests/oracles.json`. This grader builds every host tool with the
candidate (cached by identity, `scripts/host_tools.py`) and compares:

- **scripts:** each build script's status, directives, generated files and
  compiler probes with the rustc-built script's; PA34's driver then replays
  with the RustGM-built script
- **macros:** each macro crate's host, over original crates configured by the
  RustGM-built scripts
- **expansions:** `--emit-expanded-crate` cases, whose `OUT` literal (or the
  declared `constants`, one per line) equals what the rustc-built program
  prints, and whose failures are diagnosed
- **programs:** native programs whose output equals the rustc-built ones'
- **identity** and **scaling** checks
"""
import argparse
import assignment_checks
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))

import backend  # noqa: E402
from resource_runner import quiet_crash_reports  # noqa: E402
import build_environment  # noqa: E402
import build_self_hosting as whole  # noqa: E402
import grade_pa34_driver  # noqa: E402
import host_tools  # noqa: E402
import proc_macro_host  # noqa: E402
import setup_rust_src  # noqa: E402

NAME = 'pa38'
STAGE = ROOT / NAME
TESTS = STAGE / 'tests'
TARGET = 'x86_64-unknown-linux-gnu'
PROBE = ROOT / 'scripts/script_probe.py'
GENERATED = host_tools.CACHE / 'generated'
COMPILE_TIMEOUT = 600
RUN_TIMEOUT = 60
VALUE = re.compile(r'^value (\d+) string \d+ \d+ \d+ "(.*)"$')


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def select(stage):
    """Grade `stage`, a host-tools assignment such as `pa38` or `pa39`."""
    global NAME, STAGE, TESTS
    if stage not in setup_rust_src.HOST_TOOL_CRATES:
        raise ValueError(f'{stage}: not a host-tools stage')
    NAME, STAGE = stage, ROOT / stage
    TESTS = STAGE / 'tests'


def load():
    outcomes = json.loads((TESTS / 'outcomes.json').read_text())
    if outcomes.get('schema') != 1 or outcomes.get('stage') != NAME:
        raise ValueError(f'{NAME}: malformed outcomes')
    declared = set()
    for script in outcomes['scripts']:
        if 'package' in script and script['package'].startswith('tests/'):
            declared.add(f"{script['package']}/build.rs")
    for library in outcomes['libraries'].values():
        if 'package' in library:
            declared.add(f"{library['package']}/{library['root']}")
    for macro in outcomes['macros']:
        if 'package' in macro:
            declared.add(f"{macro['package']}/src/lib.rs")
    for case in outcomes['expansions']:
        declared.add(f"tests/expansion/{case['name']}.rs")
    for program in outcomes['programs']:
        declared.add(f"tests/native/{program['name']}.rs")
    present = {path.relative_to(STAGE).as_posix() for path in TESTS.rglob('*.rs')}
    if present != declared:
        raise ValueError(f'{NAME}: declared and present sources differ: {sorted(present ^ declared)}')
    if names := outcomes.get('prerequisite_scripts'):
        # The macro libraries consume build outputs. Only PA36 grades the scripts.
        source = json.loads((ROOT / 'pa36/tests/outcomes.json').read_text())
        scripts = {entry['name']: entry for entry in source['scripts'] if 'crate' in entry}
        if (outcomes['scripts'] or len(set(names)) != len(names) or not set(names) <= scripts.keys()
                or set(names) != {lib['script'] for lib in outcomes['libraries'].values() if 'script' in lib}):
            raise ValueError(f'{NAME}: invalid prerequisite build scripts')
        outcomes['scripts'] = [scripts[name] for name in names]
    return outcomes


def oracles():
    receipt = json.loads((TESTS / 'oracles.json').read_text())
    if receipt.get('outcomes_sha256') != sha256((TESTS / 'outcomes.json').read_bytes()):
        raise ValueError(f'{NAME}: the oracles were recorded for other outcomes')
    present = {path.relative_to(STAGE).as_posix()
               for path in (TESTS / 'oracles').rglob('*') if path.is_file()}
    if present != set(receipt['files']):
        raise ValueError(f'{NAME}: the oracle files differ from their receipt')
    for relative, digest in receipt['files'].items():
        if sha256((STAGE / relative).read_bytes()) != digest:
            raise ValueError(f'{NAME}: oracle {relative} differs from its recorded hash')
    return receipt


def package_dir(entry):
    """A script's or library's package root: an original crate or a fixture."""
    if 'crate' in entry:
        vendor = setup_rust_src.ensure_vendor_crates(
            ROOT, crates=setup_rust_src.HOST_TOOL_CRATES[NAME])
        return vendor / entry['crate']
    return (STAGE / entry['package']).resolve(strict=True)


def package_environment(entry, package):
    """Cargo's package environment for a crate's compiles and its script run: an
    original crate's from its manifest; a fixture package, which has none,
    declares its folder's name and version 0.0.0."""
    if 'crate' in entry:
        identity = re.fullmatch(r'(.+?)-(\d+\.\d+\.\d+.*)', package.name)
        if identity is None:
            raise ValueError(f'crate folder {package.name} lacks its version')
        return build_environment.package_environment(
            SimpleNamespace(root=package, name=identity[1], version=identity[2]))
    environment = {'CARGO_MANIFEST_DIR': str(package), 'CARGO_PKG_NAME': package.name,
                   'CARGO_PKG_VERSION': '0.0.0', 'CARGO_PKG_AUTHORS': ''}
    for key, value in (('MAJOR', '0'), ('MINOR', '0'), ('PATCH', '0'), ('PRE', '')):
        environment['CARGO_PKG_VERSION_' + key] = value
    return environment


def crate_environment(entry, package, name):
    """The environment Cargo gives one crate's compile."""
    return {**package_environment(entry, package), 'CARGO_CRATE_NAME': name}


def feature_cfgs(features):
    return [f'feature="{feature}"' for feature in features]


def script_environment(entry, package, out_dir, log, compiler):
    """PA34's declared environment for one script run."""
    environment = {
        'PATH': '/usr/bin:/bin', 'LANG': 'C.UTF-8', 'OUT_DIR': str(out_dir),
        'TARGET': TARGET, 'HOST': TARGET, 'NUM_JOBS': '1', 'OPT_LEVEL': '0',
        'DEBUG': 'false', 'PROFILE': 'debug', 'CARGO_ENCODED_RUSTFLAGS': '',
        **package_environment(entry, package), 'CARGO_CFG_TARGET_OS': 'linux',
        'CARGO_CFG_TARGET_ARCH': 'x86_64', 'CARGO_CFG_TARGET_POINTER_WIDTH': '64',
        'CARGO_CFG_TARGET_ENDIAN': 'little', 'CARGO_CFG_TARGET_FAMILY': 'unix',
        'CARGO_CFG_UNIX': '', 'CARGO_CFG_PANIC': 'abort',
        'CARGO_CFG_FEATURE': ','.join(entry['features']),
        'RUSTC': str(PROBE), 'RUSTGM_PROBE_COMPILER': str(compiler),
        'RUSTGM_PROBE_SHA256': whole.digest(compiler), 'RUSTGM_PROBE_LOG': str(log),
    }
    for feature in entry['features']:
        environment['CARGO_FEATURE_' + feature.upper().replace('-', '_')] = '1'
    return environment


def pinned_rustc():
    path = subprocess.check_output(['rustup', 'which', '--toolchain', '1.98.0', 'rustc'],
                                   text=True, timeout=30).strip()
    return Path(path).resolve(strict=True)


def run_script(executable, entry, work):
    """Run one script under the contract; its observable results."""
    package = package_dir(entry)
    if work.exists():
        shutil.rmtree(work)
    out_dir = work / 'out'
    out_dir.mkdir(parents=True)
    log = work / 'probes.jsonl'
    log.touch()
    environment = script_environment(entry, package, out_dir, log, pinned_rustc())
    result = subprocess.run([str(executable)], cwd=package, env=environment, capture_output=True,
                            timeout=RUN_TIMEOUT, check=False)
    files = {path.relative_to(out_dir).as_posix(): sha256(path.read_bytes())
             for path in sorted(out_dir.rglob('*')) if path.is_file()}
    # A probe writes under the run's own OUT_DIR; the path is not an answer.
    probes = [json.loads(line.replace(str(out_dir), '$OUT_DIR'))
              for line in log.read_text().splitlines()]
    status = result.returncode if result.returncode >= 0 else 'failure'
    return {'status': status, 'stdout': result.stdout.decode(errors='replace'),
            'stderr': result.stderr.decode(errors='replace'), 'files': files,
            'probes': probes, 'out_dir': out_dir}


def script_outcome(entry, observed):
    """The declared outcome: status and stderr; oracles compare the rest."""
    declared = entry['status']
    status = observed['status']
    if declared == 'failure':
        if status == 0:
            raise ValueError('the script succeeded; it is declared to fail')
    elif status != declared:
        raise ValueError(f'the script exited {status}, declared {declared}')
    for piece in entry.get('stderr_contains', []):
        if piece not in observed['stderr']:
            raise ValueError(f'the script\'s stderr lacks {piece!r}')


def comparable(entry, observed):
    """What a RustGM-built script must share with the rustc-built one. A
    script declared to fail may fail differently: a panic exits 101 under
    unwinding and dies of SIGABRT under the course's abort profile."""
    status = 'failure' if entry['status'] == 'failure' else observed['status']
    return {'status': status, 'stdout': observed['stdout'], 'files': observed['files'],
            'probes': [{key: row.get(key) for key in ('arguments', 'input', 'state', 'status')}
                       for row in observed['probes']]}


def generated_store(out_dir):
    """A content-addressed copy of a script's generated files, so that an
    `OUT_DIR` path is part of a tool's identity only through its content."""
    rows = sorted((path.relative_to(out_dir).as_posix(), sha256(path.read_bytes()))
                  for path in out_dir.rglob('*') if path.is_file())
    folder = GENERATED / sha256(json.dumps(rows).encode())[:32]
    if not folder.is_dir():
        GENERATED.parent.mkdir(parents=True, exist_ok=True)
        staging = Path(tempfile.mkdtemp(dir=GENERATED.parent, prefix='generated-'))
        for relative, _ in rows:
            (staging / relative).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(out_dir / relative, staging / relative)
        folder.parent.mkdir(parents=True, exist_ok=True)
        try:
            staging.rename(folder)
        except OSError:
            shutil.rmtree(staging)
    return folder


def directives(stdout):
    """A script's `rustc-cfg` and `rustc-env` directives, in order."""
    cfgs, environment = [], {}
    for line in stdout.splitlines():
        for prefix in ('cargo::', 'cargo:'):
            if line.startswith(prefix):
                rest = line[len(prefix):]
                if rest.startswith('rustc-cfg='):
                    cfgs.append(rest[len('rustc-cfg='):])
                elif rest.startswith('rustc-env='):
                    key, _, value = rest[len('rustc-env='):].partition('=')
                    environment[key] = value
                break
    return cfgs, environment


class Grader:
    def __init__(self, app, outcomes, receipt, work, jobs):
        self.app = Path(app).resolve(strict=True)
        self.outcomes, self.receipt, self.work, self.jobs = outcomes, receipt, work, jobs
        self.scripts, self.hosts, self.rows = {}, {}, []

    def record(self, family, name, error=None, **fields):
        row = {'family': family, 'name': name, 'passed': error is None, **fields}
        if error is not None:
            row['error'] = str(error)
        self.rows.append(row)
        verdict = 'PASS' if error is None else f'FAIL — {error}'
        print(f'{NAME}/{family}/{name}: {verdict}', flush=True)

    # Build scripts ---------------------------------------------------------
    def script(self, entry):
        package = package_dir(entry)
        relative = f"scripts/{entry['name']}/build.rs"
        guest = {'name': 'app', 'edition': entry['edition'], 'path': relative,
                 'cfg': feature_cfgs(entry['features'])}
        tool = host_tools.build(f"script-{entry['name']}", [guest],
                                {relative: package / 'build.rs'}, self.app,
                                timeout=COMPILE_TIMEOUT)
        observed = run_script(tool['executable']['path'], entry,
                              self.work / 'scripts' / entry['name'])
        script_outcome(entry, observed)
        expected = json.loads((TESTS / 'oracles/scripts' / f"{entry['name']}.json").read_text())
        actual = comparable(entry, observed)
        for key in ('status', 'stdout', 'files', 'probes'):
            if actual[key] != expected[key]:
                raise ValueError(f'{key} differs from the rustc-built script: '
                                 f'{actual[key]!r} != {expected[key]!r}'[:600])
        return tool, observed

    def run_scripts(self):
        def task(entry):
            try:
                tool, observed = self.script(entry)
                self.scripts[entry['name']] = observed
                if self.outcomes.get('prerequisite_scripts'):
                    return
                self.record('scripts', entry['name'], identity=tool['identity'],
                            cached=tool['cached'], executable=tool['executable']['sha256'])
            except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
                if self.outcomes.get('prerequisite_scripts'):
                    raise ValueError(f"prerequisite {entry['name']}: {error}") from error
                self.record('scripts', entry['name'], error)
        with ThreadPoolExecutor(max_workers=self.jobs) as pool:
            list(pool.map(task, self.outcomes['scripts']))
        if any(entry['name'] == 'pa34-driver' for entry in self.outcomes['scripts']):
            self.pa34_driver()

    def pa34_driver(self):
        """PA34's driver, replayed twice with its RustGM-built script."""
        name = 'pa34-driver'
        if name not in self.scripts:
            self.record('scripts', 'pa34-driver-replay', 'its script did not pass')
            return
        try:
            tool = next(row for row in self.rows if row['name'] == name and row['family'] == 'scripts')
            folder = host_tools.CACHE / tool['identity']
            executable = host_tools.cached(folder)['executable']['path']
            tools = backend.load_tools(('cppgm',))
            fixture = ROOT / 'pa34/tests/build-driver'
            with tempfile.TemporaryDirectory(dir=self.work, prefix='pa34-driver-') as scratch:
                first = grade_pa34_driver.run_once(self.app, fixture, Path(scratch) / 'a', tools,
                                                   Path(executable))
                second = grade_pa34_driver.run_once(self.app, fixture, Path(scratch) / 'b', tools,
                                                    Path(executable))
            if first != second:
                raise ValueError('the replay is not deterministic')
            self.record('scripts', 'pa34-driver-replay', **first)
        except (OSError, ValueError, KeyError, StopIteration, subprocess.SubprocessError) as error:
            self.record('scripts', 'pa34-driver-replay', error)

    # Libraries and macro hosts ----------------------------------------------
    def library_guest(self, name):
        """A library crate's guest, configured by its RustGM-built script."""
        library = self.outcomes['libraries'][name]
        package = package_dir(library)
        cfg = feature_cfgs(library['features'])
        environment = crate_environment(library, package, name)
        if library.get('script'):
            observed = self.scripts.get(library['script'])
            if observed is None:
                raise ValueError(f"library {name} lacks its script {library['script']}")
            cfgs, variables = directives(observed['stdout'])
            cfg += cfgs
            environment.update(variables)
            environment['OUT_DIR'] = str(generated_store(observed['out_dir']))
        root = Path(library['root'])
        folder = f'crates/{name}/{root.parent.as_posix()}'
        guest = {'name': name, 'edition': library['edition'],
                 'path': f'crates/{name}/{root.as_posix()}', 'cfg': cfg, 'env': environment}
        return guest, {folder: package / root.parent}

    def libraries(self, names):
        """Guests in dependency order for these libraries and their inputs."""
        ordered, inputs = [], {}

        def visit(name):
            if name in [guest['name'] for guest in ordered]:
                return
            for dependency in self.outcomes['libraries'][name].get('dependencies', []):
                visit(dependency)
            guest, folders = self.library_guest(name)
            ordered.append(guest)
            inputs.update(folders)

        for name in names:
            visit(name)
        return ordered, inputs

    def library_macros(self, guests):
        """Each library guest's own macro crates, selected for that guest only."""
        arguments = []
        for guest in guests:
            for macro in self.outcomes['libraries'][guest['name']].get('macros', []):
                record = self.hosts.get(macro)
                if record is None:
                    raise ValueError(f'macro crate {macro} has no host')
                selection = f"{guest['name']}={macro}="
                arguments += ['--source-guest-proc-macro-extern',
                              selection + record['interface']['path'],
                              '--source-guest-proc-macro-host',
                              selection + record['executable']['path']]
        return arguments

    def inner_macros(self, macro):
        """The macro crates used by the libraries a macro crate depends on."""
        seen, found = set(), set()

        def visit(name):
            if name not in seen:
                seen.add(name)
                library = self.outcomes['libraries'][name]
                for dependency in library.get('dependencies', []):
                    visit(dependency)
                found.update(library.get('macros', []))

        for name in macro.get('dependencies', []):
            visit(name)
        return found

    def host(self, macro):
        guests, inputs = self.libraries(macro.get('dependencies', []))
        # A library this crate uses may itself use macros. Their hosts, built
        # first, expand it inside this host's own graph session.
        arguments = self.library_macros(guests)
        name = macro['name']
        package = package_dir(macro)
        graph = {'crate': name, 'guests': [*guests, {
            'name': name, 'edition': macro['edition'], 'path': f'macros/{name}/src/lib.rs',
            'cfg': feature_cfgs(macro.get('features', [])),
            'env': crate_environment(macro, package, name)}]}
        inputs[f'macros/{name}/src'] = package / 'src'
        # A checkout that also includes PA40 must still exercise the
        # pre-unwind host and its panic hook in PA38 and PA39.
        return proc_macro_host.build_graph(graph, inputs, self.app, timeout=COMPILE_TIMEOUT,
                                           arguments=arguments, panic_strategy='abort')

    def run_hosts(self):
        def task(macro):
            try:
                record = self.host(macro)
                self.hosts[macro['name']] = record
                self.record('macros', macro['name'], identity=record['identity'],
                            cached=record['cached'], interface=record['interface']['sha256'],
                            executable=record['executable']['sha256'])
            except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
                self.record('macros', macro['name'], error)
        # Each round builds the hosts whose own macro crates have been tried.
        pending = list(self.outcomes['macros'])
        with ThreadPoolExecutor(max_workers=self.jobs) as pool:
            while pending:
                tried = {row['name'] for row in self.rows if row['family'] == 'macros'}
                ready = [macro for macro in pending if self.inner_macros(macro) <= tried]
                if not ready:
                    for macro in pending:
                        self.record('macros', macro['name'], 'its macro crates are undeclared or cyclic')
                    return
                list(pool.map(task, ready))
                pending = [macro for macro in pending if macro not in ready]

    def procedural_arguments(self, macros, hosts=None):
        arguments = []
        for name in macros:
            record = self.hosts.get(name)
            if record is None:
                raise ValueError(f'macro crate {name} has no host')
            executable = record['executable']['path']
            selected = (hosts or {}).get(name)
            if selected == 'missing':
                executable = str(self.work / 'missing-host')
            elif selected is not None:
                executable = self.hosts[selected]['executable']['path']
            arguments += ['--proc-macro-extern', f"{name}={record['interface']['path']}",
                          '--proc-macro-host', f'{name}={executable}']
        return arguments

    # Expansions -------------------------------------------------------------
    def expansion(self, case):
        # A failure found after expansion, such as an unresolved name, needs a
        # later view of the same single crate.
        command = [str(self.app), case.get('mode', '--emit-expanded-crate'), '--edition=2021',
                   *self.procedural_arguments(case['macros'], case.get('host'))]
        if 'timeout' in case:
            command += ['--proc-macro-timeout', str(case['timeout'])]
        command.append(f"tests/expansion/{case['name']}.rs")
        environment = {'PATH': '/usr/bin:/bin', 'LANG': 'C.UTF-8', **case.get('env', {})}
        started = time.monotonic()
        result = subprocess.run(command, cwd=STAGE, env=environment, capture_output=True,
                                timeout=COMPILE_TIMEOUT, check=False)
        seconds = round(time.monotonic() - started, 3)
        stderr = result.stderr.decode(errors='replace')
        if result.returncode != case['status']:
            raise ValueError(f"exit {result.returncode}, declared {case['status']}: {stderr[:400]}")
        for piece in case.get('stderr_contains', []):
            if piece not in stderr:
                raise ValueError(f'stderr lacks {piece!r}: {stderr[:400]}')
        if case['status'] == 0:
            if stderr and not case.get('stderr_contains'):
                raise ValueError(f'unexpected stderr: {stderr[:400]}')
            # The rustc-built program prints each named constant on its own line.
            view = result.stdout.decode()
            names = case.get('constants')
            value = (constant(view, 'OUT') if names is None
                     else ''.join(constant(view, name) + '\n' for name in names))
            expected = (TESTS / 'oracles/expansion' / f"{case['name']}.out").read_text()
            if value != expected:
                raise ValueError(f'OUT differs from the rustc-built program\'s: {first_difference(value, expected)}')
        return seconds

    def run_expansions(self):
        def task(case):
            try:
                seconds = self.expansion(case)
                self.record('expansions', case['name'], seconds=seconds)
            except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
                self.record('expansions', case['name'], error)
        with ThreadPoolExecutor(max_workers=self.jobs) as pool:
            list(pool.map(task, self.outcomes['expansions']))

    # Native programs ----------------------------------------------------------
    def program(self, program):
        guests, inputs = self.libraries(program.get('crates', []))
        relative = f"programs/{program['name']}.rs"
        inputs[relative] = TESTS / 'native' / f"{program['name']}.rs"
        arguments = [*self.library_macros(guests),
                     *self.procedural_arguments(program.get('macros', []))]
        guests.append({'name': 'app', 'edition': '2021', 'path': relative, 'cfg': []})
        configuration = host_tools.session(guests, arguments)
        folder = self.work / 'programs' / program['name']
        if folder.exists():
            shutil.rmtree(folder)
        folder.mkdir(parents=True)
        sources = host_tools.tree(inputs, folder / 'sources')
        if 'compile_stderr' in program:
            # A program the strict build must refuse with this message.
            try:
                host_tools.compile_program(configuration, sources, folder, self.app,
                                           COMPILE_TIMEOUT, 1)
            except ValueError:
                stderr = (folder / 'target/compile.stderr').read_text(errors='replace')
                if program['compile_stderr'] not in stderr:
                    raise ValueError(f"compile stderr lacks {program['compile_stderr']!r}: "
                                     f'{stderr[:400]}') from None
                shutil.rmtree(sources)
                return None
            raise ValueError('the strict build succeeded; declared a refusal')
        linked, seconds = host_tools.compile_program(configuration, sources, folder, self.app,
                                                     COMPILE_TIMEOUT, 1)
        shutil.rmtree(sources)
        expected = (TESTS / 'oracles/native' / f"{program['name']}.stdout").read_bytes()
        with tempfile.TemporaryDirectory(dir=folder, prefix='run-') as run:
            result = subprocess.run([linked['path']], cwd=run, env={}, capture_output=True,
                                    timeout=RUN_TIMEOUT, check=False)
        if result.returncode != program['status']:
            raise ValueError(f"exit {result.returncode}, declared {program['status']}")
        if result.stdout != expected:
            raise ValueError(f'stdout differs from the rustc-built program\'s: '
                             f'{result.stdout[:300]!r} != {expected[:300]!r}')
        if result.stderr:
            raise ValueError(f'unexpected stderr {result.stderr[:200]!r}')
        Path(linked['path']).unlink()
        return seconds

    def run_programs(self):
        def task(program):
            try:
                seconds = self.program(program)
                self.record('programs', program['name'], compile_seconds=seconds)
            except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
                self.record('programs', program['name'], error)
        with ThreadPoolExecutor(max_workers=self.jobs) as pool:
            list(pool.map(task, self.outcomes['programs']))

    # Identity and scaling -----------------------------------------------------
    def identity(self):
        """A host's key follows its compiler, plan and sources, and nothing else."""
        try:
            macro = next(entry for entry in self.outcomes['macros'] if entry['name'] == 'introspect')
            source = (STAGE / macro['package'] / 'src').resolve(strict=True)
            guests = [{'name': 'introspect', 'edition': '2021',
                       'path': 'macros/introspect/src/lib.rs', 'cfg': []}]
            configuration = host_tools.session(guests)
            with tempfile.TemporaryDirectory(dir=self.work) as scratch:
                changed = Path(scratch) / 'src'
                shutil.copytree(source, changed)
                same = host_tools.identity(configuration, {'m': source}, self.app)
                again = host_tools.identity(configuration, {'m': source}, self.app)
                (changed / 'lib.rs').write_text((changed / 'lib.rs').read_text() + '\n// changed\n')
                edited = host_tools.identity(configuration, {'m': changed}, self.app)
            featured = host_tools.identity(
                host_tools.session([{**guests[0], 'cfg': ['feature="extra"']}]),
                {'m': source}, self.app)
            if same != again or same == edited or same == featured:
                raise ValueError('a host key ignores its inputs or depends on something else')
            keys = {row['identity'] for row in self.rows if row['family'] == 'macros' and row['passed']}
            if len(keys) != len([row for row in self.rows if row['family'] == 'macros' and row['passed']]):
                raise ValueError('two macro crates share one host key')
            self.record('identity', 'host-keys')
        except (OSError, ValueError, KeyError, StopIteration) as error:
            self.record('identity', 'host-keys', error)

    def scaling(self):
        """Echoing N tokens through a host costs time linear in N."""
        settings = self.outcomes['scaling']
        try:
            timings = {}
            folder = self.work / 'scaling'
            folder.mkdir(parents=True, exist_ok=True)
            for count in settings['tokens']:
                tokens = ' '.join(f't{index} +' for index in range(count // 2))
                for label, text in (('echo', f'introspect::echo! {{ const OUT: &str = stringify!({tokens}); }}\n'),
                                    ('plain', f'const OUT: &str = stringify!({tokens});\n')):
                    path = folder / f'{label}-{count}.rs'
                    path.write_text(text)
                    started = time.monotonic()
                    result = subprocess.run(
                        [str(self.app), '--emit-expanded-crate', '--edition=2021',
                         *self.procedural_arguments(['introspect']), str(path)],
                        capture_output=True, timeout=COMPILE_TIMEOUT, check=False)
                    elapsed = time.monotonic() - started
                    if result.returncode:
                        raise ValueError(f'{label} of {count} tokens failed: {result.stderr[:300]!r}')
                    timings[(label, count)] = (elapsed, constant(result.stdout.decode(), 'OUT'))
                if timings[('echo', count)][1] != timings[('plain', count)][1]:
                    raise ValueError(f'echo of {count} tokens differs from the tokens themselves')
            small, large = min(settings['tokens']), max(settings['tokens'])
            growth = (timings[('echo', large)][0] - timings[('plain', large)][0]) / max(
                timings[('echo', small)][0] - timings[('plain', small)][0], 0.05)
            bound = settings['max_ratio'] * large / small
            if growth > bound:
                raise ValueError(f'host cost grew {growth:.1f}x for {large // small}x tokens (bound {bound:.0f}x)')
            self.record('scaling', 'echo', seconds={f'{label}-{count}': round(value[0], 3)
                                                    for (label, count), value in timings.items()},
                        growth=round(growth, 2))
        except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
            self.record('scaling', 'echo', error)


def first_difference(observed, expected):
    """The first line where two outputs differ, numbered from 1."""
    observed, expected = observed.splitlines(), expected.splitlines()
    for number, (left, right) in enumerate(zip(observed, expected), 1):
        if left != right:
            return f'line {number}: {left!r} != {right!r}'
    return f'{len(observed)} lines != {len(expected)} lines'


def constant(view, name):
    """The string literal a constant names in an expanded-crate view."""
    lines = view.splitlines()
    item = next((line for line in lines if re.match(rf'^item \d+ "{name}" .* const \d+ \d+$', line)), None)
    if item is None:
        raise ValueError(f'the view has no constant {name}')
    node = item.split()[-1]
    literal = next((line for line in lines if re.match(rf'^node {node} \d+ \d+ literal \d+$', line)), None)
    if literal is None:
        raise ValueError(f'constant {name} is not a literal in the view')
    index = literal.split()[-1]
    start = lines.index(literal)
    for line in lines[start:]:
        match = VALUE.match(line)
        if match and match.group(1) == index:
            return decode(match.group(2))
    raise ValueError(f'constant {name} has no string value')


def decode(text):
    out, index = [], 0
    while index < len(text):
        character = text[index]
        if character != '\\':
            out.append(character)
            index += 1
            continue
        escape = text[index + 1]
        if escape == 'u':
            close = text.index('}', index)
            out.append(chr(int(text[index + 3:close], 16)))
            index = close + 1
            continue
        out.append({'n': '\n', 't': '\t', 'r': '\r', '0': '\0'}.get(escape, escape))
        index += 2
    return ''.join(out)


FAMILIES = ('scripts', 'macros', 'expansions', 'programs', 'identity', 'scaling')


def main(argv=None):
    quiet_crash_reports()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--app', default=str(ROOT / 'obj/rust/release/rustgm'))
    parser.add_argument('--stage', default='pa38', help='the host-tools stage to grade')
    parser.add_argument('--jobs', type=int, default=int(os.environ.get('RUSTGM_TEST_JOBS', '2')))
    parser.add_argument('--family', action='append', choices=FAMILIES,
                        help='run only these families (scripts and macros run when later ones need them)')
    parser.add_argument('--case', action='append', help='run only these expansion or program cases')
    parser.add_argument('--evidence-root', type=Path, default=ROOT / 'obj/tests')
    args = parser.parse_args(argv)
    try:
        select(args.stage)
        declared = json.loads((TESTS / 'suite.json').read_text())['families']
        outcomes = load()
        receipt = oracles()
        expected = assignment_checks.host_rows(outcomes, declared)
        filtered = bool(args.case or args.family)
        if args.jobs < 1 or set(args.family or ()) - set(declared):
            raise ValueError("require positive jobs and declared host-tool families")
        if args.case:
            available = {case["name"] for family in ("expansions", "programs")
                         if family in (args.family or declared) for case in outcomes[family]}
            if set(args.case) - available:
                raise ValueError(f"unknown or excluded host-tool cases: {sorted(set(args.case) - available)}")
            for family in ('expansions', 'programs'):
                outcomes[family] = [case for case in outcomes[family] if case['name'] in args.case]
        families = set(args.family or declared)
        work = (args.evidence_root / NAME / str(time.time_ns())).resolve()
        work.mkdir(parents=True)
        grader = Grader(args.app, outcomes, receipt, work, args.jobs)
        app_sha = whole.digest(grader.app)
        started = time.monotonic()
        if families & {'scripts', 'macros', 'expansions', 'programs', 'scaling'}:
            grader.run_scripts()
        if families & {'macros', 'expansions', 'programs', 'identity', 'scaling'}:
            grader.run_hosts()
        if 'expansions' in families:
            grader.run_expansions()
        if 'programs' in families:
            grader.run_programs()
        if 'identity' in families:
            grader.identity()
        if 'scaling' in families:
            grader.scaling()
        passed = sum(row['passed'] for row in grader.rows)
        actual = [assignment_checks.case_id("host-tools", row) for row in grader.rows]
        complete = (bool(actual) and len(actual) == len(set(actual))
                    and (filtered or sorted(actual) == expected) and whole.digest(grader.app) == app_sha)
        ok = complete and passed == len(grader.rows)
        result = {'schema': 1, 'stage': NAME, 'app': str(grader.app),
                  'app_sha256': app_sha, 'families': sorted(families),
                  'scope': 'filtered' if filtered else 'full', 'passed': ok,
                  'expected_rows': expected, 'failed': [name for name, row in zip(actual, grader.rows) if not row['passed']],
                  'seconds': round(time.monotonic() - started, 3), 'rows': grader.rows}
        (work / 'results.json').write_text(json.dumps(result, indent=2, default=str) + '\n')
        print(f'{NAME}: {passed}/{len(grader.rows)} in {result["seconds"]:.1f}s')
        print(f'Evidence: {work}')
        return 0 if ok else 1
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        print(f'{NAME} grading error: {error}', file=sys.stderr)
        return 2


if __name__ == '__main__':
    sys.exit(main())
