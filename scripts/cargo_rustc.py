#!/usr/bin/env python3
"""RustGM as Cargo's compiler: `RUSTC=scripts/cargo_rustc.py cargo build`.

Interim reference for PA46 (docs/cargo-builds-plan.md): rustgm's own rustc
interface replaces this script once it builds the same workspaces with the same output.

Cargo plans the build and runs build scripts. RustGM compiles every crate,
build scripts and procedural macros included, and the host links. Cargo
calls this adapter once per unit, as it would call rustc:

- A query (`-vV`, `--version`, `--print ...`) is answered from answers
  recorded once from the pinned toolchain (`record-queries`).
- A library writes a *recipe* at each output Cargo expects (`.rlib`,
  `.rmeta`): the crate's root, edition, cfgs, environment, externs, native
  link directives and a hard-link view of the files its package holds. A
  local library is also checked: one session over std, its recipe closure
  and the crate, whose dep-info becomes Cargo's.
- A procedural-macro crate builds a host (PA38/PA39); its `.so` path holds a
  recipe naming the host.
- A program, build scripts included, compiles its recipe closure as one
  session over std and is linked with its native directives.
- A compile a build script runs to probe the compiler (autocfg, rustix) is a
  check session over std: it succeeds when the crate compiles.

Separate compilation against std metadata is not available yet, so every
final unit compiles its whole graph. Environment:
  RUSTGM_COMPILER        the RustGM compiler (required)
  RUSTGM_CARGO_CACHE     the host-tool cache (default obj/host-tools)
  RUSTGM_CARGO_QUERIES   recorded query answers (default obj/cargo-rustc/queries.json)
  RUSTGM_CARGO_TIMEOUT   seconds for one session (default 3600)
"""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))

import build_self_hosting as whole  # noqa: E402
import host_tools  # noqa: E402
import proc_macro_host  # noqa: E402

FORMAT = 'rustgm-cargo-recipe/1'
QUERY_FORMAT = 'rustgm-cargo-queries/1'
MAIN = 'rustgm-cargo-main.rs'
PINNED = Path.home() / '.rustup/toolchains/1.98.0-x86_64-unknown-linux-gnu/bin/rustc'
TARGET = 'x86_64-unknown-linux-gnu'
VALUE_OPTIONS = {
    '--crate-name', '--edition', '--crate-type', '--emit', '-C', '--codegen', '--out-dir',
    '-L', '--extern', '--cfg', '--check-cfg', '--cap-lints', '--error-format', '--json',
    '--target', '-l', '--diagnostic-width', '--print', '-A', '-W', '-D', '-F', '--allow',
    '--warn', '--deny', '--forbid', '--force-warn', '--sysroot', '--remap-path-prefix',
    '-o', '--explain', '--crate-attr', '-Z',
}
SHORT_VALUES = ('-C', '-L', '-l', '-A', '-W', '-D', '-F', '-Z')
# Variables a crate's own environment keeps besides CARGO_* and OUT_DIR.
DROPPED = {'CARGO_MAKEFLAGS', 'CARGO_ENCODED_RUSTFLAGS'}
CRATE_TYPES = ('bin', 'lib', 'rlib', 'proc-macro', 'dylib', 'cdylib', 'staticlib')


class Failure(Exception):
    """A unit RustGM cannot or did not compile; the message goes to Cargo."""


def expand_argfiles(argv):
    expanded = []
    for argument in argv:
        if argument.startswith('@') and len(argument) > 1:
            expanded.extend(Path(argument[1:]).read_text().splitlines())
        else:
            expanded.append(argument)
    return expanded


