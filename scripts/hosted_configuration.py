#!/usr/bin/env python3
"""The std graph's hosted configuration for host tools (criterion F1).

Every crate's features and edition come from the frozen Cargo unit graph of
`std` (`pa34/tests/spec/stdlib-unit-graphs/course-profile/std.json`). The cfgs
and environment that the sysroot's own build scripts add come from their
outputs, recorded once from the pinned toolchain in
`shared/hosted/configuration.json`. Nothing here is a hand-written cfg.

RustGM supplies only what rustc supplies itself. `compiler_builtins` is RustGM's
empty stand-in (`shared/hosted/compiler_builtins.rs`); the host's libgcc links the
symbols. Edges that Cargo renames to the workspace shims (`core` and `alloc`
from `rustc-std-workspace-*`) resolve to the crates the shims re-export, because
a whole-graph session names each crate once.

`record` writes the configuration from a `stdlib_targets.py --archives` run,
which executes the original scripts under the pinned toolchain.

A test harness (`rustc --test`) adds the original `test` crate and getopts to
the unwind graph. `record-test` plans `std,panic_unwind,proc_macro,test` with
the pinned Cargo (`pa45/hosted/test.json`, paths normalized as in PA40's
graph), checks that every unit it shares with PA40's graph is unchanged, and
records the output of `test`'s own build script, run by the pinned toolchain
(`pa45/hosted/test-configuration.json`).
"""
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
GRAPH = ROOT / 'pa34/tests/spec/stdlib-unit-graphs/course-profile/std.json'
RECORDED = ROOT / 'shared/hosted/configuration.json'
UNWIND_GRAPH = ROOT / 'pa40/hosted/std.json'
UNWIND_RECORDED = ROOT / 'pa40/hosted/configuration.json'
TEST_GRAPH = ROOT / 'pa45/hosted/test.json'
TEST_RECORDED = ROOT / 'pa45/hosted/test-configuration.json'
TEST_FORMAT = 'rustgm-hosted-test-configuration/1'
TEST_PLAN = ROOT / 'obj/hosted-test-plan'
PINNED_TOOLCHAIN = '1.98.0'
TARGET = 'x86_64-unknown-linux-gnu'
# The pinned Cargo's dev profile set to the unwind graph's: PA40's profile.
TEST_PROFILE = {'OPT_LEVEL': '0', 'DEBUG': '0', 'DEBUG_ASSERTIONS': 'false',
                'OVERFLOW_CHECKS': 'true', 'PANIC': 'unwind', 'INCREMENTAL': 'false'}
# The recorded Cargo graph retains its original package identity.
TEST_PLANNER = 'pa46-test-observer'
BUILTINS = ROOT / 'shared/hosted/compiler_builtins.rs'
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


def unit_key(units, index):
    unit = units[index]
    return unit['pkg_id'], unit['target']['name'], unit['mode']


def unit_shape(units, index):
    """A unit with its dependencies named by unit key rather than index."""
    unit = dict(units[index])
    unit['dependencies'] = sorted(
        (unit_key(units, edge['index']), edge['extern_crate_name'], edge.get('public'),
         edge.get('noprelude')) for edge in unit['dependencies'])
    return unit


def test_additions(plan, base):
    """The test graph's units beyond the unwind graph, after checking that
    every unit the two share, all but each graph's planner root, is equal."""
    def shapes(graph):
        units = graph['units']
        roots = set(graph['roots'])
        return {unit_key(units, index): unit_shape(units, index)
                for index in range(len(units)) if index not in roots}
    old, new = shapes(base), shapes(plan)
    if any(new.get(key) != shape for key, shape in old.items()):
        raise ValueError('the test graph changes a unit of the unwind graph')
    added = {key: shape for key, shape in new.items() if key not in old}
    names = {key[1] for key, shape in added.items() if shape['mode'] == 'build'
             and shape['target']['kind'] != ['custom-build']}
    if names != {'test', 'getopts', 'rustc_std_workspace_std'}:
        raise ValueError(f'unexpected test graph additions: {sorted(names)}')
    return added


