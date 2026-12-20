# RustGM Programming Assignment 6 — Modules and names

Use the [PA5 crate parser](../pa5/README.md) to load modules and resolve names.
The fixed profile is Rust 1.98.0, edition 2024, on Linux x86-64. Later
assignments expand macros, check types, and lower executable code.

## Command-line interface

```text
rustgm --emit-names [--cfg OPTION]... [--edition=2024] [-o OUTPUT] [SOURCE|-]
```

Use PA1's input and output options and PA3's `--cfg` options. When reading
standard input, use a virtual root source in the current directory for module
lookup.

## Required implementation

Load configured modules, intern semantic names, collect declarations and resolve
lexical references. A relative primitive-headed path first uses an actual module
member when one exists. When ordinary module lookup is missing, use the canonical
primitive and retain the remaining associated-member obligation. Nominal/alias
shadows, imports, explicitly qualified modules, privacy and ambiguity keep their
own lookup rules. Keep the PA1–PA5 inspection modes. Use a source-provider
interface to pass loaded files from the driver to the resolver. Keep
filesystem and environment access in the driver.

Names use Unicode 17 NFC, remove raw-identifier prefixes and distinguish type,
value, macro, lifetime and label namespaces. Interned names occupy a shared byte
arena with dense IDs. Preserve physical spelling in immutable source images.
Borrowed literal payloads become checked source ranges; decoded payloads share
one pool per file. Loading another source must not invalidate existing facts.

Modules support inline bodies, `name.rs`, `name/mod.rs`, explicit `#[path]`,
configured path attributes and nested directory ownership. Diagnose conflicting
candidate files, missing files and circular inclusion. External modules in
blocks and non-ASCII filesystem module names require explicit paths. An explicit
file path acts like a `mod.rs` directory owner for child lookup. Parse each
canonical source path once, but give each inclusion its own module/scope identity.
The provider supplies both a canonical cache identity and the requested path.
Child directories follow the requested path, including aliases and symlinks;
canonicalization must not relocate them to a physical target directory.
Disabled declarations must never request files or resolve their contents.

A path can start with [`self::super`](tests/spec/self-aliases/parents.rs).
Start in the current module and go up one level for each leading `super`.
Apply the same rule to named imports, globs and expressions. Reject a
path that [climbs above the crate root](tests/spec/self-aliases/above.rs).

Collect forward-visible items before resolving bodies. Keep primitive-type
fallback, block items, generics, parameter/local shadowing, closure capture,
item capture barriers, lifetime binders, labels and their scope boundaries
explicit. Initializers and let-else bodies precede new local bindings; condition
bindings are visible in the consequent, not its else branch or following code.
Guard-chain bindings are visible to subsequent operands and the arm body;
their initializers see earlier bindings, and neither later arms nor code after
the match can see them. Guard bindings can shadow the arm's pattern bindings.
Or-patterns must agree on binding names/modes. Constants and constructors in
patterns are references rather than invented local variables.

A free `const _` retains a distinct declaration, item key and initializer scope,
but contributes no binding named `_`. Repeated module/block declarations and
macro-generated copies remain separate items. Associated constants require a
name. The ordinary type and constant-evaluation phases still check every
retained initializer, including within unused functions. Public visibility does
not give an unnamed constant an export name; its semantic lint is
`unused_visibilities`.

In a [foreign declaration](tests/spec/names/parameter-names/foreign.rs)
or a trait method with no body, separate parameters may use the same
name. Resolve each declared type. A function or closure with a body
still needs distinct bindings throughout its parameter list.

An opaque external type contributes an ordinary type-namespace declaration,
with its actual extern-block owner, visibility and source identity. Reexports
retain that identity; duplicates and private uses follow the ordinary rules.
The name kind is `foreign-type`, distinct from aliases and aggregates. Names
supply no value size, alignment or empty field list. PA30/PA31 own the semantic
and language-binding consumers.

Associated functions, constants and type aliases require qualified paths; they
do not shadow bare lexical items of the same name. Ordinary items nested inside
a method still introduce lexical bindings in that body. Method-call syntax is
type-directed and belongs to the later method-selection contract.

For a bare generic argument, prefer an available type name; if no type exists,
resolve a single-segment const parameter or named constant in the value namespace.
An explicit const block resolves its contents as expressions, so `{N}` selects
the value even when a type also has that name. Checking whether the selected
argument has the declaration's required kind belongs to PA18.

Resolve nested use trees, aliases, underscore imports, self imports, globs,
reexports and import cycles. Direct/explicit bindings take precedence over globs;
different glob targets are ambiguous on use. Repeated paths to the same target
retain one definition identity. Imports follow namespace and privacy rules,
retaining each available namespace at its own effective visibility. A public
type re-export keeps an available restricted constructor or same-named function
at that narrower visibility; a public value can likewise retain a restricted
type. At least one available namespace must permit the requested import
visibility, and ordinary uses still enforce each name's privacy. Imports
preserve restrictions, including ancestor-restricted visibility and
tuple-constructor field visibility.
Direct trait members inherit the trait's visibility; items nested inside a
default method retain their own visibility. Anonymous imports retain their final
resolved type target and import identity without creating a binding named `_`.
An explicit import cannot widen its target's visibility. A dependency worklist
must wake affected paths and propagate changed glob bindings; do not rescan the
whole crate. Provisional ambiguity is not a final error while a stronger import
is still resolving. Replaced targets must update downstream aliases and globs.

