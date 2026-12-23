# RustGM Programming Assignment 27: Unsafe language

The [student handout](README.md) gives the course instructions.

Status: **closed at its finite contract.** What is graded is the contract under
[Graded contract](#graded-contract). The rest of this brief is buildout guidance
for work that the original contract deferred.
[PA46 records its completion](../pa46/MAINTAINER.md#carried-requirements). Checkpoint notes below
that say the assignment remains planned predate the closure and describe that
deferred work.
Work prerequisites: [ordered dependency units](../docs/assignment-order.md). The common source profile is Rust 1.98.0, initially edition
2024 and Linux x86-64. PA34 adds Rust 2021; PA41 closes the remaining editions.

## Graded contract

PA27 is graded as a finite contract: the published manifest of each released
component, less the fixtures on that component's deferred list. A fixture that
no released manifest claims is not graded, whatever this brief says about it.

| Component | Manifest | Cases | Deferred list |
| --- | --- | --- | --- |
| `unsafe-places` | [unsafe-places.json](tests/units/unsafe-places.json) | 262 | [2 fixtures](../docs/pa27-unsafe-places-release.md#deferred-list) |

From the repository root, `python3 scripts/course.py pa27 --app BIN` runs the whole
contract and `--unit unsafe-places` selects one component. `make test`,
`make test-rustc` and `make test-native` include PA27.

Not released: `raw-validity` is partial.

The draft [raw-validity suite](tests/units/raw-validity.json) covers raw slice
element selection, raw stores, shared and mutable reference formation, and
stored reference cells. It preserves the archive's 13 executable outcomes,
and other positives use object generation only. The complete unsized value
and reference-formation rules remain required.

Transient mutable-typed reborrows of typed local storage retain the raw
pointer's restricted authority. The draft includes three retained Rust-valid
cases, including reading through such a view. The opposing store still
rejects as a write through a shared-derived pointer. Expired and unaligned
storage remain separate requirements.

PA27 is closed at this contract. [tests/manifest.json](tests/manifest.json) is
exactly the union of the released manifests above and runs against their
references; `python3 scripts/finite_contracts.py compose pa27` rewrites it when a
component is released. Closing waives nothing. Each unreleased unit and each
[requirement row](../docs/assignment-requirements.json) a released unit does not
cover is deferred to [PA46](../pa46/MAINTAINER.md#carried-requirements), which cannot
be complete while one of them is unreleased. Everything the self-hosting corpus
needs stays required through PA32–PA37 and PA46.

| Formerly deferred | Status at the initial release |
| --- | --- |
| `raw-validity` | Interior mutation and wide-value validity (partial) |
| `const-memory` (PA25) | Symbolic constant storage and provenance (partial) |
| Row 27.4 | CTFE raw access, references and symbolic permissions |
| Row 27.5 | Byte-backed unions/enums/closures/opaque/string storage |
| Row 27.6 | Interior mutation and runtime validity lints |
| Row 27.7 | Raw slices/ranges and reconstructed wide values |

## Required implementation

For row 27.7, [whole slice reborrows](tests/hosted-slice-reborrow.json)
exercise shared and mutable raw pointers, including a view at the end
of an array. Keep the original wide value together in hosted LowIR.

For row 27.5, [record transfers](tests/hosted-copy-chain.json) cover
private temporaries, byte-aligned pairs, mutation between snapshots and
assignments through overlapping raw pointers. Inspect the hosted LowIR
before optimization.

The SIMD lane-limit consumer belongs to PA42's existing SIMD representation
contract. This assignment supplies ordinary unsafe-language prerequisites;
PA31/40 own annotation authority and PA29 owns imported policy transport. See
the [lane-limit packet](../pa42/tests/spec/simd-lane-limit/README.md). Its early
core source demand does not move target layout into this assignment.

Unsafe operations, raw pointers, unions, packed access and validity.

The [runtime null-argument controls](tests/runtime-null-arguments.json)
check the diagnostic on all twelve source pointer and slice roles, including
both positions of two-pointer calls. The lint follows zero literals, casts,
the original null producers, and immutable initializers. It distinguishes
an alignment-one zero-sized pointee from more strictly aligned pointees and
still rejects a null input to slice constructors at length zero. The
compile-only matrix predicts default deny, allow, warn, expect, forbid and
lint caps independently from unsafe permission. It compares a reduced
source provider with pinned Rust's original library and never runs an
invalid program. Use `scripts/check_pa27_pointer_diagnostics.py` to repeat it.

The [runtime reference-cast controls](tests/runtime-reference-casting.json)
check direct stores and borrows, the actual pointer-write functions, larger
known allocation requirements, and the real `UnsafeCell::raw_get` exception.
They also check lint policy and accepted inputs. Use the same script with
`--manifest pa27/tests/runtime-reference-casting.json`.

The [separately compiled pointer controls](tests/spec/runtime-pointer-diagnostic-transport/outcomes.json)
exercise the same diagnostics after importing the provider, including a renamed
import, an unrelated lookalike, and a malformed diagnostic binding. The
version-seventeen source profile retains checked diagnostic identities without
granting unsafe operation or intrinsic authority. Earlier profiles do not
carry these identities. Run `scripts/check_pa27_pointer_transport.py` with the
prebuilt compiler and pinned Rust to compare these compile-only outcomes.

The [hosted slice cell fixture](tests/hosted-interior-slices.json) writes
through raw slices obtained from the actual shared UnsafeCell in original
std. Both runtime and constant execution update the selected bytes and
words while preserving unselected elements of the backing arrays.

The [hosted trait-object cell fixture](tests/hosted-dynamic-cell.json)
coerces the original UnsafeCell to a trait-object view. Both executions
write through its actual get operation to the same backing scalar or
record. The selected vtable, concrete type and storage layout must agree.
This does not make a separately shared frozen field writable.

The [immutable static fixture](tests/hosted-raw-static-cycles.json) forms
typed shared references through raw pointers to whole objects and exact
fields of structs, arrays and tuples. Self and mutual cycles retain address
identity. A contents read still needs a finished initializer, and paths
through an active enum or union variant need a separate validity proof.

The [static address fixture](tests/hosted-raw-static-addresses.json) checks
raw shared reborrows of a mutable static field and an ordinary foreign
static. Both retain the actual native address. Neither grants constant
execution access to that static's contents.

Track unsafe permission lexically in the typed body checker. An `unsafe` block
permits its descendant expressions and closures; a nested item starts its own
context. An unsafe function requires unsafe permission at every call site,
including calls through a function pointer and selected methods. Its body follows
the pinned `unsafe_op_in_unsafe_fn` policy. Unsafe permission does not bypass
ordinary typing, initialization, ownership, packed-reference alignment or constant
evaluation rules.

Interpret retained `allow`, `warn`, `deny` and `forbid` attributes for
`unsafe_op_in_unsafe_fn` and `static_mut_refs`. Their lexical inheritance crosses
closure and nested item boundaries independently of unsafe permission. An
explicit unsafe block satisfies a denied unsafe-operation lint. Descendant
`allow` or `warn` cannot weaken `forbid`; `deny` retains its prohibition. Keep
the ordinary no-policy path free of allocated per-node policy tables.
Emit default and explicit Warn diagnostics through the shared bounded warning
sink, using original source/expansion identities. Preserve distinct uses and
warnings before later errors; repeated checking must not duplicate a warning.
Allow remains silent. The [warning checkpoint](../docs/unsafe-policy-warning-gap.md)
records focused implementation evidence; component publication remains pending.

Keep raw pointer dereferences distinct from reference dereferences in the typed
place representation. Raw accesses have no reference lifetime or inherited loan
promise. Evaluate and check the pointer storage before selecting its referent;
reject writes through `*const T` and moves of non-`Copy` referents. Forming a raw
address does not itself create a reference or its alignment promise. The direct
`&raw const *pointer` cancellation does not read its referent, while accessing a
field through the pointer still requires unsafe permission.

The [loop result packet](tests/spec/loop-results/README.md) checks reconstructed
references across repeated pointer-producing calls, actual writes and tied-loan
opponents. The safe callback minimum belongs to PA16. The ordinary unbounded
manual Copy-wrapper contract remains an explicit required positive; source-role
Copy declarations and its corresponding loop are qualified in PA31.

Mutable static storage requires unsafe permission for reads and writes. Keep its
declaration mutability separate from the permission to form a reference: the
edition-2024 `static_mut_refs` lint denies explicit and implicit references by
default. A direct raw address does not create such a reference. Retain the types
of static places actually used by each body so assignment cleanup can run an old
value's destructor before replacing it. Constant evaluation has its own mutable
static access restrictions, including inside an unsafe block.

Union fields share storage and therefore overlap during borrow checking. Exactly
one field initializes a union; reading or borrowing a union field requires unsafe
permission, while assigning a field does not. Enforce the pinned allowed-field
contract and represent union layout directly, without a discriminant or a fake
struct sequence. Validate demanded constant results using symbolic allocations,
initialization, alignment and scalar validity; never obtain host addresses or
execute input-language unsafe operations in the compiler implementation.

The current runtime union checkpoint places every field at byte offset zero and
initializes only the selected field's storage. Different fields overlap for
loans; subfields within the same selected field retain ordinary disjointness.
Moving a non-`Copy` field consumes the containing union. Field eligibility uses
the canonical `ManuallyDrop` identity, and implicit field cleanup is suppressed
while an explicit union destructor still runs.

Constant unions whose concrete fields are all primitive scalars use immutable
byte images with an independent initialized-byte mask. They have no active
member. A selected field read checks its byte range, initialization and scalar
validity, including bool and char representations. A field store replaces only
its bytes and preserves the remaining initialization facts. Copies retain an
immutable snapshot. Closed generic scalar families use the same rules.

The original demanded and unused invalid-boolean and uninitialized-byte inputs
remain unchanged and now reject for their respective validity failures. An
unread alternative field need not contain a valid representation. Native output
may choose zero for unspecified padding without marking those bytes initialized
for constant evaluation. The constants view prints explicit bytes and mask bits.

Pointer, reference, function and aggregate field families remain explicit
constant-execution boundaries. Scalar union-field raw addresses retain canonical
field ordinals over the same parent Image. Different field pointers alias its
current bytes, with initialization and scalar validity checked on every read.
Field stores publish a new parent Image while copied union values retain their
prior snapshots. Static field-pointer relocations retain byte offset zero. This first
image profile contains no pointer bits or relocations. Images are limited to
64 KiB each and a bounded 64 MiB arena; operations also consume the existing
execution work budget. These controls do not activate the assignment or create
generated text references. General provenance reinterpretation and the remaining
packed/pattern validity controls still require qualification before release.

Final constant storage follows logical aggregate reachability. A zero-length
repeat stores no fill value, so a raw pointer computed for its operand does not
escape through that array. The operand still executes and retains every const
eligibility and validity check. Nonzero repeats retain their dangling-pointer
checks, and discarded transient raw pointers do not become stored results.

Typed raw constant reads use symbolic allocation origins and existing initialized
cells. They check storage lifetime, requested type, bounds and physical alignment
from retained layout facts. Direct raw-address cancellation does not read its
referent. Exact-type raw stores to live local storage also check per-pointer write
permission before changing a cell. Shared borrows and promotions restrict that
pointer value; copies, calls, casts and field projections retain the restriction,
while raw constness alone does not introduce sharing. A separate shared reborrow
does not poison an earlier writable raw pointer. Writes retain the actual raw
access alignment anchor, so packed-base field assignment differs from assignment
through a separately formed unaligned field pointer. Static stores remain
forbidden independently of pointer mutability. No old value is read merely to
store a replacement; source initialization rules remain separate.

Exact-type shared references reconstructed through raw pointers validate live,
fully initialized ordinary symbolic storage and the actual leaf alignment.
They monotonically restrict that pointer's write authority without changing an
earlier writable alias. Packed raw-base by-value reads and source packed-reference
rules remain separate. Existing final reference escape checks still apply.
Physical direct-reference cells may differ only in their outer lifetime identity
when raw storage is checked: outer mutability and the exact referent type must
still match. This does not relax source lifetime proofs or recursively inspect
unused inner references. Different inner lifetime structure remains unsupported;
actual dereferences retain lifetime, initialization and per-pointer checks.
Mutable references through raw pointers additionally require existing writable
pointer authority and ordinary nonstatic storage. Success retains the identical
pointer; a cast to `*mut` cannot upgrade a shared-derived value. Copies, products,
function calls and a separate shared reborrow preserve an original writable alias.
This initial profile checks initialized storage even for unused references. Pinned
Rust accepts some unused null/expired/unaligned mutable borrows and read-only uses
of shared-derived mutable borrows; those forms remain explicit unsupported cases,
not qualified language rejections. The [numeric ZST fixture](tests/hosted-numeric-empty-reborrow.json)
checks an aligned nonnull raw reborrow without giving it allocation provenance.
The [alignment opponent](tests/hosted-numeric-empty-misaligned.json) still
rejects. The [cyclic static fixture](tests/hosted-raw-static-cycles.json)
also forms shared slices of declared arrays in self- and peer-referential
statics. It checks the original element type, alignment, range, and native
address without reading the initializer while it is active. It also checks
signed aliases and byte views backed wholly by a declared numeric field.
The [content-dependent controls](tests/hosted-cyclic-content.json) also keep
self and peer addresses when a scalar view must check validity against the
initializer's completed bytes. The owning initializer checks the active
payload and initialized bits before publishing dependent values. Opposing
typed loads reject invalid booleans, invalid characters, and uninitialized
inactive payloads. The [byte-range controls](tests/hosted-raw-byte-ranges.json)
check a retyped static slice, a mutable slice of local storage, and numeric
zero-byte slices. Alignment, backing extent, and symbolic relocation checks
are independent of slice metadata. Whole unsized values and additional
raw-range storage families remain separate requirements.

Raw-derived references into scalar union Images retain the canonical typed
field projection. Reads and stores through them use the same current Image bytes
as other field pointers, with no active-member tracking or product-field cells.
Selected reads still check initialized masks and bool/char validity. Mutable
reconstruction retains its writable, initialized nonstatic profile; write-only
repair of uninitialized or invalid selected bytes remains unsupported. Direct
source `&u.field`/`&mut u.field` uses the same canonical projection and checked
reference rules. The typed UnionField capability does not synthesize a raw access
or grant unsafe permission; an existing raw-base anchor remains intact. Source
packed alignment and initialization/ownership checks stay independent. Pointer-
bearing and zero-sized/aggregate union families remain explicit boundaries.

Typed byte-addressed raw reads, stores and logical field/index offsets reuse the
original scalar/aggregate backing and symbolic fragments. Actual selected bounds,
initialization, raw alignment anchors, lifetime and incoming write permission
remain independent checks. A reconstructed reference also validates its complete
selected type and leaf alignment; an already normalized view retains its exact
pointer identity. These controls are reviewed in `docs/pa27-byte-access-review.md`.
Canonical const/mut `.add` now preserves checked offset identity and access restrictions.
Initialized whole `[u8; N]` snapshots retain symbolic fragments through copies and
const calls, without manufacturing numeric pointer bytes. Final byte-array
publication rejects all provenance; typed scalar and reference demands still
validate selected bytes. Owned U8 array-rest/range values preserve selected
fragments and original word coordinates. Range stores commit one selected
backing update. General raw/unsized ranges, numeric pointer reconstruction and
unsupported backing families remain required work. Shared-
derived interior-mutable writes remain unsupported. Unsafe permission grants none
of these missing constant capabilities. Foreign and mutable static contents remain
forbidden in this development profile.

Raw slice indexing selects an exact sized element from original array/rest
storage. Logical metadata bounds and the selected physical backing bounds remain
separate; oversized raw metadata does not grant access beyond that backing.
Reads, stores and reconstructed references retain their ordinary liveness,
initialization, alignment, static and per-pointer authority checks. Raw length
observes metadata only. Exact wildcard patterns do not select unused elements;
bindings, literals and other refutable children retain their accesses. These
controls do not implement whole unsized raw values or general range reconstruction.

Packed by-value copies, primitive compound assignment and raw address formation
remain distinct from creating a field reference. The qualified let-reference
and match-reference controls reject in the executable pipeline. Earlier type
inspection retains their alignment obligations under PA9's phase boundary.

Closure capture precision stops before a packed field access, at the union,
or before a raw-pointer dereference. Full typed leaf paths remain available for
ordinary access checking. Raw pointee writes capture the pointer prefix as a
read and can use an immutable `Fn` closure; separate pointer-slot writes retain
their mutable capture and `FnMut` requirement. Move captures preserve that
separation. Nested formation checks the same raw/reference and union/ordinary
field capabilities, including exact nominal field ownership. Capture truncation
grants no unsafe, alignment or constant-evaluation permission.

The isolated draft capture receipt preserves its original reference-output
boundaries. A separate integration receipt qualifies the unchanged packed and
union reference-output controls after the closure lifetime proof: both succeed,
while an unaligned returned reference rejects for packed alignment. Original
hypothesis disagreements for union Copy reads and direct raw field addresses
remain explicit. These checkpoints do not complete the assignment.

The maintainer implements this responsibility in `dev/src/` and introduces its
typed interface before generating text views. Consult `spec.md`, the pinned
Rust Reference, and the existing CPPGM implementation for efficient algorithms.
Do not introduce rendered text as transport between compiler phases.

## Tool surface

Extend `dev/rustgm --emit-lowir -o OUTPUT SOURCE`. Earlier stage views remain
available. Freeze the exact text vocabulary, deterministic ordering, error
contract and example outputs before declaring this assignment active.

## Tests to develop with the reference

required unsafe contexts; alignment; raw borrows; union reads.

Add spec fixtures, positive/negative controls and cross-feature regressions in
the earliest owning assignment. Use the course reference for text oracles and
pinned rustc for independent language checks. From PA11, execute emitted LowIR
with the configured CPPGM backend. Do not require new future-stage behavior
implicitly. An empty suite or a not-implemented result cannot pass.

## Completion and review

Publish the semantic and lowering boundary, tests/manifest.json and reference
sidecars together. Run all active earlier suites, lint, file/architecture audits,
and affected scaling measurements. Record independent checks before setting
status active in `assignments.json` and adding the stage to the root report.
Student export is a later operation: this repository owns the full solution.


Explicit `repr(u8)` and `repr(i8)` fieldless enums can use constant byte backing.
Sparse and signed tag bytes select exact declaration variants; invalid tags and
uninitialized typed reads reject. Raw copies preserve those bytes without
interpreting them, so a destination may be repaired before a typed read. Ordinary
enum values retain their existing product/variant identity, and padding remains
independently uninitialized. The draft `tests/enum-byte-outcomes.json` and
`docs/pa27-enum-bytes.md` record this bounded profile; payload, default-layout and
wider-tag enum storage remain required work.


The wider-tag followup supports explicit fieldless integer representations
through u128/i128 and usize/isize using retained tag widths and full discriminant
bits. All tag bytes must be initialized and free of numeric-read provenance at
typed demand. The draft `tests/wide-enum-byte-outcomes.json` and
`docs/pa27-wide-enum-bytes.md` record the independently qualified profile.
Payload and default-layout backing remain required.

The explicit integer-tag payload enum development slice reuses retained variant
field offsets and existing recursive byte storage. Typed reads validate only the
selected active payload; inactive bytes/padding retain independent initialization
facts. Canonical field pointers preserve their physical offsets across tag
changes. `tests/payload-enum-byte-outcomes.json` and
`docs/pa27-payload-enum-bytes.md` record the independently qualified profile.
Default-layout/niche enum and other required backing families remain open.

The C enum byte-backing slice admits repr(C) without a written integer tag by
using retained target ABI facts. Existing tag/payload validity, physical field
addresses and raw transport rules remain separate. The draft
`tests/c-enum-byte-outcomes.json` records the original default/tagless
Rust-positive gaps; the tagless followup below supersedes that one boundary.
See `docs/pa27-c-enum-bytes.md`.

The unique no-tag enum byte-backing slice reuses the exact retained sole variant
and physical fields as a product. It preserves ordinary field projections,
initialized-byte masks, symbolic fragments and reference validity; the original
tagless positive is now supported. Multi-variant default/niche layouts remain
required. See `tests/tagless-enum-byte-outcomes.json` and
`docs/pa27-tagless-enum-bytes.md` for the independently declared scope.

Ordinary multi-variant enum constant byte storage now consumes the existing
retained direct tag and selected payload layout. Sparse/signed discriminants map
to canonical variants; current bytes, initialization, provenance and reference
validity remain checked at demand. Ordinary typed fields retain their previous
path when their complete backing family is unsupported. This target layout is
not a claim of universal rustc `repr(Rust)` byte equality. See
`tests/default-tag-enum-outcomes.json` and `docs/pa27-default-tag-enum-bytes.md`;
broader niches and opaque/closure backing remain required work.

Closure capture backing now reuses its exact completed tuple environment and
retained layout. Selected values preserve initialization, reference validity and
incoming pointer restrictions; nested zero-byte capture products remain checked.
Matching bytes never select a callable body: the demanded closure type retains
that identity. See `tests/closure-byte-outcomes.json` and
`docs/pa27-closure-byte-storage.md` for the bounded capture-family contract.

Opaque byte storage now consumes an already checked full-TypeId defining head
and its exact retained layout. The iterative physical codec and readonly product
inspection preserve the original source identity, ownership, permissions and
callable authority. Shared heads reuse one validated family dependency; current
byte validity is never cached with it. `tests/opaque-byte-outcomes.json` records
supported scalar/aggregate/closure/reference cases, validity negatives and an
owned transfer retaining its runtime destructor. Previously unclosed defining
results close from the exact fully proved original body; deferred applications
replay once under their original identity. String words and broader backing families remain
required. See `docs/pa27-opaque-byte-storage.md`.

The [source wrapper checkpoint](../docs/pa31-source-wrappers-checkpoint.md) exercises
scoped MaybeDangling pointer validity alongside null/alignment/scalar, extraction,
mutation provenance and lifetime opponents. Owned interior-mutable storage remains
ordinary ownership work. Context survives byte-read retries and cannot become a
stored-value permission. Actual source MaybeUninit's initialization masks and
unsafe operations, broader pointer domains and imported nominal authority remain
required before whole-library/assignment completion.

The [initializer-storage checkpoint](../docs/pa25-initializer-storage.md) retains
computed temporary backing using existing lexical extension facts, with safe
PA25, unsafe PA27, C ABI PA28 and source-role PA31 reductions. Local/callee expiry
and mutable temporary restrictions remain checked. Qualified native programs do
not replace the required named mutable-static and library metadata surfaces.
Whole-assignment status and the separate const-machine component are unchanged.

## Whole raw reborrows

The [slice-tail control](tests/hosted-raw-product-reference.json) preserves
typed prefix and tail layout in nested products, including a selected empty
range with a nonempty original backing. The [raw vtable control](tests/hosted-raw-object-reference.json)
retains the actual concrete storage and vtable. It separately observes a
constant-created view and an ordinary runtime reborrow and dispatch.

The [nested vtable-tail fixture](tests/hosted-raw-object-product.json) adds
a dynamically aligned tail below two fixed prefixes. Its constant and
runtime reborrows preserve the actual vtable, data layout and dispatch.

The [cyclic reference-word case](tests/hosted-cyclic-transitive.json) checks
actual reference-bearing views of the completed initializer. Publication
waits for the nested target's validity. An [invalid Boolean target](tests/hosted-cyclic-transitive-invalid.json)
is independently compiled but never executed by the pinned Rust oracle.

The [nested dynamic cell](tests/hosted-dynamic-cell-product.json) retains
the write boundary of the original `UnsafeCell`. Its physical extent
comes from the checked backing and actual vtable, including alignment
padding through both dynamically sized products. The hosted tests compare
compile-time and runtime mutation with pinned Rust.
