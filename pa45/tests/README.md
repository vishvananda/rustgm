# PA45 tests

Run `make -C pa45 test` from the repository root. The Makefile builds your
compiler and passes its path to `scripts/grade_cargo.py`. The grader
prepares a sysroot under `obj/pa45/toolchain`. To use an existing compiler,
pass `RUSTGM_TEST_APP=/absolute/path/to/rustgm`. To run part of the suite,
pass `PA45_ARGS='--family workspaces'` or `PA45_ARGS='--case NAME'`.

`outcomes.json` declares every case and its expected outcome before any
oracle exists. For each case, the grader works in this order:

1. The pinned rustc 1.98.0 and its Cargo run the case first. Their results
   are the oracle.
2. The oracle must match the declaration. A mismatch is a grading error, not
   something to bless.
3. Your compiler runs the same case in a fresh folder, and the grader
   compares the two.

The pinned toolchain's results are saved under `obj/oracle-cache/pa45`. Each
result's key hashes the pinned tools, the grader and the case's inputs, so
the pinned toolchain runs again only after one of those changes. Pass
`PA45_ARGS=--fresh-oracle` to rerun it anyway.

Results go to `obj/tests/pa45/<time>/results.json`, one row per case. A
failing case keeps its folders for diagnosis.

## Families

- `options/` (**options**): one rustc command line per case. Each case
  compares:
  - the exit status
  - for queries such as `-vV`, `--print cfg` and `--print file-names`, the
    standard output. Each sysroot is written as `SYSROOT`, and rustc's
    `LLVM version` line is left out.
  - for builds, the names of the files left behind, covering `--emit`
    naming, `-o`, `--out-dir`, `-C extra-filename`, `@file` and
    build-script probes on standard input

  A case with a `difference` is an option the census below classes as later,
  stage B or rejected: rustc accepts it, and your compiler must fail with
  status 1 and an error that names the option.
