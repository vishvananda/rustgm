# RustGM Programming Assignment 4 — Expressions and statements

Build on [PA3](../pa3/README.md) to parse one Rust expression fragment,
including a block containing statements. Use Rust 1.98.0, edition 2024, on
Linux x86-64. PA5 adds a separate entry point for items and crates. Keep
this expression mode available for the PA4 tests.

## Command-line interface

```text
rustgm --emit-ast [--edition=2024] [-o OUTPUT] [SOURCE|-]
```

Follow PA1's input and output options.

## Required implementation

Consume PA1 tokens through bounded lookahead, interpret demanded PA2 literals,
and construct typed syntax. Do not retain a token forest for ordinary source,
call rustc, relex source slices, or recover facts from a rendered tree. Capture
PA3 token forests only when an actual macro invocation owns a delimited input.
Names and punctuation retain normalized byte spans. Reuse scratch capacity and
store children in contiguous ranges in an append-only arena. Nodes must not
recursively own other nodes.

The grammar includes:

- Literals, paths (including leading `::` and raw identifiers), grouping, tuples,
  arrays/repeats, struct expressions and update bases, calls, method calls,
  fields, tuple projections, indexing, `?` and `.await`.
- Unary negation, not, dereference, shared/mutable/raw borrows; casts; all binary
  arithmetic, shift, comparison, bitwise, lazy boolean and assignment operators;
  half-open, inclusive and open-ended ranges.
- Blocks, empty statements, semicolon statements, final tail expressions, `let`
  declarations with optional type/initializer, and `let ... else`.
- `if`/`else if`/`else`, condition let chains, loops, while/for, loop/block labels,
  return/break/continue, match arms and guards, closures (including move and async),
  and plain/unsafe/const/async blocks.
- `try { ... }` has its own typed wrapper around the ordinary block. PA4 parses
  it without granting its unstable feature or Try protocol; PA31 checks source
  feature authority and PA26 owns the executable question-mark protocol.
- `const || ...` and `const move |...| ...` retain a typed const wrapper around
  the ordinary closure. Parsing grants no const callable semantics. PA31 gates
  the actual `const` keyword; PA25 owns const creation and evaluation.
- Delimited macro invocations with opaque input. Invocation syntax is recorded;
  expansion is PA7/PA8. PA4 intentionally does not validate escapes or arbitrary
  suffixes inside opaque captures, even where rustc diagnoses them eagerly.
  Reject a reserved prefix at its source offset, including in a captured
  group. Compare [adjacent tokens](tests/spec/macros/reserved-joint.rs)
  with [the same tokens separated by a space](tests/spec/macros/reserved-spaced.rs).

Calls through a named method and through a field have different syntax facts:
`x.f(1)` is a method call, `(x.f)(1)` is a call of a grouped field expression,
and `x.0(1)` is a call of a tuple field. Splitting float-shaped tokens in
`x.0.1`, or `&&` into two borrows, operates on typed tokens and source spans.
It never invokes the lexer again.

### Precedence and boundaries

From lowest to highest, the order is assignment (right associative), ranges (nonassociative),
`||`, `&&`, comparisons (nonassociative), `|`, `^`, `&`, shifts, additive,
multiplicative, casts, unary, postfix. Other binary operators associate left.
Parentheses make explicit grouping nodes. Unparenthesized chained comparisons
and ranges, missing inclusive-range ends, and invalid tuple indices are errors.
A brace immediately after a range separator in a control-flow header opens
the body. Parenthesize the range when a block is its endpoint.
Casts followed directly by postfix syntax, or ambiguous `<`/`<<` following a
path type, require parentheses.

A statement beginning with an expression-with-block ends at that expression
unless continued with `.` or `?`. Thus `{ if true {} [1,2] }` contains an if
statement followed by an array tail; `{ if true {} + 1 }` is rejected. Async
blocks are expressions-without-block for this purpose. Let-else initializers
ending in `}` or consisting of a lazy boolean expression require parentheses.
Only condition conjunction operands may be let expressions; parentheses and
ordinary expression positions do not introduce let chains. Match guards also
accept these conditional lets and conjunctions, with the same restrictions on
ungrouped `||` and range operands. Guard expressions and let scrutinees permit
unparenthesized struct expressions because `=>` delimits the guard; if/while
conditions retain their separate struct-expression ambiguity restriction.

### PA5 boundary

PA4 supports the type and pattern atoms its body grammar needs. Types include
nongeneric paths, grouped/tuple/slice/array types, references with optional
lifetimes and mutability, raw pointers, `_` and `!`. Patterns include bindings
with `ref`/`mut`/`@`, wildcards, literal/negative-numeric patterns, paths,
parenthesized/tuple/slice/tuple-variant patterns, reference patterns, rest
patterns in collections, and alternatives where allowed by the owner.

