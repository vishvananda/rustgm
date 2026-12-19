#!/usr/bin/env python3
"""Compare RustGM's rustc interface with the pinned rustc (PA46, slice 1).

A maintainer check until PA46's own option, direct and workspace families
exist (docs/cargo-builds-plan.md, step 9). Every case declares its outcome
before either compiler runs; both must meet it.

- Queries: Cargo's and build scripts' `-vV` and `--print` command lines. The
  exit status and standard output must be identical, except that the sysroot
  is each compiler's own and RustGM prints no `LLVM version` line.
- Probes: compiles a build script runs to test the compiler (autocfg,
  anyhow, rustversion), from a file or standard input. The exit status and
  the names of the files left in a fresh output folder must be identical.
- Workspace (`--cargo`): the pinned Cargo checks a two-crate library
  workspace with a renamed dependency and features: it passes, a second
  check does no work, the dep-info equals rustc's but for the unit hashes,
  and a type error in the dependency fails that unit with status 101.

Usage: scripts/check_rustc_interface.py --rustgm obj/toolchain/bin/rustgm [--cargo]
`make toolchain` lays out the sysroot the compiler finds beside itself.
"""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
PINNED = Path.home() / '.rustup/toolchains/1.98.0-x86_64-unknown-linux-gnu/bin'
OUTPUT = ROOT / 'obj/parallel/rustc-interface'
TIMEOUT = 900
CARGO_QUERY = ['-', '--crate-name', '___', '--print=file-names', '--crate-type', 'bin',
               '--crate-type', 'rlib', '--crate-type', 'dylib', '--crate-type', 'cdylib',
               '--crate-type', 'staticlib', '--crate-type', 'proc-macro', '--print=sysroot',
               '--print=split-debuginfo', '--print=crate-name', '--print=cfg', '-Wwarnings']

# (arguments, expected exit status)
QUERIES = [
    (CARGO_QUERY, 0),
    (['-vV'], 0),
    (['--version'], 0),
    (['-V', '-v'], 0),
    (['--print', 'cfg'], 0),
    (['--print', 'cfg', '-C', 'opt-level=3'], 0),
    (['--print', 'cfg', '-O', '-C', 'opt-level=0'], 0),
    (['--print', 'cfg', '-C', 'opt-level=2', '-C', 'debug-assertions'], 0),
    (['--print', 'cfg', '-C', 'overflow-checks', '-C', 'panic=abort'], 0),
    (['--print', 'cfg', '--cfg', 'foo', '--cfg', 'feature="std"', '--cfg', 'bar="x y"'], 0),
    (['--print', 'cfg', '--crate-type', 'lib', '--crate-type', 'proc-macro'], 0),
    (['--print', 'cfg', '--test'], 0),
    (['--print', 'cfg', '--target', 'x86_64-unknown-linux-gnu'], 0),
    (['-', '--crate-name', 'foo', '-C', 'extra-filename=-abc', '--crate-type', 'lib',
      '--crate-type', 'bin', '--print', 'file-names'], 0),
    (['probe.rs', '--print', 'file-names', '--print', 'crate-name'], 0),
    (['-', '--print', 'crate-name', '--print', 'host-tuple', '--print', 'split-debuginfo'], 0),
    (['-', '--print', 'sysroot', '--print', 'target-libdir'], 0),
    (['--print', 'crate-name'], 1),
    (['-', '--crate-name', 'foo-bar', '--print', 'crate-name'], 1),
    (['-', '--print', 'bogus'], 1),
    (['--bogus'], 1),
    (['-Zunpretty=expanded', '-'], 1),
    (['--crate-name', 'a', '--crate-name', 'b', '-'], 1),
    (['-C', 'opt-level=9', '-'], 1),
    (['-C', 'ar=x', '-'], 1),
    (['--edition', 'future', '-'], 1),
    (['--json', 'artifacts', '--print', 'crate-name', '-'], 1),
    (['--extern', 'priv:foo=x', '-'], 1),
]

PROBE_SOURCES = {
    'sized': 'pub fn probe() { let _ = std::mem::size_of::<u128>(); }\n',
    'no_std_path': '#![no_std]\npub use core::ops::RangeInclusive as Probe;\n',
    'missing_path': 'pub use std::ops::NoSuchThing as Probe;\n',
    'type_error': 'pub fn probe() -> u32 { "no" }\n',
    'nightly_api': ('#![feature(error_generic_member_access)]\nuse core::error::Request;\n'
                    'pub fn probe(request: &mut Request<\'_>) { request.provide_ref::<str>("x"); }\n'),
    'feature': '#![feature(never_type)]\npub fn probe() {}\n',
    'library_only': 'pub fn probe() {}\n',
}

