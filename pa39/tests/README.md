# PA39 fixture ownership

[outcomes.json](outcomes.json) declares every case before any reference was
recorded, and `scripts/grade_host_tools.py --stage pa39` refuses an undeclared
`.rs` file. `scripts/host_tools_oracle.py --stage pa39 --record` records the
pinned rustc's results in [oracles/](oracles) and their hashes in
[oracles.json](oracles.json). It refuses to record when rustc contradicts a
declared outcome. Never edit an oracle by hand.

| Folder | Family | Contents |
| --- | --- | --- |
| `macros/` | derive and attribute hosts | `probe`: `Describe`, a derive with a `describe` helper, and the attribute macros `stamp` (keeps the item), `replace` (replaces it), `nest` (emits an item with a derive of its own) and `again` (emits another attribute). Each reports the tokens it receives: a group's delimiters, `$(`…`)$` for an invisible one, and `~` after a joint punctuation. `herald`: a function-like macro whose own crate derives and stamps through `relay`, so `probe`'s host expands it before its own host is built |
| `libraries/` | re-exported entries | `relay`: re-exports `probe`'s `Describe`, its `stamp` renamed `label`, and every entry through the module `all`, using `probe` as its own macro crate |
| `expansion/` | attribute order, arguments, configuration, delimiter-none groups, a macro crate built with macros, failures | One crate per case. A success defines constants the rustc-built program prints |
| `native/` | derive output, nested expansion, helper scope, re-exported entries, serde_derive integration | Programs built through the LowIR pipeline and run |

proc-macro2 1.0.107, quote 1.0.47 and unicode-ident 1.0.26 are PA38's crates.
Original syn 3.0.7, serde_derive 1.0.229, serde 1.0.229 and serde_core 1.0.229
are added to them. All come from `scripts/setup_rust_src.py --with-upstream-crates`,
checked against their locked SHA-256s.

- `attribute-order`: attribute macros expand in source order. Each sees the
  attributes still after it, and inert attributes stay where they are.
- `attribute-arguments`: the arguments reach the host without their
  delimiters, each punctuation with its spacing. The replaced item is gone,
  with empty arguments too.
- `attribute-configured`: a satisfied `cfg_attr` reaches the host as the
  attributes it selects, each framed as its own `#[...]`. An unsatisfied one is
  gone, and a `cfg_attr` may select an attribute macro.
- `attribute-groups`: a `macro_rules!` fragment reaches the host as an invisible
  group, in the item and in the arguments.
- `replaced-extern` and `retained-extern` check a generic foreign type
  inside an attribute macro's input. Only the returned declaration is an error.
- `nested-host`: `herald!` reports the constants `probe`'s derive and
  attribute added to `herald`'s own crate, and the value of the function the
  attribute kept.
- `macro-use` imports a derive and attribute macro into a nested module
  through `#[macro_use] extern crate`. The derive registers helpers on the
  item and its field. `macro-use-filter` imports the derive alone and
  rejects the excluded attribute.
- `helper-without-derive`, `derive-as-attribute`, `attribute-statement` and
  `attribute-inner` are errors with rustc's statuses.
- `course-derive`: a course crate refuses a procedural derive, which rustc
  accepts; see the [handout](../README.md#required-implementation).
- `probes`: derive output, helpers, nested derives and attributes, ordering
  and jointness, run natively.
- `helper-scope`: a helper is inert only inside the item whose derive
  registers it.
- `reexported-macros`: a derive and attributes that only `relay` makes
  visible, reached by import, qualified path, renamed re-export and glob
  import. The program never names `probe`.
- `serde-roundtrip`: real `Serialize` and `Deserialize` derives, with
  `rename`, `rename_all`, `default`, `skip` and `borrow`, through a token-stream
  data format written in the program. Every value round-trips, a borrowed
  string points into its input, and a missing field reports serde's message.

A new case is declared in `outcomes.json` first. A failure case also declares
`rustc_status`, which the oracle checks.

The [returned module](native/returned-module.rs) tests a sibling's
reference through an inline module that an attribute returned. Its
disabled definition stays inactive. The [unresolved name](expansion/returned-unresolved.rs)
inside a returned body must produce an ordinary name error. The
[probes](native/probes.rs) also exercise a derive introduced by an attribute.
