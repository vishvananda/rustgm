#!/usr/bin/env python3
"""Compare RustGM's rustc interface with the pinned rustc (PA46).

A maintainer check until PA46's own option, direct and workspace families
exist (docs/cargo-builds-plan.md, step 9). Every case declares its outcome
before either compiler runs; both must meet it.

- Queries: Cargo's and build scripts' `-vV` and `--print` command lines. The
  exit status and standard output must be identical, except that the sysroot
  is each compiler's own and RustGM prints no `LLVM version` line.
- Probes: compiles a build script runs to test the compiler (autocfg,
  anyhow, rustversion), from a file or standard input. The exit status and
  the names of the files left in a fresh output folder must be identical.
- Lints and names: deny-by-default lints, `--cap-lints warn` over `deny`
  and `forbid`, and `#![crate_name]` naming a library's outputs.
- Programs: `rustgm main.rs` and its output options, `#![crate_name]`,
  opt-level, the panic strategy, overflow checks on and off (with std's
  inherited checks and a generic body from a library that wraps), debug
  assertions, and a library used through `--extern`. Each program is compiled by both compilers and run: the
  compile status, the files left, and the program's exit status, standard
  output and standard error must be identical. Standard error is compared
  without thread ids, and without the `RUST_BACKTRACE` note, which the
  hosted std omits: it is built without std's `backtrace` feature.
- Workspaces (`--cargo`):
  - The pinned Cargo checks a two-crate library workspace with a renamed
    dependency and features: it passes, a second check does no work, the
    dep-info equals rustc's but for the unit hashes, and a type error in the
    dependency fails that unit with status 101.
  - A five-crate workspace with a build script that writes `OUT_DIR` code,
    a `cfg` and a variable, a renamed dependency, a local crate named like
    one of std's dependencies and a derive macro: `cargo check` passes, and
    `cargo build` and `cargo run` give rustc's program output and rebuild
    nothing the second time.
  - A build script that compiles C into a static library and links it with
    `cargo::rustc-link-lib` and `cargo::rustc-link-search`.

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
THREAD_ID = re.compile(rb"thread '([^']*)' \(\d+\)")
BACKTRACE_NOTE = (b'note: run with `RUST_BACKTRACE=1` environment variable to display a '
                  b'backtrace\n')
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

PROGRAM_SOURCES = {
    'hello': ('use std::collections::HashMap;\n'
              'fn main() {\n'
              '    let mut counts = HashMap::new();\n'
              '    for word in "a b a c a".split(\' \') {\n'
              '        *counts.entry(word).or_insert(0) += 1;\n'
              '    }\n'
              '    let mut keys: Vec<_> = counts.iter().collect();\n'
              '    keys.sort();\n'
              '    println!("{keys:?} {}", std::env::args().count());\n'
              '    let caught = std::panic::catch_unwind(|| panic!("boom {}", 7));\n'
              '    println!("caught {}", caught.is_err());\n'
              '}\n'),
    'overflow': ('fn main() {\n'
                 '    let x: u8 = std::hint::black_box(255);\n'
                 '    println!("{}", x + 1);\n'
                 '}\n'),
    'panics': 'fn main() {\n    println!("before");\n    panic!("stop here");\n}\n',
    'assertions': ('fn main() {\n'
                   '    println!("debug {}", cfg!(debug_assertions));\n'
                   '    debug_assert!(std::hint::black_box(1) == 2, "checked");\n'
                   '    println!("after");\n'
                   '}\n'),
    'exit': 'fn main() {\n    println!("leaving");\n    std::process::exit(3);\n}\n',
    # Each operation wraps, a shift masks its amount, and std's
    # `#[rustc_inherit_overflow_checks]` sum follows the program's setting.
    'wrapping': ('use std::hint::black_box;\n'
                 'fn main() {\n'
                 '    println!("{}", black_box(250u8) + black_box(9));\n'
                 '    println!("{}", black_box(3u8) - black_box(5));\n'
                 '    println!("{}", black_box(200u8) * black_box(2));\n'
                 '    println!("{}", -black_box(i8::MIN));\n'
                 '    println!("{}", black_box(1u32) << black_box(33u32));\n'
                 '    println!("{}", black_box(-8i64) >> black_box(65u32));\n'
                 '    println!("{}", black_box(i128::MAX) * black_box(3));\n'
                 '    println!("{}", [255u8, 2].iter().sum::<u8>());\n'
                 '}\n'),
    'inherited': ('fn main() {\n'
                  '    let x: u8 = std::hint::black_box(255);\n'
                  '    println!("{}", std::ops::Add::add(x, 1));\n'
                  '}\n'),
    'named': ('#![crate_name = "declared"]\n'
              'fn main() {\n    println!("{}", module_path!());\n}\n'),
}

# (name, source, arguments, expected compile status, the program's path in
# the case folder, expected program exit status)
PROGRAMS = [
    ('hello', 'hello', ['--edition', '2024', 'hello.rs'], 0, 'hello', 0),
    ('overflow-checked', 'overflow', ['overflow.rs'], 0, 'overflow', 101),
    ('overflow-forced', 'overflow', ['-O', '-C', 'overflow-checks=on', 'overflow.rs'], 0,
     'overflow', 101),
    ('overflow-optimized', 'overflow', ['-O', 'overflow.rs'], 0, 'overflow', 0),
    ('overflow-off', 'overflow', ['-C', 'overflow-checks=off', 'overflow.rs'], 0, 'overflow', 0),
    ('overflow-wrapping', 'wrapping', ['-C', 'overflow-checks=off', 'wrapping.rs'], 0,
     'wrapping', 0),
    ('overflow-inherited', 'inherited', ['inherited.rs'], 0, 'inherited', 101),
    ('overflow-inherited-off', 'inherited', ['-O', 'inherited.rs'], 0, 'inherited', 0),
    ('panic-unwind', 'panics', ['panics.rs'], 0, 'panics', 101),
    ('panic-abort', 'panics', ['-C', 'panic=abort', 'panics.rs'], 0, 'panics', -6),
    ('assertions-on', 'assertions', ['assertions.rs'], 0, 'assertions', 101),
    ('assertions-off', 'assertions', ['-C', 'opt-level=2', 'assertions.rs'], 0, 'assertions', 0),
    ('exit-status', 'exit', ['exit.rs', '-o', 'out/renamed'], 0, 'out/renamed', 3),
    ('extra-filename', 'exit', ['exit.rs', '--crate-name', 'tool', '--out-dir', 'out',
                                '-C', 'extra-filename=-abc', '--emit=dep-info,link'], 0,
     'out/tool-abc', 3),
    ('crate-name-attribute', 'named', ['named.rs', '--emit=dep-info,link'], 0, 'declared', 0),
]

LIBRARY = 'pub fn greeting(name: &str) -> String {\n    format!("hello {name}")\n}\n'
LIBRARY_USER = 'fn main() {\n    println!("{}", greet::greeting("extern"));\n}\n'
# A generic body takes its own crate's overflow checks into a program whose
# arithmetic is checked: wrapping in the library, it wraps in the program.
COUNTER = ('pub fn bump<T: Copy + Into<u64>>(base: u8, _unused: T) -> u8 {\n'
           '    base + std::hint::black_box(10)\n}\n')
COUNTER_USER = 'fn main() {\n    println!("{}", greet::bump(250, 1u8));\n}\n'

PROBE_SOURCES = {
    'overflowing': 'pub fn byte() -> u8 {\n    256\n}\n',
    'forbidden': '#![forbid(overflowing_literals)]\npub fn byte() -> u8 {\n    256\n}\n',
    'named_library': '#![crate_name = "declared_library"]\npub fn probe() {}\n',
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
    ('deny-by-default', 'overflowing', False, {}, ['--crate-type=lib', '--emit=metadata'], 1),
    ('cap-lints-warn', 'overflowing', False, {}, ['--crate-type=lib', '--emit=metadata',
                                                 '--cap-lints', 'warn'], 0),
    ('cap-lints-warn-forbid', 'forbidden', False, {}, ['--crate-type=lib', '--emit=metadata',
                                                      '--cap-lints=warn'], 0),
    ('crate-name-attribute', 'named_library', False, {}, ['--crate-type=lib',
                                                        '--emit=dep-info,metadata'], 0),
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
FIVE = {
    'Cargo.toml': ('[workspace]\nmembers = ["leaf", "hashbrown", "hello_derive", "app"]\n'
                   'resolver = "3"\n'),
    'app/Cargo.toml': ('[package]\nname = "app"\nversion = "1.2.0"\nedition = "2024"\n\n'
                       '[dependencies]\nrenamed = { package = "leaf", path = "../leaf" }\n'
                       'hashbrown = { path = "../hashbrown" }\n'
                       'hello_derive = { path = "../hello_derive" }\n'),
    'app/src/main.rs': ('use hello_derive::Hello;\nuse std::collections::HashMap;\n\n'
                        'trait Hello {\n    fn hello() -> String;\n}\n\n'
                        '#[derive(Hello)]\nstruct Widget;\n\n'
                        'fn main() {\n    let mut counts = HashMap::new();\n'
                        '    counts.insert(hashbrown::owner(), renamed::total());\n'
                        '    println!("{} -> {}", hashbrown::owner(), '
                        'counts[hashbrown::owner()]);\n'
                        '    println!("leaf {} stamped {} configured {}", renamed::VERSION, '
                        'renamed::STAMP, renamed::configured());\n'
                        '    println!("{}", Widget::hello());\n'
                        '    println!("crate {} package {}", module_path!(), '
                        'env!("CARGO_PKG_NAME"));\n}\n'),
    'hello_derive/Cargo.toml': ('[package]\nname = "hello_derive"\nversion = "0.1.0"\n'
                                'edition = "2021"\n\n[lib]\nproc-macro = true\n'),
    'hello_derive/src/lib.rs': ('extern crate proc_macro;\n'
                                'use proc_macro::{TokenStream, TokenTree};\n\n'
                                '#[proc_macro_derive(Hello)]\n'
                                'pub fn derive_hello(input: TokenStream) -> TokenStream {\n'
                                '    let mut tokens = input.into_iter();\n'
                                '    let mut name = None;\n'
                                '    while let Some(token) = tokens.next() {\n'
                                '        if let TokenTree::Ident(ident) = &token {\n'
                                '            if ident.to_string() == "struct" {\n'
                                '                name = tokens.next().map(|token| '
                                'token.to_string());\n'
                                '                break;\n            }\n        }\n    }\n'
                                '    let name = name.expect("a struct");\n'
                                '    format!("impl Hello for {name} {{ fn hello() -> String '
                                '{{ String::from(\\"hello from {name}\\") }} }}")\n'
                                '        .parse()\n        .unwrap()\n}\n'),
    'hashbrown/Cargo.toml': ('[package]\nname = "hashbrown"\nversion = "0.1.0"\n'
                             'edition = "2024"\n'),
    'hashbrown/src/lib.rs': ('//! A local crate that shares its name with one of std\'s own '
                             'dependencies.\npub fn owner() -> &\'static str {\n'
                             '    "workspace hashbrown"\n}\n'),
    'leaf/Cargo.toml': ('[package]\nname = "leaf"\nversion = "0.3.1"\nedition = "2021"\n'
                        'build = "build.rs"\n'),
    'leaf/build.rs': ('use std::env;\nuse std::fs;\nuse std::path::Path;\n\n'
                      'fn main() {\n    let out = env::var("OUT_DIR").unwrap();\n'
                      '    fs::write(Path::new(&out).join("table.rs"), '
                      '"pub const TABLE: [u8; 3] = [2, 3, 5];\\n").unwrap();\n'
                      '    println!("cargo::rustc-cfg=leaf_generated");\n'
                      '    println!("cargo::rustc-check-cfg=cfg(leaf_generated)");\n'
                      '    println!("cargo::rustc-env=LEAF_STAMP=from-build-script");\n'
                      '    println!("cargo::rerun-if-changed=build.rs");\n}\n'),
    'leaf/src/lib.rs': ('mod generated {\n'
                        '    include!(concat!(env!("OUT_DIR"), "/table.rs"));\n}\n\n'
                        'pub fn total() -> u32 {\n'
                        '    generated::TABLE.iter().map(|&x| u32::from(x)).sum()\n}\n\n'
                        'pub const STAMP: &str = env!("LEAF_STAMP");\n'
                        'pub const VERSION: &str = env!("CARGO_PKG_VERSION");\n\n'
                        '#[cfg(leaf_generated)]\npub fn configured() -> bool {\n    true\n}\n'),
}

NATIVE = {
    'Cargo.toml': '[workspace]\nmembers = ["native", "runner"]\nresolver = "3"\n',
    'native/Cargo.toml': ('[package]\nname = "native"\nversion = "0.1.0"\nedition = "2021"\n'
                          'build = "build.rs"\n'),
    'native/shim.c': 'int shim_triple(int value) { return 3 * value; }\n',
    'native/build.rs': ('use std::env;\nuse std::path::PathBuf;\nuse std::process::Command;\n\n'
                        'fn main() {\n'
                        '    let out = PathBuf::from(env::var("OUT_DIR").unwrap());\n'
                        '    let object = out.join("shim.o");\n'
                        '    let compiled = Command::new("cc").args(["-c", "-fPIC", "shim.c", '
                        '"-o"]).arg(&object).status().unwrap();\n'
                        '    assert!(compiled.success());\n'
                        '    let archived = Command::new("ar").arg("crs")'
                        '.arg(out.join("libshim.a")).arg(&object).status().unwrap();\n'
                        '    assert!(archived.success());\n'
                        '    println!("cargo::rustc-link-search=native={}", out.display());\n'
                        '    println!("cargo::rustc-link-lib=static=shim");\n'
                        '    println!("cargo::rerun-if-changed=shim.c");\n}\n'),
    'native/src/lib.rs': ('unsafe extern "C" {\n    fn shim_triple(value: i32) -> i32;\n}\n\n'
                          'pub fn triple(value: i32) -> i32 {\n'
                          '    unsafe { shim_triple(value) }\n}\n'),
    'runner/Cargo.toml': ('[package]\nname = "runner"\nversion = "0.1.0"\nedition = "2024"\n\n'
                          '[dependencies]\nnative = { path = "../native" }\n'),
    'runner/src/main.rs': 'fn main() {\n    println!("triple {}", native::triple(14));\n}\n',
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


def program_outcome(compiler, case, arguments, program):
    """Compile in `case`, then run the program; the outcome without thread ids."""
    compiled = run([str(compiler), *arguments], case)
    files = sorted(str(path.relative_to(case)) for path in case.rglob('*') if path.is_file())
    if compiled.returncode != 0:
        return compiled.returncode, files, None
    ran = run([str(case / program)], case)
    stderr = THREAD_ID.sub(rb"thread '\1'", ran.stderr).replace(BACKTRACE_NOTE, b'')
    return compiled.returncode, files, (ran.returncode, ran.stdout, stderr)


def check_programs(rustgm, folder, failures):
    compilers = {'rustc': PINNED / 'rustc', 'rustgm': rustgm}
    for name, source, arguments, expected, program, status in PROGRAMS:
        outcomes = {}
        for compiler_name, compiler in compilers.items():
            case = fresh(folder / f'program-{name}-{compiler_name}')
            (case / f'{source}.rs').write_text(PROGRAM_SOURCES[source])
            (case / 'out').mkdir()
            outcomes[compiler_name] = program_outcome(compiler, case, arguments, program)
        statuses = {compiler: outcome[0] for compiler, outcome in outcomes.items()}
        ran = {compiler: outcome[2] and outcome[2][0] for compiler, outcome in outcomes.items()}
        if (set(statuses.values()) != {expected} or set(ran.values()) != {status}
                or outcomes['rustc'] != outcomes['rustgm']):
            failures.append(f'program {name}: expected {expected} then {status}, got {outcomes}')
    externs = [('extern', LIBRARY, LIBRARY_USER, []),
               ('extern-wrapping', COUNTER, COUNTER_USER, ['-C', 'overflow-checks=off'])]
    for name, library_source, user, settings in externs:
        outcomes = {}
        for compiler_name, compiler in compilers.items():
            case = fresh(folder / f'program-{name}-{compiler_name}')
            (case / 'greet.rs').write_text(library_source)
            (case / 'main.rs').write_text(user)
            library = run([str(compiler), '--crate-type', 'lib', '--edition', '2021', *settings,
                           'greet.rs'], case)
            outcomes[compiler_name] = (library.returncode, *program_outcome(
                compiler, case, ['main.rs', '--extern', 'greet=libgreet.rlib'], 'main'))
        ran = outcomes['rustc'][3]
        if (outcomes['rustc'] != outcomes['rustgm'] or outcomes['rustc'][:2] != (0, 0)
                or ran is None or ran[0] != 0):
            failures.append(f'program {name} with an --extern library: {outcomes}')
    return len(PROGRAMS) + len(externs)


def write_workspace(folder, overrides=(), files=None):
    for relative, text in [*(WORKSPACE if files is None else files).items(), *overrides]:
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


def built_output(workspace, target, compiler, package):
    """`cargo build`, then `cargo run`: the build status and the run's outcome."""
    built = cargo(workspace, target, compiler, 'build')
    if built.returncode != 0:
        return built.returncode, built.stderr.decode(errors='replace')[-3000:]
    ran = cargo(workspace, target, compiler, 'run', '-q', '-p', package)
    return built.returncode, (ran.returncode, ran.stdout.decode(errors='replace'))