class Invocation:
    """One rustc command line as Cargo or a build script wrote it."""

    def __init__(self, argv):
        self.values, self.flags, self.source = {}, [], None
        index = 0
        while index < len(argv):
            argument = argv[index]
            if argument.startswith('--') and '=' in argument:
                name, value = argument.split('=', 1)
            elif argument in VALUE_OPTIONS:
                if index + 1 >= len(argv):
                    raise Failure(f'{argument} requires a value')
                name, value = argument, argv[index + 1]
                index += 1
            elif argument[:2] in SHORT_VALUES and len(argument) > 2:
                name, value = argument[:2], argument[2:]
            elif argument == '-' or (not argument.startswith('-')):
                if self.source is not None:
                    raise Failure(f'more than one input: {self.source}, {argument}')
                self.source = argument
                name = None
            else:
                name, value = None, None
                self.flags.append(argument)
            if name is not None:
                self.values.setdefault('-C' if name == '--codegen' else name, []).append(value)
            index += 1
        self.codegen = {}
        for value in self.values.get('-C', []):
            key, _, setting = value.partition('=')
            self.codegen[key] = setting

    def one(self, name, default=None):
        values = self.values.get(name)
        return values[-1] if values else default

    @property
    def crate_types(self):
        types = []
        for value in self.values.get('--crate-type', []):
            types.extend(kind for kind in value.split(',') if kind)
        return types or ['bin']

    @property
    def emits(self):
        kinds = []
        for value in self.values.get('--emit', []):
            kinds.extend(kind.split('=', 1)[0] for kind in value.split(',') if kind)
        return kinds or ['link']

    @property
    def query(self):
        return ('--print' in self.values or '-vV' in self.flags or '-V' in self.flags
                or '--version' in self.flags)


# Queries -------------------------------------------------------------------

def record_queries(output):
    """Record the pinned toolchain's answers to the queries Cargo makes."""
    def run(*arguments):
        result = subprocess.run([str(PINNED), *arguments], input=b'', capture_output=True,
                                check=True)
        return result.stdout.decode()
    names = {}
    for kind in CRATE_TYPES:
        if kind == 'lib':
            continue
        lines = run('-', '--crate-name', '___', '--print=file-names', '--target', TARGET,
                    '--crate-type', kind).splitlines()
        names[kind] = lines
    answers = {'format': QUERY_FORMAT, 'version': run('--version'),
               'verbose_version': run('-vV'), 'file_names': names,
               'cfg': run('-', '--crate-name', '___', '--print=cfg', '--target', TARGET),
               'split_debuginfo': run('-', '--crate-name', '___', '--print=split-debuginfo',
                                      '--target', TARGET)}
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(answers, indent=1) + '\n')


def answer_query(invocation):
    path = Path(os.environ.get('RUSTGM_CARGO_QUERIES', ROOT / 'obj/cargo-rustc/queries.json'))
    try:
        answers = json.loads(path.read_text())
    except OSError as error:
        raise Failure(f'no recorded rustc query answers at {path}: {error}') from error
    if answers.get('format') != QUERY_FORMAT:
        raise Failure(f'{path} is not a {QUERY_FORMAT} record')
    target = invocation.one('--target', TARGET)
    if target != TARGET:
        raise Failure(f'RustGM targets only {TARGET}, not {target}')
    if '--version' in invocation.flags or '-V' in invocation.flags or '-vV' in invocation.flags:
        verbose = '-vV' in invocation.flags or '--verbose' in invocation.flags
        sys.stdout.write(answers['verbose_version' if verbose else 'version'])
        if '--print' not in invocation.values:
            return
    crate_name = invocation.one('--crate-name', 'main')
    for request in invocation.values.get('--print', []):
        request, _, destination = request.partition('=')
        if request == 'file-names':
            text = ''.join(f'{line.replace("___", crate_name)}\n'
                           for kind in invocation.crate_types
                           for line in answers['file_names']['rlib' if kind == 'lib' else kind])
        elif request == 'sysroot':
            text = f'{ROOT}\n'
        elif request == 'split-debuginfo':
            text = answers['split_debuginfo']
        elif request == 'crate-name':
            text = f'{crate_name}\n'
        elif request == 'cfg':
            panic = invocation.codegen.get('panic', 'unwind')
            text = answers['cfg'].replace('panic="unwind"', f'panic="{panic}"')
        else:
            raise Failure(f'RustGM does not answer --print {request}')
        if destination:
            Path(destination).write_text(text)
        else:
            sys.stdout.write(text)


# Recipes -------------------------------------------------------------------