# (name, source, standard input?, environment, arguments, expected exit status)
PROBES = [
    ('autocfg-type', 'sized', True, {}, ['--crate-name', 'probe0', '--crate-type', 'lib',
                                        '--emit=llvm-ir'], 0),
    ('autocfg-path', 'no_std_path', True, {}, ['--crate-name', 'probe1', '--crate-type=lib',
                                              '--emit=llvm-ir'], 0),
    ('autocfg-missing', 'missing_path', True, {}, ['--crate-name', 'probe2',
                                                  '--crate-type=lib', '--emit=llvm-ir'], 1),
    ('type-error', 'type_error', True, {}, ['--crate-name', 'probe3', '--crate-type=lib',
                                           '--emit=metadata'], 1),
    ('file-metadata', 'sized', False, {}, ['--crate-name', 'probe4', '--crate-type=lib',
                                          '--emit=metadata'], 0),
    ('anyhow-nightly', 'nightly_api', False, {}, ['--edition=2018', '--crate-name=anyhow',
                                                 '--crate-type=lib', '--cap-lints=allow',
                                                 '--emit=dep-info,metadata'], 1),
    ('feature-stable', 'feature', True, {}, ['--crate-name', 'probe5', '--crate-type=lib',
                                            '--emit=metadata'], 1),
    ('feature-bootstrap', 'feature', True, {'RUSTC_BOOTSTRAP': '1'},
     ['--crate-name', 'probe6', '--crate-type=lib', '--emit=metadata'], 0),
    ('feature-bootstrap-named', 'feature', True, {'RUSTC_BOOTSTRAP': 'probe7'},
     ['--crate-name', 'probe7', '--crate-type=lib', '--emit=metadata'], 0),
    ('feature-bootstrap-other', 'feature', True, {'RUSTC_BOOTSTRAP': 'other'},
     ['--crate-name', 'probe8', '--crate-type=lib', '--emit=metadata'], 1),
    ('feature-bootstrap-off', 'feature', True, {'RUSTC_BOOTSTRAP': '-1'},
     ['--crate-name', 'probe9', '--crate-type=lib', '--emit=metadata'], 1),
    ('bin-without-main', 'library_only', True, {}, ['--crate-name', 'probe10',
                                                   '--crate-type=bin', '--emit=metadata'], 1),
]

WORKSPACE = {
    'Cargo.toml': '[workspace]\nmembers = ["alpha", "beta"]\nresolver = "3"\n',
    'alpha/Cargo.toml': ('[package]\nname = "alpha"\nversion = "0.1.0"\nedition = "2021"\n'
                         'description = """A library\nwith a two-line description"""\n\n'
                         '[features]\ndefault = ["extra"]\nextra = []\nfancy = []\n'),
    'alpha/src/lib.rs': ('mod util;\n\npub const NAME: &str = env!("CARGO_PKG_NAME");\n'
                         'pub const DESCRIPTION: &str = env!("CARGO_PKG_DESCRIPTION");\n'
                         'pub const TEXT: &str = include_str!("data.txt");\n\n'
                         'pub fn value() -> u32 {\n    util::base() + 1\n}\n\n'
                         '#[cfg(feature = "extra")]\npub fn extra() -> u32 {\n    10\n}\n\n'
                         '#[cfg(feature = "fancy")]\n'
                         'compile_error!("the fancy feature is not selected");\n\n'
                         '#[cfg(debug_assertions)]\npub fn mode() -> &\'static str {\n'
                         '    "debug"\n}\n\n#[cfg(not(debug_assertions))]\n'
                         'pub fn mode() -> &\'static str {\n    "release"\n}\n'),
    'alpha/src/util.rs': 'pub fn base() -> u32 {\n    41\n}\n',
    'alpha/src/data.txt': 'hello\n',
    'beta/Cargo.toml': ('[package]\nname = "beta"\nversion = "0.1.0"\nedition = "2024"\n\n'
                        '[dependencies]\nrenamed = { package = "alpha", path = "../alpha", '
                        'default-features = false, features = ["extra"] }\n'),
    'beta/src/lib.rs': ('pub fn total() -> u32 {\n    renamed::value() + renamed::extra()\n}\n\n'
                        'pub fn describe() -> String {\n    format!("{} {} {}", renamed::NAME, '
                        'renamed::TEXT.trim(), renamed::mode())\n}\n'),
}
TYPE_ERROR = ('alpha/src/util.rs', 'pub fn base() -> u32 {\n    "forty-one"\n}\n')


def fresh(folder):
    if folder.exists():
        shutil.rmtree(folder)
    folder.mkdir(parents=True)
    return folder


def run(command, folder, *, stdin=b'', environment=None):
    variables = dict(os.environ)
    variables.update(environment or {})
    return subprocess.run(command, cwd=folder, input=stdin, capture_output=True,
                          env=variables, timeout=TIMEOUT, check=False)


def sysroot_of(compiler):
    return subprocess.run([str(compiler), '--print', 'sysroot'], capture_output=True,
                          check=True, timeout=TIMEOUT).stdout.decode().strip()


def normalized(stdout, sysroot):
    lines = [line.replace(sysroot, 'SYSROOT') for line in stdout.decode().splitlines()
             if not line.startswith('LLVM version: ')]
    return lines