Full item, generic/qualified-path, type and pattern grammar belongs to PA5,
including items within blocks, struct/range patterns, function/trait-object
and impl-trait types. Attributes and docs attach to those syntax-owned
constructs in PA5, reusing PA3's configuration facts. PA4 does not accept an
attribute-bearing body or silently skip an unsupported construct. PA7/PA8 own
macro grammar/expansion; PA41 closes remaining edition and attribute semantics.

This is syntax, not type checking. Name lookup, binding validity, expression
places, exhaustiveness, lifetimes and valid return/break/await contexts are
later responsibilities. `1 + true` produces syntax here and is rejected later.
No LowIR or executable is produced by PA4.

## Text contract

Successful output is a flat, deterministic, postorder construction log. Each
node is printed as `node ID START END TAG FIELDS`. IDs are zero-based arena
indices. Spans are half-open normalized source byte offsets. Every child ID
precedes its parent; lists use `[0,1,2]`, an empty list `[]`, and missing optional
children `-`. Booleans use `true`/`false`. Names and labels use PA1's quoted byte
escaping. A relative path of one plain name is its `name` node alone, and a
path type is its path node; neither has a wrapper node. An identifier pattern
replaces the name it was parsed from, so every node is reachable from the `root`
record, which identifies the expression.

| Tag | Fields after the tag |
| --- | --- |
| `literal` | literal ID |
| `name` | quoted source spelling |
| `path` | absolute boolean, segment list |
| `group` | child |
| `tuple`, `array` | child list |
| `repeat` | value, count |
| `unary` | operator, operand |
| `binary` | source operator spelling, left, right |
| `range` | inclusive boolean, optional start, optional end |
| `cast` | value, type |
| `call` | callee, arguments |
| `method-call` | receiver, quoted method name, arguments |
| `index` | value, index |
| `field` | value, quoted name/index |
| `struct` | path, field list, optional update base |
| `field-init` | quoted name, value |
| `block` | flavor, statements, optional tail |
| `try-block` | actual block child |
| `empty-statement` | no fields |
| `statement` | expression |
| `let` | pattern, optional type, optional value, optional else block |
| `let-condition` | pattern, value |
| `if` | condition, then block, optional else expression |
| `loop` | body |
| `while` | condition, body |
| `for` | pattern, iterator, body |
| `label` | quoted label, expression |
| `return` | optional value |
| `break` | optional quoted label, optional value |
| `continue` | optional quoted label |
| `match` | scrutinee, arms |
| `arm` | pattern, optional guard, value |
| `closure` | move boolean, async boolean, parameters, optional result type, body |
| `const-closure` | actual closure child |
| `parameter` | pattern, optional type |
| `macro` | path, capture ID |
| `binding` | mutable boolean, by-ref boolean, quoted name, optional subpattern |
| `wildcard`, `rest-pattern`, `infer-type`, `never-type` | no fields |
| `pattern` | flavor, optional path, children |
| `reference-pattern` | mutable boolean, pattern |
| `type` | flavor, children |

Unary names are `negate`, `not`, `deref`, `borrow`, `borrow-mut`, `raw-const`,
`raw-mut`, `try`, `await`. Block flavors are `Plain`, `Unsafe`, `Const`, `Async`,
`AsyncMove`. Pattern flavors are `Tuple`, `Slice`, `Variant`, `Or`. Type flavors
are `Tuple`, `Slice`, `Array`, `Ref`, `RefMut`, `PointerConst`, `PointerMut`.
Reference type children contain an optional lifetime name followed by the type.
An array type's second child is its length expression.

Immediately after a literal node, print `value LITERAL_ID ` followed by PA2's
literal record, with the same span. After all nodes, print each capture as
`capture ID START END TREE_COUNT "SOURCE"`; its typed in-process forest is
retained independently of this text view. The quoted source includes the
opening/closing delimiters and original comments/spacing. Finish with
`root ID` and `eof NORMALIZED_SOURCE_BYTES`.

For `1+2*3`, the final expression records are:

```text
node 3 2 5 binary * 1 2
node 4 0 5 binary + 0 3
root 4
eof 5
```

Parse fully before writing any output. A source error returns 1, emits no stdout
and prints `ERROR: OFFSET: MESSAGE` to stderr. Successful runs return 0 with
empty stderr. The fixtures supply the expected messages and offsets. A panic, signal,
timeout, or exit 86 is an implementation failure.
Ordinary recursive syntax has a 256-call nesting budget; reaching it diagnoses
an error. Flat left chains and captured delimiter trees do not consume that
budget. The cursor retains at most three lookahead tokens.

## Run the tests

Run the PA4 test target from the repository root.

```sh
make -C pa4 test
```

[The test manifest](tests/manifest.json) covers precedence, associativity,
child ordering, calls, spans, statement boundaries, and error handling.
Check that long flat chains and deeply nested macro captures stay within
the required space bounds, and that oversized recursive syntax receives
a diagnostic. When changing a shared interface, rerun the affected earlier
assignment suites.
