use std::collections::BTreeMap;

use super::*;
use crate::names::LibraryIdentity;

mod allocator;

pub(crate) struct UnitWriter<W: Write> {
    out: BufWriter<W>,
    templates: Templates,
    symbols: Symbols,
}

impl<W: Write> UnitWriter<W> {
    pub(crate) fn new(out: W) -> Self {
        Self {
            out: BufWriter::new(out),
            templates: Templates::default(),
            symbols: Symbols::default(),
        }
    }

    pub(crate) fn write(
        &mut self,
        mut program: Program,
        identity: &LibraryIdentity,
    ) -> io::Result<()> {
        self.write_borrowed(&mut program, identity)
    }

    pub(crate) fn write_borrowed(
        &mut self,
        program: &mut Program,
        identity: &LibraryIdentity,
    ) -> io::Result<()> {
        program.linkage.joined = true;
        if program.library_prefix.is_none() {
            program.library_prefix = Some(identity.prefix().into());
        }
        self.templates
            .add(Templates::from(&*program))
            .write(&mut self.out)?;
        program.write_unit(&mut self.out, Some(&mut self.symbols))
    }

    pub(crate) fn finish(self) -> io::Result<()> {
        self.finish_with_allocator(false)
    }

    pub(crate) fn finish_with_allocator(mut self, weak: bool) -> io::Result<()> {
        self.symbols.finish(&mut self.out, weak)?;
        self.out.flush()
    }
}

#[derive(Default)]
pub(super) struct Symbols {
    entries: BTreeMap<String, External>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExternalKind {
    Function,
    Memory,
    Global,
    WeakAddress,
}

impl ExternalKind {
    fn name(self) -> &'static str {
        match self {
            Self::Function | Self::Memory => "function",
            Self::Global | Self::WeakAddress => "global",
        }
    }
}

struct External {
    kind: ExternalKind,
    signature: String,
    defined: bool,
    never: bool,
    may_return: bool,
}

impl External {
    fn compatible(&self, other: &Self) -> bool {
        if self.kind.name() != other.kind.name() {
            return false;
        }
        if self.never == other.never {
            return self.signature == other.signature;
        }
        let (diverging, ordinary) = if self.never {
            (self, other)
        } else {
            (other, self)
        };
        !ordinary.may_return
            && diverging
                .signature
                .split_once(NORETURN)
                .is_some_and(|(before, after)| {
                    ordinary.signature.strip_prefix(before) == Some(after)
                })
    }
}

impl Symbols {
    pub(super) fn finish(mut self, out: &mut impl Write, weak_default: bool) -> io::Result<()> {
        self.write_default_allocator(out, weak_default)?;
        self.write_default_alloc_error(out, weak_default)?;
        self.write_declarations(out)
    }

    pub(super) fn write_declarations(self, out: &mut impl Write) -> io::Result<()> {
        for (name, entry) in self.entries {
            if !entry.defined {
                writeln!(
                    out,
                    "declare {} {}{}{}",
                    entry.kind.name(),
                    name,
                    entry.signature,
                    if entry.kind == ExternalKind::Memory {
                        super::MEMORY_BOUNDARY
                    } else {
                        ""
                    }
                )?;
            }
        }
        Ok(())
    }

    fn write_default_alloc_error(
        &mut self,
        out: &mut impl Write,
        weak_default: bool,
    ) -> io::Result<()> {
        const HANDLER: &str = "@__rust_alloc_error_handler";
        const DEFAULT: &str = "@__rdl_alloc_error_handler";
        const SIGNATURE: &str = "(%p0 : i64, %p1 : i64) -> void [return=noreturn]";
        if let Some(fallback) = self.entries.get(DEFAULT).filter(|symbol| symbol.defined)
            && let Some(handler) = self.entries.get(HANDLER).filter(|symbol| !symbol.defined)
        {
            if fallback.kind != ExternalKind::Function
                || handler.kind != ExternalKind::Function
                || fallback.signature != SIGNATURE
                || handler.signature != SIGNATURE
            {
                return Err(io::Error::other(
                    "incompatible Rust allocation error handler signature",
                ));
            }
            let binding = if weak_default {
                " [binding=weak, replaceable=yes]"
            } else {
                ""
            };
            writeln!(
                out,
                "function {HANDLER}{SIGNATURE}{binding} {{\n  block ^entry:"
            )?;
            writeln!(
                out,
                "    call void {DEFAULT}(%p0, %p1)\n    unreachable\n}}"
            )?;
            self.entries
                .get_mut(HANDLER)
                .ok_or(crate::source::Missing("allocation error handler"))?
                .defined = true;
        }
        Ok(())
    }