def check_queries(rustgm, folder, failures):
    compilers = {'rustc': PINNED / 'rustc', 'rustgm': rustgm}
    sysroots = {name: sysroot_of(path) for name, path in compilers.items()}
    for index, (arguments, expected) in enumerate(QUERIES):
        outcomes = {}
        for name, compiler in compilers.items():
            case = fresh(folder / f'query-{index}-{name}')
            (case / 'probe.rs').write_text('fn main() {}\n')
            result = run([str(compiler), *arguments], case)
            outcomes[name] = (result.returncode, normalized(result.stdout, sysroots[name]))
        statuses = {name: status for name, (status, _) in outcomes.items()}
        if set(statuses.values()) != {expected} or outcomes['rustc'][1] != outcomes['rustgm'][1]:
            failures.append(f'query {arguments}: expected {expected}, got {statuses}; '
                            f'outputs differ: {outcomes["rustc"][1] != outcomes["rustgm"][1]}')
    return len(QUERIES)


def check_probes(rustgm, folder, failures):
    for name, source, stdin, environment, arguments, expected in PROBES:
        outcomes = {}
        for compiler_name, compiler in (('rustc', PINNED / 'rustc'), ('rustgm', rustgm)):
            case = fresh(folder / f'probe-{name}-{compiler_name}')
            out = fresh(case / 'out')
            text = PROBE_SOURCES[source].encode()
            if stdin:
                command = [str(compiler), *arguments, '--out-dir', str(out), '-']
            else:
                (case / f'{source}.rs').write_bytes(text)
                command = [str(compiler), *arguments, '--out-dir', str(out), f'{source}.rs']
                text = b''
            result = run(command, case, stdin=text, environment=environment)
            outcomes[compiler_name] = (result.returncode, sorted(path.name for path in out.iterdir()))
        statuses = {compiler: status for compiler, (status, _) in outcomes.items()}
        if set(statuses.values()) != {expected} or outcomes['rustc'][1] != outcomes['rustgm'][1]:
            failures.append(f'probe {name}: expected {expected}, got {outcomes}')
    return len(PROBES)


def write_workspace(folder, overrides=()):
    for relative, text in [*WORKSPACE.items(), *overrides]:
        path = folder / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)


def cargo(workspace, target, compiler, *arguments):
    environment = {'RUSTC': str(compiler), 'CARGO_TARGET_DIR': str(target)}
    return run([str(PINNED / 'cargo'), *arguments, '--offline'], workspace,
               environment=environment)


def dep_infos(target):
    found = {}
    for path in sorted((target / 'debug/deps').glob('*.d')):
        text = path.read_text().replace(str(target), 'TARGET')
        found[re.sub(r'-[0-9a-f]{16}', '', path.name)] = re.sub(r'-[0-9a-f]{16}', '', text)
    return found


def check_workspace(rustgm, folder, failures):
    workspace = fresh(folder / 'workspace')
    write_workspace(workspace)
    oracle = cargo(workspace, folder / 'target-rustc', PINNED / 'rustc', 'check')
    first = cargo(workspace, folder / 'target-rustgm', rustgm, 'check')
    second = cargo(workspace, folder / 'target-rustgm', rustgm, 'check', '-v')
    if oracle.returncode != 0 or first.returncode != 0:
        failures.append(f'workspace check: rustc {oracle.returncode}, rustgm {first.returncode}: '
                        f'{first.stderr.decode(errors="replace")[-2000:]}')
    elif b'Fresh alpha' not in second.stderr or b'Fresh beta' not in second.stderr:
        failures.append(f'workspace recheck did work: {second.stderr.decode(errors="replace")}')
    elif dep_infos(folder / 'target-rustc') != dep_infos(folder / 'target-rustgm'):
        failures.append('workspace dep-info differs from rustc\'s')
    broken = fresh(folder / 'workspace-type-error')
    write_workspace(broken, [TYPE_ERROR])
    failed = cargo(broken, folder / 'target-type-error', rustgm, 'check')
    if failed.returncode != 101 or b'could not compile `alpha` (lib)' not in failed.stderr:
        failures.append(f'dependency type error: status {failed.returncode}: '
                        f'{failed.stderr.decode(errors="replace")[-2000:]}')
    return 3


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--rustgm', type=Path, required=True,
                        help='the compiler, inside a sysroot laid out by `make toolchain`')
    parser.add_argument('--cargo', action='store_true', help='also check the Cargo workspace')
    parser.add_argument('--output', type=Path, default=OUTPUT)
    args = parser.parse_args(argv)
    rustgm = args.rustgm.absolute()
    folder = fresh(args.output)
    failures = []
    count = check_queries(rustgm, folder, failures)
    count += check_probes(rustgm, folder, failures)
    if args.cargo:
        count += check_workspace(rustgm, folder, failures)
    for failure in failures:
        print(f'FAIL {failure}')
    print(f'rustc interface: {count - len(failures)}/{count} cases agree with rustc 1.98.0')
    return 1 if failures else 0


if __name__ == '__main__':
    sys.exit(main())