def load_test():
    """The test graph, its additions in dependency order, and the cfgs of
    `test`'s recorded build script."""
    graph_bytes = TEST_GRAPH.read_bytes()
    configuration = json.loads(TEST_RECORDED.read_text())
    base_bytes = UNWIND_GRAPH.read_bytes()
    if (configuration.get('format') != TEST_FORMAT
            or configuration.get('graph_sha256') != sha256(graph_bytes)
            or configuration.get('base_graph_sha256') != sha256(base_bytes)):
        raise ValueError('test configuration does not belong to the frozen graphs')
    script = configuration['script']
    stdout = '\n'.join(script['stdout']) + '\n'
    if sha256(stdout.encode()) != script['stdout_sha256']:
        raise ValueError('recorded test script output changed')
    plan = json.loads(graph_bytes)
    test_additions(plan, json.loads(base_bytes))
    return plan, directives(stdout)


def test_guests():
    """The guests a test harness adds after the unwind graph: getopts, the
    `std` workspace shim and `test`, in Cargo's dependency order."""
    plan, (cfgs, variables) = load_test()
    if variables:
        raise ValueError('the test crate has no build-script environment')
    units = plan['units']
    base = json.loads(UNWIND_GRAPH.read_bytes())
    known = {unit_key(base['units'], index) for index in range(len(base['units']))}
    result = []
    for index in order(units):
        unit = units[index]
        if unit_key(units, index) in known or index in plan['roots']:
            continue
        cfg = [f'feature="{feature}"' for feature in unit['features']]
        if unit['target']['name'] == 'test':
            cfg += cfgs
        result.append({'name': unit['target']['name'], 'edition': unit['target']['edition'],
                       'path': library_path(unit), 'cfg': cfg})
    return result


def test_sources():
    """The library subtrees and vendored crates the test guests read."""
    subtrees, vendor = [], []
    for guest in test_guests():
        parts = PurePosixPath(guest['path']).parts
        if parts[1] == 'vendor':
            vendor.append(parts[2])
        else:
            subtrees.append(parts[1])
    return tuple(subtrees), tuple(vendor)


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
    import self_host
    import setup_rust_src
    if library is None:
        library = setup_rust_src.ensure_rust_library(ROOT, verify=False)
    for sub in (*self_host.STDLIB_LIBRARY_SUBTREES, 'rustc-std-workspace-core',
                'rustc-std-workspace-alloc', *library_subtrees):
        if not (sources / 'library' / sub).exists():
            self_host.copy_tree_regular(library / sub, sources / 'library' / sub)
    for crate in (*self_host.STDLIB_VENDOR_CRATES, *vendor_crates):
        if not (sources / 'library/vendor' / crate).exists():
            self_host.copy_tree_regular(library / 'vendor' / crate, sources / 'library/vendor' / crate)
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


def pinned_tool(name):
    path = subprocess.check_output(['rustup', 'which', '--toolchain', PINNED_TOOLCHAIN, name],
                                   text=True, timeout=30).strip()
    return Path(path).resolve(strict=True)


