//! `RustGM` frontend. Object emission is supplied by the caller.
#![forbid(unsafe_code)]
pub mod backend;
#[path = "../bin/driver/mod.rs"]
mod driver;
mod procedural;
pub use driver::run;

mod arena_index;
mod assembly;
mod ast_output;
mod attribute;
mod cfg;
mod edition;
mod fasthash;
mod identifier;
mod interner;
mod lexer;
mod literal;
mod literal_output;
mod macros;
pub use names::{Analysis, WarningCode, analyze};
mod names;
mod numeric;
mod on_demand;
mod operator;
mod parser;
mod source;
mod syntax;
mod token_output;
mod token_tree;
mod tree_output;

#[cfg(test)]
#[path = "../tests/invariants/analysis.rs"]
mod analysis_tests;
