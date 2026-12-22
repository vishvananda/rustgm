use std::fmt::Write as _;
use std::fmt::{self, Display, Formatter};
use std::io::{self, BufWriter, Write};

use super::model::{
    Atomic, AtomicKind, Binary, Callee, Cmp, ConstantData, ConstantObject, Convert, DataKind,
    DataWalk, End, Function, GeneratedSymbol, Inst, Memory, ObjectClasses, Operand, OperandKind,
    Procedure, Program, Relocation, ResultStorage, SignatureId, Slot, Symbol, Ty, Unary, VectorOp,
};

pub(super) mod symbols;
mod units;
pub(crate) use units::UnitWriter;
const NORETURN: &str = " [return=noreturn]";
const MEMORY_BOUNDARY: &str = " [unwind=no] [linkage=c]";

#[derive(Clone, Copy)]
enum ParameterFacts {
    Include,
    Omit,
}

macro_rules! spelling {
    ($ty:ident { $($name:ident => $text:literal),+ $(,)? }) => {
        impl Display for $ty {
            fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
                out.write_str(match self { $(Self::$name => $text,)+ })
            }
        }
    };
}

spelling!(Ty {
    Void => "void", I1 => "i1",
    I8 => "i8", U8 => "u8", I16 => "i16", U16 => "u16", I32 => "i32", U32 => "u32",
    I64 => "i64", I128 => "i128", F16 => "u16", F32 => "f32", F64 => "f64", F128 => "i128",
    V128 => "v128", Ptr => "ptr", Object => "obj",
});
spelling!(Unary { Neg => "neg", Not => "not", BitNot => "bitnot", Clz => "clz", Ctz => "ctz", Bswap => "bswap" });
spelling!(Binary {
    Add => "add", Sub => "sub", Mul => "mul", Div => "div", Mod => "mod", UDiv => "udiv",
    UMod => "umod", And => "and", Or => "or", Xor => "xor", Shl => "shl",
    Shr => "shr", UShr => "ushr",
});
spelling!(Cmp {
    Eq => "eq", Ne => "ne", Lt => "lt", Le => "le", Gt => "gt", Ge => "ge",
    ULt => "ult", ULe => "ule", UGt => "ugt", UGe => "uge",
});
spelling!(Convert {
    SExt => "sext", ZExt => "zext", Trunc => "trunc", TruncExact => "trunc exact", SIToFP => "sitofp", UIToFP => "uitofp",
    FPToSI => "fptosi", FPToUI => "fptoui", FPExt => "fpext", FPTrunc => "fptrunc",
});
spelling!(ObjectClasses {
    Integer => "integer", Sse => "sse", None => "none", Memory => "memory",
    IntegerInteger => "integer_integer", IntegerSse => "integer_sse", IntegerNone => "integer_none",
    SseInteger => "sse_integer", SseSse => "sse_sse", SseSseUp => "sse_sseup", SseNone => "sse_none",
    NoneInteger => "none_integer", NoneSse => "none_sse", NoneNone => "none_none",
});

pub(super) struct SymbolName<'a>(pub(super) &'a Program, pub(super) Symbol);

