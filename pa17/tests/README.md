# PA17 fixture ownership

The [eight-arm match](spec/field-moves/scaling-arms-8.rs) and
[partially initialized array](spec/counters/conditional-array-gaps.rs)
exercise immediately overwritten flag clears around local stores.
Check the transfer itself and the destructor counts on both exits.

Every source is registered in `manifest.json` with declared frontend, rustc and,
for accepted programs, native outcomes. These are original RustGM tests;
`maintainer_origin` records promoted vectors. No upstream reference text is used.

- `identity/` and `headers/`: language-trait resolution, destructor receivers,
  lifetime bounds, Copy conflicts, aliases and invalid implementations.
- `field-moves/`, `loans/`, `replacement-loans/` and `temporaries/`: ownership,
  destructor-induced liveness and storage/temporary validity, including unused
  bodies that still require proof.
  [Conditional owners](spec/loans/conditional-owner/taken.rs) check
  both paths through a move and count destructor effects. Reject a write
  in the other branch, after a possible move, or with a new owner still
  waiting for cleanup.
  In `field-moves/shared-cleanups/`, `many-returns` checks the storage bound
  with 96 partially moved rows and 400 returns. `count-drops` takes four
  exits with two different sets of remaining fields, checking one drop per
  field on each path. `moved-offsets` transfers both middle fields to a pair
  and checks the separate drop counts on both exits.
  `variant-plans` moves the same enum field in two arguments and a
  different field in the third, then exercises the other variants.
  Every owned field must drop once.
  `borrowed-variant-plans` borrows an enum through a shared reference before
  matching and moving fields in its arms, and separately replaces an enum
  through a mutable borrow after testing its discriminant, verifying exact
  drop counts in both cases.
  `successive-bodies` checks three unused functions. Two
  move alternating fields of a wide row and need distinct cleanup plans.
  The middle function needs many conditional drops across early returns.
  The [borrowed arrays](spec/temporaries/borrowed-arrays/) compare the
  destructor's effect on a counter after a call and after an explicit
  block. Reject borrowing the temporary past its statement, returning a
  member by reference and assigning to the counter before destruction.

- `counters/`: observable cleanup counts and state assertions in unchanged source.
- `order/`: declared callback order, independently observed by rustc and by a
  test-only native LowIR observer after successful frontend compilation.
- `abort/`: explicitly declared panic-abort behavior.
- `boundaries/`: the general inherent-method capability owned by PA19.
  The type-generic destructor source has moved unchanged to PA18.

The manifest has 228 cases. Of the 149 accepted native programs, 147 must
pass and two must panic. Both compilers must reject the remaining 79 inputs.
The order fixtures use a no-op observer for course checks. The separate
maintainer native suite checks all 33 exact callback sequences. The
shared counter and order fixtures are read directly by maintainer tests.

Only explicit `ref-test` regenerates sidecars. Missing oracles, mismatched
outcomes, signals, timeouts and compiler panics fail; none counts as rejection.
