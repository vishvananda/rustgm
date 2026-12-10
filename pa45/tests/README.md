# PA45 fixture ownership

Active graded corpus for PA45 (`frontend-acceptance` and `complete-self-hosting`).

- [`manifest.json`](manifest.json) and
  [`units/frontend-acceptance.json`](units/frontend-acceptance.json): 10
  cross-feature `--emit-lowir` text and native cases (7 executable positives
  including C ABI interop, multi-edition crate-graph round-trip, and bounded
  scaling, plus 3 negative controls).
- [`hosted-cross-feature-acceptance.json`](hosted-cross-feature-acceptance.json)
  and [`hosted-unwind-async-acceptance.json`](hosted-unwind-async-acceptance.json):
  original-`std` cross-feature hosted fixtures (`panic=abort` and `panic=unwind`),
  tracked in [`companion-inventory.json`](companion-inventory.json).
- [`suite.json`](suite.json): full F1–F4 self-hosting suite contract
  (`scripts/pa37_self_host.py complete`).
