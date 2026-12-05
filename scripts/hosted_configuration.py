#!/usr/bin/env python3
"""The std graph's hosted configuration for host tools (criterion F1).

Every crate's features and edition come from the frozen Cargo unit graph of
`std` (`pa34/tests/spec/stdlib-unit-graphs/course-profile/std.json`). The cfgs
and environment that the sysroot's own build scripts add come from their
outputs, recorded once from the pinned toolchain in
`pa38/hosted/configuration.json`. Nothing here is a hand-written cfg.

RustGM supplies only what rustc supplies itself. `compiler_builtins` is RustGM's
empty stand-in (`pa38/hosted/compiler_builtins.rs`); the host's libgcc links the
symbols. Edges that Cargo renames to the workspace shims (`core` and `alloc`
from `rustc-std-workspace-*`) resolve to the crates the shims re-export, because
a whole-graph session names each crate once.

`record` writes the configuration from a `stdlib_targets.py --archives` run,
which executes the original scripts under the pinned toolchain.
"""
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import sys

ROOT = Path(__file__).resolve().parents[1]
GRAPH = ROOT / 'pa34/tests/spec/stdlib-unit-graphs/course-profile/std.json'
RECORDED = ROOT / 'pa38/hosted/configuration.json'
UNWIND_GRAPH = ROOT / 'pa40/hosted/std.json'
UNWIND_RECORDED = ROOT / 'pa40/hosted/configuration.json'
BUILTINS = ROOT / 'pa38/hosted/compiler_builtins.rs'
BUILTINS_PATH = 'hosted/compiler_builtins.rs'
CORE_DISAMBIGUATOR = 'core_1_98_88d9'
FORMAT = 'rustgm-hosted-configuration/1'
# Scripts of the sysroot whose outputs configure the crates RustGM compiles.
# compiler_builtins' script configures the original crate, which the stand-in
# replaces, so its output is not part of the configuration.
SCRIPTS = ('std', 'libc')
DIRECTIVES = ('rustc-cfg=', 'rustc-env=')


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def package_name(pkg_id):
    _, _, fragment = pkg_id.partition('#')
    if '@' in fragment:
        return fragment.partition('@')[0]
    return pkg_id.partition('#')[0].rstrip('/').rsplit('/', 1)[-1]


def library_path(unit):
    """The unit's crate root relative to a sources tree that holds `library/`."""
    source = PurePosixPath(unit['target']['src_path'])
    pkg_id = unit['pkg_id']
    if pkg_id.startswith('registry+'):
        name, _, version = pkg_id.partition('#')[2].partition('@')
        parts = source.parts
        folder = f'{name}-{version}'
        if folder not in parts:
            raise ValueError(f'registry crate root is outside its package: {source}')
        relative = PurePosixPath(*parts[parts.index(folder) + 1:])
        return (PurePosixPath('library/vendor') / folder / relative).as_posix()
    parts = source.parts
    if 'library' not in parts:
        raise ValueError(f'local crate root is outside the library tree: {source}')
    index = len(parts) - 1 - parts[::-1].index('library')
    return PurePosixPath(*parts[index:]).as_posix()


def directives(stdout):
    """`rustc-cfg` and `rustc-env` values, in order, from one script's stdout."""
    cfgs, environment = [], {}
    for line in stdout.splitlines():
        for prefix in ('cargo::', 'cargo:'):
            if line.startswith(prefix):
                rest = line[len(prefix):]
                if rest.startswith('rustc-cfg='):
                    cfgs.append(rest[len('rustc-cfg='):])
                elif rest.startswith('rustc-env='):
                    key, separator, value = rest[len('rustc-env='):].partition('=')
                    if not separator or key in environment:
                        raise ValueError(f'malformed or repeated rustc-env directive: {line}')
                    environment[key] = value
                break
    return cfgs, environment


def load(graph=GRAPH, recorded=RECORDED):
    graph_bytes = Path(graph).read_bytes()
    configuration = json.loads(Path(recorded).read_text())
    if configuration.get('format') != FORMAT or configuration.get('graph_sha256') != sha256(graph_bytes):
        raise ValueError('hosted configuration does not belong to the frozen std unit graph')
    scripts = {}
    for name in SCRIPTS:
        script = configuration['scripts'][name]
        stdout = '\n'.join(script['stdout']) + '\n'
        if sha256(stdout.encode()) != script['stdout_sha256']:
            raise ValueError(f'recorded {name} script output changed')
        scripts[name] = directives(stdout)
    return json.loads(graph_bytes), scripts


def order(units):
    """Library units in dependency order, ties broken by unit index."""
    libraries = {index for index, unit in enumerate(units) if unit['mode'] == 'build'
                 and unit['target']['kind'] != ['custom-build']}
    done, result = set(), []

    def visit(index, path):
        if index in done:
            return
        if index in path:
            raise ValueError('std unit graph has a cycle')
        for edge in units[index]['dependencies']:
            if edge['index'] in libraries:
                visit(edge['index'], path | {index})
        done.add(index)
        result.append(index)

    for index in sorted(libraries):
        visit(index, frozenset())
    return result


