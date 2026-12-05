# PA40 fixture ownership

The draft [`unwind` unit](units/unwind.json) covers panic-profile selection,
scoped `ffi_unwind_calls` diagnostics and native foreign unwinding.
The host observer checks cleanup order, a non-unwinding boundary,
termination on a second exception and a call that unwinds before returning
a value. Run it against a prebuilt compiler with
`scripts/check_pa40_unwind.py --app PATH` through the storage wrapper.
The whole assignment is pending.

Required families: cleanup after panic; double panic; C-unwind; abort boundaries.

Follow the [owning brief](../README.md) and
[library bootstrap plan](../../docs/library-bootstrap-roadmap.md).
Declare independent outcomes before creating text references. Register every
input in a nonempty `manifest.json` when the stage is ready for activation;
no undiscovered fixtures or empty-suite success. Preserve upstream checksums,
configuration/build provenance and linked native output evidence.