impl Display for SymbolName<'_> {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        if let Some(name) = self.0.renamed(GeneratedSymbol::Procedure(self.1)) {
            return write!(out, "@{name}");
        }
        let prefix = self.0.prefix();
        match self.1 {
            Symbol::Rust(def)
                if let Some(index) = super::caller::shim_ordinal(def, self.0.caller_shim_count) =>
            {
                write!(out, "@{prefix}rg.caller.shim.{index}")
            }
            Symbol::Rust(def) if let Some(index) = self.0.callable_virtual_names.get(&def) => {
                write!(out, "@{prefix}rg.callable.virtual.{index}")
            }
            Symbol::Rust(def) if let Some(index) = self.0.callable_target_names.get(&def) => {
                write!(out, "@{prefix}rg.callable.target.{index}")
            }
            Symbol::Rust(def)
                if let Some(&(owner, borrowed)) = self.0.owned_closure_names.get(&def) =>
            {
                let id = crate::names::types::ClosureId::from_symbol(owner, self.0.closure_count)
                    .ok_or(fmt::Error)?;
                let suffix = if borrowed { ".owned" } else { "" };
                write!(out, "@{prefix}rg.closure.{}{suffix}", id.0)
            }
            Symbol::Rust(def)
                if let Some(&(kind, index)) = self.0.callable_closure_names.get(&def) =>
            {
                write!(out, "@{prefix}rg.closure.adapter.{kind}.i{index}")
            }
            Symbol::Rust(def) if let Some(&(shape, slot)) = self.0.virtual_names.get(&def) => {
                write!(out, "@{prefix}rg.virtual.{shape}.{slot}")
            }
            Symbol::Rust(def)
                if let Some(&(declaration, index)) = self.0.instance_names.get(&def) =>
            {
                if let Some(id) =
                    crate::names::types::ClosureId::from_symbol(declaration, self.0.closure_count)
                {
                    write!(out, "@{prefix}rg.closure.{}.i{index}", id.0)
                } else if let Ok(closure) = self.0.imported_closures.binary_search(&declaration) {
                    let closure = self.0.closure_count as usize + closure;
                    write!(out, "@{prefix}rg.closure.{closure}.i{index}")
                } else if let Some(ordinal) = self.0.source_specialization_number(declaration) {
                    write!(out, "@{prefix}rg.{ordinal}.i{index}")
                } else if let Some(name) = self.0.linkage_symbols.get(&declaration) {
                    let prefix = if self.0.linkage.joined { prefix } else { "" };
                    write!(out, "@{prefix}{name}.i{index}")
                } else {
                    write!(
                        out,
                        "@{prefix}rg.{}.i{index}",
                        self.0.declaration_number(declaration)
                    )
                }
            }
            Symbol::Rust(def)
                if let Some(id) =
                    crate::names::types::ClosureId::from_symbol(def, self.0.closure_count) =>
            {
                write!(out, "@{prefix}rg.closure.{}", id.0)
            }
            Symbol::Rust(def)
                if let Some(intrinsic) = super::Intrinsic::get(&self.0.intrinsics, def) =>
            {
                let operation = intrinsic.operation.name();
                if self.0.linkage.has_dependency_metadata {
                    let ordinal = super::Intrinsic::ordinal(def).ok_or(fmt::Error)?;
                    write!(out, "@{prefix}rg.intrinsic.{operation}.i{ordinal}")
                } else {
                    write!(
                        out,
                        "@{prefix}rg.intrinsic.{operation}.t{}",
                        self.0.intrinsic_ordinals[&def]
                    )
                }
            }
            Symbol::Rust(def) => match self.0.linkage_symbols.get(&def) {
                Some(name) => write!(out, "@{name}"),
                None => write!(out, "@{prefix}rg.{}", self.0.declaration_number(def)),
            },
            Symbol::ReadSliceCursor => {
                let ordinal = self.0.slice_read_ordinal.ok_or(fmt::Error)?;
                write!(out, "@{prefix}rg.intrinsic.read.t{ordinal}")
            }
            Symbol::RemF32 => write!(out, "@{prefix}rg.rem.f32"),
            Symbol::RemF64 => write!(out, "@{prefix}rg.rem.f64"),
            Symbol::FloatRuntime(operation) => write!(out, "@{}", operation.symbol()),
            Symbol::X86Immediate(index) => write!(out, "@{prefix}rg.x86.{index}"),
            Symbol::Abort => out.write_str("@abort"),
            Symbol::UnwindResume => out.write_str("@_Unwind_Resume"),
            Symbol::Memory(op) => write!(out, "@{}", op.name()),
            Symbol::Drop(recipe) => {
                let index = recipe.index();
                let number = self
                    .0
                    .recipe_numbers
                    .get(index)
                    .map_or(index, |&id| id as usize);
                write!(out, "@{prefix}rg.drop.{number}")
            }
            Symbol::Entry => out.write_str("@main"),
        }
    }
}

impl Display for super::model::IndexType {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scalar(ty) => Display::fmt(ty, out),
            Self::Object { size, align } => write!(out, "obj<{size}x{align}>"),
        }
    }
}

impl Display for Slot {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        write!(out, "$s{}", self.index())
    }
}

struct Show<'a>(&'a Function, Operand);

impl Display for Show<'_> {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        match self.1.kind() {
            OperandKind::Small(n) => write!(out, "{n}"),
            OperandKind::Null => out.write_str("nullptr"),
            OperandKind::Parameter(n) => write!(out, "%p{n}"),
            OperandKind::Temporary(n) => write!(out, "%t{n}"),
            OperandKind::Object(n) => write!(out, "%o{n}"),
            OperandKind::Slot(n) => write!(out, "$s{n}"),
            OperandKind::Literal(n) => {
                let literal = &self.0.literals[n as usize];
                let number = match literal.ty {
                    Ty::F32 => f64::from(f32::from_le_bytes(
                        literal.bits[..4].try_into().map_err(|_| fmt::Error)?,
                    )),
                    Ty::F64 => {
                        f64::from_le_bytes(literal.bits[..8].try_into().map_err(|_| fmt::Error)?)
                    }
                    _ => return write!(out, "{}", u128::from_le_bytes(literal.bits)),
                };
                if number.is_nan() {
                    out.write_str("nan")
                } else {
                    write!(out, "{number:.17e}")
                }
            }
        }
    }
}

struct ShowMemory<'a>(&'a Function, &'a Program, Memory);

impl Display for ShowMemory<'_> {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        match self.2 {
            Memory::Slot(slot) => slot.fmt(out),
            Memory::Pointer(operand) => Show(self.0, operand).fmt(out),
            Memory::Global(index) => write!(out, "{}", GlobalName(self.1, index)),
        }
    }
}

fn write_bytes(out: &mut impl Write, bytes: &[u8], align: u32) -> io::Result<()> {
    let mut zero = 0;
    let words = if align >= 8 { bytes.len() / 8 } else { 0 };
    for &word in bytes[..words * 8].as_chunks::<8>().0 {
        let bits = u64::from_le_bytes(word);
        if bits == 0 {
            zero += 8;
        } else {
            if zero != 0 {
                writeln!(out, "  zero {zero}")?;
                zero = 0;
            }
            writeln!(out, "  i64 {bits}")?;
        }
    }
    for &byte in &bytes[words * 8..] {
        if byte == 0 {
            zero += 1;
        } else {
            if zero != 0 {
                writeln!(out, "  zero {zero}")?;
                zero = 0;
            }
            writeln!(out, "  u8 {byte}")?;
        }
    }
    if zero != 0 {
        writeln!(out, "  zero {zero}")?;
    }
    Ok(())
}

