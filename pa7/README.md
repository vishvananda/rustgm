# RustGM Programming Assignment 7 — Macro matching

Build on [PA6](../pa6/README.md) to check `macro_rules!` definitions, match
rules in order, and transcribe one expansion step. Use Rust 1.98.0, edition
2024, on Linux x86-64.

## Command-line interface

```text
rustgm --emit-expanded [--cfg OPTION]... [--edition=2024] [-o OUTPUT] [SOURCE|-]
```

The input is a configured crate source file. Use PA1's input and output
options and PA3's configuration options. Pass `--cfg test` to enable
`cfg(test)` filtering. PA46 covers test harness generation.

## Responsibility and boundary

PA7 does not parse the transcription as a new item, expression, type or pattern,
recursively invoke generated macros, load generated modules, resolve qualified
macro imports, provide builtins, or apply hygiene. PA8 owns that expansion
session and consumes these typed results. Ordinary name/type errors in captured
and discarded arguments are not demanded. Qualified calls and calls without a
preceding textual definition are diagnosed in this view. External source modules
are not loaded by this single-image matching view; PA6 retains its package view.

Walk active source in grammar order. A definition becomes textually visible after
its declaration, may shadow an earlier definition, is inherited by nested inline
modules/blocks, and stops at the end of its containing scope. Disabled definitions
are neither compiled nor published. Validate every enabled definition, including
ones that are never called. Template repetition shape errors are invocation-time
errors, since unused templates may contain nested macro definitions.

## Matcher and transcriber

Retain flat matcher/template arenas, stable variable IDs and repetition ancestry.
Outer matcher delimiters match any invocation delimiter; inner groups must agree.
Match literal tokens by category and spelling, with NFC identifier equality and
raw-identifier flags preserved. A raw string and a cooked string with the same
decoded value are different matcher tokens.

Implement all 15 fragment specifiers: `block`, `expr`, `expr_2021`, `ident`,
`item`, `lifetime`, `literal`, `meta`, `pat`, `pat_param`, `path`, `stmt`, `tt`,
`ty`, and `vis`. Grammar fragments call the ordinary parser over classified
tokens, including resuming inside `>>`/`>>=` after generic arguments. Preserve
opaque parsed fragments by identity; only `ident`, `lifetime` and `tt` remain
transparent. An empty visibility capture requires a following eligible token;
`($v:vis)` alone does not match an empty invocation.

Reject reserved prefixes before trying rules. A `tt` fragment or repetition
can consume arbitrary valid tokens. It cannot make `word"text"` legal in
Rust 2024. Compare [the repetition case](tests/spec/rules/reserved-hash-joint.rs)
with [its spaced counterpart](tests/spec/rules/reserved-hash-spaced.rs).

Try rules in order. After an eligible fragment parser reports an error, do not
try later rules. Diagnose local ambiguity before speculative parsing. Memoize a
fragment by kind and input position across failed rule alternatives. Use a
bounded NFA frontier or equivalent shared-state algorithm, not exponential
recursive backtracking. Reject empty-consuming repetitions and illegal follow
sets, including nullable paths and nested groups.

Reconstruct captures from the winning trace. Transcription indexes nested
repetition instances, checks zipped cardinalities, preserves empty sequences,
and permits outer scalar captures inside repetitions driven by another binding.
Substituting a still-repeated binding is an error. A repetition must have a
repeating binding, and `+` must produce at least one iteration. Unknown template
substitutions retain `$` and identifier tokens for generated nested definitions.
`$crate` remains a typed definition-site marker for PA8.

Invocation documentation comments become typed `#[doc = RAW_STRING]` or inner
attribute tokens. Preserve their origin spans. Allocate a spelling image only
for a capture needing generated doc tokens; never lex that generated image.
Definition matcher comments remain literal doc nodes, while template comments
remain typed documentation pieces awaiting expansion. Do not stringify ASTs.

Treat a trailing `$` as a literal matcher or template token. For repetitions
without separators, skip the follow-set check across iteration boundaries.
A capture from `*` can drive a `+` template when nonempty. A `?` template
uses the capture's iteration count, which can exceed one. See the
[optional-transcription example](tests/spec/repetition/operator-optional.rs).
Read `$crate:ident` as the crate marker
followed by the literal tokens `: ident`. A documentation comment in a matcher
cannot match a comment already desugared into an invocation attribute.

See the pinned [macros-by-example chapter](../doc/rust-reference/src/macros-by-example.md)
and [macro ambiguity chapter](../doc/rust-reference/src/macro-ambiguity.md).

## Typed interface and exact text view

Return typed definitions, source invocations, and transcriptions in traversal
order. Keep the compiled matcher graph reusable across invocations. Preserve
memoized captures, the winning trace, and flat repetition instances. A
transcription contains origin-tagged tokens, opaque capture IDs, documentation
pieces, and crate markers. PA8 consumes these records directly.

IDs and positions are zero-based decimal. Invocation token positions are
`INDEX:BYTE_OFFSET`; the offset represents a remainder inside one classified
compound token. Definition spans and invocation spans use normalized source
offsets. Quote as in PA1. Emit the definitions first, then the invocations.

```text
macro-matching 1
definition ID START END "NFC_NAME" rules COUNT
invocation ID START END definition ID rule INDEX
capture ID FRAGMENT START_POSITION END_POSITION "SPELLING" nodes COUNT
token definition|invocation CATEGORY "SPELLING"
opaque CAPTURE_ID
crate definition DEFINITION_ID
doc definition inner=BOOL "BODY"
end-invocation parser-calls COUNT
end-macro-matching definitions COUNT invocations COUNT
```

Capture IDs follow first demand, including captures memoized from failed earlier
rules. `nodes` is the retained parsed syntax node count, or zero for transparent
fragments/visibility without a path. Each result piece emits exactly one line of
its appropriate kind. Repeated opaque substitutions reuse the capture ID.
Output is deterministic and independent of hash iteration order or filesystem
location. Analyze completely before writing; on a source error stdout is empty,
stderr is `ERROR: OFFSET: MESSAGE\n`, and status is 1. Resource errors are
diagnosed: definition nesting 128, matcher work 1,000,000 plus 128 per input
token, and transcription work 1,000,000. Internal failures cannot become empty
successful output.

## Run the tests

Run the PA7 test target from the repository root.

```sh
make -C pa7 test
```

[The test manifest](tests/manifest.json) covers rule ordering, parser fragments,
opaque captures, nested repetitions, textual scope, and documentation
origins. Check that repeated failed alternatives share fragment parsing and
that long invocations finish within the work budget. PA8 tests the grammar
and expansion of generated output.
