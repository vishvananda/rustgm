#!/usr/bin/env python3
"""Probe whether RustGM compiles real Cargo workspaces, one whole graph at a time.

Cargo plans and runs the build with the pinned toolchain (`record`); the
probe then replays each workspace target's crate closure as one strict RustGM
session over the hosted std graph (`build`). This is a bug-finding probe, not
a graded build: build scripts are compiled and run by the pinned toolchain
here, and their outputs are reused as recorded configuration.

Layout under obj/cargo-probe/PROJECT/:
  src/            snapshot of the workspace (target, .git, .cache excluded)
  target/         Cargo's target directory for the recorded check
  record.jsonl    one row per rustc invocation (scripts/cargo_probe_rustc.py)
  tree/           session source tree: the hosted library plus every file
                  rustc's dep-info names, mirrored under root/<absolute path>
  sessions/NAME/  command, stdout, stderr and result of each RustGM session
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))

import build_self_hosting as whole  # noqa: E402
import host_tools  # noqa: E402
import proc_macro_host  # noqa: E402

PROBES = ROOT / 'obj/cargo-probe'
# A library target is compiled as a library guest before this empty program.
MAIN = 'cargo-probe-main.rs'
TARGET = 'x86_64-unknown-linux-gnu'
TOOLCHAIN = '1.98.0'
EXCLUDES = ('/target', '.git', 'node_modules', '/.cache', '/obj')
VALUE_OPTIONS = {
    '--crate-name', '--edition', '--crate-type', '--emit', '-C', '--codegen', '--out-dir',
    '-L', '--extern', '--cfg', '--check-cfg', '--cap-lints', '--error-format', '--json',
    '--target', '-l', '--diagnostic-width', '--print', '-A', '-W', '-D', '-F', '--allow',
    '--warn', '--deny', '--forbid', '--force-warn', '--sysroot', '--remap-path-prefix',
    '-o', '--explain', '--crate-attr', '-Z',
}


@dataclass
class Unit:
    key: str
    crate_name: str
    crate_types: list
    edition: str
    source: Path
    cfgs: list
    externs: list
    env: dict
    target: bool
    out_dir: Path
    cwd: Path
    options: dict = field(default_factory=dict)

    @property
    def manifest_dir(self):
        return Path(self.env['CARGO_MANIFEST_DIR'])

    @property
    def dep_info(self):
        return self.out_dir / f'{self.key}.d'

    @property
    def build_script(self):
        return self.crate_name.startswith('build_script_')

    @property
    def proc_macro(self):
        return 'proc-macro' in self.crate_types

    @property
    def label(self):
        kind = 'bin' if 'bin' in self.crate_types else self.crate_types[0]
        return f'{self.env.get("CARGO_PKG_NAME", self.crate_name)}:{kind}:{self.crate_name}'


def parse_invocation(row):
    """One recorded rustc call as a Unit, or None for a query."""
    argv = row['argv'][1:]
    values, source = {}, None
    index = 0
    while index < len(argv):
        argument = argv[index]
        if argument.startswith('--') and '=' in argument:
            name, value = argument.split('=', 1)
        elif argument in VALUE_OPTIONS:
            name, value = argument, argv[index + 1]
            index += 1
        elif argument[:2] in ('-C', '-L', '-l', '-A', '-W', '-D', '-Z') and len(argument) > 2:
            name, value = argument[:2], argument[2:]
        elif not argument.startswith('-') and argument.endswith('.rs'):
            source = argument
            name = None
        else:
            name, value = argument, None
        if name is not None:
            values.setdefault(name, []).append(value)
        index += 1
    if source is None or '--crate-name' not in values:
        return None
    codegen = dict(value.split('=', 1) if '=' in value else (value, '')
                   for value in values.get('-C', []))
    crate_name = values['--crate-name'][0]
    key = crate_name + codegen.get('extra-filename', '')
    externs = []
    for value in values.get('--extern', []):
        alias, _, path = value.partition('=')
        if path:
            externs.append((alias.split(':')[-1], path))
    source_path = Path(source)
    if not source_path.is_absolute():
        source_path = Path(row['cwd']) / source_path
    return Unit(key=key, crate_name=crate_name, crate_types=values.get('--crate-type', ['lib']),
                edition=values.get('--edition', ['2015'])[0], source=source_path,
                cfgs=values.get('--cfg', []), externs=externs, env=row['env'],
                target='--target' in values, out_dir=Path(values['--out-dir'][0]),
                cwd=Path(row['cwd']),
                options={'codegen': codegen, 'link': values.get('-l', []),
                         'search': values.get('-L', [])})


def load_units(folder):
    units = {}
    for line in (folder / 'record.jsonl').read_text().splitlines():
        unit = parse_invocation(json.loads(line))
        if unit is not None:
            units[unit.key] = unit
    return units


def artifact_key(path):
    stem = Path(path).name
    for suffix in ('.rmeta', '.rlib', '.so'):
        if stem.endswith(suffix):
            stem = stem[:-len(suffix)]
    return stem[3:] if stem.startswith('lib') else stem


def record(args):
    project = Path(args.source).resolve(strict=True)
    folder = PROBES / args.name
    if folder.exists():
        raise SystemExit(f'{folder} exists; remove it or choose another name')
    folder.mkdir(parents=True)
    snapshot = folder / 'src'
    # Cargo marks every target directory, nested ones included, with CACHEDIR.TAG.
    caches = [f'/{tag.parent.relative_to(project)}' for tag in project.rglob('CACHEDIR.TAG')]
    command = ['rsync', '-a', *(f'--exclude={pattern}' for pattern in (*EXCLUDES, *caches)),
               f'{project}/', f'{snapshot}/']
    subprocess.run(command, check=True)
    environment = {key: value for key, value in os.environ.items()
                   if not key.startswith(('CARGO_', 'RUSTC', 'RUSTUP_TOOLCHAIN'))}
    environment.update(RUSTUP_TOOLCHAIN=args.toolchain, CARGO_TARGET_DIR=str(folder / 'target'),
                       CARGO_PROFILE_DEV_PANIC='abort', CARGO_INCREMENTAL='0',
                       CARGO_BUILD_JOBS=os.environ.get('CARGO_BUILD_JOBS', '4'))
    (folder / 'ambient.json').write_text(json.dumps(environment, indent=1) + '\n')
    environment.update(RUSTC_WRAPPER=str(ROOT / 'scripts/cargo_probe_rustc.py'),
                       RUSTGM_CARGO_PROBE_LOG=str(folder / 'record.jsonl'),
                       RUSTGM_CARGO_PROBE_AMBIENT=str(folder / 'ambient.json'))
    cargo = ['cargo', 'check', '--workspace', '--lib', '--bins', '--target', TARGET,
             '--offline', '--locked', '--message-format=json', *args.cargo_args]
    started = time.monotonic()
    with (folder / 'cargo.stdout').open('wb') as stdout, \
            (folder / 'cargo.stderr').open('wb') as stderr:
        result = subprocess.run(cargo, cwd=snapshot, env=environment, stdout=stdout,
                                stderr=stderr, check=False)
    receipt = {'project': str(project), 'command': cargo, 'status': result.returncode,
               'seconds': round(time.monotonic() - started, 1), 'toolchain': args.toolchain}
    (folder / 'record.json').write_text(json.dumps(receipt, indent=1) + '\n')
    print(json.dumps(receipt))
    return result.returncode


def dependencies(unit):
    """Files and env dependencies named by one unit's rustc dep-info file."""
    files, env = [], {}
    for line in unit.dep_info.read_text().splitlines():
        if line.startswith('# env-dep:'):
            name, _, value = line[len('# env-dep:'):].partition('=')
            env[name] = value
        elif line.endswith(':') and not line.startswith('#'):
            files.append((unit.cwd / line[:-1].replace('\\ ', ' ')).resolve())
    return files, env


