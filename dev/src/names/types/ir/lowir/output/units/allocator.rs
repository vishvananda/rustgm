use super::{ExternalKind, Symbols};
use std::io::{self, Write};

impl Symbols {
    pub(super) fn write_default_allocator(
        &mut self,
        out: &mut impl Write,
        weak: bool,
    ) -> io::Result<()> {
        const MARKER: &str = "@__rust_no_alloc_shim_is_unstable_v2";

        if !self
            .entries
            .get("@__rdl_alloc")
            .is_some_and(|symbol| symbol.defined)
        {
            return Ok(());
        }
        let binding = if weak {
            " [binding=weak, replaceable=yes]"
        } else {
            ""
        };
        for (operation, params, result, align, args) in [
            ("alloc", "%p0 : i64, %p1 : ptr", "ptr", 1, "%p0, %alignment"),
            (
                "alloc_zeroed",
                "%p0 : i64, %p1 : ptr",
                "ptr",
                1,
                "%p0, %alignment",
            ),
            (
                "dealloc",
                "%p0 : ptr, %p1 : i64, %p2 : ptr",
                "void",
                2,
                "%p0, %p1, %alignment",
            ),
            (
                "realloc",
                "%p0 : ptr, %p1 : i64, %p2 : ptr, %p3 : i64",
                "ptr",
                2,
                "%p0, %p1, %alignment, %p3",
            ),
        ] {
            let hook = format!("@__rust_{operation}");
            let fallback = format!("@__rdl_{operation}");
            let Some(symbol) = self.entries.get(&hook).filter(|symbol| !symbol.defined) else {
                continue;
            };
            let Some(default) = self.entries.get(&fallback).filter(|symbol| symbol.defined) else {
                continue;
            };
            let signature = format!("({params}) -> {result}");
            let default_params =
                params.replace(&format!("%p{align} : ptr"), &format!("%p{align} : i64"));
            if symbol.kind != ExternalKind::Function
                || default.kind != ExternalKind::Function
                || symbol.signature != signature
                || default.signature != format!("({default_params}) -> {result}")
            {
                return Err(io::Error::other(format!(
                    "incompatible Rust allocator signature for {hook}"
                )));
            }
            // The Rust ABI passes Alignment indirectly. The std defaults
            // take its underlying alignment as a word.
            writeln!(
                out,
                "function {hook}{signature}{binding} {{\n  block ^entry:"
            )?;
            writeln!(out, "    %alignment = load i64 %p{align}")?;
            if result == "void" {
                writeln!(out, "    call void {fallback}({args})\n    return void\n}}")?;
            } else {
                writeln!(
                    out,
                    "    %result = call ptr {fallback}({args})\n    return ptr %result\n}}"
                )?;
            }
            self.entries
                .get_mut(&hook)
                .ok_or(crate::source::Missing("allocator hook"))?
                .defined = true;
        }

        if let Some(symbol) = self
            .entries
            .get_mut(MARKER)
            .filter(|symbol| !symbol.defined)
        {
            if symbol.kind != ExternalKind::Function || symbol.signature != "() -> void" {
                return Err(io::Error::other(
                    "incompatible Rust allocator marker signature",
                ));
            }
            writeln!(
                out,
                "function {MARKER}() -> void{binding} {{\n  block ^entry:\n    return void\n}}"
            )?;
            symbol.defined = true;
        }
        Ok(())
    }
}
