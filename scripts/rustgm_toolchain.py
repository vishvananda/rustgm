#!/usr/bin/env python3
"""Lay out RustGM's sysroot as rustc's, under `obj/toolchain` (PA46 step 4).

`rustgm` finds its sysroot from its own location, as rustc does, so Cargo can
call it directly (`RUSTC=obj/toolchain/bin/rustgm cargo check`):

    bin/rustgm                          a hard link to the compiler
    lib/rustlib/src/rust/               the assembled library sources: the std
                                        graph, proc_macro, panic_unwind, test,
                                        their vendored crates and the
                                        compiler_builtins stand-in
    lib/rustlib/rustgm/hosted-abort.args
    lib/rustlib/rustgm/hosted-unwind.args
                                        the hosted configuration as the
                                        driver's own source-graph options,
                                        one argument per line, absolute paths
    lib/rustlib/rustgm/hosted-unwind-test.args
                                        the unwind configuration followed by
                                        the original `test` crate and its
                                        dependencies, for `rustc --test`
    lib/rustlib/rustgm/proc-macro-server/
                                        the server half of the bridge, laid
                                        out as a host tool's tree expects
    lib/rustlib/rustgm/text-backend     the pinned CPPGM object backend, for
                                        the text adapter when the in-process
                                        bridge cannot load; absent when the
                                        backend is not configured
    lib/rustlib/x86_64-unknown-linux-gnu/lib/
                                        empty: recipes live beside Cargo's units

The library sources are copied once; rebuilding the compiler only re-links
`bin/rustgm`. The configuration files are rewritten on every run, from the
recorded hosted configuration (`scripts/hosted_configuration.py`).
"""
import argparse
import os
from pathlib import Path
import shutil
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))

import backend  # noqa: E402
import build_self_hosting as whole  # noqa: E402
import host_tools  # noqa: E402
import hosted_configuration  # noqa: E402
import proc_macro_host  # noqa: E402

TARGET = 'x86_64-unknown-linux-gnu'
DEFAULT_ROOT = ROOT / 'obj/toolchain'
COMPILERS = (ROOT / 'obj/rust/observe/rustgm', ROOT / 'obj/rust/dev-fast/rustgm')
STRATEGIES = ('abort', 'unwind')


def default_compiler():
    """The newest observe or dev-fast build."""
    built = [path for path in COMPILERS if path.is_file()]
    if not built:
        raise ValueError('no compiler: run `make observe` or pass --compiler')
    return max(built, key=lambda path: path.stat().st_mtime)


def link_compiler(compiler, destination):
    """Replace `destination` with a hard link to `compiler` (a copy across devices)."""
    destination.parent.mkdir(parents=True, exist_ok=True)
    partial = destination.with_name(destination.name + '.partial')
    partial.unlink(missing_ok=True)
    try:
        os.link(compiler, partial)
    except OSError:
        shutil.copy2(compiler, partial)
    partial.replace(destination)


def hosted_arguments(sources, panic_strategy, test=False):
    """The driver's source-graph options for the hosted configuration.

    The core root comes last, as the positional source of the course
    command line; every path is absolute under `sources`. A test harness's
    configuration adds the test graph's guests after the unwind graph's."""
    core, guests, _ = hosted_configuration.guests(panic_strategy=panic_strategy)
    if test:
        guests = [*guests, *hosted_configuration.test_guests()]
    configuration = {'core': core, 'guests': guests}
    if panic_strategy == 'unwind':
        configuration['panic_strategy'] = 'unwind'
    arguments, roots = whole.source_arguments(configuration, application=False)
    absolute = []
    following_guest = False
    for argument in arguments:
        if following_guest:
            head, separator, path = argument.partition('=')
            if not separator:
                raise ValueError(f'malformed source guest: {argument}')
            argument = f'{head}={sources / path}'
        following_guest = argument == '--source-guest'
        absolute.append(argument)
    absolute.append(str(sources / roots[0]))
    for argument in absolute:
        if '\n' in argument or '\r' in argument or not argument:
            raise ValueError(f'an argument file cannot hold {argument!r}')
    return absolute


def write_text(path, text):
    partial = path.with_name(path.name + '.partial')
    partial.write_text(text)
    partial.replace(path)


def copy_server(destination):
    """The proc-macro server's inputs under their host-tool tree folders."""
    if destination.exists():
        shutil.rmtree(destination)
    for folder, source in proc_macro_host.SERVER_INPUTS.items():
        for relative, path in host_tools.regular_files(source).items():
            target = destination / folder
            if not Path(source).is_file():
                target = target / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, target)


def write_text_backend(path):
    """Record the verified pinned `cppgm`, or remove a stale record."""
    try:
        cppgm = Path(backend.load_tools(('cppgm',))['cppgm']).resolve(strict=True)
    except (OSError, ValueError, KeyError):
        path.unlink(missing_ok=True)
        return
    write_text(path, f'{cppgm}\n')


def lay_out(root, compiler):
    root = Path(root).resolve()
    rustlib = root / 'lib/rustlib'
    sources = rustlib / 'src/rust'
    sources.mkdir(parents=True, exist_ok=True)
    test_subtrees, test_vendor = hosted_configuration.test_sources()
    hosted_configuration.assemble(sources, (*host_tools.LIBRARY_SUBTREES, *test_subtrees),
                                  (*host_tools.LIBRARY_VENDOR, *test_vendor))
    configuration = rustlib / 'rustgm'
    configuration.mkdir(parents=True, exist_ok=True)
    for strategy in STRATEGIES:
        lines = hosted_arguments(sources, strategy)
        write_text(configuration / f'hosted-{strategy}.args', ''.join(f'{line}\n' for line in lines))
    lines = hosted_arguments(sources, 'unwind', test=True)
    write_text(configuration / 'hosted-unwind-test.args', ''.join(f'{line}\n' for line in lines))
    copy_server(configuration / 'proc-macro-server')
    write_text_backend(configuration / 'text-backend')
    (rustlib / TARGET / 'lib').mkdir(parents=True, exist_ok=True)
    link_compiler(compiler, root / 'bin/rustgm')
    return root


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--compiler', type=Path,
                        help='the RustGM compiler (default: the newest observe or dev-fast build)')
    parser.add_argument('--root', type=Path, default=DEFAULT_ROOT,
                        help='the sysroot to write (default: obj/toolchain)')
    parser.add_argument('--link-only', action='store_true',
                        help='only re-link bin/rustgm to the compiler')
    args = parser.parse_args(argv)
    try:
        compiler = (args.compiler or default_compiler()).resolve(strict=True)
        if args.link_only:
            link_compiler(compiler, Path(args.root).resolve() / 'bin/rustgm')
            root = Path(args.root).resolve()
        else:
            root = lay_out(args.root, compiler)
    except (OSError, ValueError) as error:
        print(f'rustgm_toolchain: {error}', file=sys.stderr)
        return 1
    print(f'{root}/bin/rustgm -> {compiler}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
