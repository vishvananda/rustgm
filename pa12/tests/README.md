# PA12 fixture ownership

The manifest declares 149 cases before reference generation. It covers
59 clean native programs, ten native bounds panics, 18 layout vectors
and 62 source rejections or explicit later-stage boundaries. Each
fixture declares its expected output, status and runtime behavior.

The [macro alignment](spec/layout/macro-alignment/) cases check layout
and field offsets when macros forward `repr` arguments through literal,
expression, and attribute captures. Invalid token shapes, suffixes,
packing, and out-of-range values still fail at the representation check.

`aggregates`, `arrays`, `enums`, `representation`, `bounds`, `packages`, `reject`
and `boundary` exercise `--emit-lowir`. `layout` explicitly selects the declared
supplementary `--emit-layouts` mode. Its metadata contains independently chosen
sizes/alignments/offsets and names rustc can inspect. Unspecified Rust field order
and transparent zero-sized offsets have explicit comparison exceptions.

The fixtures are authored for RustGM; no new upstream text is imported here.
Required partial-move/pattern/lifetime tests belong to PA14/PA13/PA15, respectively.

Nominal lifetime and nested-reference executable boundary cases moved to PA15
and PA16 when those contracts became independently testable.

The generic constructor boundary moved to PA18, where its unchanged source now
has an independently checked accepted LowIR oracle.

The unchanged constant-statements and constant-function boundaries now belong to PA25's draft migrated
fixtures. The maintainer executes those statements and calls; the earlier
rejections are no longer expected compiler outcomes. PA25 remains planned until its full contract
is independently qualified and released.