    pub(super) fn function(
        &mut self,
        program: &Program,
        procedure: &Procedure,
        body: Option<&Function>,
        naked: bool,
    ) -> io::Result<bool> {
        let symbol = procedure.symbol;
        let exported = match symbol {
            Symbol::Rust(def) => program.native_procedure_name(def).is_some(),
            Symbol::Abort
            | Symbol::UnwindResume
            | Symbol::Memory(_)
            | Symbol::FloatRuntime(_)
            | Symbol::Entry => true,
            _ => false,
        };
        if !exported {
            return Ok(true);
        }
        let ty = &program.signatures[procedure.signature.index()];
        let mut signature = Vec::new();
        // A client may not see enough of a private referent to prove the
        // definition's extent or exclusivity. Compare joined units without
        // those facts. The definition keeps them, and the indirect result
        // convention and its byte count remain part of every signature.
        let facts = if program.linkage.joined {
            ParameterFacts::Omit
        } else {
            ParameterFacts::Include
        };
        program.write_procedure_signature(&mut signature, procedure, facts)?;
        let defined = body.is_some() || naked;
        // A definition with a unit result can satisfy a diverging import
        // when its emitted control flow has no normal return.
        let may_return = defined
            && !ty.never
            && (ty.result != Ty::Void
                || body.is_none_or(|body| {
                    body.blocks
                        .iter()
                        .any(|block| matches!(block.terminator, End::Return(_)))
                }));
        self.merge(
            SymbolName(program, symbol).to_string(),
            External {
                kind: if matches!(symbol, Symbol::Memory(_)) {
                    ExternalKind::Memory
                } else {
                    ExternalKind::Function
                },
                signature: String::from_utf8(signature)
                    .map_err(|_| crate::source::Missing("UTF-8 symbol signature"))?,
                defined,
                never: ty.never,
                may_return,
            },
        )
    }

    pub(super) fn global(
        &mut self,
        program: &Program,
        index: u32,
        object: &ConstantObject,
        imported: bool,
    ) -> io::Result<bool> {
        let mut signature = Vec::new();
        program.write_global_signature(&mut signature, index, object)?;
        self.merge(
            GlobalName(program, index).to_string(),
            External {
                signature: String::from_utf8(signature)
                    .map_err(|_| crate::source::Missing("UTF-8 symbol signature"))?,
                defined: !imported,
                never: false,
                may_return: false,
                kind: if program
                    .weak_globals
                    .as_ref()
                    .is_some_and(|globals| globals.contains(&index))
                {
                    ExternalKind::WeakAddress
                } else {
                    ExternalKind::Global
                },
            },
        )
    }

    fn merge(&mut self, name: String, symbol: External) -> io::Result<bool> {
        use std::collections::btree_map::Entry;
        let defined = symbol.defined;
        match self.entries.entry(name) {
            Entry::Vacant(entry) => {
                entry.insert(symbol);
            }
            Entry::Occupied(mut entry) => {
                if (entry.get().kind == ExternalKind::WeakAddress)
                    != (symbol.kind == ExternalKind::WeakAddress)
                {
                    // An address relocation also works against a definition
                    // or a typed declaration for the same native symbol.
                    if symbol.kind != ExternalKind::WeakAddress {
                        entry.insert(symbol);
                    }
                    return Ok(defined);
                }
                let existing = entry.get();
                if !existing.compatible(&symbol) {
                    return Err(io::Error::other(format!(
                        "incompatible native declarations for {}",
                        entry.key()
                    )));
                }
                if defined && existing.defined {
                    return Err(io::Error::other(format!(
                        "duplicate native definition for {}",
                        entry.key()
                    )));
                }
                let existing = entry.get_mut();
                existing.defined |= defined;
                existing.may_return |= symbol.may_return;
                if symbol.kind == ExternalKind::Memory {
                    existing.kind = symbol.kind;
                }
                if symbol.never && !existing.never {
                    existing.never = true;
                    existing.signature = symbol.signature;
                }
            }
        }
        Ok(defined)
    }
}

#[derive(Default)]
pub(super) struct Templates {
    black_box: bool,
    frame_fence: bool,
    streaming: u32,
    scalar: u16,
    memory: u32,
    float: u8,
    masked: u16,
}

impl From<&Program> for Templates {
    fn from(program: &Program) -> Self {
        Self {
            black_box: program.black_box_assembly,
            frame_fence: program.linkage.joined
                && program
                    .procedures
                    .iter()
                    .filter_map(|procedure| program.procedure_body(procedure))
                    .any(Function::needs_frame_fence),
            streaming: program.streaming_assembly,
            scalar: program.scalar_assembly,
            memory: program.memory_assembly,
            float: program.float_assembly,
            masked: program.masked_assembly,
        }
    }
}

impl Templates {
    fn add(&mut self, mut new: Self) -> Self {
        macro_rules! retain_new {
            ($($field:ident),+) => {$(
                let additional = new.$field & !self.$field;
                self.$field |= new.$field;
                new.$field = additional;
            )+};
        }
        retain_new!(
            black_box,
            frame_fence,
            streaming,
            scalar,
            memory,
            float,
            masked
        );
        new
    }

    pub(super) fn write(self, mut out: impl Write) -> io::Result<()> {
        if self.black_box {
            writeln!(out, "assembly @asm0 intel readwrite 1 0 0 1 {{")?;
            writeln!(out, "  operand ptr 0 -1 1 0 0 {{")?;
            writeln!(out, "    alternative 1 0 -1 {{")?;
            for register in [
                "rax", "rcx", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14",
                "r15",
            ] {
                writeln!(out, "      group ({register}:0)")?;
            }
            writeln!(
                out,
                "    }}
  }}
}}"
            )?;
        }
        if self.frame_fence {
            writeln!(
                out,
                "assembly @rg.asm.frame_fence intel none 1 24 0 0 {{\n}}"
            )?;
        }
        super::super::assembly::write_templates(&mut out, self.streaming)?;
        super::super::scalar_assembly::write_templates(&mut out, self.scalar)?;
        super::super::memory_assembly::write_templates(&mut out, self.memory)?;
        super::super::float_assembly::write_templates(&mut out, self.float)?;
        super::super::masked_assembly::write_templates(&mut out, self.masked)?;
        Ok(())
    }
}
