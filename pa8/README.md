# RustGM Programming Assignment 8 — Expansion and hygiene

Build on [PA7](../pa7/README.md) to expand macros throughout a crate and
resolve ordinary names after expansion. The profile is Rust 1.98.0, edition
2024, on Linux x86-64. PA9 begins type inference. Later assignments cover
library hooks, procedural macros, older editions, and the remaining
attribute and lint behavior.

## Command-line interface

```text
rustgm --emit-expanded-crate [--cfg OPTION]... [--crate-name NAME] [--edition=2024] [-o OUTPUT] [SOURCE|-]
```

Use PA1's input and output options and PA3's configuration options. Keep
the earlier inspection modes available.

## Required implementation

Expand configured crate syntax to a fixed point using a dependency worklist.
Generated definitions, imports, modules and invocations participate in the same
textual and path scopes as source-written syntax. Preserve mixed-site hygiene:
local variables and labels use definition contexts, captured syntax keeps its
context, ordinary item lookup follows call sites, and `$crate` has typed defining
crate identity. Honor macro exports, aliases, `macro_use`, local-inner rewriting,
shadowing and scope restoration. Diagnose unresolved calls, ambiguity, invalid
output syntax and recursion limits without repeatedly scanning the whole crate.

When one macro defines another, keep the context in which each
[captured identifier](tests/spec/hygiene/nested-captured.rs) entered the
outer invocation. A local introduced by the inner macro can have the
[same spelling](tests/spec/hygiene/nested-same-spelling.rs). Resolve each
use through its own expansion history. A local first declared after the
outer invocation cannot supply a missing binding.

A module can expose a local `macro_rules!` definition within the crate
using `pub(crate) use`. A private alias stays private. A public re-export
across the crate boundary requires `#[macro_export]`. A captured `path`
can supply the [attribute name](tests/spec/expansion/forwarded-attribute-path.rs)
or the [macro path](tests/spec/resolution/crate-macro-paths.rs) of an
item or statement invocation.
For a [macro invoked through `self::super`](tests/spec/resolution/self-parents.rs),
start in the module selected by hygiene and climb one level per `super`
before resolving the macro name.

A macro can generate an [attribute path](tests/spec/expansion/cfg-crate-root/nested.rs)
beginning with `$crate`. Preserve that token while checking the syntax
of a disabled `cfg_attr` branch. A trailing `::` still needs a segment.
At the start of a statement, a captured path can supply the constructor
of a [record or enum value](tests/spec/expansion/record-paths/). For
example, a generated function body can end in `$ctor { value: 42 }`.
A captured expression is complete even when it contains a path. A path
in an initializer, argument or match arm also ends the fragment there.
A path that includes trait arguments can supply a
[qualified call](tests/spec/expansion/trait-path-qualified.rs) such as
`<Source as $bound>::read(item, 42)` or a
[trait bound](tests/spec/expansion/trait-path-where.rs). Accept a
forwarded type in this position when it is a path. Reject a
[tuple](tests/spec/expansion/trait-path-tuple.rs) or an expression.

Use PA7's typed captures and the ordinary parser for newly generated syntax.
Forwarded opaque fragments are installed from their typed facts. A capture can
begin at a forwarded fragment wherever Rust's grammar lets that fragment begin
it: an `item`, `stmt` or `vis` capture at any forwarded fragment, a `block` at
a forwarded block, statement, expression or literal. The fragment parser then
reads the forwarded fragment inside the capture, as a forwarded visibility
before `fn`, or fails without trying later rules. An `item` fragment is parsed
without an owner, so a function without a body and a `static`, `const` or
`type` without a value all match. The owner it lands in decides which kinds of
item it may be. After configuration, an item in a module, block or impl needs
its definition, an item in an `extern` block cannot have one, and a trait item
may omit it. A `path`
fragment, or a `ty` fragment that is a plain path, is a whole module-style path:
a use path (whose separator can only introduce a group or glob), a `pub(in ...)`
restriction or an item macro path. Such a path cannot carry generic arguments.

Settle nested statement expansions from the inside out. An
[empty final invocation](tests/spec/statement-forwarding/empty-output.rs)
contributes no tail. When the last remaining statement is an expression
without a semicolon, show it as the tail, including when it came through
a [forwarded statement](tests/spec/expansion/fragment-forwarded-starts.rs).
Keep the original invocation records for both expansions.