# Sessions use the unwind graph, as rustc's sysroot does whatever a crate's own
# strategy: only it holds `proc_macro`, which ordinary libraries such as
# proc-macro2 link.
PANIC = 'unwind'


def mirrored(path):
    """A file's place in a session tree: root/<absolute path>."""
    return 'root' + str(Path(path).resolve())


class Graph:
    """The recorded units of one project and the closures the probe replays."""

    def __init__(self, folder):
        self.folder = folder
        self.units = load_units(folder)
        self.workspace = [unit for unit in self.units.values()
                          if unit.target and not unit.build_script
                          and unit.env.get('CARGO_PRIMARY_PACKAGE') == '1']

    def dependency(self, path):
        unit = self.units.get(artifact_key(path))
        if unit is None:
            raise ValueError(f'no recorded unit produced {path}')
        return unit

    def closure(self, unit):
        """Libraries before their users, the unit last; macro crates apart."""
        ordered, macros, seen = [], {}, set()

        def visit(current):
            if current.key in seen:
                return
            seen.add(current.key)
            for alias, path in current.externs:
                dependency = self.dependency(path)
                if dependency.proc_macro:
                    macros.setdefault(current.key, []).append((alias, dependency))
                else:
                    visit(dependency)
            ordered.append(current)

        visit(unit)
        return ordered, macros

    def keys(self, ordered, application=None, reserved=frozenset()):
        """Each unit's guest key. A unit keeps its crate name as its key unless
        another unit or a std-graph crate (`reserved`) shares the name, when
        the key adds Cargo's unit hash. The application is the final `app`."""
        counts = {}
        for unit in ordered:
            counts[unit.crate_name] = counts.get(unit.crate_name, 0) + 1
        keys = {}
        for unit in ordered:
            if unit is application:
                keys[unit.key] = 'app'
            elif counts[unit.crate_name] > 1 or unit.crate_name in reserved | {'app'}:
                keys[unit.key] = unit.key.replace('-', '_')
            else:
                keys[unit.key] = unit.crate_name
        return keys

    def externs(self, unit, keys):
        """The unit's `--extern` list as (alias, guest key) for library crates."""
        listed = []
        for alias, path in unit.externs:
            target = self.dependency(path)
            if target is not None and not target.proc_macro and target.key in keys:
                listed.append([alias, keys[target.key]])
        return listed


