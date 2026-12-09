# Pinned source intrinsic declarations

PA28 owns intrinsic header and operation contracts, PA31 source authority and
PA42 target-specific semantics. PA29 must transport actual compiler contracts.
The raw pinned compiler has315 names, of which19 have existing dedicated contracts.
The296 additional declarations share100 distinct type/safety profiles. The
source inventory is not a cfg-active count or evidence of operation support.
Expected language outcomes are declared before independent observation. Real
source-body/CTFE/native consumers and positive unsupported requirements remain
separate; a recognized declaration cannot execute through an empty placeholder
or an ordinary fallback body. Full assignments and original library artifacts
remain required.

`compiler-contracts.json` records the primary compiler file and SHA-256 at
Rust revision88d9e12ae178fab0fb5cc050a94da85685d449ea, under Rust's
MIT/Apache-2.0 attribution. The raw source inventory has308 attributed functions;
the compiler additionally knows seven names absent from that raw inventory.
Neither count represents configured/active functions or implemented operations.

`contract.json` freezes 668 independent Rust outcomes. It contains 298
positive and 370 negative cases, including four signature opponents for
each of 86 non-nominal profiles, eight nominal-identity opponents, and
actual execution and reification cases. The selected tables contain 642
structural headers, 23 named-role headers and three execution/reification
cases.

Pinned Rust rejects reification of the intrinsic function item. The
same authored fallback remains in both positive direct cases. The checked
intrinsic counts three bits both at compile time and in native code,
rather than returning the fallback's seven.
Use `scripts/check_retained_bit_execution.py` for the independent
runtime and constant comparison.

The named cases include the original nominal shapes for DynMetadata,
four VaList declarations and the owned Box operation. The declaration
checks do not claim execution of declarations that this test does not
call. Actual source roles, layouts, ABI and transported effects stay
separate checks.
