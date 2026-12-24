# PA8 fixtures

For a [macro invoked through `self::super`](spec/resolution/self-parents.rs),
start in the module selected by hygiene and climb one level per `super`
before resolving the macro name.

The manifest declares 192 complete-program cases and every auxiliary source or
resource. `expansion/` covers generated syntax and worklist completion;
`hygiene/` covers definition/call-site identity; `resolution/` covers macro scopes,
exports and imports; `builtins/` covers typed and eager builtin values;
`include/` covers cached source insertion, directory ownership and byte resources
(including [nested-macro-bytes](spec/include/nested-macro-bytes/main.rs), where a
two-level macro resolves `include_bytes!` relative to the physical caller file).
Every case owns a committed `.ref`, `.ref.stderr` and `.ref.exit_status`.

In [nested-captured](spec/hygiene/nested-captured.rs), the generated
assignment changes the outer `count` from 3 to 5. The shadowing `count`
stays 10. In [nested-same-spelling](spec/hygiene/nested-same-spelling.rs),
the tuple uses two different definitions of `item` and would return
`(4, 9)`. Check the resolved definitions in the expansion listing.
[nested-late](spec/hygiene/nested-late.rs) has no visible definition
at the capture site.

[Conditional attributes](spec/expansion/cfg-crate-root/) check generated
`$crate` path segments, including a nested `cfg_attr`. A disabled branch
does not resolve the attribute. A missing or invalid segment is still an error.

[Record constructors](spec/expansion/record-paths/) cover paths with a
module qualifier or a generic argument, a variant and a forwarded path.
The rejection cases move the same tokens out of statement position or
capture the constructor as an expression.

All cases have pinned-rustc acceptance checks. The trailing-expression include
case uses default lints: rustc otherwise suppresses its incomplete-include error
with the harness's usual `--cap-lints allow`. No acceptance differences are hidden.
Environment cases explicitly set or remove their fixture variables in both
compilers' child processes. They never depend on the developer's environment.
File inputs use repository-relative requested paths for stable `file!()` output.

Fixtures exercise PA8 behavior even when their supporting item/type syntax was
introduced earlier. Type inference, ownership, library hooks and lowering are
not PA8 prerequisites. Typed implementation invariants separately test values,
provenance, parse/read counts and independently resolved definition identities.

`statement-forwarding/` adds ten predeclared source controls for raw nested
statement expansions and opposing forced/opaque expression categories. Its
independent source contract is separate from generated expanded-text references.