def guest(unit, name, tree):
    """One unit as a source guest of a session rooted at `tree`.

    Without a tree (a macro host, whose tree lives under its cache key), the
    recorded absolute manifest and OUT_DIR paths are kept.
    """
    roots = [str(unit.manifest_dir)] if tree is not None else []
    if 'OUT_DIR' in unit.env and tree is not None:
        roots.append(unit.env['OUT_DIR'])
    environment = {}
    for key, value in unit.env.items():
        if key in ('CARGO', 'CARGO_MAKEFLAGS', 'RUSTC', 'RUSTC_WRAPPER', 'PATH'):
            continue
        for root in roots:
            if value.startswith(root):
                value = str(tree / mirrored(root)) + value[len(root):]
                break
        environment[key] = value
    entry = {'name': name, 'edition': unit.edition, 'path': mirrored(unit.source),
             'cfg': list(unit.cfgs), 'env': environment}
    if name != unit.crate_name:
        entry['crate_name'] = unit.crate_name
    return entry


def link_into(tree, files):
    for path in files:
        destination = tree / mirrored(path)
        if destination.exists():
            continue
        destination.parent.mkdir(parents=True, exist_ok=True)
        try:
            os.link(path, destination)
        except OSError:
            shutil.copyfile(path, destination)


def mirror_directories(tree, root):
    """Every folder of a package, so that a `#[path]` stepping through one that
    holds no compiled file (`a/b/../../c.rs`) resolves as it does in place."""
    for folder, subfolders, _ in os.walk(root):
        subfolders[:] = [name for name in subfolders if name != 'target' and not name.startswith('.')]
        (tree / mirrored(folder)).mkdir(parents=True, exist_ok=True)


def prepare_tree(graph):
    """One tree for the project's sessions: the library, every dep-info file
    and the folders of each package."""
    tree = graph.folder / 'tree'
    if tree.exists():
        shutil.rmtree(tree)
    host_tools.tree({}, tree)
    (tree / MAIN).write_text('fn main() {}\n')
    packages = set()
    for unit in graph.units.values():
        if unit.dep_info.is_file():
            link_into(tree, dependencies(unit)[0])
            packages.add(unit.manifest_dir)
    for root in sorted(packages):
        if root.is_dir():
            mirror_directories(tree, root)
    return tree.resolve()


