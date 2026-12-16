use super::{
    ASM_NOSTACK, ASM_PRESERVES_FLAGS, AssemblyRegister, AssemblyResult, Expansion, MemoryAssembly,
    Operand, Outputs, Syntax, load, placeholder,
};
use crate::assembly::MemoryInstruction;
use crate::syntax::Children;

pub(super) fn repeated_forward(
    template: &str,
    operands: [Operand<'_>; 3],
    options: u16,
    file: &load::File,
    inputs: Children,
) -> AssemblyResult {
    use MemoryInstruction::{MoveBytes, MoveWords, StoreBytes, StoreWords};
    let op = match template.trim() {
        "rep movsb" | "rep movsb [rdi], [rsi]" => MoveBytes,
        "rep movsq" => MoveWords,
        "rep stosb" | "rep stosb [rdi], al" => StoreBytes,
        "rep stosq" => StoreWords,
        _ => return Err("unsupported x86 repeat instruction"),
    };
    if options != ASM_NOSTACK | ASM_PRESERVES_FLAGS {
        return Err("forward repeat assembly requires options(nostack, preserves_flags)");
    }
    repeated_operands(op, operands, file, inputs, None)
}

pub(super) fn repeated_backward(
    template: &mut impl FnMut() -> std::result::Result<String, &'static str>,
    operands: [Operand<'_>; 5],
    options: u16,
    file: &load::File,
    inputs: Children,
) -> AssemblyResult {
    if options != ASM_NOSTACK {
        return Err("backward repeat assembly requires options(nostack)");
    }
    for expected in ["std", "rep movsb", "sub rsi, 7", "sub rdi, 7"] {
        if template()?.trim() != expected {
            return Err("unsupported backward x86 repeat sequence");
        }
    }
    let word = template()?;
    let word = word
        .trim()
        .strip_prefix("mov rcx, ")
        .and_then(placeholder)
        .and_then(|name| name.strip_suffix(":r"))
        .ok_or("expected a named x86 repeat word count")?;
    for expected in ["rep movsq", "add rsi, 7", "add rdi, 7"] {
        if template()?.trim() != expected {
            return Err("unsupported backward x86 repeat sequence");
        }
    }
    let leading = template()?;
    let leading = leading
        .trim()
        .strip_prefix("mov ecx, ")
        .and_then(placeholder)
        .and_then(|name| name.strip_suffix(":e"))
        .ok_or("expected a named x86 repeat byte count")?;
    if leading == word || template()?.trim() != "rep movsb" || template()?.trim() != "cld" {
        return Err("unsupported backward x86 repeat sequence");
    }
    repeated_operands(
        MemoryInstruction::MoveBackward,
        operands,
        file,
        inputs,
        Some((leading, word)),
    )
}

fn repeated_operands<const N: usize>(
    op: MemoryInstruction,
    operands: [Operand<'_>; N],
    file: &load::File,
    inputs: Children,
    names: Option<(&str, &str)>,
) -> AssemblyResult {
    use AssemblyRegister::{Al, Ecx, General, Rax, Rcx, Rdi, Rsi};
    let mut order = 0;
    let mut seen = 0u8;
    let mut places = [(
        0,
        operands[0].input.ok_or("repeat assembly requires inputs")?,
    ); 4];
    let mut count = 0;
    let mut retained = 0u8;
    for (index, operand) in operands.iter().enumerate() {
        let role: u8 = match (operand.class, operand.name) {
            (Ecx | Rcx, "") => 0,
            (Rdi, "") => 1,
            (Rsi, "") if op.output_mask() != 1 => 2,
            (Rax | Al, "") if op.output_mask() == 1 => 2,
            (General, name) if names.is_some_and(|(leading, _)| name == leading) => 3,
            (General, name) if names.is_some_and(|(_, word)| name == word) => 4,
            _ => return Err("invalid x86 repeat operand register"),
        };
        if seen & (1 << role) != 0 || operand.input.is_none() {
            return Err("repeat assembly requires one input for each operand");
        }
        seen |= 1 << role;
        order |= u16::from(role) << (3 * index);
        let pointer = matches!(operand.class, Rdi | Rsi);
        let discard = operand
            .output
            .is_some_and(|output| file.source.spelling(file.arena.node(output).span) == "_");
        match (pointer, operand.class, operand.output, discard) {
            (true, _, Some(_), true)
            | (false, Ecx | Rcx | Al, Some(_), true)
            | (false, Rax | General, None, false) => {}
            (true, _, Some(place), false) if op.output_mask() != 0 => {
                places[count] = (role - 1, place);
                retained |= 1 << (role - 1);
                count += 1;
            }
            _ => return Err("invalid x86 repeat operand output"),
        }
        if operand.class == Al && op != MemoryInstruction::StoreBytes {
            return Err("al fill requires a repeated byte store");
        }
    }
    if retained == 2 {
        places[0].0 = 0;
    }
    Ok(Expansion {
        expression: Syntax::MemoryAssembly(MemoryAssembly::new(op, retained), inputs, order),
        outputs: if count == 0 {
            Outputs::None
        } else {
            Outputs::Pointers {
                places,
                count: super::operand_number(count)?,
            }
        },
    })
}
