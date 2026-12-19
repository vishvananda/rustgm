#!/usr/bin/env python3
"""Build a procedural-macro host executable with RustGM.

A macro crate becomes a host in two whole-graph sessions over one source
tree (spec.md, "Procedural-macro hosts"):

1. The interface session reads the macro crate's entries and writes the
   interface and the harness crate. A root that invokes an item macro is
   expanded over the std graph, `rustc-literal-escaper`, the original
   `proc_macro` and the macro crate's dependencies.
2. The host session compiles the same graph, then the server crate and the
   harness crate as the binary, and links it through CPPGM and the host
   linker.

The graph file names the macro crate's own guests (its dependencies, then the
crate) and the folders they come from:
`{"crate": NAME, "guests": [{name, edition, path, cfg, env}, ...],
"inputs": {TREE_FOLDER: SOURCE, ...}}`. Guest paths are relative to the
tool's tree, and sources relative to the graph file. The host is a host tool
(`scripts/host_tools.py`), cached by identity.
"""
import argparse
import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))

import build_self_hosting as whole  # noqa: E402
import host_tools  # noqa: E402

FORMAT = 'rustgm-proc-macro-host/2'
SERVER = 'rustgm_proc_macro_server'
SERVER_INPUTS = {
    'rustgm/proc-macro-server/src': ROOT / 'dev/proc-macro-server/src',
    # The server includes the protocol's constants by path from the frontend.
    'rustgm/src/expand/procedural/protocol.rs': ROOT / 'dev/src/expand/procedural/protocol.rs',
}


# PA38 and PA39 course bundles may precede the PA40 configuration. When the
# recorded Cargo unit graph (`pa40/hosted/std.json`) is present, derive
# `rustc_literal_escaper` and `proc_macro` directly from it (criterion F1).
_PRE_PA40_ABORT_LIBRARY_GUESTS = (
    {'name': 'rustc_literal_escaper', 'edition': '2021',
     'path': 'library/vendor/rustc-literal-escaper-0.0.8/src/lib.rs',
     'cfg': ['feature="rustc-dep-of-std"']},
    {'name': 'proc_macro', 'edition': '2024', 'path': 'library/proc_macro/src/lib.rs',
     'cfg': ['feature="default"', 'feature="rustc-dep-of-std"']},
)


def abort_library_guests():
    """Return `rustc_literal_escaper` and `proc_macro` guests for abort mode."""
    hosted = host_tools.hosted_configuration
    if hosted.UNWIND_GRAPH.is_file() and hosted.UNWIND_RECORDED.is_file():
        _, unwind_guests, _ = hosted.guests(panic_strategy='unwind')
        selected = [dict(g) for g in unwind_guests
                    if g['name'] in ('rustc_literal_escaper', 'proc_macro')]
        if len(selected) == 2:
            return selected
    return [dict(g) for g in _PRE_PA40_ABORT_LIBRARY_GUESTS]


def default_panic_strategy():
    return ('unwind' if host_tools.hosted_configuration.UNWIND_GRAPH.is_file() else 'abort')


def load(graph_path):
    graph_path = Path(graph_path).resolve(strict=True)
    graph = json.loads(graph_path.read_text())
    name = graph['crate']
    if not graph['guests'] or graph['guests'][-1]['name'] != name:
        raise ValueError("the macro crate must be the graph's last guest")
    inputs = {folder: (graph_path.parent / source).resolve(strict=True)
              for folder, source in graph['inputs'].items()}
    return graph, inputs


def build(graph_path, compiler, *, cache=host_tools.CACHE, timeout=3600, optimization=1,
          panic_strategy=None):
    graph, inputs = load(graph_path)
    return build_graph(graph, inputs, compiler, cache=cache, timeout=timeout,
                       optimization=optimization, panic_strategy=panic_strategy)


def build_graph(graph, inputs, compiler, *, cache=host_tools.CACHE, timeout=3600,
                optimization=1, panic_strategy=None, arguments=()):
    """Build one macro crate's host from its guests and resolved inputs.

    `arguments` are further driver options for both sessions, such as the
    macro hosts its own dependencies use."""
    extra = list(arguments)
    if set(inputs) & set(SERVER_INPUTS):
        raise ValueError('a macro crate input overlaps the server crate')
    inputs = {**inputs, **SERVER_INPUTS}
    name = graph['crate']
    if panic_strategy is None:
        panic_strategy = default_panic_strategy()
    macro_guests = graph['guests']
    if panic_strategy == 'abort':
        macro_guests = [*abort_library_guests(), *macro_guests]
    harness_relative = f'rustgm/harness/{name}.rs'
    compiler = Path(compiler).resolve(strict=True)

    def interface(sources, folder, key):
        expansion = host_tools.session(
            macro_guests, ['--proc-macro-crate', name, *extra], panic_strategy=panic_strategy)
        arguments, roots = whole.source_arguments(expansion, application=False)
        # The strict profile selects LowIR; this session only expands.
        arguments = [argument for argument in arguments if argument != '--emit-lowir']
        path = folder / f'{name}.interface'
        harness = sources / harness_relative
        harness.parent.mkdir(parents=True, exist_ok=True)
        command = [str(compiler), '--emit-expanded-crate', *arguments,
                   '--proc-macro-identity', key, '--proc-macro-interface-output', str(path),
                   '--proc-macro-harness-output', str(harness), roots[0]]
        result = whole.measure(command, cwd=sources, stdout=folder / 'interface.stdout',
                               stderr=folder / 'interface.stderr', limit=timeout,
                               environment=whole.COMPILER_ENVIRONMENT)
        (folder / 'interface.stdout').unlink()
        if result['status'] != 0 or result['timed_out'] or not path.is_file():
            raise ValueError(f'interface session failed; see {folder / "interface.stderr"}')
        return {'crate': name, 'interface': whole.artifact(path),
                'interface_seconds': result['seconds']}

    guests = [*macro_guests,
              {'name': SERVER, 'edition': '2024',
               'path': 'rustgm/proc-macro-server/src/lib.rs', 'cfg': []},
              {'name': 'app', 'edition': '2024', 'path': harness_relative, 'cfg': []}]
    return host_tools.build(name, guests, inputs, compiler,
                            arguments=['--proc-macro-crate', name, *extra], cache=cache,
                            timeout=timeout, optimization=optimization, prepare=interface,
                            panic_strategy=panic_strategy)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('graph', type=Path)
    parser.add_argument('--compiler', type=Path, default=ROOT / 'obj/rust/release/rustgm')
    parser.add_argument('--cache', type=Path, default=host_tools.CACHE)
    parser.add_argument('--timeout', type=int, default=3600)
    parser.add_argument('--optimization', type=int, default=1)
    parser.add_argument('--panic', choices=('abort', 'unwind'))
    args = parser.parse_args()
    try:
        record = build(args.graph, args.compiler, cache=args.cache, timeout=args.timeout,
                       optimization=args.optimization, panic_strategy=args.panic)
    except (OSError, ValueError, KeyError) as error:
        print(f'proc-macro host: {error}', file=sys.stderr)
        return 1
    print(json.dumps(record, indent=2, sort_keys=True))
    return 0


if __name__ == '__main__':
    sys.exit(main())