- `direct/` (**direct**): command lines a person types, covering:
  - `rustgm main.rs`, `-o` and `--out-dir`
  - a library used through repeated identical `--extern` arguments
    (`extern-library`) and a conflicting pair of providers under the
    same alias (`extern-conflict`)
  - `compiled-std` uses a sysroot with installed artifacts and no library
    sources. Build ordinary programs with both panic strategies and run a
    test harness over the original `test` crate.
  - `compiled-local-symbols` builds [one library](direct/compiled/twin.rs)
    twice with distinct `-Cmetadata` values. Delete the source and link
    [both versions](direct/compiled/use_twin.rs) under different aliases.
    Each copy of the private helper must read its own byte string. The
    explicit export that resembles a generated name must return `!`.
  - `compiled-inline-reader` removes the [library source](direct/compiled/reader.rs)
    before optimizing the [client](direct/compiled/use_reader.rs).
    The program must link without a definition of `optional_input_byte`
    because every call to `read` selects the slice. Direct calls, a
    library-supplied function pointer and a trait object must agree
    at each index. A [second client](direct/compiled/read_external.rs)
    supplies the missing symbol and takes the address of `read`. At
    levels 0 and 3 the pointer must return `!` from the external source
    and `a` from the slice. Direct calls also check the end of the slice.
    The library's `next_index` computes a constant in the client and
    wraps at runtime even when the client enables overflow checks.
  - `compiled-small-accessor` removes the [library source](direct/compiled/accessor.rs)
    and [re-export source](direct/compiled/reexport_accessor.rs) before
    optimizing [the client](direct/compiled/use_accessor.rs) at level 3.
    Compare direct calls to small accessors and derived `Clone` methods
    with function pointers in a constant and a static. The client must
    eliminate a call to `missing_entry` behind a small predicate with no
    inline hint and link without the unused foreign fallback. A
    [second client](direct/compiled/accessor_external.rs)
    defines the fallback and calls `Table::lookup` through a function
    pointer at levels 0 and 3. Check `read_first`, `record` and
    `record_choice` as well. The first two can use the provider's
    native entries even in an optimized build. In the first client the
    log must contain `[17, 17]`. The second must record `[10, 17, 99, 17]`.
    To check repeated work, inspect the first client's lowered functions
    before optimization. Check that the two unannotated wrappers are
    external calls and that the hinted choice is available to inline.
  - `compiled-generic-relays` compiles the [provider](direct/compiled/relays.rs)
    at levels zero and three, removes its source, then builds the
    [client](direct/compiled/use_relays.rs) twice at level zero. Both runs
    must preserve pointer identity and ownership, choose the second argument
    in `reversed`, and count three calls. In both `client0.ll` and
    `client3.ll`, inspect `selected` for a direct call to `element` and
    `through_boundary` for a call to `boundary`. The same checks apply
    when a client imports a library built before this optimization.
  - `compiled-boxed-receiver` removes the library source and instantiates
    a closure for two element types. It copies the payload through a
    temporary box, checks both returned pointers and observes one guard
    destructor per invocation.
  - `compiled-boxed-tree` drops a generic tree returned by a trait
    object. The client reads a counter from the library after filtering
    out one value and after mapping another. Each caption must be
    destroyed once.
  - `compiled-tokens` removes the parser library source, reads two
    borrowed tokens in a client and checks the exhausted stream.
  - `compiled-token-method` uses the same library without annotating the
    returned references. Select a method on the first token after reading
    the second.
  - `compiled-token-escape` rejects a client that tries to return
    a borrowed token for the static lifetime.
  - `compiled-palette` borrows an array from an imported associated
    constant as the fallback for an optional slice.
  - `compiled-palette-cell` rejects a static borrow of an array of cells
    from the same library. The cells allow mutation through a shared borrow.
  - `compiled-sections` links a Rust library after removing its source.
    One function returns the value the client checks. Another calls
    an undefined foreign function. Discard the unused function and its
    reference, even with optimization disabled.
  - `compiled-diamond` removes each library source after compiling it.
    Two libraries use the same generic instance. Their client calls a
    different instance through a re-export and runs as a program and a test.
  - `compiled-archive-mismatch` replaces the provider archive after its
    dependent used the original metadata. The native link must reject the
    mismatched builds. `compiled-stale-dependent` replaces **both** the
    metadata and the archive with a new build. They match each other,
    but the caller still requires the previous build.
  - `compiled-allocators` imports a library that selects the global
    allocator. Reject a second selection in the consumer. The diamond
    uses a single selection shared by both branches.
  - `compiled-hidden-wrapper` calls a generic method after the provider's
    source is removed. `compiled-conventions` checks distinct calling
    conventions through metadata and rejects a mismatched pointer.
    `compiled-const-limit` checks short and permitted evaluations.
    `diagnostic-const-limit` checks the denied evaluation and its location.
  - `compiled-visibility` removes a metadata-only provider. A public generic
    function remains callable and a direct call to its private helper fails.
  - a `cdylib` and `rlib` built together, with one client using the shared
    library's C functions and static and another using its Rust API
  - `-C overflow-checks`, `-C panic` and `-C debug-assertions`
  - `@file`
  - `--test`: a harness with top-level and nested tests, `#[ignore]`,
    `#[should_panic]` and tests returning `Result`, run with libtest's
    options (`--test-threads`, filters, `--ignored`, `--include-ignored
    --exact`, `--skip`, `--nocapture`, `--list` and the JSON list)
  - `--test` on [empty input](direct/empty_harness.rs), a
    [crate doc comment](direct/documented_harness.rs), and a
    [configured-out item](direct/disabled_harness.rs). Each harness
    reports zero tests and accepts `--list`.
  - `--test` over a crate that calls a library through `--extern`, where
    `#[should_panic]` and `catch_unwind` expect the library's overflow check
    to unwind

  The grader compares each step's status, the files left and each program's
  exit status and output with the rustc-built program's. The rustc-built
  harness must also report the test counts the case declares.

  Program output is compared without thread ids, without test timings
  (`finished in T`) and without the `RUST_BACKTRACE` note. A panicking
  program built by RustGM omits that note, and `RUST_BACKTRACE=1` prints no
  backtrace, because the hosted std is built without std's `backtrace`
  feature. This is a documented difference.
