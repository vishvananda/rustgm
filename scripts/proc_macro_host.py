#!/usr/bin/env python3
"""Build a procedural-macro host executable with RustGM.

A macro crate becomes a host in two whole-graph sessions over one source
tree (spec.md, "Procedural-macro hosts"):

1. The interface session expands the std graph, `rustc-literal-escaper`, the
   original `proc_macro`, the macro crate's dependencies and the macro crate,
   and writes the interface and the harness crate.
2. The host session compiles the same graph, then the server crate and the
   harness crate as the binary, and links it through CPPGM and the host
   linker.

The graph file names the macro crate's own guests (its dependencies, then the
crate): `{"crate": NAME, "guests": [{name, edition, path, cfg}, ...]}`, with
paths relative to `--sources`. The std graph comes from PA37's configuration
in its hosted form.
"""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))

import build_self_hosting as whole  # noqa: E402
import link_self_hosting as link_stage  # noqa: E402
import pa37_self_host as pa37  # noqa: E402
import setup_rust_src  # noqa: E402

FORMAT = 'rustgm-proc-macro-host/1'
SERVER = 'rustgm_proc_macro_server'
SERVER_SOURCE = ROOT / 'dev/proc-macro-server/src'
LIBRARY_GUESTS = [
    {'name': 'rustc_literal_escaper', 'edition': '2021',
     'path': 'library/vendor/rustc-literal-escaper-0.0.8/src/lib.rs',
     'cfg': ['feature="rustc-dep-of-std"']},
    {'name': 'proc_macro', 'edition': '2024', 'path': 'library/proc_macro/src/lib.rs',
     'cfg': ['feature="default"', 'feature="rustc-dep-of-std"']},
]


def std_graph():
    """Core and the std graph's guests, through std."""
    base = json.loads((ROOT / 'pa37/configuration.json').read_text())
    guests = []
    for guest in base['guests']:
        guests.append(guest)
        if guest['name'] == 'std':
            break
    return base['core'], guests


def assemble(sources):
    """Copy the original library sources and the server crate under `sources`."""
    library = setup_rust_src.ensure_rust_library(ROOT, verify=False)
    for sub in (*pa37.STDLIB_LIBRARY_SUBTREES, 'proc_macro'):
        target = sources / 'library' / sub
        if not target.exists():
            pa37.copy_tree_regular(library / sub, target)
    for crate in (*pa37.STDLIB_VENDOR_CRATES, 'rustc-literal-escaper-0.0.8'):
        target = sources / 'library/vendor' / crate
        if not target.exists():
            pa37.copy_tree_regular(library / 'vendor' / crate, target)
    server = sources / 'rustgm/proc-macro-server/src'
    if server.exists():
        shutil.rmtree(server)
    pa37.copy_tree_regular(SERVER_SOURCE, server)


def identity(graph, sources, compiler):
    """The host's identity key: the compiler and every source the graph reads."""
    hasher = hashlib.sha256()
    hasher.update(whole.artifact(compiler)['sha256'].encode())
    hasher.update(json.dumps(graph, sort_keys=True).encode())
    hasher.update(whole.fingerprint(whole.inventory(sources)).encode())
    return f"{graph['crate']}-{hasher.hexdigest()[:32]}"


def build(graph_path, sources, compiler, work, timeout, optimization):
    graph = json.loads(Path(graph_path).read_text())
    name = graph['crate']
    if not graph['guests'] or graph['guests'][-1]['name'] != name:
        raise ValueError('the macro crate must be the graph\'s last guest')
    sources = Path(sources).resolve(strict=True)
    work = Path(work).resolve()
    if work.exists():
        shutil.rmtree(work)
    work.mkdir(parents=True)
    assemble(sources)
    harness_relative = f'rustgm/harness/{name}.rs'
    harness = sources / harness_relative
    harness.parent.mkdir(parents=True, exist_ok=True)
    if harness.exists():
        harness.unlink()
    core, std_guests = std_graph()
    macro_guests = [*std_guests, *LIBRARY_GUESTS, *graph['guests']]
    key = identity(graph, sources, compiler)
    interface = work / f'{name}.interface'
    expansion = {'core': core, 'guests': macro_guests,
                 'arguments': ['--proc-macro-crate', name]}
    arguments, roots = whole.source_arguments(expansion, application=False)
    # The strict profile selects LowIR; this session only expands.
    arguments = [argument for argument in arguments if argument != '--emit-lowir']
    command = [str(compiler), '--emit-expanded-crate', *arguments,
               '--proc-macro-identity', key, '--proc-macro-interface-output', str(interface),
               '--proc-macro-harness-output', str(harness), roots[0]]
    result = whole.measure(command, cwd=sources, stdout=work / 'interface.stdout',
                           stderr=work / 'interface.stderr', limit=timeout,
                           environment=whole.COMPILER_ENVIRONMENT)
    if result['status'] != 0 or result['timed_out'] or not interface.is_file():
        raise ValueError(f'interface session failed; see {work / "interface.stderr"}')
    host = {'core': core,
            'guests': [*macro_guests,
                       {'name': SERVER, 'edition': '2024',
                        'path': 'rustgm/proc-macro-server/src/lib.rs', 'cfg': []},
                       {'name': 'app', 'edition': '2024', 'path': harness_relative, 'cfg': []}],
            'arguments': ['--proc-macro-crate', name]}
    linker = pa37.default_linker()
    plan = whole.freeze(host, sources, compiler, linker, work / 'graph.json')
    receipt = whole.build(work / 'graph.json', sources, compiler, plan['stage0_sha256'],
                          work / 'target', timeout)
    if receipt.get('state') != 'complete':
        raise ValueError(f"host session failed: {receipt.get('error')}")
    linked = link_stage.link(work / 'target', None, work / 'native', linker,
                             plan['tools']['linker'], timeout=timeout,
                             optimization=optimization)['linked_compiler']
    record = {'format': FORMAT, 'crate': name, 'identity': key,
              'interface': whole.artifact(interface), 'host': linked,
              'interface_seconds': result['seconds'],
              'host_seconds': receipt['command']['seconds']}
    whole.save(work / 'host.json', record)
    return record


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('graph', type=Path)
    parser.add_argument('--sources', type=Path, required=True)
    parser.add_argument('--work', type=Path, required=True)
    parser.add_argument('--compiler', type=Path, default=ROOT / 'obj/rust/release/rustgm')
    parser.add_argument('--timeout', type=int, default=3600)
    parser.add_argument('--optimization', type=int, default=1)
    args = parser.parse_args()
    try:
        record = build(args.graph, args.sources, args.compiler.resolve(strict=True), args.work,
                       args.timeout, args.optimization)
    except (OSError, ValueError) as error:
        print(f'proc-macro host: {error}', file=sys.stderr)
        return 1
    print(json.dumps(record, indent=2, sort_keys=True))
    return 0


if __name__ == '__main__':
    sys.exit(main())
