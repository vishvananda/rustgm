//! Serialize the typed scalar model using the pinned CPPGM `LowIR` vocabulary.
use super::{
    asm::{AssemblyId, Piece},
    program::{
        Access, Exception, Function, Instruction, Literal, Operand, Operation, Program, Range,
        SignatureId, Storage, Terminator,
    },
    validation,
    vocabulary::Type,
};
use std::io::{self, Write};
mod objects;

/// Count owned, already constructed records without rendering them.
///
/// # Errors
/// Propagates output errors.
pub fn count(program: &Program, out: &mut impl Write) -> io::Result<()> {
    let (mut functions, mut blocks, mut instructions, mut slots, mut temporaries) =
        (0_usize, 0, 0, 0, 0);
    for body in program
        .symbols
        .iter()
        .filter_map(|symbol| symbol.body.as_ref())
    {
        functions += 1;
        blocks += body.blocks.len();
        instructions += body.instructions.len();
        slots += body.slots.len();
        temporaries += body.temporaries.len()
            + body
                .objects
                .as_ref()
                .map_or(0, |objects| objects.temporaries.len());
    }
    write!(
        out,
        "symbols {} functions {functions} blocks {blocks} instructions {instructions} slots {slots} temporaries {temporaries}",
        program.symbols.len() + program.globals.len()
    )?;
    if !program.globals.is_empty() {
        write!(
            out,
            " globals {} data_items {}",
            program.globals.len(),
            program.data.len()
        )?;
    }
    writeln!(out)
}

/// # Errors
/// Propagates output errors and inconsistent typed identities.
pub fn write(program: &Program, out: &mut impl Write) -> io::Result<()> {
    globals(program, out)?;
    templates(program, out)?;
    for (index, symbol) in program.symbols.iter().enumerate() {
        if symbol.body.is_none() || symbol.is_naked() {
            write!(out, "declare ")?;
        }
        write!(out, "function @{}(", symbol.name)?;
        parameters(program, symbol.signature, true, out)?;
        write!(out, ") -> ")?;
        objects::result(program, symbol.signature, out)?;
        objects::result_metadata(program, symbol.signature, out)?;
        if let Some(binding) = symbol.native_binding().metadata() {
            write!(out, " [binding={binding}]")?;
        }
        if symbol.entry {
            write!(out, " [role=entry]")?;
        }
        if program
            .rust_personality()
            .is_some_and(|personality| personality.0 as usize == index)
        {
            write!(out, " [role=eh_personality]")?;
        }
        if program
            .noreturn(symbol.signature)
            .map_err(io::Error::other)?
        {
            write!(out, " [return=noreturn]")?;
        }
        if let Some(function) = &symbol.body {
            if symbol.is_naked() {
                writeln!(out, "\nassembly_function @{} {{", symbol.name)?;
            } else {
                writeln!(out, " {{")?;
            }
            function_body(program, symbol.signature, function, out)?;
            writeln!(out, "}}")?;
        } else {
            writeln!(out)?;
        }
    }
    module_assembly(program, out)?;
    Ok(())
}
fn module_assembly(program: &Program, out: &mut impl Write) -> io::Result<()> {
    use super::asm::ModuleArgument;
    let Some(assemblies) = program.assemblies.as_deref() else {
        return Ok(());
    };
    for invocation in &assemblies.module_invocations {
        write!(out, "assembly_global @asm{}(", invocation.template.0)?;
        for (index, argument) in invocation.arguments.iter().enumerate() {
            if index != 0 {
                write!(out, ", ")?;
            }
            match *argument {
                ModuleArgument::Integer(bits) => write!(out, "{bits}")?,
                ModuleArgument::Function(id) => write!(
                    out,
                    "@{}",
                    program
                        .data_target(super::data::Target::Function(id))
                        .map_err(io::Error::other)?
                )?,
                ModuleArgument::Static(id) => write!(
                    out,
                    "@{}",
                    program
                        .data_target(super::data::Target::Global(id))
                        .map_err(io::Error::other)?
                )?,
            }
        }
        writeln!(out, ")")?;
    }
    Ok(())
}
fn global_metadata(
    binding: Option<&str>,
    storage: Option<&str>,
    section: Option<&str>,
    out: &mut impl Write,
) -> io::Result<()> {
    let mut separator = " [";
    for (key, value) in [
        ("binding", binding),
        ("storage", storage),
        ("section", section),
    ] {
        if let Some(value) = value {
            write!(out, "{separator}{key}={value}")?;
            separator = ", ";
        }
    }
    if separator == ", " {
        write!(out, "]")?;
    }
    Ok(())
}
fn parameters(
    program: &Program,
    signature: SignatureId,
    names: bool,
    out: &mut impl Write,
) -> io::Result<()> {
    objects::parameters(program, signature, names, out)
}