Eager builtins wait for expanded argument facts; source includes cache parsed
fragments. Keep source provenance, expansion ancestry and syntax hygiene
distinct. Every library I/O or environment dependency is an explicit provider
input at the driver boundary.
See [Macros by example](../doc/rust-reference/src/macros-by-example.md) in the pinned Rust Reference.

Source diagnostic attribute values also use this worklist. PA31 owns their
source-provider authority and exact identity data; PA41 owns complete attribute
form closure. Retain the original attribute and one demanded expression root,
including opaque forwarding. Resolve actual macro definitions and aliases in
the proper module scope. An external-module declaration keeps its source file
while lookup uses the child module. Do not treat arbitrary constant expressions
as literal metadata or enter ordinary body scopes for invalid values.

## Text view

The view begins with `expanded-crate 1` and writes the following records in order.

```text
macro ID name=NAME module=MODULE context=CONTEXT introduction=CONTEXT source=FILE:NODE|builtin rules=COUNT local-inner=BOOL
macro ID name=NAME module=MODULE context=CONTEXT introduction=CONTEXT source=builtin builtin=NAME
invocation ID context=CONTEXT parent=CONTEXT macro=ID source=FILE:NODE original=START:END generated=START:END rule=ID|builtin parser-calls=COUNT
file FILE
[include-template Expression|Statements|Items(Module), only for cached sources]
[PA5 configuration and syntax records]
origin START:END source=FILE:START:END context=CONTEXT|inherit
end-file FILE
[PA6 name-resolution records]
end-expanded-crate files COUNT modules COUNT macros COUNT invocations COUNT captures COUNT definitions COUNT references COUNT
```

The two macro forms distinguish declarative definitions from builtins. Macro and
invocation IDs follow creation/expansion order. Context 0 denotes physical source;
context N identifies invocation N−1. Introduction/parent contexts record expansion
ancestry, while token origins retain syntax hygiene independently. Builtins have
no invented source definition node or matcher rule. `parser-calls` counts ordinary
fragment-parser callbacks from matching, the single argument-list parse for
an eager builtin, and a demanded uncached include-source parse. A forwarded opaque fragment does not need another callback.

Cfg name/value predicates consume captured string literal roots directly,
including literal-root expression and metadata forwarding. They do not promote
arbitrary opaque expressions. Demanded `target_has_atomic_load_store` uses retain
their actual `cfg_target_has_atomic` feature or macro-allowance authority even
when false. Earlier disabled owners and unselected nested `cfg_attr` attributes
retain the ordinary ordering rules.

Per-file syntax IDs index retained arenas. The PA5 `active` record identifies the
configured tree; inactive original nodes may remain as provenance. An
`include-template` unit retains unexpanded source facts for reuse and provenance.
It is not an additional module or executable body: semantic traversal starts
from module roots and reaches the installed copies. File counts include these
cached sources. Offsets use
the normalized, append-only spelling image, with origin records mapping generated
ranges to their parents. These images and records are diagnostic views, never
inputs reparsed by a later phase. Literal values are read directly from the
source unit's typed storage without cloning its syntax arena.

Name IDs use the PA6 spelling table, now including the early builtin prelude and
ordinary item declarations. Name definitions can additionally have kind
`builtin-macro`. Successful output contains fully resolved ordinary names and no
pending expansion references. Source failures emit no view bytes, exit 1 and
report `ERROR: file FILE: OFFSET: MESSAGE` on stderr. Error offsets refer to
normalized physical source, not the appended expansion image. When applicable,
subsequent lines report innermost-first expansion ancestry:

```text
  in macro NAME at file FILE: OFFSET; defined at file FILE: OFFSET
  in macro NAME at file FILE: OFFSET; builtin
```

A captured expression keeps its original physical error location. A failed
expansion can report its selected definition even before an invocation record
has been committed. Module parse errors retain their introducing expansion,
including when the invalid file has not yet entered the source registry. These
are RustGM diagnostic messages; rustc's wording and note layout are not an oracle
contract.

## Built-in macros

This assignment implements `cfg!`, `line!`, `column!`, `file!` and `module_path!`
using typed literals. Location builtins accept no arguments. `file!` follows the
physical invocation cause and retains the requested source path, including
symlink aliases, leading `./` and `..`; redundant interior `.` components are
normalized. Stdin is named `<anon>`. `module_path!` uses the module receiving the
expansion, including modules generated around a captured invocation. Function
names do not become module-path components.

