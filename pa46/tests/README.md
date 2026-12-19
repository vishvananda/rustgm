# PA46 fixture ownership

Planned: no graded fixtures or generated reference outputs yet.

Follow the [owning brief](../README.md) and the
[Cargo builds plan](../../docs/cargo-builds-plan.md). Declare each program's
outcome before recording the oracle, and register every input in the
assignment's manifest.

## Planned families

- `options/`: the option census below. Each case runs the pinned rustc and
  your compiler with the same command line in fresh directories, then
  compares:
  - the exit status
  - the names of the files left
  - `--print` output
  - the behaviour of the programs built
- `direct/`: command lines a person writes:
  - `rustgm main.rs`
  - `-o` and `--out-dir`
  - a library and `--extern`
  - `@file` arguments
  - `--test`
  - human and JSON diagnostics
- `workspaces/`: offline workspaces built by the pinned Cargo with `RUSTC`
  set to your compiler, covering:
  - rebuilds
  - failures in a dependency's unit
  - a vendored crates.io graph with build scripts and derive macros

## Option census

This census covers rustc 1.98.0's stable command line on
`x86_64-unknown-linux-gnu`, and it places every entry in one of three
classes:
- **Same:** behave as rustc does. An option with no observable effect on the
  build, such as `-C codegen-units`, is accepted and needs nothing more.
- **Difference:** accepted, but its effect comes from LLVM. The note says
  what your compiler does instead.
- **Rejected:** fail with an error that names the option.

The **PA46** column lists what this assignment grades:
- **required:** Cargo sends it for a unit or one of its profile keys, or a
  person types it.
- **later:** a follow-on step implements it. Until then, reject it by name.
- **stage B:** waits for separate compilation. Until then, reject it by name.

Never accept an option silently without giving it its class's behaviour.
rustc's errors for unstable and removed options stay errors.

### Command line

| Option | Class | PA46 | Notes |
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
| `--extern NAME[=PATH]` | same | required | A recipe at `.rlib`/`.rmeta`, or a macro host at `.so`; the `priv:` and `noprelude:` modifiers are unstable errors |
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
| `--test` | same | required | [PA31](../../pa31/README.md)'s harness generation |
| `-O` | same | required | As `-C opt-level=3` |
| `-g` | difference | required | As `-C debuginfo=2` |
| `-C`, `--codegen` | per setting | required | See [codegen settings](#codegen-settings) |
| `--explain` | same | later | Explain each error code you report |
| `--remap-path-prefix`, `--remap-path-scope` | same | later | Also changes `file!()` and panic locations |
| `-Z` | rejected | — | Rejected by name, even with `RUSTC_BOOTSTRAP` |

### Crate types

| Type | Class | PA46 | Notes |
| --- | --- | --- | --- |
| `bin`, `lib`, `rlib`, `proc-macro` | same | required | A library's `.rlib` and `.rmeta` hold your recipe |
| `dylib`, `cdylib`, `staticlib` | same | stage B | `--print=file-names` already answers for them |

### Emit kinds

| Kind | Class | PA46 | Notes |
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

| Kind | Class | PA46 | Notes |
| --- | --- | --- | --- |
| `cfg` | same | required | Exactly the cfgs your compiler evaluates as true, after `--cfg`, `-C panic`, `-C debug-assertions`, `-C overflow-checks` and target features |
| `sysroot`, `target-libdir` | same | required | Your RustGM sysroot |
| `file-names` | same | required | Every crate type |
| `crate-name`, `split-debuginfo`, `host-tuple` | same | required | |
| `target-list`, `target-cpus`, `target-features`, `code-models`, `relocation-models`, `tls-models`, `stack-protector-strategies`, `calling-conventions` | same | later | What your compiler supports: one target, and the CPUs, features and models it can honour |
| `link-args` | same | later | The host link command you run |
| `deployment-target` | same | later | An Apple-only error, as in rustc |
| `native-static-libs` | same | stage B | |
| `all-target-specs-json`, `backend-has-mnemonic`, `backend-has-zstd`, `check-cfg`, `crate-root-lint-levels`, `supported-crate-types`, `target-spec-json`, `target-spec-json-schema` | rejected | — | Unstable in rustc too |

### Codegen settings

| Setting | Class | PA46 | Notes |
| --- | --- | --- | --- |
| `opt-level` | same | required | `0`–`3`, `s`, `z` pick the backend's level and the `debug-assertions` default |
| `debug-assertions`, `overflow-checks` | same | required | |
| `panic` | same | required | `unwind`, `abort` |
| `metadata`, `extra-filename` | same | required | Unit identity, symbols and output names |
| `codegen-units`, `incremental` | same | required | No observable effect |
| `rpath`, `strip`, `linker`, `link-arg`, `link-args` | same | required | The host link |
| `prefer-dynamic` | same | required | Required for procedural-macro units; elsewhere stage B |
| `debuginfo`, `split-debuginfo` | difference | required | The backend emits no debug information |
| `embed-bitcode`, `linker-plugin-lto` | difference | required | There is no bitcode; Cargo sends these for every unit and for an LTO build's dependencies |
| `lto` | difference | required | A program's whole graph is already one session |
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

| Variable | Class | PA46 | Notes |
| --- | --- | --- | --- |
| `RUSTC_BOOTSTRAP` | same | required | `1` permits `#![feature]`; a comma-separated list permits it for the `--crate-name`s it names; `-1` keeps the stable channel |
| Variables Cargo and build scripts set | same | required | `env!` and `option_env!` read them, and dep-info records them |