- `diagnostics/` (**diagnostics**): a failing compile in the `human`,
  `short` or `json` format. The wording is yours. The checks are:
  - The output follows rustc's form:
    - human: `error[CODE]: message`, then ` --> file:line:column`
    - short: `file:line:column: error[CODE]: message`
    - JSON: one message object per line, with rustc's keys and spans
  - The primary span names the same file as rustc's. Human cases with
    `position` also compare the line and column. The [expansion cases](diagnostics/expansion/first.rs)
    remove the provider source before invoking imported macros and check
    missing format operands in plain, escaped and raw strings. They also
    locate bad counts, format traits, unmatched braces and unused values.
    [The long evaluation](direct/compiled/long_eval.rs) checks the loop's
    position even though the array length supplies the lint level.
  - Any error code you give equals rustc's.
  - The output ends with rustc's `aborting due to` summary.

  The cases include:
  - E0554 under the stable channel
  - an error in a module file
  - standard input
  - an error inside a macro expansion
  - a lint capped to a warning
- `workspaces/` (**workspaces**): each case runs
  `cargo build --offline --locked --message-format=json` (or `check`) with
  `RUSTC` set to each compiler, a private `CARGO_HOME` and target folder.
  The two builds must produce the same compiled units, and every program
  must give the same exit status and output.
  - `library`: two crates, a renamed dependency, features and
    `include_str!`.
  - `five`: a build script that writes code to `OUT_DIR` and sets
    `rustc-cfg` and `rustc-env`, a local crate named `hashbrown`, and a
    derive macro.
  - `native` compiles two C functions into separate sections of one
    archive member. The runner calls `shim_triple`. Linking succeeds
    only if the linker discards the unused function and its reference
    to an undefined helper.
  - `mixed`: a crate-root invocation of `macro_rules!` generates the
    [derive entry](workspaces/mixed/derive_macros/src/lib.rs). A library
    re-exports it beside its trait under one name. Another package's
    library and program share a crate name. The grader passes an installed
    sysroot with neither library sources nor the procedural-macro server
    sources. Both invocations of the derive must report that debug
    assertions were on for the macro. The program reports that its own
    debug assertions were off.
  - `tested`: `cargo test --lib --bins --tests --no-fail-fast --
    --test-threads=1` over a library's unit tests, a program's, and an
    integration test whose `#[should_panic]` expects the library's overflow
    check to unwind. The library's tests use a derive macro from a
    development dependency. Discover both the inline tests and the one
    in [generated.rs](workspaces/tested/calc/src/generated.rs). The
    library must report two passes and one ignored test. The integration
    test calls a helper enabled by the package's own development
    dependency. Cargo supplies the same library twice under one alias.
    What the test programs print must equal rustc's, without
    timings. The rustc build must report the declared counts for each test
    program.
- **real-graphs**: `workspaces/serde` builds serde with its derive macros
  over syn, quote and proc-macro2, and serde_json. That graph includes the
  build scripts of five of its crates. The application exercises an
  untagged enum whose derived deserializer tries a number before a label
  and rejects a boolean. The packages are the original
  crates.io archives, locked by `Cargo.lock`. Each is attributed with its
  checksum in `third_party/sources.json`. `scripts/setup_rust_src.py`
  verifies and extracts them under `obj/vendor-crates`, and the grader turns
  them into a Cargo directory source under `obj/pa45/vendor`.
- **rebuilds**: after a workspace builds, a second build must compile
  nothing. Touching each declared file must rebuild exactly the units it
  declares, and those must be exactly the units rustc's build rebuilt.
- `failures/` (**failures**): the grader changes one file of a workspace.
  - A type error in a dependency, or in a crate with a build script:
    - Cargo must stop with status 101, reporting the same unit as rustc's
      build.
    - Cargo reads the errors from your JSON diagnostics. Each error's
      primary span must name rustc's file.
  - An integration test that fails under `cargo test`: Cargo must exit with
    status 101, and the test programs' output must equal rustc's.

## Option census

This census covers rustc 1.98.0's stable command line on
`x86_64-unknown-linux-gnu`, and it places every entry in one of three
classes:
- **Same:** behave as rustc does. An option with no observable effect on the
  build, such as `-C codegen-units`, is accepted and needs nothing more.
- **Difference:** accepted, but its effect comes from LLVM, or from a
  documented choice of this stage. The note says what your compiler does
  instead.
- **Rejected:** fail with an error that names the option.

The **PA45** column lists what this assignment grades:
- **required:** Cargo sends it for a unit or one of its profile keys, or a
  person types it.
