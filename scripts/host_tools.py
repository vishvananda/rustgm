#!/usr/bin/env python3
"""Host tools compiled by RustGM (spec.md, "Host tools").

A host tool, such as a build script or a procedural-macro host, is one strict
whole-graph session over the hosted std graph. It ends with the tool's binary
crate and is linked through CPPGM and the host linker. Its sources are the
pinned library, shared through hard links, plus the tool's own crates. The
tool is cached under `obj/host-tools` using the compiler, the session's crate
plan and sources, and the native backend lock and optimization level.
"""
import contextlib
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))

import build_self_hosting as whole  # noqa: E402
import hosted_configuration  # noqa: E402
import link_self_hosting as link_stage  # noqa: E402
import pa37_self_host as pa37  # noqa: E402

FORMAT = 'rustgm-host-tool/1'
CACHE = ROOT / 'obj/host-tools'
# The library a host tool may read: the std graph, and what a macro host adds.
LIBRARY_SUBTREES = ('panic_unwind', 'proc_macro')
LIBRARY_VENDOR = ('rustc-literal-escaper-0.0.8',)
_LIBRARIES = {}


def digest_text(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True).encode()).hexdigest()


@contextlib.contextmanager
def locked(path):
    """Serialize work on one cache entry across processes."""
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open('a') as stream:
        fcntl.flock(stream, fcntl.LOCK_EX)
        try:
            yield
        finally:
            fcntl.flock(stream, fcntl.LOCK_UN)


def library(cache=CACHE):
    """The shared, assembled library tree and its fingerprint."""
    cache = Path(cache).resolve()
    if cache in _LIBRARIES:
        return _LIBRARIES[cache]
    folder = cache / 'library-unwind'
    with locked(cache / 'library-unwind.lock'):
        stamp = folder / '.rustgm-library.json'
        if not stamp.is_file():
            if folder.exists():
                shutil.rmtree(folder)
            staging = cache / 'library-unwind.partial'
            if staging.exists():
                shutil.rmtree(staging)
            staging.mkdir(parents=True)
            hosted_configuration.assemble(staging, LIBRARY_SUBTREES, LIBRARY_VENDOR)
            fingerprint = whole.fingerprint(whole.inventory(staging))
            staging.rename(folder)
            stamp.write_text(json.dumps({'fingerprint': fingerprint}) + '\n')
        fingerprint = json.loads(stamp.read_text())['fingerprint']
    _LIBRARIES[cache] = (folder, fingerprint)
    return folder, fingerprint


def regular_files(root):
    root = Path(root)
    if root.is_file():
        return {root.name: root}
    files = {}
    for path in sorted(root.rglob('*')):
        if path.is_symlink():
            raise ValueError(f'host tool input is a symlink: {path}')
        if path.is_file():
            files[path.relative_to(root).as_posix()] = path
    return files


def inputs_digest(inputs):
    """`inputs` maps a folder of the tool's tree to a file or directory."""
    rows = []
    for destination, source in sorted(inputs.items()):
        for relative, path in regular_files(source).items():
            rows.append((destination, relative, whole.digest(path)))
    return digest_text(rows)


def identity(configuration, inputs, compiler, cache=CACHE, *, optimization=1, native=None):
    _, fingerprint = library(cache)
    identity = {'format': FORMAT, 'compiler': whole.artifact(compiler)['sha256'],
                'configuration': configuration, 'library': fingerprint,
                'inputs': inputs_digest(inputs),
                'backend_lock': whole.digest(ROOT / 'backend.lock.json'),
                'optimization': optimization}
    if native:
        # Build-script link directives: the libraries, their search paths and
        # the bytes of each static archive they select.
        identity['native'] = native
    if configuration.get('panic_strategy') == 'unwind':
        identity['objcopy'] = whole.digest(whole.unwind_objcopy())
    return digest_text(identity)[:40]


