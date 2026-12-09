# PA26 source operator and iteration hooks

Operators, coercions, and iterator calls retain the source declarations
selected by ordinary typing. The hosted programs check real Deref and
DerefMut bodies, array and slice indexing, range endpoints, heterogeneous
residuals, and ownership transfer through collection and adapter chains.
The early exit and cleanup observations distinguish staged builtin
operations from the result of an actual source call.

The reference cases also check primitive floating constants, literal slice
windows, and nested record equality. Closed source-free derived records
retain field order and short-circuit at the first mismatch. That bootstrap
path does not stand in for actual source-backed equality or iteration.

- [Retained course contract](../pa26/tests/units/hook-closure.json)
- [Actual source operators](../pa26/tests/hosted-operator-hooks.json)
- [Range and owned collection matrix](../pa26/tests/hosted-borrowed-range-matrix.json)
- [Original collection adapters](../pa26/tests/hosted-source-adapters.json)
- [Heterogeneous residuals](../pa26/tests/hosted-heterogeneous-residual.json)
