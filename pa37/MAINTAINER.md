# PA37 maintainer notes

The [student handout](README.md) defines the active grading contract. See
the [full self-hosting plan](../docs/full-self-hosting-plan.md) for the
later requirements that belong to PA45.

## Strict self-hosting

Use the pinned Rust 1.98.0 seed and the original Linux x86-64 panic-abort
source graph. Run both self-hosted stages at CPPGM `-O3`. Stage 0 builds
stage 1. Stage 1 must pass the existing PA1–PA24 ladder and itself build
stage 2. Both builds must be strict and report no bring-up records or
unproven obligations. Match each independently produced native object and
linked compiler byte for byte. No text serialization is required by the
PA37 fixed-point comparison.

The preferred student driver passes the checked module to the CPPGM
library using its C API, then hands off the object and native link plan.
The reference driver still uses the text compatibility path in PA37.
Both use the same frozen link inputs. RustGM compiles all Rust sources
in the graded graph. CPPGM supplies only the native backend and the host
linker supplies the usual C runtime. Once built, the rustc seed is the
only compiler in the chain built by rustc.

## Running and diagnosing the gate

Run `make inception` or `make -C pa37 test`. For a maintainer qualification
using a packaged seed, pass `RUSTGM_STAGE0=/absolute/path/to/rustgm` and use
the storage wrapper. Stage artifacts and receipts live under
`obj/pa37`. `scripts/pa37_self_host.py` freezes the source inventory,
configuration, tool identities, transport and optimization level.
[configuration.json](configuration.json) adds the compiler's own crates to
the original std and recorded build-script configuration. Reuse the same
frozen graph and actual linked stage 1 compiler for stage 2.

Use `stage1`, `stage2`, `compare` and `negative-controls` for focused
diagnosis. The native comparison rejects a changed executable and the strict
gate rejects a nonzero bring-up record. Text LowIR is useful for diagnosis
with the compatibility path, and `--count-lowir` isolates checked lowering
without writing the full text. Keep earlier text-oracle tests intact.
Run the [repository's qualification checks](../TESTING_AND_REFERENCES.md)
for release. Retain stage receipts and build time and memory observations
under `obj/` and use disk-backed scratch.