def guests(graph=GRAPH, recorded=RECORDED, *, panic_strategy="abort"):
    """The core root, the std-graph guests and the session environment.

    A recorded script's `rustc-env` values are its own crate's environment,
    as Cargo gives them to that compile alone. The session environment
    gathers them too, for drivers that set one environment for every crate.
    """
    if panic_strategy == 'unwind':
        graph, recorded = UNWIND_GRAPH, UNWIND_RECORDED
    elif panic_strategy != 'abort':
        raise ValueError('unknown hosted panic strategy')
    plan, scripts = load(graph, recorded)
    units = plan['units']
    core, result, environment = None, [], {}
    for index in order(units):
        unit = units[index]
        if panic_strategy == 'unwind':
            if not unit.get('is_std'):
                continue
            if unit['profile']['panic'] != 'unwind':
                raise ValueError('unwind sysroot graph contains a different panic profile')
        name = unit['target']['name']
        cfg = [f'feature="{feature}"' for feature in unit['features']]
        package = package_name(unit['pkg_id'])
        variables = {}
        if package in scripts:
            cfgs, variables = scripts[package]
            cfg += cfgs
            for key, value in variables.items():
                if environment.setdefault(key, value) != value:
                    raise ValueError(f'sysroot scripts disagree on {key}')
        if name == 'core':
            if variables:
                raise ValueError('core has no build-script environment')
            core = {'path': library_path(unit), 'disambiguator': CORE_DISAMBIGUATOR, 'cfg': cfg}
            continue
        path = BUILTINS_PATH if name == 'compiler_builtins' else library_path(unit)
        guest = {'name': name, 'edition': unit['target']['edition'], 'path': path, 'cfg': cfg}
        if variables:
            guest['env'] = dict(variables)
        result.append(guest)
    if panic_strategy == 'unwind':
        names = {guest['name'] for guest in result}
        if core is None or not {'std', 'panic_unwind', 'unwind', 'proc_macro'} <= names:
            raise ValueError('unwind unit graph lacks its original std runtime or proc_macro')
    elif core is None or result[-1]['name'] != 'std':
        raise ValueError('std unit graph must contain core and end with std')
    return core, result, environment


def assemble(sources, library_subtrees=(), vendor_crates=(), library=None):
    """Copy the std graph's original sources, the workspace shims and the
    builtins stand-in under `sources`, plus further library subtrees and
    vendored crates that a host tool needs. Existing copies are kept."""
    import pa37_self_host as pa37
    import setup_rust_src
    if library is None:
        library = setup_rust_src.ensure_rust_library(ROOT, verify=False)
    for sub in (*pa37.STDLIB_LIBRARY_SUBTREES, 'rustc-std-workspace-core',
                'rustc-std-workspace-alloc', *library_subtrees):
        if not (sources / 'library' / sub).exists():
            pa37.copy_tree_regular(library / sub, sources / 'library' / sub)
    for crate in (*pa37.STDLIB_VENDOR_CRATES, *vendor_crates):
        if not (sources / 'library/vendor' / crate).exists():
            pa37.copy_tree_regular(library / 'vendor' / crate, sources / 'library/vendor' / crate)
    builtins = sources / BUILTINS_PATH
    builtins.parent.mkdir(parents=True, exist_ok=True)
    builtins.write_bytes(BUILTINS.read_bytes())


def record(receipt, graph=GRAPH, out=RECORDED):
    """Write the configuration from one stdlib_targets host run's receipt folder."""
    receipt = Path(receipt)
    host = json.loads((receipt / 'receipt.json').read_text())
    graph_bytes = Path(graph).read_bytes()
    scripts = {}
    for row in host['completed']:
        if 'generated' not in row:
            continue
        name = package_name(host['units'][row['unit']]['pkg_id'])
        if name not in SCRIPTS:
            continue
        stdout = (receipt / f"unit-{row['unit']}/execute.stdout").read_bytes()
        scripts[name] = {'stdout': stdout.decode().splitlines(), 'stdout_sha256': sha256(stdout),
                         'key': row['generated']['key']}
    if set(scripts) != set(SCRIPTS):
        raise ValueError('host run lacks a sysroot script output')
    value = {'format': FORMAT,
             'source': 'original sysroot scripts run by scripts/stdlib_targets.py --archives '
                       'with the pinned rustc 1.98.0 and Cargo 1.98.0',
             'graph_sha256': sha256(graph_bytes),
             'host_receipt_sha256': sha256((receipt / 'receipt.json').read_bytes()),
             'scripts': scripts}
    Path(out).write_text(json.dumps(value, indent=2) + '\n')
    return value


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    recording = commands.add_parser('record', help='record the sysroot script outputs')
    recording.add_argument('receipt', type=Path, help='the host folder of a stdlib_targets --archives run')
    commands.add_parser('show', help='print the derived configuration')
    args = parser.parse_args()
    if args.command == 'record':
        record(args.receipt)
    core, result, environment = guests()
    print(json.dumps({'core': core, 'guests': result, 'environment': environment}, indent=2))
    return 0


if __name__ == '__main__':
    sys.exit(main())
