# Wider vector register classes and actual payload widths

The outcome manifest declares the AVX2-host runtime and AVX-512 object-only
contracts before execution. The three original 256-bit non-temporal stores run
with every byte checked, source preservation and surrounding sentinels. Authored
256-bit copy/load and 128-bit payloads in YMM registers have the same guards.
The complete original eight streaming functions are inserted verbatim from the
three pinned files under `../../upstream/rust`; see `third_party/sources.json`
and `shared/RUST-NOTICE` for source identity and licensing.

A payload keeps its actual 128-, 256- or 512-bit storage width independently of
its YMM/ZMM register view. Narrow operands never acquire wider snapshot reads.
The AVX-512 client is independently object-qualified and lowered to an actual
backend object, including 128/256-bit payloads in ZMM views. This host lacks
AVX-512, so its expected-success runtime remains pending with a C observer.

The original 256-bit non-temporal load runs on AVX2 and requires a YMM
`vmovntdqa` in the emitted object. The 512-bit load qualifies through object
generation with a ZMM `vmovntdqa`. Its runtime observer requires AVX-512F.
Version 13 retains the YMM-class fence. A wrong-type client must reject for
its argument type.

`forged_client.rs` is an honest compile-only control under a stronger caller.
The in-process forgery changes the defining body's YMM operands to ZMM while
keeping its AVX-only header. Fresh import must reject that requirement even
though the caller declares AVX-512.

The mask client retains the original masked scalar load and imports a
16-bit allocated mask output, a fixed 64-bit mask copy, and discarded
allocated and `k0` writes. Its object checks the authored mask instructions.
The transport checks reject values bound to `k0`, out-of-bank mask
numbers, conflicting fixed aliases, and 64-bit operands whose defining
function lacks AVX-512BW.