pub(super) struct GlobalName<'a>(pub(super) &'a Program, pub(super) u32);

impl std::fmt::Display for GlobalName<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(&(def, _)) = self.0.named_globals.get(&self.1) {
            return write!(out, "{}", SymbolName(self.0, Symbol::Rust(def)));
        }
        if let Some(name) = self.0.renamed(GeneratedSymbol::Data(self.1)) {
            return write!(out, "@{name}");
        }
        write!(
            out,
            "@{}rg.data.{}",
            self.0.prefix(),
            self.0.data_number(self.1)
        )
    }
}

impl Program {
    fn write_inline_call(
        &self,
        out: &mut impl Write,
        body: Option<&Function>,
        index: u32,
    ) -> io::Result<()> {
        use super::inline_assembly::Argument;
        let prefix = if self.linkage.joined {
            self.prefix()
        } else {
            ""
        };
        let assembly = &self.inline_assembly[index as usize];
        let opcode = if (index as usize) < self.global_assembly_count {
            "assembly_global"
        } else {
            "asm"
        };
        write!(out, "{opcode} @{prefix}asm{index}(")?;
        let mut separator = "";
        for argument in &self.inline_arguments[assembly.arguments()] {
            write!(out, "{separator}")?;
            match *argument {
                Argument::Value(value) => write!(
                    out,
                    "{}",
                    Show(
                        body.ok_or(crate::source::Missing("inlined call body"))?,
                        value
                    )
                )?,
                Argument::Constant(index) => write!(
                    out,
                    "{}",
                    u128::from_ne_bytes(self.assembly_constants[index as usize])
                )?,
                Argument::Function(def) => write!(out, "{}", SymbolName(self, Symbol::Rust(def)))?,
                Argument::Static(index) => write!(out, "{}", GlobalName(self, index))?,
            }
            separator = ", ";
        }
        writeln!(out, ")")
    }

    fn prefix(&self) -> &str {
        self.library_prefix.as_deref().unwrap_or_default()
    }

    pub(crate) fn write_counts(&self, mut out: impl Write) -> io::Result<()> {
        let (mut bodies, mut blocks, mut instructions) = (0usize, 0usize, 0usize);
        for body in self
            .procedures
            .iter()
            .filter_map(|procedure| procedure.body.as_ref())
        {
            bodies += 1;
            blocks += body.blocks.len();
            instructions += body.insts.len();
        }
        writeln!(
            out,
            "procedures={} bodies={bodies} blocks={blocks} instructions={instructions} constants={}",
            self.procedures.len(),
            self.constants.len()
        )
    }

    pub(crate) fn write(&self, out: impl Write) -> io::Result<()> {
        let mut out = BufWriter::new(out);
        units::Templates::from(self).write(&mut out)?;
        let runtime = self.linkage.alloc_runtime || self.weak_globals.is_some();
        if runtime || self.linkage.has_dependency_metadata && self.has_repeated_native_names() {
            let mut symbols = units::Symbols::default();
            self.write_unit(&mut out, Some(&mut symbols))?;
            if runtime {
                symbols.finish(&mut out, true)?;
            } else {
                symbols.write_declarations(&mut out)?;
            }
        } else {
            self.write_unit(&mut out, None)?;
        }
        out.flush()
    }

    pub(super) fn native_procedure_name(&self, def: super::DefId) -> Option<&str> {
        self.linkage_symbols
            .get(&def)
            .filter(|_| !self.instance_names.contains_key(&def))
            .map(Box::as_ref)
    }

    fn has_repeated_native_names(&self) -> bool {
        // Discovery groups local declarations. An imported declaration can
        // still name the same native symbol as a different Rust item.
        let mut names = crate::fasthash::HashSet::default();
        let procedures = self
            .procedures
            .iter()
            .filter_map(|procedure| match procedure.symbol {
                Symbol::Rust(def) => self.native_procedure_name(def),
                _ => None,
            });
        let globals = self
            .named_globals
            .values()
            .map(|&(def, _)| self.linkage_symbols[&def].as_ref());
        procedures.chain(globals).any(|name| !names.insert(name))
    }

