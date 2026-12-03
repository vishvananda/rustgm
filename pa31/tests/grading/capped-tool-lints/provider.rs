//! A capped dependency names every lint tool rustc knows: its own `rustc`, `rustdoc`, `clippy`.
#![allow(rustc::internal)]
#![allow(rustdoc::broken_intra_doc_links)]
#![allow(clippy::all)]
#[allow(rustc::potential_query_instability, clippy::pedantic)]
pub fn twice(n: u32) -> u32 { n * 2 }
#[warn(rustdoc::missing_crate_level_docs)]
pub mod nested { pub fn one() -> u32 { 1 } }
