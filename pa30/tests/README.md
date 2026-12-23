# PA30 fixture ownership

The released `c-abi` component publishes `units/c-abi.json` and the reference
sidecars of its 143 cases; see the
[release record](../../docs/pa30-c-abi-release.md) for its deferred list. Every
other family here is unpublished.

[Compact returns](hosted-compact-relay.json) exercise three-byte arrays
and both variants of a nine-byte result. Check the calls before
optimization and run the mutation case at both optimization levels.

The [hosted aggregate test](hosted-aggregate-slots.json) exercises
a one-word C return and two successive by-value calls with a nested
array. Check the named fields after a reference mutates one copy.
The installed compiler runs this case at levels 0 and 3. A slot used
only by a return can otherwise disappear during optimization.
The `advance` call mixes an integer pair, an array of floats and a
wide reference. Check the interior pointer, length, contents and score
of the aggregate result. Inspect the exported signature too, since
a caller and callee with the same wrong convention can agree at runtime.

The [weak callback test](hosted-weak-callback.json) calls the C library's
`abs` through a weak import and checks a missing callback in the same
program. Run both installed optimization levels to exercise symbol folding.

A program that imports C symbols names its host providers in
`native.providers`. The native check compiles each one with
`cc -std=c11 -O0 -c` and links the same objects into the rustc executable and
into the candidate's, whose LowIR is emitted as an object for that link. The
text check does not use them.

PA30 is closed at its finite contract: `manifest.json` is exactly the union of
the released unit manifests, written by
`python3 scripts/finite_contracts.py compose pa30` and never by hand. It has no
reference receipt of its own; the released units own every sidecar.

Required families: repr(C); aggregate ABI; callbacks; exported globals; C interoperability.

Put required regressions here, in the earliest assignment owning all their
features. Register every input in `manifest.json`; no undiscovered fixtures.