def mirrored(path):
    """A file's place in a session tree: root/<absolute path>."""
    return 'root' + str(Path(path).resolve())


def stage_view(source, view):
    """Hard-link the files a package can read: no target, dot or nested package."""
    source = Path(source).resolve()
    if view.exists():
        shutil.rmtree(view)
    view.mkdir(parents=True)
    pending = [source]
    count = 0
    while pending:
        folder = pending.pop()
        for entry in sorted(folder.iterdir()):
            if entry.name.startswith('.'):
                continue
            if entry.is_dir() and not entry.is_symlink():
                if ((entry / 'CACHEDIR.TAG').is_file() or (entry / 'Cargo.toml').is_file()):
                    continue
                pending.append(entry)
                continue
            if not entry.is_file():
                continue
            destination = view / entry.relative_to(source)
            destination.parent.mkdir(parents=True, exist_ok=True)
            real = entry.resolve()
            try:
                os.link(real, destination)
            except OSError:
                shutil.copyfile(real, destination)
            count += 1
    return count


def build_output_env(out_dir):
    """The `rustc-env` variables the crate's build script set."""
    output = Path(out_dir).parent / 'output'
    names = set()
    if output.is_file():
        for line in output.read_text(errors='replace').splitlines():
            for prefix in ('cargo::rustc-env=', 'cargo:rustc-env='):
                if line.startswith(prefix):
                    names.add(line[len(prefix):].partition('=')[0])
    return names


def crate_environment():
    kept = build_output_env(os.environ['OUT_DIR']) if 'OUT_DIR' in os.environ else set()
    return {key: value for key, value in sorted(os.environ.items())
            if key not in DROPPED and (key.startswith('CARGO_') or key == 'CARGO'
                                       or key == 'OUT_DIR' or key in kept)}


def native_directives(invocation):
    libraries, search = [], []
    for value in invocation.values.get('-l', []):
        kind, _, name = value.rpartition('=')
        kind = kind.split(':', 1)[0] or 'dylib'
        name = name.split(':', 1)[0]
        if kind not in ('static', 'dylib'):
            raise Failure(f'unsupported native library kind {kind} for {name}')
        libraries.append({'name': name, 'kind': kind})
    for value in invocation.values.get('-L', []):
        kind, separator, path = value.partition('=')
        if not separator:
            kind, path = 'all', value
        if kind in ('native', 'all'):
            search.append(str(Path(path).resolve()))
    return libraries, search


def load_recipe(path):
    try:
        recipe = json.loads(Path(path).read_text())
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as error:
        raise Failure(f'{path} is not a RustGM recipe: {error}') from error
    if recipe.get('format') != FORMAT:
        raise Failure(f'{path} is not a {FORMAT} recipe')
    return recipe


def unit_name(invocation):
    crate = invocation.one('--crate-name')
    if crate is None:
        raise Failure('expected --crate-name')
    return crate, crate + invocation.codegen.get('extra-filename', '')


def describe(invocation, kind):
    """The recipe for this unit, without its files or host fields."""
    crate, unit = unit_name(invocation)
    if invocation.source in (None, '-'):
        raise Failure(f'{crate}: expected a source file')
    source = Path(invocation.source)
    if not source.is_absolute():
        source = Path.cwd() / source
    externs, macros = [], []
    for value in invocation.values.get('--extern', []):
        alias, separator, path = value.partition('=')
        alias = alias.split(':')[-1]
        if not separator:
            continue
        recipe = load_recipe(path)
        (macros if recipe['kind'] == 'proc-macro' else externs).append([alias, recipe['unit'],
                                                                         str(Path(path).resolve())])
    libraries, search = native_directives(invocation)
    return {'format': FORMAT, 'kind': kind, 'crate_name': crate, 'unit': unit,
            'edition': invocation.one('--edition', '2015'), 'source': str(source.resolve()),
            'cfg': list(invocation.values.get('--cfg', [])), 'env': crate_environment(),
            'externs': externs, 'macros': macros, 'libraries': libraries, 'search': search,
            'local': '--cap-lints' not in invocation.values}