def host_arguments(macros, keys, hosts):
    """Driver options that hand each macro crate's host to the guests that use
    it, and a problem for each host that is unavailable."""
    arguments, problems = [], []
    for user, used in sorted(macros.items()):
        for alias, macro in used:
            host = hosts.get(macro.key)
            if host is None or 'error' in host:
                problems.append(f'macro host {macro.label} is unavailable')
                continue
            arguments += ['--source-guest-proc-macro-extern',
                          f"{keys[user]}={alias}={host['interface']['path']}",
                          '--source-guest-proc-macro-host',
                          f"{keys[user]}={alias}={host['executable']['path']}"]
    return arguments, problems


def macro_host(graph, unit, compiler, hosts, build_graph=proc_macro_host.build_graph):
    """Build (or reuse) the RustGM host for one recorded proc-macro unit.

    The hosts its own closure uses are built first and handed to both of its
    sessions, as a target session receives them."""
    ordered, macros = graph.closure(unit)
    for used in macros.values():
        for _, inner in used:
            ensure_host(graph, inner, compiler, hosts, build_graph)
    keys = graph.keys(ordered, reserved=hosted_names())
    arguments, problems = host_arguments(macros, keys, hosts)
    if problems:
        raise ValueError(f"{unit.label}: {'; '.join(problems)}")
    inputs = {}
    for member in ordered:
        for path in dependencies(member)[0]:
            inputs[mirrored(path)] = path
    guests = []
    for member in ordered:
        entry = guest(member, keys[member.key], None)
        entry['externs'] = graph.externs(member, keys)
        guests.append(entry)
    return build_graph({'crate': keys[unit.key], 'guests': guests}, inputs, compiler,
                       timeout=1800, arguments=arguments)


def ensure_host(graph, unit, compiler, hosts, build_graph=proc_macro_host.build_graph):
    """The host of one macro unit, built once per probe; a failure is kept as
    the host's `error`."""
    if unit.key not in hosts:
        try:
            hosts[unit.key] = macro_host(graph, unit, compiler, hosts, build_graph)
            print(f"host {unit.label}: {'cached' if hosts[unit.key]['cached'] else 'built'}",
                  flush=True)
        except (OSError, ValueError, KeyError) as error:
            hosts[unit.key] = {'error': str(error)}
            print(f'host {unit.label}: FAILED {error}', flush=True)
    return hosts[unit.key]


def hosted_names():
    return {entry['name'] for entry in host_tools.session([{'name': 'app'}], panic_strategy=PANIC)['guests'][:-1]}


def session_configuration(graph, unit, tree, hosts):
    """The session for one unit: each crate keyed apart from std's graph and
    given exactly its recorded `--extern` list."""
    ordered, macros = graph.closure(unit)
    application = 'bin' in unit.crate_types
    keys = graph.keys(ordered, unit if application else None, hosted_names())
    guests = []
    for member in ordered:
        entry = guest(member, keys[member.key], tree)
        entry['externs'] = graph.externs(member, keys)
        guests.append(entry)
    if not application:
        guests.append({'name': 'app', 'edition': '2024', 'path': MAIN, 'cfg': []})
    arguments, problems = host_arguments(macros, keys, hosts)
    configuration = host_tools.session(guests, arguments, panic_strategy=PANIC)
    configuration['substituted'] = []
    return configuration, application, problems


