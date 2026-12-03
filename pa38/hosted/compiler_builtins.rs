//! RustGM's stand-in for `compiler_builtins`, as rustc supplies its own.
//!
//! The std graph names this crate. The host's libgcc links the symbols that
//! the original crate would define.
#![feature(no_core, compiler_builtins)]
#![no_core]
#![compiler_builtins]