def attach_views(recipe, folder):
    """Stage the package (and OUT_DIR) the crate may read, under `folder`."""
    manifest = Path(recipe['env'].get('CARGO_MANIFEST_DIR', Path(recipe['source']).parent))
    package = manifest.resolve()
    if not Path(recipe['source']).is_relative_to(package):
        package = Path(recipe['source']).parent
    view = folder / 'view'
    stage_view(package, view)
    recipe['package'] = str(package)
    inputs = {mirrored(package): str(view)}
    out_dir = recipe['env'].get('OUT_DIR')
    if out_dir and Path(out_dir).is_dir() and any(Path(out_dir).iterdir()):
        inputs[mirrored(out_dir)] = str(Path(out_dir).resolve())
    recipe['inputs'] = inputs


# Sessions ------------------------------------------------------------------

def closure(recipe):
    """Library recipes before their users, by unit; the recipe last."""
    ordered, seen = [], {}

    def visit(entry):
        for _, unit, path in entry['externs']:
            if unit not in seen:
                seen[unit] = None
                visit(load_recipe(path))
        ordered.append(entry)
    visit(recipe)
    return ordered


def session_guests(ordered, root_key=None):
    """Guests keyed apart from std's graph and from each other, each with its
    own extern list, and the macro-host arguments of every guest."""
    reserved = {'app', 'core'}
    for strategy in ('abort', 'unwind'):
        _, hosted, _ = host_tools.hosted_configuration.guests(panic_strategy=strategy)
        reserved |= {guest['name'] for guest in hosted}
    counts = {}
    for recipe in ordered:
        counts[recipe['crate_name']] = counts.get(recipe['crate_name'], 0) + 1
    keys = {}
    for index, recipe in enumerate(ordered):
        name = recipe['crate_name']
        if index == len(ordered) - 1 and root_key is not None:
            keys[recipe['unit']] = root_key
        elif counts[name] > 1 or name in reserved:
            suffix = recipe['unit'][len(name):].lstrip('-')
            key = f'{name}_{suffix}' if suffix else f'{name}_unit'
            keys[recipe['unit']] = key if len(key) <= 64 else f'u{hashlib.sha256(key.encode()).hexdigest()[:24]}'
        else:
            keys[recipe['unit']] = name
    guests, arguments, inputs = [], [], {}
    libraries, search = [], []
    for recipe in ordered:
        key = keys[recipe['unit']]
        guest = {'name': key, 'edition': recipe['edition'], 'path': mirrored(recipe['source']),
                 'cfg': recipe['cfg'], 'env': recipe['env'], 'stable': True,
                 'externs': [[alias, keys[unit]] for alias, unit, _ in recipe['externs']]}
        if key != recipe['crate_name']:
            guest['crate_name'] = recipe['crate_name']
        guests.append(guest)
        for alias, _, path in recipe['macros']:
            host = load_recipe(path)
            arguments += ['--source-guest-proc-macro-extern', f"{key}={alias}={host['interface']}",
                          '--source-guest-proc-macro-host', f"{key}={alias}={host['executable']}"]
        for destination, source in recipe['inputs'].items():
            if inputs.setdefault(destination, source) != source:
                raise Failure(f'two crates stage {destination} differently')
        libraries += [library for library in recipe['libraries'] if library not in libraries]
        search += [path for path in recipe['search'] if path not in search]
    return guests, arguments, inputs, (libraries, search)


def compiler():
    path = os.environ.get('RUSTGM_COMPILER')
    if not path:
        raise Failure('set RUSTGM_COMPILER to the RustGM compiler')
    return Path(path).resolve(strict=True)


def cache():
    return Path(os.environ.get('RUSTGM_CARGO_CACHE', host_tools.CACHE)).resolve()


def timeout():
    return int(os.environ.get('RUSTGM_CARGO_TIMEOUT', '3600'))


def panic_strategy(invocation):
    strategy = invocation.codegen.get('panic', 'unwind')
    if strategy not in ('abort', 'unwind'):
        raise Failure(f'unsupported panic strategy {strategy}')
    return strategy


