# RustGM student export

The complete export includes PA1–PA46. Maintainer and student assignment
numbers match. The [course order](../student/README.md#course-order)
explains which language features precede the original library builds.
PA37 ends the initial self-hosting track. PA38–PA45 add host tools,
procedural macros, unwinding, edition and target support, async and full
self-hosting. PA46 adds the [Cargo suite](../pa46/README.md).

Export the complete student repository from a committed revision.

```sh
python3 scripts/export_assignments.py --revision HEAD --through pa46 obj/student-preview
make -C obj/student-preview
make -C obj/student-preview setup-backend backend-example setup-rust-src
make -C obj/student-preview/pa1 test RUSTGM_TEST_APP=/absolute/path/to/rustgm
make -C obj/student-preview/pa46 test RUSTGM_TEST_APP=/absolute/path/to/rustgm
make -C obj/student-preview/pa46 test-regressions RUSTGM_TEST_APP=/absolute/path/to/rustgm
```

Use `--through paN` for a shorter prefix. The `--self-hosting` option
selects PA1–PA37 and requires a grading suite for each assignment. A
release export has an empty `handouts_only` list in `export.json`.
For PA46 the export includes both the Cargo manifests and the hosted
regressions in their earlier owning assignments.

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