    fn write_unit(
        &self,
        out: &mut impl Write,
        mut external: Option<&mut units::Symbols>,
    ) -> io::Result<()> {
        let mut data = DataWalk::default();
        let mut tables = self.vtable_roots.iter().copied().peekable();
        for index in 0..=crate::source::output_index(self.constants.len())? {
            while let Some((table, _)) = tables.next_if(|&(_, position)| position == index) {
                self.write_vtable(out, table as usize)?;
            }
            if let Some(object) = self.constants.get(index as usize) {
                if let Some(external) = external.as_deref_mut()
                    && let Some(&(_, imported)) = self.named_globals.get(&index)
                    && !external.global(self, index, object, imported)?
                {
                    continue;
                }
                self.write_global_data(out, &mut data, index, object)?;
            }
        }
        let roots = crate::source::output_index(self.vtable_roots.len())?;
        if self.vtable_numbers.len() > roots as usize {
            for (table, &number) in self.vtable_numbers.iter().enumerate() {
                if number >= roots {
                    self.write_vtable(out, table)?;
                }
            }
        }
        let asm_prefix = if self.linkage.joined {
            self.prefix()
        } else {
            ""
        };
        for (index, assembly) in self.inline_assembly.iter().enumerate() {
            assembly.write(out, asm_prefix, index, index < self.global_assembly_count)?;
        }
        for procedure in &self.procedures {
            let naked = match procedure.symbol {
                Symbol::Rust(def) => self
                    .naked_assembly
                    .as_deref()
                    .and_then(|bodies| bodies.get(&def)),
                _ => None,
            };
            let body = self.procedure_body(procedure);
            if let Some(external) = external.as_deref_mut()
                && !external.function(self, procedure, body, naked.is_some())?
            {
                continue;
            }
            if body.is_none() {
                write!(out, "declare ")?;
            }
            write!(out, "function {}", SymbolName(self, procedure.symbol))?;
            self.write_procedure_signature(out, procedure, ParameterFacts::Include)?;
            let binding = match procedure.symbol {
                Symbol::Entry => Some("role=entry"),
                Symbol::Memory(_) => {
                    out.write_all(MEMORY_BOUNDARY.as_bytes())?;
                    None
                }
                Symbol::Rust(def) if self.is_weak_definition(def) => {
                    Some("binding=weak, replaceable=yes")
                }
                symbol if self.internal_procedure(symbol, body.is_some()) => {
                    Some("binding=internal")
                }
                _ => None,
            };
            let hints = body
                .into_iter()
                .flat_map(|body| body.hints().map(|(_, name)| name));
            let mut attributes = binding.into_iter().chain(hints);
            if let Some(first) = attributes.next() {
                write!(out, " [{first}")?;
                for next in attributes {
                    write!(out, ", {next}")?;
                }
                write!(out, "]")?;
            }
            if let Some(body) = body {
                writeln!(out, " {{")?;
                self.write_body(out, procedure.signature, body)?;
                writeln!(out, "}}")?;
            } else {
                writeln!(out)?;
                if let Some(&assembly) = naked {
                    writeln!(
                        out,
                        "assembly_function {} {{\n  block ^b0:",
                        SymbolName(self, procedure.symbol)
                    )?;
                    write!(out, "    ")?;
                    self.write_inline_call(out, None, assembly)?;
                    writeln!(out, "    unreachable\n}}")?;
                }
            }
        }
        for index in 0..self.global_assembly_count {
            self.write_inline_call(out, None, crate::source::output_index(index)?)?;
        }
        Ok(())
    }

    pub(super) fn procedure_body<'a>(&'a self, procedure: &'a Procedure) -> Option<&'a Function> {
        procedure.body.as_ref().or_else(|| {
            let Symbol::Rust(def) = procedure.symbol else {
                return None;
            };
            let &index = self.shared_bodies.as_ref()?.get(&def)?;
            self.procedures[index].body.as_ref()
        })
    }

    pub(super) fn internal_procedure(&self, symbol: Symbol, defined: bool) -> bool {
        match symbol {
            // Weak bindings take precedence in both writers.
            Symbol::Rust(def) if defined && self.local_rust_symbols() => {
                self.linkage.external_functions.binary_search(&def).is_err()
            }
            Symbol::Drop(_) | Symbol::RemF32 | Symbol::RemF64 => {
                defined && self.local_rust_symbols()
            }
            Symbol::Rust(def)
                if defined
                    && self.hosted()
                    && self.linkage.has_dependency_metadata
                    && self.library_prefix.is_some()
                    && !self.instance_names.contains_key(&def)
                    && !self.linkage_symbols.contains_key(&def)
                    && self.linkage.native_exports.binary_search(&def).is_err() =>
            {
                true
            }
            Symbol::ReadSliceCursor | Symbol::X86Immediate(_) => true,
            Symbol::Rust(def) => {
                self.intrinsic_ordinals.contains_key(&def)
                    || super::caller::shim_ordinal(def, self.caller_shim_count).is_some()
                    // Ordinary generic specializations are local to the LowIR unit.
                    || defined && self.instance_names.get(&def).is_some_and(|&(owner, _)| {
                        self.linkage_symbols.contains_key(&owner)
                            || self.source_specialization_number(owner).is_some()
                            || self.imported_closures.binary_search(&owner).is_ok()
                            || self.library_prefix.is_some()
                                && crate::names::types::ClosureId::from_symbol(owner, self.closure_count).is_none()
                                && !self.callable_closure_names.contains_key(&def)
                    })
            }
            _ => false,
        }
    }

    fn data_number(&self, index: u32) -> u32 {
        self.data_numbers
            .get(index as usize)
            .copied()
            .unwrap_or(index)
    }

    fn write_global_data(
        &self,
        out: &mut impl Write,
        data: &mut DataWalk,
        index: u32,
        object: &ConstantObject,
    ) -> io::Result<()> {
        let symbol = GlobalName(self, index);
        if self
            .named_globals
            .get(&index)
            .is_some_and(|&(_, imported)| imported)
        {
            write!(out, "declare global {symbol}")?;
            self.write_global_signature(out, index, object)?;
            return writeln!(out);
        }
        write!(out, "global {symbol}")?;
        self.write_global_signature(out, index, object)?;
        writeln!(out, " = {{")?;
        let bytes = match &object.data {
            ConstantData::Bytes(bytes) => {
                write_bytes(out, bytes, object.align)?;
                bytes.len() as u64
            }
            ConstantData::RepeatedByte(0) => 0,
            ConstantData::RepeatedByte(byte) => {
                let word = u64::from_le_bytes([*byte; 8]);
                for _ in 0..object.size / 8 {
                    writeln!(out, "  i64 {word}")?;
                }
                for _ in 0..object.size % 8 {
                    writeln!(out, "  u8 {byte}")?;
                }
                object.size
            }
            ConstantData::Parts(parts) => {
                data.start(parts.clone());
                self.write_data(out, data)?
            }
        };
        if object.size > bytes {
            writeln!(out, "  zero {}", object.size - bytes)?;
        }
        writeln!(out, "}}")?;
        Ok(())
    }