def check(guests, arguments, inputs, folder, dep_info_key=None, *, panic='abort'):
    """Check a graph without linking: expand and lower every guest. A graph
    of libraries gets an empty program; a program's graph ends with `app`.

    Returns the dep-info rustc would write for `dep_info_key`, if given, with
    the session tree's paths mapped back to the files they mirror."""
    tree = folder / 'tree'
    host_tools.tree(inputs, tree, cache())
    if guests[-1]['name'] != 'app':
        (tree / MAIN).write_text('fn main() {}\n')
        guests = [*guests, {'name': 'app', 'edition': '2024', 'path': MAIN, 'cfg': [],
                            'externs': []}]
    configuration = host_tools.session(guests, arguments, panic_strategy=panic)
    command_arguments, roots = whole.source_arguments(configuration)
    raw = folder / 'raw.d'
    command = [str(compiler()), *command_arguments,
               '--native-links-output', str(folder / 'native-links.json'),
               '-o', str(folder / 'check.lowir')]
    if dep_info_key is not None:
        command += ['--source-guest-dep-info', f'{dep_info_key}={raw}']
    command.append(roots[0])
    try:
        result = subprocess.run(command, cwd=tree, env=whole.COMPILER_ENVIRONMENT,
                                stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                timeout=timeout(), check=False)
    except subprocess.TimeoutExpired as error:
        raise Failure(f'RustGM session timed out after {timeout()} s') from error
    finally:
        (folder / 'check.lowir').unlink(missing_ok=True)
    sys.stderr.write(result.stderr.decode(errors='replace'))
    if result.returncode != 0:
        raise Failure(f'RustGM exited with status {result.returncode}')
    text = None
    if dep_info_key is not None:
        prefix = f'{tree.resolve()}/root'
        text = raw.read_text().replace(prefix, '')
    shutil.rmtree(tree)
    return text


def outputs(invocation, unit, kind):
    """The files Cargo expects, by emit kind."""
    out_dir = Path(invocation.one('--out-dir', '.'))
    crate = invocation.one('--crate-name')
    extra = invocation.codegen.get('extra-filename', '')
    explicit = invocation.one('-o')
    files = {}
    for emit in invocation.emits:
        if emit == 'dep-info':
            files[emit] = out_dir / f'{crate}{extra}.d'
        elif emit == 'metadata':
            files[emit] = out_dir / f'lib{crate}{extra}.rmeta'
        elif emit == 'link':
            name = {'lib': f'lib{crate}{extra}.rlib', 'proc-macro': f'lib{crate}{extra}.so',
                    'bin': f'{crate}{extra}'}[kind]
            files[emit] = Path(explicit) if explicit else out_dir / name
        else:
            raise Failure(f'RustGM does not emit {emit}')
    return files


def listed_dep_info(recipe):
    """A superset of what the crate reads: every file its package view holds."""
    package = Path(recipe['package'])
    view = Path(recipe['inputs'][mirrored(package)])
    files = [recipe['source']]
    files += [str(package / path.relative_to(view)) for path in sorted(view.rglob('*'))
              if path.is_file() and str(package / path.relative_to(view)) != recipe['source']]
    escaped = ' '.join(file.replace(' ', '\\ ') for file in files)
    return f'x: {escaped}\n\n' + ''.join(f"{file.replace(' ', '\\ ')}:\n" for file in files)


def write_dep_info(path, target_files, text):
    """Cargo's dep-info: RustGM's rule, restated for each output Cargo reads."""
    rules, rest = [], []
    for line in text.splitlines():
        (rest if line.startswith('#') or not line.strip() or line.endswith(':') else rules).append(line)
    dependencies = rules[0].split(': ', 1)[1] if rules and ': ' in rules[0] else ''
    lines = [f'{file}: {dependencies}' for file in target_files]
    path.write_text('\n'.join([*lines, '', *rest]) + '\n')


def notify(files):
    for emit, path in files.items():
        if emit in ('metadata', 'link'):
            sys.stderr.write(json.dumps({'$message_type': 'artifact', 'artifact': str(path),
                                         'emit': emit}) + '\n')


# Units ---------------------------------------------------------------------

