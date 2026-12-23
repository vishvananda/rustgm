# PA37 fixture ownership

PA37 owns the core, alloc and Unicode groups. All three are required.
[suite.json](suite.json) is run by `scripts/grade_consumers.py pa37` (or
`make -C pa37 test`): it runs twelve consumers across three independently
recompiled groups. The [core](core-crates-consumer-outcomes.json) and
[alloc](alloc-crates-consumer-outcomes.json) graphs exercise RustGM-built
scripts. The four consumers in
`spec/unicode-consumers/` run over unmodified pinned Rust 1.98.0 stdlib and
RustGM's locked upstream crates (`unicode-ident 1.0.24`, `tinyvec_macros 0.1.1`,
`tinyvec 1.10.0`, `unicode-normalization 0.1.25`) in strict zero-bringup mode.
The grader compares each binary (3 repeats) against pinned `rustc 1.98.0` `.stdout`
oracles declared in `unicode-consumer-outcomes.json`, and checks byte-identical
recompilation of `xid`. See
[original Unicode release](../../docs/pa35-unicode-crates-release.md).

Regenerate or compare the independent `rustc` stdout oracles with
`scripts/consumer_oracle.py m4` (see the
[runtime tracker](../../docs/self-hosting-runtime.md)).
