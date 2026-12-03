//! Expansion consumes syntax facts and never reparses rendered text.
pub mod ancestry;
pub mod builtin;
pub mod config;
pub mod configured;
pub mod crate_syntax;
mod link_conditions;
pub mod macros;
pub mod marks;
pub mod procedural;
pub mod registry;
pub mod render;
pub mod stream;
pub mod stringify;
pub mod textual;