def library_unit(invocation):
    recipe = describe(invocation, 'lib')
    files = outputs(invocation, recipe['unit'], 'lib')
    folder = Path(invocation.one('--out-dir', '.')) / '.rustgm' / recipe['unit']
    folder.mkdir(parents=True, exist_ok=True)
    attach_views(recipe, folder)
    dep_info = None
    if recipe['local']:
        ordered = closure(recipe)
        guests, arguments, inputs, _ = session_guests(ordered)
        dep_info = check(guests, arguments, inputs, folder, guests[-1]['name'])
    text = json.dumps(recipe, indent=1, sort_keys=True) + '\n'
    for emit in ('metadata', 'link'):
        if emit in files:
            files[emit].write_text(text)
    if 'dep-info' in files:
        if dep_info is None:
            dep_info = listed_dep_info(recipe)
        write_dep_info(files['dep-info'],
                       [str(path) for emit, path in files.items() if emit != 'dep-info']
                       + [str(files['dep-info'])], dep_info)
    notify(files)


def proc_macro_unit(invocation):
    recipe = describe(invocation, 'proc-macro')
    files = outputs(invocation, recipe['unit'], 'proc-macro')
    folder = Path(invocation.one('--out-dir', '.')) / '.rustgm' / recipe['unit']
    folder.mkdir(parents=True, exist_ok=True)
    attach_views(recipe, folder)
    ordered = closure(recipe)
    guests, arguments, inputs, _ = session_guests(ordered, root_key=recipe['crate_name'])
    try:
        host = proc_macro_host.build_graph({'crate': recipe['crate_name'], 'guests': guests},
                                           inputs, compiler(), cache=cache(), timeout=timeout(),
                                           arguments=arguments)
    except (OSError, ValueError) as error:
        report_session(recipe['crate_name'])
        raise Failure(f"procedural-macro host for {recipe['crate_name']}: {error}") from error
    recipe.update(interface=host['interface']['path'], executable=host['executable']['path'],
                  identity=host['identity'])
    text = json.dumps(recipe, indent=1, sort_keys=True) + '\n'
    if 'link' in files:
        files['link'].write_text(text)
    if 'dep-info' in files:
        write_dep_info(files['dep-info'], [str(files['link']), str(files['dep-info'])],
                       listed_dep_info(recipe))
    notify(files)


def report_session(name):
    """Print the newest failed session's diagnostics for `name`."""
    candidates = sorted([*cache().glob(f'{name}-*/**/compile.stderr'),
                         *cache().glob(f'{name}-*/interface.stderr')],
                        key=lambda path: path.stat().st_mtime)
    if candidates:
        sys.stderr.write(candidates[-1].read_text(errors='replace'))


def program_unit(invocation):
    recipe = describe(invocation, 'bin')
    files = outputs(invocation, recipe['unit'], 'bin')
    folder = Path(invocation.one('--out-dir', '.')) / '.rustgm' / recipe['unit']
    folder.mkdir(parents=True, exist_ok=True)
    attach_views(recipe, folder)
    ordered = closure(recipe)
    guests, arguments, inputs, (libraries, search) = session_guests(ordered, root_key='app')
    panic = panic_strategy(invocation)
    dep_info = None
    if 'link' not in files:
        # `cargo check`: Cargo wants metadata and dep-info only.
        dep_info = check(guests, arguments, inputs, folder, 'app', panic=panic)
        if 'metadata' in files:
            files['metadata'].write_text(json.dumps(recipe, indent=1, sort_keys=True) + '\n')
    else:
        level = invocation.codegen.get('opt-level', '0')
        optimization = {'0': 0, '1': 1, '2': 2, '3': 3, 's': 2, 'z': 2}.get(level)
        if optimization is None:
            raise Failure(f'unsupported opt-level {level}')
        name = f"cargo-{recipe['unit']}"
        try:
            tool = host_tools.build(name, guests, inputs, compiler(), arguments=arguments,
                                    cache=cache(), timeout=timeout(), optimization=optimization,
                                    panic_strategy=panic, libraries=libraries,
                                    search=[Path(path) for path in search])
        except (OSError, ValueError) as error:
            report_session(name)
            raise Failure(f"{recipe['crate_name']}: {error}") from error
        output = files['link']
        temporary = output.with_name(output.name + '.rustgm-partial')
        shutil.copyfile(tool['executable']['path'], temporary)
        temporary.chmod(0o755)
        temporary.replace(output)
    if 'dep-info' in files:
        write_dep_info(files['dep-info'],
                       [str(path) for emit, path in files.items() if emit != 'dep-info']
                       + [str(files['dep-info'])], dep_info or listed_dep_info(recipe))
    notify(files)