def run_session(graph, unit, tree, hosts, compiler, timeout):
    label = unit.label.replace(':', '--')
    folder = graph.folder / 'sessions' / label
    if folder.exists():
        shutil.rmtree(folder)
    folder.mkdir(parents=True)
    configuration, application, problems = session_configuration(graph, unit, tree, hosts)
    substituted = configuration.pop('substituted')
    result = {'label': unit.label, 'guests': len(configuration['guests']), 'problems': problems,
              'substituted': substituted}
    if problems:
        result.update(state='skipped')
    else:
        arguments, roots = whole.source_arguments(configuration)
        command = ['/usr/bin/time', '-f', '%e %M', '-o', str(folder / 'time'), str(compiler),
                   *arguments, '--native-links-output', str(folder / 'native-links.json'),
                   '-o', str(folder / 'program.lowir'), roots[0]]
        (folder / 'command.json').write_text(json.dumps(command, indent=1) + '\n')
        try:
            with (folder / 'stdout').open('wb') as stdout, (folder / 'stderr').open('wb') as stderr:
                status = subprocess.run(command, cwd=tree, stdout=stdout, stderr=stderr,
                                        env=whole.COMPILER_ENVIRONMENT, timeout=timeout,
                                        check=False).returncode
        except subprocess.TimeoutExpired:
            status = 'timeout'
        seconds, kib = ((folder / 'time').read_text().split()[-2:]
                        if (folder / 'time').is_file() else ('?', '0'))
        stderr = (folder / 'stderr').read_text(errors='replace').strip().splitlines()
        result.update(state='passed' if status == 0 else 'failed', status=status,
                      seconds=seconds, peak_gib=round(int(kib) / 1048576, 2),
                      first_error=next((line for line in stderr if line.strip()), ''))
        lowir = folder / 'program.lowir'
        if lowir.is_file():
            result['lowir_bytes'] = lowir.stat().st_size
            lowir.unlink()
    (folder / 'result.json').write_text(json.dumps(result, indent=1) + '\n')
    return result


def build(args):
    folder = PROBES / args.name
    graph = Graph(folder)
    compiler = Path(args.compiler).resolve(strict=True)
    tree = prepare_tree(graph)
    chosen = [unit for unit in graph.workspace
              if not args.only or any(name in unit.label for name in args.only)]
    # Only the chosen targets' hosts are built; each builds the hosts it uses.
    hosts, used = {}, {}
    for unit in chosen:
        if unit.proc_macro:
            used[unit.key] = unit
        for users in graph.closure(unit)[1].values():
            used.update((macro.key, macro) for _, macro in users)
    for _, macro in sorted(used.items()):
        ensure_host(graph, macro, compiler, hosts)
    selected = [unit for unit in chosen if not unit.proc_macro]
    jobs = int(os.environ.get('RUSTGM_TEST_JOBS', '2'))
    with ThreadPoolExecutor(max_workers=max(1, min(jobs, args.jobs))) as pool:
        results = list(pool.map(lambda unit: run_session(graph, unit, tree, hosts, compiler,
                                                         args.timeout), selected))
    summary = {'compiler': whole.artifact(compiler), 'hosts': {
        graph.units[key].label: ({'error': host['error']} if 'error' in host else
                                 {'identity': host['identity'], 'cached': host['cached']})
        for key, host in hosts.items()}, 'sessions': results}
    (folder / 'summary.json').write_text(json.dumps(summary, indent=1) + '\n')
    for result in results:
        print(f"{result['state']:8} {result['label']:70} {result.get('seconds', '-'):>7}s "
              f"{result.get('peak_gib', '-')}GiB  {result.get('first_error', '')[:160]}"
              f"{'; '.join(result['problems'])[:200]}")
    return 0 if all(result['state'] == 'passed' for result in results) else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest='action', required=True)
    rec = sub.add_parser('record', help='snapshot a workspace and record a pinned cargo check')
    rec.add_argument('name')
    rec.add_argument('source')
    rec.add_argument('--toolchain', default=TOOLCHAIN)
    rec.add_argument('cargo_args', nargs='*')
    run = sub.add_parser('build', help='replay each workspace target as a RustGM session')
    run.add_argument('name')
    run.add_argument('--compiler', default=str(ROOT / 'obj/rust/release/rustgm'))
    run.add_argument('--jobs', type=int, default=2)
    run.add_argument('--timeout', type=int, default=1800)
    run.add_argument('--only', action='append', default=[])
    args = parser.parse_args()
    return {'record': record, 'build': build}[args.action](args)


if __name__ == '__main__':
    sys.exit(main())
