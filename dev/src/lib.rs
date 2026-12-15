//! RustGM frontend. Object emission is supplied by the caller.
#![forbid(unsafe_code)]
pub mod backend;
#[path = "../bin/driver/mod.rs"]
mod driver;
use driver::procedural;
pub use driver::run;

mod arena_index;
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
mod names;
mod parser;
mod source;
mod syntax;
mod token_output;
mod token_tree;
mod tree_output;