def check_builds(rustgm, folder, failures):
    """Programs Cargo builds: build scripts, native libraries and a derive macro."""
    count = 0
    for name, files, package in (('five', FIVE, 'app'), ('native', NATIVE, 'runner')):
        workspace = fresh(folder / f'build-{name}')
        write_workspace(workspace, files=files)
        oracle = built_output(workspace, folder / f'target-{name}-rustc', PINNED / 'rustc',
                              package)
        target = folder / f'target-{name}-rustgm'
        result = built_output(workspace, target, rustgm, package)
        again = cargo(workspace, target, rustgm, 'build', '-v')
        if oracle[0] != 0 or result != oracle:
            failures.append(f'workspace {name}: rustc {oracle}, rustgm {result}')
        elif b'Compiling' in again.stderr or b'Running' in again.stderr:
            failures.append(f'workspace {name} rebuilt: {again.stderr.decode(errors="replace")}')
        count += 1
    workspace = fresh(folder / 'check-five')
    write_workspace(workspace, files=FIVE)
    checked = cargo(workspace, folder / 'target-check-five', rustgm, 'check')
    if checked.returncode != 0:
        failures.append(f'five-crate check: {checked.stderr.decode(errors="replace")[-3000:]}')
    return count + 1


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--rustgm', type=Path, required=True,
                        help='the compiler, inside a sysroot laid out by `make toolchain`')
    parser.add_argument('--cargo', action='store_true', help='also check the Cargo workspaces')
    parser.add_argument('--output', type=Path, default=OUTPUT)
    args = parser.parse_args(argv)
    rustgm = args.rustgm.absolute()
    folder = fresh(args.output)
    failures = []
    count = check_queries(rustgm, folder, failures)
    count += check_probes(rustgm, folder, failures)
    count += check_programs(rustgm, folder, failures)
    if args.cargo:
        count += check_workspace(rustgm, folder, failures)
        count += check_builds(rustgm, folder, failures)
    for failure in failures:
        print(f'FAIL {failure}')
    print(f'rustc interface: {count - len(failures)}/{count} cases agree with rustc 1.98.0')
    return 1 if failures else 0


if __name__ == '__main__':
    sys.exit(main())