- **later:** a follow-on step implements it. Until then, reject it by name.
- **stage B:** additional object and library formats. Reject these by name for PA45.

Never accept an option silently without giving it its class's behaviour.
rustc's errors for unstable and removed options stay errors.

### Command line

| Option | Class | PA45 | Notes |
| --- | --- | --- | --- |
| input path, `-` | same | required | Build-script probes read standard input |
| `@path` | same | required | One argument per line |
| `-h`, `--help` | same | required | Your own usage text, exit status 0 |
| `-V`, `--version`, `-vV` | same | required | rustc 1.98.0's `binary`, `commit-hash`, `commit-date`, `host` and `release` lines; omit `LLVM version` |
| `-v`, `--verbose` | same | required | |
| `--cfg` | same | required | |
| `--check-cfg` | same | required | Drives the `unexpected_cfgs` lint |
| `--crate-name` | same | required | |
| `--crate-type` | same | required | See [crate types](#crate-types) |
| `--edition` | same | required | 2015, 2018, 2021, 2024; `future` is an error, as in rustc |
| `--emit` | per kind | required | See [emit kinds](#emit-kinds) |
| `--print` | per kind | required | See [print kinds](#print-kinds) |
| `-o`, `--out-dir` | same | required | |
| `--extern NAME[=PATH]` | same | required | A compiled library at `.rlib`/`.rmeta`, or a macro host at `.so`. The `priv:` and `noprelude:` modifiers are unstable errors |
| `-L [KIND=]PATH` | same | required | `framework` is an Apple-only error, as in rustc |
| `-l [KIND[:MODIFIERS]=]NAME[:RENAME]` | same | required | `static` and `dylib` with `bundle`, `verbatim`, `whole-archive`, `as-needed` reach the host link; `framework` is an error |
| `--target` | same | required | Only `x86_64-unknown-linux-gnu`; reject any other tuple or target file by name |
| `--sysroot` | same | required | Your RustGM sysroot |
| `-A`, `-W`, `--force-warn`, `-D`, `-F` and long forms | same | required | Tool lints such as `clippy::` are accepted, as rustc accepts them |
| `--cap-lints` | same | required | |
| `--error-format` | same | required | `human`, `json`, `short` |
| `--json` | same | required | `diagnostic-short`, `diagnostic-rendered-ansi`, `artifacts`, `future-incompat` required; `unused-externs`, `unused-externs-silent`, `timings` later |
| `--color` | same | required | |
| `--diagnostic-width` | same | required | |
| `--test` | same | required | The generated harness of the handout's **Tests** requirement |
| `-O` | same | required | As `-C opt-level=3` |
| `-g` | difference | required | As `-C debuginfo=2` |
| `-C`, `--codegen` | per setting | required | See [codegen settings](#codegen-settings) |
| `--explain` | same | later | Explain each error code you report |
| `--remap-path-prefix`, `--remap-path-scope` | same | later | Also changes `file!()` and panic locations |
| `-Z` | rejected | — | Rejected by name, even with `RUSTC_BOOTSTRAP` |

### Crate types

| Type | Class | PA45 | Notes |
| --- | --- | --- | --- |
| `bin`, `lib`, `rlib`, `proc-macro` | same | required | Both library files carry checked metadata. The `.rlib` also supplies native code |
| `cdylib` | same | required | A native shared object, alone or together with `rlib` |
| `dylib`, `staticlib` | same | stage B | `--print=file-names` already answers for them |

### Emit kinds

| Kind | Class | PA45 | Notes |
| --- | --- | --- | --- |
| `link` | same | required | The outputs of each crate type |
| `metadata` | same | required | |
| `dep-info` | same | required | Every file read and one `# env-dep:` line per variable |
| `llvm-ir` | difference | required | A probe; it succeeds exactly when rustc's does, and the file holds your LowIR text |
| `llvm-bc` | difference | later | As `llvm-ir` |
| `obj` | same | stage B | |
| `asm` | rejected | — | The backend writes ELF directly and has no assembly text |
| `mir` | rejected | — | RustGM has no MIR |
| `thin-link-bitcode` | rejected | — | Unstable in rustc too |

### Print kinds

| Kind | Class | PA45 | Notes |
| --- | --- | --- | --- |
| `cfg` | same | required | Exactly the cfgs your compiler evaluates as true, after `--cfg`, `-C panic`, `-C debug-assertions`, `-C overflow-checks` and target features |
| `sysroot`, `target-libdir` | same | required | Your RustGM sysroot |
| `file-names` | same | required | Every crate type |
| `crate-name`, `split-debuginfo`, `host-tuple`, `target-features` | same | required | `target-features` lists the x86 features RustGM honours |
| `target-list`, `target-cpus`, `code-models`, `relocation-models`, `tls-models`, `stack-protector-strategies`, `calling-conventions` | same | later | What your compiler supports: one target, and the CPUs and models it can honour |
| `link-args` | same | later | The host link command you run |
| `deployment-target` | same | later | An Apple-only error, as in rustc |
| `native-static-libs` | same | stage B | |
| `all-target-specs-json`, `backend-has-mnemonic`, `backend-has-zstd`, `check-cfg`, `crate-root-lint-levels`, `supported-crate-types`, `target-spec-json`, `target-spec-json-schema` | rejected | — | Unstable in rustc too |

### Codegen settings

| Setting | Class | PA45 | Notes |
| --- | --- | --- | --- |
| `opt-level` | difference | required | `0`–`3`, `s`, `z` pick the backend's level and the `debug-assertions` default. Apply each Cargo unit's own level when compiling its object |
| `debug-assertions`, `overflow-checks` | same | required | |
| `panic` | same | required | `unwind`, `abort` |
| `metadata`, `extra-filename` | same | required | Unit identity, symbols and output names |
| `codegen-units`, `incremental` | same | required | No observable effect |
| `rpath`, `strip`, `linker`, `link-arg`, `link-args` | same | required | The host link |
| `prefer-dynamic` | same | required | Required for procedural-macro units (including `--test` builds linking `proc_macro`); elsewhere stage B |
| `debuginfo`, `split-debuginfo` | difference | required | The backend emits no debug information |
| `embed-bitcode`, `linker-plugin-lto` | difference | required | There is no bitcode; Cargo sends these for every unit and for an LTO build's dependencies |
| `lto` | difference | required | Accept the setting. Cross-object optimization is outside this assignment |
| `collapse-macro-debuginfo`, `dwarf-version` | difference | later | No debug information |
| `jump-tables`, `no-prepopulate-passes`, `no-vectorize-loops`, `no-vectorize-slp`, `remark` | difference | later | LLVM pass controls with no effect |
| `code-model` | same | later | `small`, the default; reject other models |
| `relocation-model` | same | later | `pic`, the default, and `pie`; reject others |
| `force-frame-pointers`, `force-unwind-tables`, `no-redzone` | same | later | |
| `control-flow-guard`, `dlltool` | same | later | No effect on this target, as in rustc |
| `default-linker-libraries`, `link-dead-code`, `relro-level`, `linker-flavor`, `linker-features`, `link-self-contained` | same | later | The host link; `gcc` flavour and no self-contained runtime |
| `symbol-mangling-version` | same | later | `v0`; `legacy` and `hashed` are unstable errors |
| `target-cpu`, `target-feature` | same | later | They change `cfg(target_feature)` |
| `save-temps`, `help`, `unsafe-allow-abi-mismatch` | same | later | |
| `llvm-args`, `passes` | rejected | — | They pass text to LLVM |
| `instrument-coverage`, `profile-generate`, `profile-use` | rejected | — | They need LLVM's profiling runtime |
| `ar`, `inline-threshold`, `no-stack-check`, `soft-float` | same | — | Removed options: errors, as in rustc |

### Environment

| Variable | Class | PA45 | Notes |
| --- | --- | --- | --- |
| `RUSTC_BOOTSTRAP` | same | required | `1` permits `#![feature]`; a comma-separated list permits it for the `--crate-name`s it names; `-1` keeps the stable channel |
| Variables Cargo and build scripts set | same | required | `env!` and `option_env!` read them, and dep-info records them |
| `RUST_BACKTRACE`, read by the programs built | difference | required | The hosted std is built without std's `backtrace` feature, which would add addr2line, gimli, object, miniz_oxide and adler2 to every session. A panicking program's standard error omits rustc's `note: run with RUST_BACKTRACE=1 environment variable to display a backtrace` line, and `RUST_BACKTRACE=1` prints no backtrace. Program comparisons drop that line |
