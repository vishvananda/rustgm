#!/usr/bin/env python3
"""A host-tools stage's oracle: what the pinned rustc builds and prints for
every case of PA36, PA38 or PA39 (`--stage`).

The outcomes in `STAGE/tests/outcomes.json` come first. This script then builds
each case with the pinned rustc 1.98.0:

- each build script, run under the same declared environment and probe
  wrapper the grader uses
- each library as an rlib, configured by its rustc-built script
- each macro crate as a proc-macro library
- each expansion case as a program that prints `OUT`, or as a crate whose
  build must fail with the declared rustc status
- each native program

It refuses to write anything when a result contradicts a declared outcome.
With `--record` it writes the references under `STAGE/tests/oracles/` and
their hashes in `STAGE/tests/oracles.json`. rustc is only an oracle here;
nothing it produces is an input to RustGM.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))

import grade_host_tools as grader  # noqa: E402



class Oracle:
    def __init__(self, outcomes, work):
        self.outcomes, self.work = outcomes, work
        self.rustc = grader.pinned_rustc()
        self.scripts, self.libraries, self.macros = {}, {}, {}
        self.files = {}

    def rustc_command(self, *arguments, env=None, cwd=None):
        environment = {'PATH': '/usr/bin:/bin', 'LANG': 'C.UTF-8', 'RUSTC_BOOTSTRAP': '1',
                       **(env or {})}
        return subprocess.run([str(self.rustc), '--cap-lints', 'allow', *arguments],
                              capture_output=True, env=environment, cwd=cwd, timeout=600,
                              check=False)

    def write(self, relative, data):
        path = grader.TESTS / 'oracles' / relative
        self.files[path.relative_to(grader.STAGE).as_posix()] = data

    def script(self, entry):
        package = grader.package_dir(entry)
        binary = self.work / 'scripts' / f"{entry['name']}-bin"
        binary.parent.mkdir(parents=True, exist_ok=True)
        cfg = [argument for setting in grader.feature_cfgs(entry['features'])
               for argument in ('--cfg', setting)]
        built = self.rustc_command(f"--edition={entry['edition']}", '--crate-name',
                                   'build_script_build', '--crate-type', 'bin', *cfg,
                                   str(package / 'build.rs'), '-o', str(binary))
        if built.returncode:
            raise ValueError(f"rustc rejects script {entry['name']}: {built.stderr.decode()[:400]}")
        observed = grader.run_script(binary, entry, self.work / 'scripts' / entry['name'])
        grader.script_outcome(entry, observed)
        self.scripts[entry['name']] = observed
        comparable = grader.comparable(entry, observed)
        self.write(f"scripts/{entry['name']}.json",
                   (json.dumps(comparable, indent=2, sort_keys=True) + '\n').encode())

    def library(self, name):
        if name in self.libraries:
            return self.libraries[name]
        library = self.outcomes['libraries'][name]
        dependencies = [self.library(dependency) for dependency in library.get('dependencies', [])]
        dependencies += [self.macros[macro] for macro in library.get('macros', [])]
        package = grader.package_dir(library)
        cfg = grader.feature_cfgs(library['features'])
        environment = grader.crate_environment(library, package, name)
        if library.get('script'):
            observed = self.scripts[library['script']]
            cfgs, variables = grader.directives(observed['stdout'])
            cfg += cfgs
            environment.update(variables)
            environment['OUT_DIR'] = str(observed['out_dir'])
        output = self.work / 'libraries' / f'lib{name}.rlib'
        output.parent.mkdir(parents=True, exist_ok=True)
        built = self.rustc_command(
            f"--edition={library['edition']}", '--crate-name', name, '--crate-type', 'rlib',
            *[argument for setting in cfg for argument in ('--cfg', setting)],
            *self.extern_arguments(dependencies), '-L', f"dependency={output.parent}",
            '-L', f"dependency={self.work / 'macros'}",
            str(package / library['root']), '-o', str(output), env=environment)
        if built.returncode:
            raise ValueError(f'rustc rejects library {name}: {built.stderr.decode()[:600]}')
        self.libraries[name] = (name, output)
        return self.libraries[name]

    @staticmethod
    def extern_arguments(pairs):
        return [argument for name, path in pairs for argument in ('--extern', f'{name}={path}')]

    def macro(self, entry):
        dependencies = [self.library(name) for name in entry.get('dependencies', [])]
        output = self.work / 'macros' / f"lib{entry['name']}.so"
        output.parent.mkdir(parents=True, exist_ok=True)
        package = grader.package_dir(entry)
        cfg = grader.feature_cfgs(entry.get('features', []))
        built = self.rustc_command(
            f"--edition={entry['edition']}", '--crate-name', entry['name'],
            '--crate-type', 'proc-macro', *self.extern_arguments(dependencies),
            *[argument for setting in cfg for argument in ('--cfg', setting)],
            '-L', f"dependency={self.work / 'libraries'}",
            # A library it uses may itself use an earlier macro crate.
            '-L', f"dependency={self.work / 'macros'}",
            str(package / 'src/lib.rs'), '-o', str(output),
            env=grader.crate_environment(entry, package, entry['name']))
        if built.returncode:
            raise ValueError(f"rustc rejects macro crate {entry['name']}: {built.stderr.decode()[:600]}")
        self.macros[entry['name']] = (entry['name'], output)

    def expansion(self, case):
        source = f"tests/expansion/{case['name']}.rs"
        externs = self.extern_arguments(self.macros[name] for name in case['macros'])
        environment = case.get('env', {})
        if case['status'] == 0:
            binary = self.work / 'expansion' / case['name']
            binary.parent.mkdir(parents=True, exist_ok=True)
            built = self.rustc_command('--edition=2021', '--cfg', 'rustc_oracle', *externs,
                                       '-L', f"dependency={self.work / 'libraries'}",
                                       source, '-o', str(binary), env=environment,
                                       cwd=grader.STAGE)
            if built.returncode:
                raise ValueError(f"rustc rejects {case['name']}: {built.stderr.decode()[:600]}")
            run = subprocess.run([str(binary)], capture_output=True, env={}, timeout=60,
                                 check=False)
            if run.returncode:
                raise ValueError(f"the rustc-built {case['name']} exits {run.returncode}")
            self.write(f"expansion/{case['name']}.out", run.stdout)
            return
        expected = case['rustc_status']
        if expected is None:
            return
        with tempfile.TemporaryDirectory(dir=self.work) as scratch:
            built = self.rustc_command('--edition=2021', '--crate-type', 'lib', *externs,
                                       '-L', f"dependency={self.work / 'libraries'}",
                                       source, '--out-dir', scratch, env=environment,
                                       cwd=grader.STAGE)
        status = built.returncode
        if status < 0 or status in (128 + signal.SIGABRT, 134):
            status = 'signal'
        if status != expected:
            raise ValueError(f"rustc exits {status} on {case['name']}, declared {expected}")

    def program(self, program):
        externs = [*self.macros_for(program), *(self.library(name) for name in program.get('crates', []))]
        binary = self.work / 'programs' / program['name']
        binary.parent.mkdir(parents=True, exist_ok=True)
        # A library's re-exported macros load their crate from `macros/`.
        built = self.rustc_command('--edition=2021', *self.extern_arguments(externs),
                                   '-L', f"dependency={self.work / 'libraries'}",
                                   '-L', f"dependency={self.work / 'macros'}",
                                   str(grader.TESTS / 'native' / f"{program['name']}.rs"), '-o', str(binary))
        if built.returncode != program.get('rustc_status', 0):
            raise ValueError(f"rustc exits {built.returncode} on program {program['name']}: "
                             f"{built.stderr.decode()[:600]}")
        if 'compile_stderr' in program:
            return
        with tempfile.TemporaryDirectory(dir=self.work) as run_dir:
            run = subprocess.run([str(binary)], capture_output=True, env={}, cwd=run_dir,
                                 timeout=60, check=False)
        if run.returncode != program['status']:
            raise ValueError(f"the rustc-built {program['name']} exits {run.returncode}")
        if run.stderr:
            raise ValueError(f"the rustc-built {program['name']} writes to stderr: {run.stderr[:200]!r}")
        self.write(f"native/{program['name']}.stdout", run.stdout)

    def macros_for(self, program):
        return [self.macros[name] for name in program.get('macros', [])]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--record', action='store_true', help='write the references and hashes')
    parser.add_argument('--stage', default='pa38', help='the host-tools stage to record')
    args = parser.parse_args()
    try:
        grader.select(args.stage)
        outcomes = grader.load()
        oracles = grader.TESTS / 'oracles'
        with tempfile.TemporaryDirectory(dir=ROOT / 'obj', prefix=f'{args.stage}-oracle-') as work:
            oracle = Oracle(outcomes, Path(work))
            for entry in outcomes['scripts']:
                oracle.script(entry)
            for entry in outcomes['macros']:
                oracle.macro(entry)
            for case in outcomes['expansions']:
                oracle.expansion(case)
            for program in outcomes['programs']:
                oracle.program(program)
            rustc = subprocess.check_output([str(oracle.rustc), '--version'], text=True).strip()
            if args.record:
                if oracles.exists():
                    shutil.rmtree(oracles)
                hashes = {}
                for relative, data in sorted(oracle.files.items()):
                    path = grader.STAGE / relative
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_bytes(data)
                    hashes[relative] = grader.sha256(data)
                receipt = {'schema': 1, 'rustc': rustc, 'files': hashes,
                           'outcomes_sha256': grader.sha256(
                               (grader.TESTS / 'outcomes.json').read_bytes())}
                (grader.TESTS / 'oracles.json').write_text(json.dumps(receipt, indent=2) + '\n')
            print(f'{args.stage} oracle: {len(oracle.files)} references from {rustc}'
                  + (' recorded' if args.record else ' (not recorded)'))
        return 0
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        print(f'{args.stage} oracle error: {error}', file=sys.stderr)
        return 1


if __name__ == '__main__':
    sys.exit(main())
