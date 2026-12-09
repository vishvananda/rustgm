# RustGM student export

The initial release for `rustgm-assignments` includes PA1–PA37, ending
with self-hosting at PA37. PA38–PA45 are the follow-on track (host tools
and procedural macros, unwinding, remaining edition/target/async closure, and
final frontend acceptance with full self-hosting). Maintainer and student PA numbers match directly,
with no renumbering during export. The [course order](../student/README.md#course-order)
explains which parts of crate building and target support precede `core`.

PA38 and PA39, the first follow-on assignments, are active. Their host-tools
suites (`scripts/grade_host_tools.py`) build build scripts, procedural-macro
hosts and, in PA39, original serde_derive with the student's compiler. Export
them with `--through pa39`; they need `make setup-rust-src`, which also
extracts proc-macro2, quote, unicode-ident, syn, serde_core, serde and
serde_derive.

All 37 assignments on the self-hosting track (PA1–PA37) now have active
grading suites: PA1–PA31 and PA34 use text/native oracle manifests (with PA34
also running its host `build.rs` driver suite), PA32/PA33/PA35/PA36 run real
upstream library and crate consumer suites via `scripts/grade_consumers.py`,
and PA37 runs the reproducible self-hosting gate (`stage0` → `stage1` →
PA1–PA24 ladder → `stage2` → byte-for-byte native compare at `-O3` and
negative controls) via `scripts/pa37_self_host.py`. Exported student builds
prefer the CPPGM library and can use the LowIR text adapter explicitly.

Export the complete PA1–PA37 student repository from a committed revision:

```sh
python3 scripts/export_assignments.py --self-hosting obj/rustgm-assignments
```

`--self-hosting` (equivalent to `--through pa37`) requires every assignment on
the track to have a grading suite and produces `"handouts_only": []` in
`export.json`. `--include-pending-handouts` remains available only for
previewing planned stages beyond PA39 (PA40–PA45). Choose `--through paN` to
export a prefix.

```sh
python3 scripts/export_assignments.py --revision HEAD --self-hosting obj/student-preview
make -C obj/student-preview
make -C obj/student-preview setup-backend backend-example
make -C obj/student-preview setup-rust-src
make -C obj/student-preview/pa1 test RUSTGM_TEST_APP=/absolute/path/to/rustgm
```

The exporter reads the selected commit through Git and creates a new directory.
It includes the handouts and manifest-declared fixtures, supporting files and
text oracles, with original bytes, source symlinks and upstream attribution.
It includes a Rust starter, the course test runner and the optional C LowIR
example. The backend lock and distribution manifest come from the same commit
as the fixtures. The shared installer verifies those files' pinned package and
members. The compiler implementation, test ownership notes, unpublished
fixtures, build outputs, and local backend configuration stay in the
maintainer repo.
`export.json` records the source commit, backend lock digest and case counts.

Follow CPPGM's two-part release process for `rustgm-assignments`. Qualify the
chosen maintainer revision with the assignment release checks and run the
exported suites against the same immutable reference executable. Use the
export's backend installer and run its library example as part of that check.
Review links and commands from a fresh export. Every assignment's
`README.md` is its student handout. `MAINTAINER.md` and fixture ownership notes
stay in this repository. See the [handout review tracker](student-handout-review.md).

The [Export Assignments workflow](../.github/workflows/export-assignments.yml)
runs after the source repository's successful main push checks. It can also
run manually from main. Pull requests qualify the export and local archive
without publication credentials. The release also runs PA37 against the
maintainer sources using the packaged executable as stage zero.

The workflow uploads the qualified Linux x86-64 reference executable to the
`reference-binaries` release. The student tree's `reference.lock.json` pins
the URL, both SHA-256 digests, source revision, build target and profile,
CPPGM commit and backend lock digest. The release job tests the public download
before pushing the student tree. Configure `ASSIGNMENTS_REPO_SSH_KEY` in the
RustGM Actions secrets with a write deploy key scoped to `rustgm-assignments`.
Students install the locked compiler with `make setup-reference`.