    pub(super) fn internal_global(&self, index: u32, readonly: bool) -> bool {
        // LowIR can fold even mutable internal cells into their initializers.
        // For a weak callback that can turn the code address into a load
        // from the code itself. Keep the relocation cell opaque in both views.
        (self.local_rust_symbols() || self.linkage.joined && readonly)
            && !self.named_globals.contains_key(&index)
            && (readonly
                || !self
                    .weak_cells
                    .get()
                    .is_some_and(|cells| cells.contains(&index)))
    }

    fn write_global_signature(
        &self,
        out: &mut impl Write,
        index: u32,
        object: &ConstantObject,
    ) -> io::Result<()> {
        if self
            .weak_globals
            .as_ref()
            .is_some_and(|globals| globals.contains(&index))
        {
            write!(out, " [binding=weak]")?;
        } else {
            write!(out, " : obj<{}x{}>", object.size, object.align)?;
            let readonly = !object.needs_fixup && !object.mutable;
            match (readonly, self.internal_global(index, readonly)) {
                (true, true) => write!(out, " [storage=readonly, binding=internal]")?,
                (true, false) => write!(out, " [storage=readonly]")?,
                (false, true) => write!(out, " [binding=internal]")?,
                (false, false) => {}
            }
        }
        if let Some(&(def, imported)) = self.named_globals.get(&index) {
            if !imported && self.is_weak_definition(def) {
                write!(out, " [binding=weak, replaceable=yes]")?;
            }
            self.write_object_symbol(out, def)?;
        }
        Ok(())
    }

    pub(super) fn is_weak_definition(&self, def: super::DefId) -> bool {
        self.weak_definitions
            .as_ref()
            .is_some_and(|symbols| symbols.contains(&def))
    }

    fn write_object_symbol(&self, out: &mut impl Write, def: super::DefId) -> io::Result<()> {
        if let Some(name) = self
            .object_symbols
            .as_deref()
            .and_then(|names| names.get(&def))
        {
            symbols::write_object_spelling(out, name)?;
        }
        Ok(())
    }

    fn write_procedure_signature(
        &self,
        out: &mut impl Write,
        procedure: &Procedure,
        facts: ParameterFacts,
    ) -> io::Result<()> {
        self.write_signature(out, procedure.signature, facts)?;
        if let Symbol::Rust(def) = procedure.symbol {
            self.write_object_symbol(out, def)?;
        }
        Ok(())
    }

    fn write_vtable(&self, out: &mut impl Write, index: usize) -> io::Result<()> {
        let table = &self.vtables[index];
        let name = symbols::VtableName(self, crate::source::output_index(index)?);
        let bytes = 24 + 8 * (table.methods.len() + table.upcasts.len());
        writeln!(
            out,
            "global {name} : obj<{bytes}x8> [storage=readonly] = {{"
        )?;
        if let Some(recipe) = table.recipe {
            writeln!(out, "  ptr addr {}", SymbolName(self, Symbol::Drop(recipe)))?;
        } else {
            writeln!(out, "  zero 8")?;
        }
        writeln!(out, "  i64 {}\n  i64 {}", table.size, table.align)?;
        for &method in &table.methods {
            if let Some(method) = method {
                writeln!(out, "  ptr addr {}", SymbolName(self, Symbol::Rust(method)))?;
            } else {
                writeln!(out, "  zero 8")?;
            }
        }
        for &target in &table.upcasts {
            writeln!(out, "  ptr addr {}", symbols::VtableName(self, target))?;
        }
        writeln!(out, "}}")?;
        Ok(())
    }

    fn write_data(&self, out: &mut impl Write, data: &mut DataWalk) -> io::Result<u64> {
        let mut cursor = 0;
        while let Some((offset, kind)) = data.next(&self.data_parts) {
            if matches!(kind, DataKind::Address(_, true)) {
                continue;
            }
            if offset > cursor {
                writeln!(out, "  zero {}", offset - cursor)?;
            }
            cursor = offset;
            match kind {
                DataKind::Scalar(ty, bits) => {
                    writeln!(out, "  {ty} {}", u128::from_le_bytes(*bits))?;
                    cursor += u64::from(ty.width() / 8);
                }
                DataKind::Bytes(bytes, align) => {
                    write_bytes(out, bytes, *align)?;
                    cursor += bytes.len() as u64;
                }
                DataKind::Address(relocation, false) => {
                    match *relocation {
                        Relocation::Global(index, 0) => {
                            writeln!(out, "  ptr addr {}", GlobalName(self, index))?;
                        }
                        Relocation::Global(index, offset) => {
                            writeln!(out, "  ptr addr {} + {offset}", GlobalName(self, index))?;
                        }
                        Relocation::Rust(def) => {
                            writeln!(out, "  ptr addr {}", SymbolName(self, Symbol::Rust(def)))?;
                        }
                        Relocation::Vtable(index) => {
                            writeln!(out, "  ptr addr {}", symbols::VtableName(self, index))?;
                        }
                    }
                    cursor += 8;
                }
                _ => unreachable!(),
            }
        }
        Ok(cursor)
    }