Use the pinned Reference's [names](../doc/rust-reference/src/names.md),
[name resolution](../doc/rust-reference/src/names/name-resolution.md),
[modules](../doc/rust-reference/src/items/modules.md),
[use declarations](../doc/rust-reference/src/items/use-declarations.md), and
[visibility](../doc/rust-reference/src/visibility-and-privacy.md) chapters.

## Typed interface and exact text view

Keep source files and module instances distinct. Return typed scopes,
definitions, namespace bindings, imports, resolved references, and pending
expansion tasks. Each reference retains the definition visible at its source
position even if a later declaration shadows the name. Pass the typed records
directly to later phases.

IDs are decimal and zero-based. Source node IDs retain PA5 identities within a
file. File/module IDs follow configured source traversal; root module/scope are
0. Name IDs follow first interning. Parsing a loaded file interns its path,
lifetime and binding names in source order, including those in syntax that
configuration later disables; other names follow as resolution first needs them
(module loading, primitive names, declarations, then uses). Scope/definition IDs
follow deterministic creation order. Write the records in this format.

```text
name ID "NFC_NAME"
module ID name=NAME file=FILE scope=SCOPE parent=MODULE|root
scope ID module=MODULE barrier=BOOL parent=SCOPE|root
def ID NAMESPACE KIND name=NAME scope=SCOPE access=ACCESS [source=FILE:NODE] [members=SCOPE]
binding scope=SCOPE NAMESPACE name=NAME def=DEF ORIGIN ambiguous=BOOL access=ACCESS
ref FILE:NODE scope=SCOPE NAMESPACE TARGET
expansion FILE:NODE scope=SCOPE
eof files=COUNT modules=COUNT definitions=COUNT references=COUNT
```

Emit sections in that order. Bindings follow scope order, then first insertion
order; references follow semantic traversal. Name strings use Rust debug-string
escaping. Namespaces are `type`, `value`, `macro`, `lifetime`, `label`. Kinds are
`primitive`, `module`, `function`, `struct`, `constructor`, `enum`, `variant`,
`trait`, `builtin-trait`, `alias`, `const`, `static`, `generic`, `local`, `parameter`, `self-type`,
`macro`, `extern-crate`, `foreign-type`, `label`, `lifetime`. Access is `public` or `module:ID`.
Origins are `Direct`, `Import(ID)`, `Glob(ID)`; import IDs follow flattened use
leaf order. Targets are `def=ID`, `associated=ID`, `pending-expansion=SCOPE`.
Optional fields are omitted. Boolean spelling is `true`/`false`. End every line,
including the last, with LF. Hash iteration must not affect any output order.

Complete loading/resolution before writing any text. Errors return 1, empty
stdout, and `ERROR: file FILE: OFFSET: MESSAGE` on stderr; offsets are normalized
UTF-8 bytes. Exact required diagnostic bytes live in the fixture sidecars. An
import work budget of 1,000,000 plus 128 times the import count diagnoses excessive
retry work. Earlier parser budgets remain applicable. Long expression chains,
module traversal and arena destruction do not consume proportional call stacks.

## Later assignments

Macro captures remain opaque. Invocation owners become explicit expansion tasks;
missing ordinary references that depend on such a scope retain pending queries.
PA7/PA8 own matching, hygiene, macro scope, generated imports/items and completing
those queries. PA6 does not claim that an opaque invocation successfully expands.

Type-directed associated lookup retains its resolved base for later analysis.
Field/method selection, type inhabitation, callable validity, pattern usefulness
and borrow validity are later contracts. A variant can resolve in the type
namespace. PA9 checks whether a type-namespace name denotes a usable type. Lifetimes `'static` and `'_` keep
their built-in meaning. Primitive scalar names are available. The supported
external metadata is deliberately small: `core`/`std` provide `ops::Drop`,
`marker::{Copy, Sized}` and `clone::Clone`. Trait modules are loaded on demand;
ordinary programs do not allocate this metadata. Their definition identities
survive aliases, reexports and globs. Prelude lookup respects `no_std` and
`no_implicit_prelude`, explicit external declarations and lexical shadowing.
Explicit crate-root `extern crate self as NAME` declarations make that actual
crate available through the extern prelude, including in nested modules and
macros. Inner declarations remain local; lexical shadowing, privacy and
`no_implicit_prelude` keep their ordinary effects. No library definitions are
synthesized for a self alias. User declarations with the same spelling remain distinct. These name facts
do not prove a bound or implement a trait; later semantic assignments own that
behavior. Other external paths still report unavailable metadata.

Iteration demand also loads canonical `Iterator`, `IntoIterator` and shared and
mutable slice/array iterator headers. Their names, scopes and definitions appear in
this view in deterministic creation order; loading these headers preserves
existing source reference identities. The name view does not prove iterator
applicability or execute a loop. PA26 owns those library contracts.

## Run the tests

Run the PA6 test target from the repository root.

```sh
make -C pa6 test
```

[The test manifest](tests/manifest.json) includes cases read from standard
input and cases run with a source file path. The latter can supply auxiliary
module files. To reproduce a module lookup failure, keep the fixture in its
directory and pass its path to `--emit-names`. Check that source files can be
reused through distinct module instances and that output is deterministic.
