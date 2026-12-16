# Maintainer tests awaiting migration

The compiler at RustGM revision `13c7521cd` exposed parser nodes, type
tables, proofs, work counters and lowering data directly to its tests. Sol
has different representations. Reusing those Rust modules unchanged would
require compiling the former compiler as a second implementation.

This directory preserves the integration roots that still depend on that
API, their private helpers and the former frontend's invariant tests. The
old suite registrations preserve their original groups. These sources do
not run under Cargo or count as passing tests. The active groups in
`dev/tests/suites` include the executable tests that still build.
The old analysis census and bring-up stubs were specific to the former
implementation. The active suites exercise strict source graphs and can
[run against a prebuilt compiler](../../TESTING_AND_REFERENCES.md#testing-another-compiler).

For each test, identify the observable contract and a distinguishing control.
Prefer the earliest owning assignment's fixture manifest when the contract is
public. Check the declared outcome independently before generating any oracle.
Keep tests of internal state beside the relevant Sol phase. Register each
restored integration root in `dev/tests/suites` and run its focused suite
before removing the original from this inventory. Use the original revision
to recover shared helpers still used by active suites.