    fn write_signature(
        &self,
        out: &mut impl Write,
        id: SignatureId,
        facts: ParameterFacts,
    ) -> io::Result<()> {
        let signature = &self.signatures[id.index()];
        write!(out, "(")?;
        for (index, ty) in self.params(signature).iter().enumerate() {
            if index != 0 {
                write!(out, ", ")?;
            }
            write!(out, "%p{index} : ")?;
            if *ty == Ty::Object {
                let object = self.object_params
                    [&(signature.params.start + crate::source::output_index(index)?)];
                write!(out, "obj<{}x{}>", object.bytes, object.align)?;
                if let Some(classes) = object.classes {
                    write!(out, " [classes={classes}]")?;
                }
            } else {
                write!(out, "{ty}")?;
                if *ty == Ty::Ptr {
                    let position = signature.params.start + crate::source::output_index(index)?;
                    if index == 0
                        && let ResultStorage::Indirect(bytes) = signature.result_storage
                    {
                        write!(
                            out,
                            " [pass=indirect_result, alias=exclusive_result, object_bytes={bytes}]"
                        )?;
                    } else if matches!(facts, ParameterFacts::Include)
                        && let Some(bytes) = self.param_object_bytes.get(&position)
                    {
                        let alias = if self.param_noalias.contains(&position) {
                            "alias=noalias, "
                        } else {
                            ""
                        };
                        write!(out, " [{alias}object_bytes={bytes}]")?;
                    }
                }
            }
        }
        write!(out, ") -> ")?;
        self.write_result(out, id)?;
        let classes = (signature.result == Ty::Object)
            .then(|| self.object_results[&id].classes)
            .flatten();
        if signature.variadic {
            write!(out, " [arity=variadic]")?;
        }
        if let Some(classes) = classes {
            write!(out, " [result_classes={classes}]")?;
        } else if signature.never {
            out.write_all(NORETURN.as_bytes())?;
        } else if signature.result_storage == ResultStorage::NonNull {
            out.write_all(b" [return=nonnull]")?;
        }
        Ok(())
    }

    fn write_result(&self, out: &mut impl Write, id: SignatureId) -> io::Result<()> {
        let result = self.signatures[id.index()].result;
        if result == Ty::Object {
            let object = self.object_results[&id];
            write!(out, "obj<{}x{}>", object.bytes, object.align)
        } else {
            write!(out, "{result}")
        }
    }