def tree(inputs, folder, cache=CACHE):
    """A tool's own source tree: hard links to the library, then its inputs."""
    source, _ = library(cache)
    if folder.exists():
        shutil.rmtree(folder)
    for relative, path in regular_files(source).items():
        if relative == '.rustgm-library.json':
            continue
        destination = folder / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        try:
            os.link(path, destination)
        except OSError:
            shutil.copyfile(path, destination)
    for destination, source in sorted(inputs.items()):
        for relative, path in regular_files(source).items():
            target = folder / destination / relative
            if Path(source).is_file():
                target = folder / destination
            if target.exists():
                raise ValueError(f'host tool input overlaps the library: {target}')
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, target)
    return folder


def session(guests, arguments=(), *, panic_strategy='abort'):
    """A session over the hosted std graph and `guests`, whose last is `app`."""
    core, std_guests, _ = hosted_configuration.guests(panic_strategy=panic_strategy)
    configuration = {'core': core, 'guests': [*std_guests, *guests], 'arguments': list(arguments)}
    if panic_strategy == 'unwind':
        configuration['panic_strategy'] = panic_strategy
    return configuration


def compile_program(configuration, sources, folder, compiler, timeout, optimization, *,
                    libraries=(), search=()):
    """Compile and link one session; keep only the executable and receipts.

    `libraries` ({name, kind}) and `search` directories are native link
    directives beyond the graph's own, as Cargo passes from build scripts."""
    linker = pa37.default_linker()
    plan = whole.freeze(configuration, sources, compiler, linker, folder / 'graph.json')
    receipt = whole.build(folder / 'graph.json', sources, compiler, plan['stage0_sha256'],
                          folder / 'target', timeout)
    linked = link_stage.link(folder / 'target', None, folder / 'native', linker,
                             plan['tools']['linker'], timeout=timeout,
                             optimization=optimization, extra_libraries=list(libraries),
                             extra_search=list(search))['linked_compiler']
    # The session's LowIR and objects are rebuildable from the identity.
    for path in (*folder.glob('target/*.lowir'), *folder.glob('native/*.o')):
        path.unlink()
    return linked, receipt['command']['seconds']


def cached(folder):
    """A complete entry whose executable still has its recorded hash."""
    path = folder / 'tool.json'
    if not path.is_file():
        return None
    record = json.loads(path.read_text())
    executable = Path(record['executable']['path'])
    if (record.get('format') != FORMAT or not executable.is_file()
            or whole.digest(executable) != record['executable']['sha256']):
        return None
    return record


def build(name, guests, inputs, compiler, *, arguments=(), cache=CACHE, timeout=3600,
          optimization=1, prepare=None, panic_strategy='abort', libraries=(), search=()):
    """Build the tool once per identity and return its record.

    `prepare(sources, folder, key)` runs in the fresh tree before the
    session, as a macro host's interface session does, and returns fields for
    the record. Its work must follow from the configuration and inputs.
    """
    compiler = Path(compiler).resolve(strict=True)
    configuration = session(guests, arguments, panic_strategy=panic_strategy)
    native = None
    if libraries or search:
        pins = link_stage.extra_static_pins(libraries, search)
        native = {'libraries': list(libraries), 'search': [str(path) for path in search],
                  'static': {name: pin['sha256'] for name, pin in pins.items()}}
    key = f"{name}-{identity(configuration, inputs, compiler, cache, optimization=optimization, native=native)}"
    folder = Path(cache).resolve() / key
    with locked(Path(cache).resolve() / f'{key}.lock'):
        record = cached(folder)
        if record is not None:
            return {**record, 'cached': True}
        if folder.exists():
            shutil.rmtree(folder)
        folder.mkdir(parents=True)
        sources = tree(inputs, folder / 'sources', cache)
        fields = prepare(sources, folder, key) if prepare is not None else {}
        linked, seconds = compile_program(configuration, sources, folder, compiler, timeout,
                                          optimization, libraries=libraries, search=search)
        shutil.rmtree(sources)
        record = {'format': FORMAT, 'name': name, 'identity': key, 'executable': linked,
                  'compile_seconds': seconds, **fields}
        whole.save(folder / 'tool.json', record)
        return {**record, 'cached': False}