def probe_unit(invocation):
    """A build script's probe: succeed exactly when the crate compiles."""
    crate = invocation.one('--crate-name', 'rustgm_probe')
    with tempfile.TemporaryDirectory(prefix='rustgm-probe-') as scratch:
        scratch = Path(scratch)
        source = Path(invocation.source) if invocation.source not in (None, '-') else None
        if source is None:
            source = scratch / 'input' / f'{crate}.rs'
            source.parent.mkdir()
            source.write_bytes(sys.stdin.buffer.read())
        elif not source.is_absolute():
            source = Path.cwd() / source
        externs = []
        for value in invocation.values.get('--extern', []):
            alias, separator, path = value.partition('=')
            if separator:
                recipe = load_recipe(path)
                if recipe['kind'] != 'proc-macro':
                    externs.append([alias.split(':')[-1], recipe['unit'], str(Path(path).resolve())])
        recipe = {'format': FORMAT, 'kind': 'lib', 'crate_name': crate, 'unit': crate,
                  'edition': invocation.one('--edition', '2015'), 'source': str(source.resolve()),
                  'cfg': list(invocation.values.get('--cfg', [])), 'env': {},
                  'externs': externs, 'macros': [], 'libraries': [], 'search': [],
                  'inputs': {mirrored(source.parent): str(source.parent.resolve())}}
        # Every guest is on the stable channel, where `#![feature]` is E0554:
        # build scripts probe exactly that to keep nightly code off.
        guests, arguments, inputs, _ = session_guests(closure(recipe))
        check(guests, arguments, inputs, scratch / 'session')
    for emit in invocation.emits:
        explicit = invocation.one('-o')
        if explicit:
            Path(explicit).write_text('')
        elif emit in ('metadata', 'llvm-ir', 'link', 'obj', 'asm'):
            out_dir = Path(invocation.one('--out-dir', '.'))
            suffix = {'metadata': '.rmeta', 'llvm-ir': '.ll', 'link': '.rlib', 'obj': '.o',
                      'asm': '.s'}[emit]
            prefix = 'lib' if emit in ('metadata', 'link') else ''
            (out_dir / f'{prefix}{crate}{suffix}').write_text('')


def compile_unit(invocation):
    if '--test' in invocation.flags:
        raise Failure('RustGM does not build test harnesses for Cargo yet')
    if '-Z' in invocation.values:
        raise Failure('RustGM accepts no unstable -Z options')
    target = invocation.one('--target', TARGET)
    if target != TARGET:
        raise Failure(f'RustGM targets only {TARGET}, not {target}')
    if 'CARGO_CFG_TARGET_ARCH' in os.environ or invocation.source == '-':
        return probe_unit(invocation)
    types = set(invocation.crate_types)
    if types == {'proc-macro'}:
        return proc_macro_unit(invocation)
    if types == {'bin'}:
        return program_unit(invocation)
    if types and types <= {'lib', 'rlib'}:
        return library_unit(invocation)
    raise Failure(f"RustGM does not produce crate type {', '.join(sorted(types))} for Cargo yet")


def main(argv):
    if argv[:1] == ['record-queries']:
        output = Path(argv[1]) if len(argv) > 1 else ROOT / 'obj/cargo-rustc/queries.json'
        record_queries(output)
        return 0
    try:
        invocation = Invocation(expand_argfiles(argv))
        if invocation.query:
            answer_query(invocation)
        else:
            compile_unit(invocation)
    except Failure as error:
        print(f'error: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