    fn write_body(
        &self,
        out: &mut impl Write,
        signature: SignatureId,
        body: &Function,
    ) -> io::Result<()> {
        let mut objects = body.objects.iter();
        for (index, ty) in body.slots.iter().enumerate() {
            if *ty == Ty::Object {
                let (bytes, align) = objects
                    .next()
                    .ok_or(crate::source::Missing("stack object"))?;
                writeln!(out, "  slot $s{index} : obj<{bytes}x{align}>")?;
            } else {
                writeln!(out, "  slot $s{index} : {ty}")?;
            }
        }
        let show = |operand| Show(body, operand);
        let memory = |memory| ShowMemory(body, self, memory);
        let mut variadic_classes = body.variadic_classes.as_slice();
        let mut start = 0;
        for block in &body.blocks {
            writeln!(out, "  block ^{}:", block.id)?;
            let end = block.end as usize;
            for inst in &body.insts[start..end] {
                write!(out, "    ")?;
                match *inst {
                    Inst::Load(dst, ty, address) => {
                        writeln!(out, "{} = load {ty} {}", show(dst), memory(address))?;
                    }
                    Inst::VaArg(dst, ty, cursor) => {
                        writeln!(out, "{} = va_arg {ty} {}", show(dst), show(cursor))?;
                    }
                    Inst::Store(ty, value, address) => {
                        writeln!(out, "store {ty} {}, {}", show(value), memory(address))?;
                    }
                    Inst::VolatileLoad(dst, ty, pointer) => {
                        writeln!(out, "{} = load volatile {ty} {}", show(dst), show(pointer))?;
                    }
                    Inst::VolatileStore(ty, value, pointer) => writeln!(
                        out,
                        "store volatile {ty} {}, {}",
                        show(value),
                        show(pointer)
                    )?,
                    Inst::GlobalAddr(dst, index) => {
                        writeln!(out, "{} = addr {}", show(dst), GlobalName(self, index))?;
                    }
                    Inst::VtableAddr(dst, index) => writeln!(
                        out,
                        "{} = addr {}",
                        show(dst),
                        symbols::VtableName(self, index)
                    )?,
                    Inst::SlotAddr(dst, slot) | Inst::IndirectAddr(dst, slot) => {
                        writeln!(out, "{} = addr {slot}", show(dst))?;
                    }
                    Inst::Index(dst, ty, base, offset) => writeln!(
                        out,
                        "{} = index {ty} {}, {}",
                        show(dst),
                        show(base),
                        show(offset)
                    )?,
                    Inst::BlackBox(pointer) => writeln!(out, "asm @asm0({})", show(pointer))?,
                    Inst::StreamingMove(op, address, value) => {
                        writeln!(
                            out,
                            "asm {}({}, {})",
                            super::assembly::TemplateName(op),
                            show(address),
                            show(value)
                        )?;
                    }
                    Inst::AssemblyFlags(read, input) => {
                        let name = if read {
                            "@rg.asm.readflags"
                        } else {
                            "@rg.asm.writeflags"
                        };
                        writeln!(out, "asm {name}({})", show(input))?;
                    }
                    Inst::AssemblyBit(action, wide, [address, index, output]) => {
                        let op = crate::assembly::ScalarAssembly::Bit(action, wide);
                        writeln!(
                            out,
                            "asm @rg.asm.{}({}, {}, {})",
                            op.mnemonic(),
                            show(address),
                            show(index),
                            show(output)
                        )?;
                    }
                    Inst::AssemblyCpuId(first) => {
                        write_assembly_call(out, body, "@rg.asm.cpuid", first, 6)?;
                    }
                    Inst::AssemblyDivideWide(first) => {
                        write_assembly_call(out, body, "@rg.asm.divwide", first, 5)?;
                    }
                    Inst::AssemblyFloat(op, first) => {
                        write_assembly_call(
                            out,
                            body,
                            super::float_assembly::TemplateName(op),
                            first,
                            op.inputs() + 1,
                        )?;
                    }
                    Inst::AssemblyMemory(op, first) => {
                        write_assembly_call(
                            out,
                            body,
                            super::memory_assembly::TemplateName(op),
                            first,
                            super::memory_assembly::argument_count(op),
                        )?;
                    }
                    Inst::InlineAssembly(index) => {
                        self.write_inline_call(out, Some(body), index)?;
                    }
                    Inst::AssemblyBreakpoint => writeln!(out, "asm @rg.asm.breakpoint()")?,
                    Inst::AssemblyPause => writeln!(out, "asm @rg.asm.pause()")?,
                    Inst::AssemblyXgetbv(first) => {
                        write_assembly_call(out, body, "@rg.asm.xgetbv", first, 3)?;
                    }
                    Inst::AssemblyMasked(op, first) => {
                        let name = super::masked_assembly::TemplateName(op);
                        write_assembly_call(
                            out,
                            body,
                            name,
                            first,
                            super::masked_assembly::argument_count(op),
                        )?;
                    }
                    Inst::Atomic(index) => {
                        Self::write_atomic(
                            out,
                            body,
                            &body
                                .target
                                .as_ref()
                                .ok_or(crate::source::Missing("LowIR function target"))?
                                .atomics[index as usize],
                        )?;
                    }
                    Inst::AtomicFence { order, signal } => {
                        let domain = if signal { "signal" } else { "thread" };
                        writeln!(out, "atomic_{domain}_fence {order}")?;
                    }
                    Inst::CopyObj(index) => {
                        let copy = &body.copies[index as usize];
                        writeln!(
                            out,
                            "copyobj {}x{} {}, {}",
                            copy.size,
                            copy.align,
                            show(copy.source),
                            show(copy.target)
                        )?;
                    }
                    Inst::Addr(dst, def) => writeln!(
                        out,
                        "{} = addr {}",
                        show(dst),
                        SymbolName(self, Symbol::Rust(def))
                    )?,
                    Inst::NonNull(dst, value) => {
                        writeln!(out, "{} = copy nonnull ptr {}", show(dst), show(value))?;
                    }
                    Inst::Copy(dst, ty, value) => {
                        writeln!(out, "{} = copy {ty} {}", show(dst), show(value))?;
                    }
                    Inst::Unary(dst, op, ty, value) => {
                        writeln!(out, "{} = unary {op} {ty} {}", show(dst), show(value))?;
                    }
                    Inst::Vector(dst, op, a, b) => {
                        let opcode = match op {
                            VectorOp::FromI32 => "fromi32",
                            VectorOp::FromI64 => "fromi64",
                            VectorOp::UnpackLowI64 => "punpcklqdq",
                            VectorOp::Xor => "pxor",
                            VectorOp::AddBytes => "paddb",
                            VectorOp::AddWords => "paddw",
                            VectorOp::AddDwords => "paddd",
                            VectorOp::AddQwords => "paddq",
                            VectorOp::SubBytes => "psubb",
                            VectorOp::SubWords => "psubw",
                            VectorOp::SubDwords => "psubd",
                            VectorOp::SubQwords => "psubq",
                            VectorOp::CompareEqualWords => "pcmpeqw",
                            VectorOp::CompareEqualDwords => "pcmpeqd",
                            VectorOp::CompareGreaterWords => "pcmpgtw",
                            VectorOp::CompareGreaterDwords => "pcmpgtd",
                            VectorOp::CompareGreaterBytes => "pcmpgtb",
                            VectorOp::CompareEqualBytes => "pcmpeqb",
                            VectorOp::And => "pand",
                            VectorOp::Or => "por",
                            VectorOp::ByteSignMask => "pmovmskb",
                        };
                        write!(out, "{} = vector {opcode} {}", show(dst), show(a))?;
                        if let Some(b) = b {
                            write!(out, ", {}", show(b))?;
                        }
                        writeln!(out)?;
                    }
                    Inst::Binary(dst, op, ty, a, b) => writeln!(
                        out,
                        "{} = binary {op} {ty} {}, {}",
                        show(dst),
                        show(a),
                        show(b)
                    )?,
                    Inst::Cmp(dst, op, ty, a, b) => writeln!(
                        out,
                        "{} = cmp {op} {ty} {}, {}",
                        show(dst),
                        show(a),
                        show(b)
                    )?,
                    Inst::Convert(dst, op, to, from, value) => {
                        writeln!(
                            out,
                            "{} = convert {op} {to} {from} {}",
                            show(dst),
                            show(value)
                        )?;
                    }
                    Inst::Call(dst, call) => {
                        self.write_call(out, body, dst, call as usize, &mut variadic_classes)?;
                    }
                    Inst::EhTry(handler) => writeln!(out, "eh_try ^{handler}")?,
                    Inst::EhCleanup(handler) => writeln!(out, "eh_cleanup ^{handler}")?,
                    Inst::EhEnd => writeln!(out, "eh_end")?,
                    Inst::EhCatchAll(selector) => writeln!(out, "eh_catch_all, {selector}")?,
                    Inst::Exception(dst) => writeln!(out, "{} = exception ptr", show(dst))?,
                }
            }
            start = end;
            match block.terminator {
                End::Jump(next) => writeln!(out, "    jump ^{next}")?,
                End::Branch(cond, yes, no) => {
                    writeln!(out, "    branch {}, ^{yes}, ^{no}", show(cond))?;
                }
                End::Return(Some(value)) => {
                    write!(out, "    return ")?;
                    self.write_result(out, signature)?;
                    writeln!(out, " {}", show(value))?;
                }
                End::Return(None) => writeln!(out, "    return void")?,
                End::Unreachable => writeln!(out, "    unreachable")?,
            }
        }
        debug_assert!(variadic_classes.is_empty());
        Ok(())
    }