fn globals(program: &Program, out: &mut impl Write) -> io::Result<()> {
    use super::data::{GlobalKind, GlobalStorage, Item};
    for (index, global) in program.globals.iter().enumerate() {
        let items = if global.kind == GlobalKind::Declaration {
            write!(out, "declare ")?;
            None
        } else {
            let range = global
                .items
                .ok_or_else(|| io::Error::other("uninitialized LowIR global"))?;
            Some(
                program
                    .data
                    .get(range.start as usize..range.end as usize)
                    .ok_or_else(|| io::Error::other("invalid LowIR global item range"))?,
            )
        };
        write!(
            out,
            "global @{} : obj<{}x{}>",
            global.name, global.span.bytes, global.span.align
        )?;
        let storage = match global.storage {
            GlobalStorage::Writable => None,
            GlobalStorage::Readonly => Some("readonly"),
            GlobalStorage::ThreadLocal => Some("thread_local"),
        };
        let id = super::data::GlobalId(
            u32::try_from(index).map_err(|_| io::Error::other("invalid LowIR global index"))?,
        );
        global_metadata(
            global.native_binding().metadata(),
            storage,
            program.init_array_section(id),
            out,
        )?;
        let Some(items) = items else {
            writeln!(out)?;
            continue;
        };
        writeln!(out, " = {{")?;
        for &item in items {
            match item {
                Item::Zero(bytes) => writeln!(out, "  zero {bytes}")?,
                Item::Bits { ty, bits } => writeln!(out, "  {} {bits}", ty.name())?,
                Item::Address { target, addend } => {
                    write!(
                        out,
                        "  ptr addr @{}",
                        program.data_target(target).map_err(io::Error::other)?
                    )?;
                    if addend > 0 {
                        write!(out, " + {addend}")?;
                    } else if addend < 0 {
                        write!(out, " - {}", addend.unsigned_abs())?;
                    }
                    writeln!(out)?;
                }
            }
        }
        writeln!(out, "}}")?;
    }
    Ok(())
}
/// Each template, in definition order, as `assembly @asmN`.
fn templates(program: &Program, out: &mut impl Write) -> io::Result<()> {
    let Some(assemblies) = program.assemblies.as_deref() else {
        return Ok(());
    };
    for (index, template) in assemblies.templates.iter().enumerate() {
        let operands = assemblies.operands(template).map_err(io::Error::other)?;
        writeln!(
            out,
            "assembly @asm{index} {} {} {} {} {} {} {{",
            if template.att { "att" } else { "intel" },
            template.memory.name(),
            template.properties,
            template.reads,
            template.writes,
            template.arguments
        )?;
        for binding in operands {
            let kind = binding.kind;
            let input = binding.input.map_or(-1, i64::from);
            let output = binding.output.map_or(-1, i64::from);
            writeln!(
                out,
                "  operand {} {input} {output} {} {} 0 {{",
                kind.type_name(),
                binding.flags(),
                binding.input_storage()
            )?;
            if kind.locations() != 0 {
                writeln!(
                    out,
                    "    alternative {} {} -1 {{",
                    kind.locations(),
                    u8::from(binding.early_write())
                )?;
                for register in binding.registers() {
                    writeln!(out, "      group ({register}:0)")?;
                }
                writeln!(out, "    }}")?;
            }
            writeln!(out, "  }}")?;
        }
        for register in template.clobbers() {
            writeln!(out, "  clobber {register}")?;
        }
        for piece in assemblies.pieces(template).map_err(io::Error::other)? {
            match *piece {
                Piece::Text(range) => {
                    write!(out, "  text ")?;
                    quoted(assemblies.text(range).map_err(io::Error::other)?, out)?;
                    writeln!(out)?;
                }
                Piece::Use {
                    operand,
                    bits,
                    offset,
                    format,
                } => writeln!(out, "  use {operand} {format} {bits} {offset}")?,
            }
        }
        writeln!(out, "}}")?;
    }
    Ok(())
}
/// The backend reader's escapes; every other byte is literal.
fn quoted(text: &str, out: &mut impl Write) -> io::Result<()> {
    out.write_all(b"\"")?;
    for byte in text.bytes() {
        match byte {
            b'\n' => out.write_all(b"\\n")?,
            b'\t' => out.write_all(b"\\t")?,
            b'\r' => out.write_all(b"\\r")?,
            b'\\' | b'"' => out.write_all(&[b'\\', byte])?,
            _ => out.write_all(&[byte])?,
        }
    }
    out.write_all(b"\"")
}
/// `asm @asmN(arguments)`, checked against the template's arity.
fn invocation(
    program: &Program,
    function: &Function,
    template: AssemblyId,
    arguments: Range,
    out: &mut impl Write,
) -> io::Result<()> {
    let assemblies = program
        .assemblies
        .as_deref()
        .ok_or_else(|| io::Error::other("LowIR assembly invocation without templates"))?;
    let declared = assemblies
        .template(template)
        .map_err(io::Error::other)?
        .arguments;
    let values = function
        .arguments
        .get(arguments.start as usize..arguments.end as usize)
        .ok_or_else(|| io::Error::other("invalid LowIR assembly argument range"))?;
    if values.len() != declared as usize {
        return Err(io::Error::other(
            "LowIR assembly invocation differs from its template arity",
        ));
    }
    write!(out, "asm @asm{}(", template.0)?;
    for (index, value) in values.iter().enumerate() {
        if index != 0 {
            write!(out, ", ")?;
        }
        operand(program, function, value.operand, out)?;
    }
    write!(out, ")")
}
fn function_body(
    program: &Program,
    signature: SignatureId,
    function: &Function,
    out: &mut impl Write,
) -> io::Result<()> {
    for (index, storage) in function.slots.iter().enumerate() {
        write!(out, "  slot $s{index} : ")?;
        match storage {
            Storage::Scalar(ty) => write!(out, "{}", ty.name())?,
            Storage::Object(id) => {
                let span = function
                    .spans
                    .get(id.0 as usize)
                    .ok_or_else(|| io::Error::other("invalid LowIR object span"))?;
                write!(out, "obj<{}x{}>", span.bytes, span.align)?;
            }
        }
        writeln!(out)?;
    }
    for id in &function.order {
        let block = function
            .blocks
            .get(id.0 as usize)
            .ok_or_else(|| io::Error::other("invalid LowIR block"))?;
        writeln!(out, "  block ^b{}:", id.0)?;
        for inst in &function.instructions
            [block.instructions.start as usize..block.instructions.end as usize]
        {
            write!(out, "    ")?;
            validation::scalar_operation(function, inst).map_err(io::Error::other)?;
            super::vararg::instruction(program, function, signature, inst)
                .map_err(io::Error::other)?;
            if let Some(temp) = inst.result {
                match temp {
                    super::program::ResultId::Scalar(id) => write!(out, "%t{} = ", id.0)?,
                    super::program::ResultId::Object(id) => write!(out, "%o{} = ", id.0)?,
                }
            }
            instruction(program, signature, function, inst, out)?;
            writeln!(out)?;
        }
        write!(out, "    ")?;
        match block.terminator {
            Terminator::Jump(target) => write!(out, "jump ^b{}", target.0)?,
            Terminator::Branch { condition, yes, no } => {
                validation::scalar_operand(condition).map_err(io::Error::other)?;
                write!(out, "branch ")?;
                operand(program, function, condition, out)?;
                write!(out, ", ^b{}, ^b{}", yes.0, no.0)?;
            }
            value @ (Terminator::Return(_) | Terminator::ReturnObject { .. }) => {
                objects::returned(program, function, signature, value, out)?;
            }
            Terminator::Resume => write!(out, "resume")?,
            Terminator::Unreachable => write!(out, "unreachable")?,
        }
        writeln!(out)?;
    }
    Ok(())
}
fn result_type(function: &Function, inst: &Instruction) -> io::Result<Type> {
    let Some(super::program::ResultId::Scalar(temp)) = inst.result else {
        return Err(io::Error::other(
            "LowIR scalar instruction lacks scalar result",
        ));
    };
    function
        .temporaries
        .get(temp.0 as usize)
        .copied()
        .ok_or_else(|| io::Error::other("invalid LowIR temporary"))
}
#[expect(
    clippy::too_many_lines,
    reason = "one exhaustive dispatch spells typed LowIR instructions and their shared operand tail"
)]
fn instruction(
    program: &Program,
    signature: SignatureId,
    function: &Function,
    inst: &Instruction,
    out: &mut impl Write,
) -> io::Result<()> {
    let value = match inst.operation {
        Operation::VaStart { list } => {
            write!(out, "va_start ")?;
            list
        }
        Operation::VaArg { ty, list } => {
            write!(out, "va_arg {} ", ty.name())?;
            list
        }
        Operation::Copy(value) => {
            write!(out, "copy {} ", result_type(function, inst)?.name())?;
            value.operand
        }
        Operation::Address(value) => {
            write!(out, "addr ")?;
            value
        }
        Operation::Index {
            element,
            base,
            offset,
        } => {
            write!(out, "index {} ", element.name())?;
            operand(program, function, base, out)?;
            write!(out, ", ")?;
            offset
        }
        Operation::CopyObject {
            span,
            source,
            destination,
        } => {
            let span = function
                .spans
                .get(span.0 as usize)
                .ok_or_else(|| io::Error::other("invalid LowIR copy span"))?;
            validation::copy_source(program, function, signature, source, *span)
                .map_err(io::Error::other)?;
            write!(out, "copyobj {}x{} ", span.bytes, span.align)?;
            operand(program, function, source, out)?;
            write!(out, ", ")?;
            destination
        }
        Operation::AtomicCompareExchange {
            value,
            address,
            expected,
            ordering,
        } => {
            write!(out, "atomic_compare_exchange {} ", value.ty.name())?;
            operand(program, function, address, out)?;
            write!(out, ", ")?;
            operand(program, function, expected, out)?;
            write!(out, ", ")?;
            operand(program, function, value.operand, out)?;
            return write!(
                out,
                ", {}, {}",
                ordering.success_encoding(),
                ordering.failure_encoding()
            );
        }
        Operation::AtomicExchange {
            value,
            address,
            ordering,
        }
        | Operation::AtomicAddFetch {
            value,
            address,
            ordering,
        } => {
            let name = match inst.operation {
                Operation::AtomicExchange { .. } => "atomic_exchange",
                _ => "atomic_add_fetch",
            };
            write!(out, "{name} {} ", value.ty.name())?;
            operand(program, function, address, out)?;
            write!(out, ", ")?;
            operand(program, function, value.operand, out)?;
            return write!(out, ", {}", ordering.encoding());
        }
        Operation::AtomicLoad {
            ty,
            address,
            ordering,
        } => {
            write!(out, "atomic_load {} ", ty.name())?;
            operand(program, function, address, out)?;
            return write!(out, ", {}", ordering.encoding());
        }
        Operation::AtomicStore {
            value,
            address,
            ordering,
        } => {
            write!(out, "atomic_store {} ", value.ty.name())?;
            operand(program, function, value.operand, out)?;
            write!(out, ", ")?;
            operand(program, function, address, out)?;
            return write!(out, ", {}", ordering.encoding());
        }
        Operation::Load {
            access,
            ty,
            address,
        } => {
            write!(out, "load{} {} ", access_modifier(access), ty.name())?;
            address
        }
        Operation::Store {
            access,
            value,
            address,
        } => {
            write!(out, "store{} {} ", access_modifier(access), value.ty.name())?;
            operand(program, function, value.operand, out)?;
            write!(out, ", ")?;
            address
        }
        Operation::Unary { op, value } => {
            write!(out, "unary {} {} ", op.name(), value.ty.name())?;
            value.operand
        }
        Operation::Binary { op, left, right } => {
            write!(out, "binary {} {} ", op.name(), left.ty.name())?;
            operand(program, function, left.operand, out)?;
            write!(out, ", ")?;
            right
        }
        Operation::Compare {
            predicate,
            left,
            right,
        } => {
            write!(out, "cmp {} {} ", predicate.name(), left.ty.name())?;
            operand(program, function, left.operand, out)?;
            write!(out, ", ")?;
            right
        }
        Operation::Convert { op, value } => {
            write!(out, "convert {} ", op.name())?;
            if matches!(op, super::vocabulary::Convert::TruncExact) {
                write!(out, "exact ")?;
            }
            write!(
                out,
                "{} {} ",
                result_type(function, inst)?.name(),
                value.ty.name()
            )?;
            value.operand
        }
        Operation::Vector {
            op,
            left,
            right,
            immediate,
        } => {
            write!(out, "vector {} ", op.name())?;
            operand(program, function, left, out)?;
            if let Some(right) = right {
                write!(out, ", ")?;
                operand(program, function, right, out)?;
            }
            if op.shape().takes_immediate() {
                write!(out, ", {immediate}")?;
            }
            return Ok(());
        }
        Operation::Call { .. } => return objects::call(program, function, signature, inst, out),
        Operation::Exception(operation) => {
            return match operation {
                Exception::Try(landing) => write!(out, "eh_try ^b{}", landing.0),
                Exception::Cleanup(landing) => write!(out, "eh_cleanup ^b{}", landing.0),
                Exception::CatchAll => write!(out, "eh_catch_all, 1"),
                Exception::End => write!(out, "eh_end"),
                Exception::Pointer => write!(out, "exception ptr"),
            };
        }
        Operation::Asm {
            template,
            arguments,
        } => return invocation(program, function, template, arguments, out),
    };
    operand(program, function, value, out)
}
fn operand(
    program: &Program,
    function: &Function,
    value: Operand,
    out: &mut impl Write,
) -> io::Result<()> {
    match value {
        Operand::Temporary(id) => {
            if function.temporaries.get(id.0 as usize).is_none() {
                return Err(io::Error::other("invalid scalar temporary"));
            }
            write!(out, "%t{}", id.0)
        }
        Operand::ObjectTemporary(id) => {
            if function
                .objects
                .as_ref()
                .and_then(|objects| objects.temporaries.get(id.0 as usize))
                .and_then(|span| function.spans.get(span.0 as usize))
                .is_none()
            {
                return Err(io::Error::other("invalid object temporary"));
            }
            write!(out, "%o{}", id.0)
        }
        Operand::Parameter(index) => write!(out, "%p{index}"),
        Operand::Slot(id) => write!(out, "$s{}", id.0),
        Operand::Symbol(id) => write!(
            out,
            "@{}",
            program
                .symbols
                .get(id.0 as usize)
                .ok_or_else(|| io::Error::other("invalid LowIR symbol"))?
                .name
        ),
        Operand::Global(id) => write!(
            out,
            "@{}",
            program
                .data_target(super::data::Target::Global(id))
                .map_err(io::Error::other)?
        ),
        Operand::Literal(id) => {
            let literal = function
                .literals
                .get(id.0 as usize)
                .ok_or_else(|| io::Error::other("invalid LowIR literal"))?;
            match *literal {
                Literal::Integer(bits) => write!(out, "{bits}"),
                Literal::Null => write!(out, "nullptr"),
                Literal::F32(bits) => floating(f64::from(f32::from_bits(bits)), out),
                Literal::F64(bits) => floating(f64::from_bits(bits), out),
            }
        }
    }
}
fn access_modifier(access: Access) -> &'static str {
    match access {
        Access::Ordinary => "",
        Access::Volatile => " volatile",
    }
}
fn floating(value: f64, out: &mut impl Write) -> io::Result<()> {
    if value.is_nan() {
        write!(out, "nan")
    } else if value == f64::INFINITY {
        write!(out, "inf")
    } else if value == f64::NEG_INFINITY {
        write!(out, "-inf")
    } else {
        write!(out, "{value:.17e}")
    }
}