def plan_test_graph(library, folder):
    """The pinned Cargo's unit graph of `std,panic_unwind,proc_macro,test`,
    with the library, its vendored crates and the planner normalized as in
    PA40's graph. Cargo only plans; nothing is compiled."""
    planner = folder / 'planner'
    (planner / 'src').mkdir(parents=True, exist_ok=True)
    (planner / 'Cargo.toml').write_text(
        f'[package]\nname = "{TEST_PLANNER}"\nversion = "0.0.0"\nedition = "2024"\n\n[workspace]\n')
    (planner / 'src/main.rs').write_text('fn main() {}\n')
    environment = {'PATH': '/usr/bin:/bin', 'HOME': str(folder), 'CARGO_HOME': str(folder / 'cargo'),
                   'RUSTC': str(pinned_tool('rustc')), 'RUSTC_BOOTSTRAP': '1',
                   # Cargo's own switch for build-std's library sources.
                   '__CARGO_TESTS_ONLY_SRC_ROOT': str(library)}
    environment.update({f'CARGO_PROFILE_DEV_{key}': value for key, value in TEST_PROFILE.items()})
    command = [str(pinned_tool('cargo')), 'build', '--manifest-path', str(planner / 'Cargo.toml'),
               '--target', TARGET, '-Zbuild-std=std,panic_unwind,proc_macro,test',
               '-Zbuild-std-features=panic-unwind',
               '--config', "source.crates-io.replace-with='vendored'",
               '--config', f"source.vendored.directory='{library / 'vendor'}'",
               '--offline', '--unit-graph', '-Zunstable-options']
    result = subprocess.run(command, env=environment, capture_output=True, timeout=300, check=False)
    if result.returncode:
        raise ValueError('Cargo planning failed: ' + result.stderr.decode(errors='replace'))
    text = (result.stdout.decode().replace(f'{library}/vendor', '/cargo-registry')
            .replace(str(library), '/rust-src/library').replace(str(planner), '/planner-root'))
    return json.loads(text)


def run_test_script(library, folder):
    """Compile and run `test`'s original build script with the pinned rustc."""
    rustc = pinned_tool('rustc')
    out = folder / 'test-script'
    (out / 'out').mkdir(parents=True, exist_ok=True)
    script = out / 'build-script-build'
    subprocess.run([str(rustc), '--edition=2024', '--crate-name', 'build_script_build',
                    '--crate-type', 'bin', str(library / 'test/build.rs'), '-o', str(script)],
                   check=True, timeout=300)
    environment = {'PATH': '/usr/bin:/bin', 'RUSTC': str(rustc), 'OUT_DIR': str(out / 'out'),
                   'TARGET': TARGET, 'HOST': TARGET, 'CARGO_PKG_NAME': 'test'}
    result = subprocess.run([str(script)], cwd=library / 'test', env=environment,
                            capture_output=True, timeout=60, check=True)
    return result.stdout


def record_test(graph_out=TEST_GRAPH, recorded_out=TEST_RECORDED):
    import setup_rust_src
    library = Path(setup_rust_src.ensure_rust_library(ROOT, verify=False)).resolve()
    TEST_PLAN.mkdir(parents=True, exist_ok=True)
    plan = plan_test_graph(library, TEST_PLAN)
    test_additions(plan, json.loads(UNWIND_GRAPH.read_bytes()))
    graph_bytes = (json.dumps(plan, separators=(',', ':')) + '\n').encode()
    stdout = run_test_script(library, TEST_PLAN)
    value = {'format': TEST_FORMAT,
             'source': 'scripts/hosted_configuration.py record-test: the pinned Cargo 1.98.0 '
                       'plans the graph; the pinned rustc 1.98.0 compiles and runs the original '
                       'library/test/build.rs',
             'graph_sha256': sha256(graph_bytes),
             'base_graph_sha256': sha256(UNWIND_GRAPH.read_bytes()),
             'script': {'stdout': stdout.decode().splitlines(), 'stdout_sha256': sha256(stdout)}}
    Path(graph_out).parent.mkdir(parents=True, exist_ok=True)
    Path(graph_out).write_bytes(graph_bytes)
    Path(recorded_out).write_text(json.dumps(value, indent=2) + '\n')
    return value


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    recording = commands.add_parser('record', help='record the sysroot script outputs')
    recording.add_argument('receipt', type=Path, help='the host folder of a stdlib_targets --archives run')
    commands.add_parser('record-test', help='record the test graph and its build script output')
    commands.add_parser('show', help='print the derived configuration')
    args = parser.parse_args()
    if args.command == 'record':
        record(args.receipt)
    if args.command == 'record-test':
        record_test()
    core, result, environment = guests()
    print(json.dumps({'core': core, 'guests': result, 'environment': environment}, indent=2))
    if TEST_GRAPH.is_file():
        print(json.dumps({'test_guests': test_guests()}, indent=2))
    return 0


if __name__ == '__main__':
    sys.exit(main())