    fn write_atomic(out: &mut impl Write, body: &Function, atomic: &Atomic) -> io::Result<()> {
        let show = |value| Show(body, value);
        let pointer = show(atomic.pointer);
        let ty = atomic.ty;
        let order = atomic.order;
        if let Some(result) = atomic.result {
            write!(out, "{} = ", show(result))?;
        }
        match atomic.kind {
            AtomicKind::Load => writeln!(out, "atomic_load {ty} {pointer}, {order}"),
            AtomicKind::Store(value) => {
                writeln!(out, "atomic_store {ty} {}, {pointer}, {order}", show(value))
            }
            AtomicKind::Exchange(value) => writeln!(
                out,
                "atomic_exchange {ty} {pointer}, {}, {order}",
                show(value)
            ),
            AtomicKind::AddFetch(value) => writeln!(
                out,
                "atomic_add_fetch {ty} {pointer}, {}, {order}",
                show(value)
            ),
            AtomicKind::CompareExchange {
                expected,
                desired,
                failure,
            } => writeln!(
                out,
                "atomic_compare_exchange {ty} {pointer}, {}, {}, {order}, {failure}",
                show(expected),
                show(desired),
            ),
        }
    }

    fn write_call(
        &self,
        out: &mut impl Write,
        body: &Function,
        dst: Option<Operand>,
        index: usize,
        classes: &mut &[(u32, ObjectClasses)],
    ) -> io::Result<()> {
        let call = &body.calls[index];
        if let Some(dst) = dst {
            write!(out, "{} = ", Show(body, dst))?;
        }
        write!(out, "call ")?;
        self.write_result(out, call.signature)?;
        write!(out, " ")?;
        match call.callee {
            Callee::Direct(symbol) => write!(out, "{}", SymbolName(self, symbol))?,
            Callee::Indirect(ptr) => write!(out, "{}", Show(body, ptr))?,
        }
        let first = call.args as usize;
        let end = body
            .calls
            .get(index + 1)
            .map_or(body.args.len(), |next| next.args as usize);
        write!(out, "(")?;
        for (index, &value) in body.args[first..end].iter().enumerate() {
            if index != 0 {
                write!(out, ", ")?;
            }
            write!(out, "{}", Show(body, value))?;
        }
        write!(out, ")")?;
        if classes
            .first()
            .is_some_and(|&(position, _)| (position as usize) < end)
        {
            let mut separator = " [";
            while let Some((&(position, class), rest)) = classes.split_first()
                && (position as usize) < end
            {
                let index = position as usize - first;
                write!(out, "{separator}classes={index}:{class}")?;
                separator = ", ";
                *classes = rest;
            }
            write!(out, "]")?;
        }
        if matches!(call.callee, Callee::Indirect(_)) {
            write!(out, " as ")?;
            self.write_signature(out, call.signature, ParameterFacts::Include)?;
        }
        writeln!(out)
    }
}

fn write_assembly_call(
    out: &mut impl Write,
    body: &Function,
    name: impl Display,
    first: u32,
    count: usize,
) -> io::Result<()> {
    let start = first as usize;
    let arguments = &body
        .target
        .as_ref()
        .ok_or(crate::source::Missing("LowIR function target"))?
        .arguments[start..start + count];
    write!(out, "asm {name}(")?;
    let mut separator = "";
    for &argument in arguments {
        write!(out, "{separator}{}", Show(body, argument))?;
        separator = ", ";
    }
    writeln!(out, ")")
}
