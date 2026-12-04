//! A course crate derives only its builtin traits; a procedural derive
//! needs the source library's derive expansion. The strict build of a crate
//! over std runs it (`tests/native/probes.rs`).
#[derive(probe::Describe)]
struct Marked;
