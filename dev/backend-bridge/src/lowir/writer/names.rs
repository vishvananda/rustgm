//! `LowIR` reference tokens and exact linker spellings are separate namespaces.
use super::super::{
    data::Target,
    program::{Name, Program},
};
use crate::support::hash::HashMap;
use std::{
    io::{self, Write},
    ops::Deref,
};

pub(super) struct Names<'a> {
    program: &'a Program,
    tokens: HashMap<Target, String>,
}

#[cfg(test)]
#[path = "../../../../tests/invariants/lowir_object_names.rs"]
mod tests;

impl<'a> Names<'a> {
    pub(super) fn new(program: &'a Program) -> io::Result<Self> {
        let mut tokens = HashMap::default();
        for (native, &name) in &program.names {
            if native.is_empty() || native.as_bytes().contains(&0) {
                return Err(io::Error::other("invalid exact LowIR object name"));
            }
            // The pinned lexer accepts UTF-8 after the sigil as well as
            // these ASCII bytes. Other names need object metadata.
            if native.bytes().all(token_byte) {
                continue;
            }
            let (target, kind, index) = match name {
                Name::Function(id) => (Target::Function(id), 'f', id.0),
                Name::Global(id) => (Target::Global(id), 'g', id.0),
            };
            // The kind and index make these candidate families disjoint.
            // Test against the complete name table, including late definitions.
            let token = (0..=program.names.len())
                .map(|alternate| format!("rg.object.{kind}.{index}.{alternate}"))
                .find(|token| !program.names.contains_key(token))
                .ok_or_else(|| io::Error::other("LowIR wire symbol name space exhausted"))?;
            tokens.insert(target, token);
        }
        Ok(Self { program, tokens })
    }

    pub(super) fn target(&self, target: Target) -> io::Result<&str> {
        if let Some(token) = self.tokens.get(&target) {
            return Ok(token);
        }
        self.program.data_target(target).map_err(io::Error::other)
    }

    pub(super) fn object(&self, target: Target, out: &mut impl Write) -> io::Result<()> {
        if self.tokens.contains_key(&target) {
            let spelling = self.program.data_target(target).map_err(io::Error::other)?;
            write!(out, " [object=")?;
            super::quoted(spelling, out)?;
            write!(out, "]")?;
        }
        Ok(())
    }
}

impl Deref for Names<'_> {
    type Target = Program;

    fn deref(&self) -> &Self::Target {
        self.program
    }
}

const fn token_byte(byte: u8) -> bool {
    !byte.is_ascii() || byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$')
}