`--crate-name NAME` supplies that path's first component. Otherwise the first
root `#![crate_name = "NAME"]` wins, then the input filename stem (with dashes
replaced by underscores), or `rust_out` for stdin. An explicit name must agree
with a root attribute. Empty names, characters other than letters/digits/`_`,
malformed duplicate attributes and `crate_name` inside `cfg_attr` are errors.
These identities do not require source reparsing or filesystem calls in the
compiler library.

`stringify!` consumes classified tokens without expanding its arguments. It walks
retained opaque fragments by identity and produces an owned string literal, with
no fragment-parser callback. Captured tokens occupy one shared arena; repeated
or forwarded substitutions do not duplicate that storage. Unicode identifier
spellings normalize to NFC. Source spacing, macro-template spacing, delimiter
edges and invisible fragment boundaries remain distinct. Direct documentation
comments retain their spelling; matching them as token trees can desugar them
into attributes before stringification.

The pinned stringification layout uses a 78-byte target width, with at least
60 bytes available after indentation, consistent brace edges and independently
wrapping contents. Long individual tokens may exceed that target. The iterative
walker diagnoses more than 1,000,000 token visits or 4,096 nested continuation
frames. Use the resulting string as the builtin's value. The typed input
remains the source of syntax and provenance.

`concat!` and `compile_error!` use eager argument expansion. The ordinary parser
reads the comma-separated argument list once. Nested invocations enter the same
resolution worklist; an explicit dependency count resumes the builtin after
those invocations finish. Delayed definitions and imports do not cause another
argument parse. Temporary argument nodes retain their source spans and typed
literal storage and are retired after the resulting value is installed.
For an eager builtin, `parser-calls=1` records that argument-list parse; the
first include in a grammar context adds one for parsing the included source.

`concat!` accepts strings, characters, booleans and numeric literals, including
unary-negative numeric literals. Integer spellings become decimal magnitudes;
float spellings keep their decoded decimal text without suffixes or underscores.
A trailing comma is allowed. Parenthesized literals, blocks, arbitrary constant
expressions, bytes, byte strings and C strings are rejected. `compile_error!`
requires one eagerly expanded string and diagnoses its contents. Both preserve
ordinary macro shadowing. `concat_bytes!` remains unstable in Rust 1.98.0 and is
outside this stable-language profile. Library-dependent builtin expansion is
owned by the later language/library hooks rather than fabricated external names.

`env!`, `include_str!` and `include_bytes!` also expand their arguments eagerly.
`env!` requires a string name and optionally a string diagnostic for an absent
variable. Missing values and non-Unicode values fail; the custom diagnostic
applies only to absence. Each lookup is an explicit source-provider request,
cached for that compilation. The library has no ambient process environment.

Resource includes require one string path. Relative paths use the requested
source filename at the invocation's physical expansion cause, including aliases;
a relative path from anonymous stdin is rejected. Absolute paths are allowed.
Repeated normalized requested paths share a provider read. `include_str!`
requires UTF-8 and preserves all original content, including BOM, CRLF and bare
CR. `include_bytes!` accepts arbitrary bytes and produces a typed byte string.
These resources are not parsed as Rust and do not create source syntax units.
Disabled code and discarded macro input request no resources. Drivers implement
raw-byte reads separately from normalized Rust source reads.

`include!` eagerly obtains one string path, then parses the included source with
ordinary source normalization and a bounded cursor. It supplies module items or
one expression; statement-position includes still require one expression. Type,
pattern, trait/impl/foreign-item positions and inner file attributes are rejected.
An item include strips a shebang. An expression include keeps it. Reject
trailing tokens after an included expression.

Canonical file identity plus grammar context keys the syntax cache. Requested
aliases retain their own observable paths while reusing parsed facts. Repeated
insertions copy typed arenas and decoded literals directly into the receiving
unit, then expand independently in each caller's scope. Included syntax is
unhygienic and retains physical file/line origins. Modules declared inside it
start beside the included file; directory ownership is restored after that
subtree. Recursive includes use the same bounded expansion worklist. Inactive
includes perform no reads. Source reads remain injected provider operations.

`option_env!`, formatting/assertion facilities and other expansions that need
library identities belong to PA26's language/library hooks. PA8 does not invent
external core/std definitions to make those calls resolve.

## Run the tests

Run the PA8 test target from the repository root.

```sh
make -C pa8 test
```

The [cfg fixture](tests/spec/builtins/cfg.rs) and its
[expected output](tests/spec/builtins/cfg.rs.ref) show one complete
expanded-crate record. The full [manifest](tests/manifest.json) also covers
hygiene, generated items, expansion diagnostics, and source includes.
