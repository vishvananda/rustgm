use super::{Context, ExpandResult, NodeId, Offset, Session, Span, Syntax, Task, load};
mod inline;
use super::builtins::EagerAction;
use crate::assembly::{
    ASM_ATT, ASM_MAY_UNWIND, ASM_NOMEM, ASM_NOSTACK, ASM_PRESERVES_FLAGS, ASM_PURE, ASM_READONLY,
    AssemblyRegister, BitAction, ExplicitRegister, FloatAssembly, MaskedMode, MaskedMove,
    MemoryAssembly, ScalarAssembly, StreamingMove,
};

#[derive(Clone, Copy)]
struct Operand<'a> {
    input: Option<NodeId>,
    output: Option<NodeId>,
    name: &'a str,
    class: AssemblyRegister,
}

type AssemblyResult = std::result::Result<Expansion, &'static str>;

fn validate_assembly_operands(
    file: &load::File,
    operands: crate::syntax::Children,
) -> std::result::Result<(), (Offset, &'static str)> {
    let (mut before, mut after) = (0, 0);
    let mut seen_named_or_explicit = false;
    for operand in file.arena.children(operands) {
        let node = file.arena.node(operand);
        let (name, register) = match node.kind {
            Syntax::AssemblyOperand(_, _, name, class, _) => (name, class.explicit()),
            Syntax::AssemblyValueOperand(_, name, _) => (name, None),
            _ => unreachable!(),
        };
        if name.start != name.end || register.is_some() {
            seen_named_or_explicit = true;
        } else if seen_named_or_explicit {
            return Err((
                node.span.start,
                "positional assembly operands must precede named and explicit register operands",
            ));
        }
        let (Syntax::AssemblyOperand(input, output, _, _, late), Some(register)) =
            (node.kind, register)
        else {
            continue;
        };
        if register.reserved() {
            return Err((
                node.span.start,
                "reserved x86-64 register cannot be used as an assembly operand",
            ));
        }
        if let Some(message) = register.clobber_only()
            && (input.is_some()
                || output.is_none_or(|output| file.source.spelling(file.span(output)) != "_"))
        {
            return Err((node.span.start, message));
        }
        let bit = register.overlap_bit();
        let live_before = input.is_some() || output.is_some() && !late;
        if live_before && before & bit != 0 || output.is_some() && after & bit != 0 {
            return Err((
                node.span.start,
                "assembly operands overlap the same explicit register",
            ));
        }
        if live_before {
            before |= bit;
        }
        if output.is_some() {
            after |= bit;
        }
    }
    Ok(())
}

fn take_operands<'a, const N: usize>(
    operands: &mut impl Iterator<Item = Operand<'a>>,
) -> Result<[Operand<'a>; N], &'static str> {
    let mut next = || operands.next().ok_or("missing assembly operand");
    let mut inputs = [next()?; N];
    for input in inputs.iter_mut().skip(1) {
        *input = next()?;
    }
    Ok(inputs)
}

fn operand_number(index: usize) -> Result<u8, &'static str> {
    u8::try_from(index).map_err(|_| "assembly operand limit exceeded")
}

struct Expansion {
    expression: Syntax,
    outputs: Outputs,
}

enum Outputs {
    None,
    Single(NodeId),
    Words {
        places: [(u8, NodeId); 4],
        count: u8,
        wide: bool,
    },
    Pointers {
        places: [(u8, NodeId); 4],
        count: u8,
    },
    Registers {
        places: [(u8, NodeId); 4],
        count: u8,
    },
}

impl Session<'_> {
    pub(super) fn assembly_output(
        &mut self,
        task: Task,
        context: Context,
        input: NodeId,
        action: EagerAction,
    ) -> ExpandResult<NodeId> {
        let file = self.graph.modules.file(task.site.file);
        let span = self.expansion.calls[context as usize - 1].original;
        let error = |message| self.error(task.site.file, span.start, message, Some(context));
        let Syntax::AssemblyArguments(templates, operands, options, abis) =
            file.arena.node(input).kind
        else {
            unreachable!()
        };
        if let Err((at, message)) = validate_assembly_operands(file, operands) {
            return Err(self.error(task.site.file, at, message, None));
        }
        if action != EagerAction::Assembly {
            return self.inline_assembly(
                task,
                context,
                span,
                (templates, operands, options, abis),
                (action, None),
            );
        }
        // The portable source profiles retain the original typed streaming
        // opcode and its checked effects on the metadata wire.
        let generic_stream = !self.graph.source_options.bodies.portable
            && file.arena.children(templates).len() == 1
            && file
                .arena
                .child_at(templates, 0)
                .and_then(|node| super::builtins::string_arg(file, node))
                .is_some_and(|text| text.split_ascii_whitespace().next() == Some("movntps"));
        if generic_stream
            || options & ASM_MAY_UNWIND != 0
            || !abis.is_empty()
            || file
                .arena
                .children(operands)
                .any(|node| matches!(file.arena.node(node).kind, Syntax::AssemblyValueOperand(..)))
        {
            return self.inline_assembly(
                task,
                context,
                span,
                (templates, operands, options, abis),
                (action, None),
            );
        }
        let template_list = templates;
        let mut templates = file.arena.children(templates);
        let operand_list = operands;
        let mut operands = file.arena.children(operands).map(|node| {
            let Syntax::AssemblyOperand(input, output, label, class, _) =
                file.arena.node(node).kind
            else {
                unreachable!()
            };
            let label = file.source.spelling(label);
            Operand {
                input,
                output,
                name: label.strip_prefix("r#").unwrap_or(label),
                class,
            }
        });
        let template_count = templates.len();
        let mut template = || {
            super::builtins::string_arg(file, templates.next().ok_or("missing assembly template")?)
                .ok_or("assembly template must expand to a string literal")
        };
        let expansion = match (template_count, operands.len()) {
            (11, 5) => match take_operands(&mut operands) {
                Ok(inputs) => repeated_backward(&mut template, inputs, options, file, operand_list),
                Err(message) => Err(message),
            },
            (1, 1 | 2) if options == 0 => template().and_then(|text| {
                let inputs = [operands.next(), operands.next()];
                register_barrier(&text, inputs, file)
            }),
            (1, 1) => template().and_then(|text| {
                float_assembly(&text, take_operands::<1>(&mut operands)?, options)
            }),
            (1, 2) => {
                template().and_then(|text| streaming(&text, take_operands(&mut operands)?, options))
            }
            (1, 3) => template().and_then(|text| {
                let operands = take_operands(&mut operands)?;
                if text.trim_start().starts_with("div ") {
                    divide_wide(&text, operands, options)
                } else if text.trim_start().starts_with("vfmadd") {
                    float_assembly(&text, operands, options)
                } else if text.trim_start().starts_with("rep ") {
                    repeated_forward(&text, operands, options, file, operand_list)
                } else {
                    masked(&text, operands, options)
                }
            }),
            (2, 1) => template().and_then(|first| {
                flags(
                    &first,
                    &template()?,
                    operands.next().ok_or("missing flags operand")?,
                    options,
                )
            }),
            (2, 3) => template().and_then(|first| {
                bit(&first, &template()?, take_operands(&mut operands)?, options)
            }),
            (3, 4) => template().and_then(|first| {
                cpuid(
                    [&first, &template()?, &template()?],
                    take_operands(&mut operands)?,
                    options,
                )
            }),
            _ => Err("assembly templates and operands are outside the supported x86 forms"),
        };
        drop(templates);
        drop(operands);
        let expansion = match expansion {
            Ok(expansion) => expansion,
            Err(message) => {
                return self.inline_assembly(
                    task,
                    context,
                    span,
                    (template_list, operand_list, options, abis),
                    (
                        action,
                        self.graph.source_options.bodies.portable.then_some(message),
                    ),
                );
            }
        };
        let named = |output| {
            matches!(
                file.arena.node(output).kind,
                Syntax::Name | Syntax::Path(..)
            )
        };
        let places_valid = match expansion.outputs {
            Outputs::None => true,
            Outputs::Single(place) => named(place),
            Outputs::Words { places, count, .. }
            | Outputs::Pointers { places, count }
            | Outputs::Registers { places, count } => places[..usize::from(count)]
                .iter()
                .all(|&(_, place)| named(place)),
        };
        if !places_valid {
            return Err(error("assembly output requires a named place"));
        }
        let arena = &mut self.graph.modules.files[task.site.file.index()].arena;
        let expression = if let Syntax::MemoryAssembly(op, operands, order) = expansion.expression {
            let mut inputs = [input; 5];
            for (slot, operand) in inputs.iter_mut().zip(arena.children(operands)) {
                let Syntax::AssemblyOperand(Some(input), ..) = arena.node(operand).kind else {
                    unreachable!()
                };
                *slot = input;
            }
            Syntax::MemoryAssembly(op, arena.list(&inputs[..op.operands().len()]), order)
        } else {
            expansion.expression
        };
        let result = arena.push(span, expression);
        Ok(match expansion.outputs {
            Outputs::None => result,
            Outputs::Single(place) => arena.push(span, Syntax::AssemblyAssignment(place, result)),
            Outputs::Words { places, count, .. }
            | Outputs::Pointers { places, count }
            | Outputs::Registers { places, count } => {
                let count = usize::from(count);
                let mut assignments = places.map(|(_, place)| place);
                for (slot, &(index, place)) in assignments.iter_mut().zip(&places[..count]) {
                    let word = match expansion.outputs {
                        Outputs::Words { wide, .. } => Syntax::AssemblyWord(index, wide),
                        Outputs::Pointers { .. } => Syntax::AssemblyPointer(index),
                        Outputs::Registers { .. } => Syntax::AssemblyRegisterValue(index),
                        _ => unreachable!(),
                    };
                    let word = arena.push(span, word);
                    *slot = arena.push(span, Syntax::AssemblyAssignment(place, word));
                }
                let assignments = arena.list(&assignments[..count]);
                arena.push(span, Syntax::AssemblyOutputs(result, assignments))
            }
        })
    }
}

fn register_barrier(
    template: &str,
    operands: [Option<Operand<'_>>; 2],
    file: &load::File,
) -> AssemblyResult {
    let args = operands.iter().flatten().count();
    let Some(mut comment) = template
        .trim()
        .strip_prefix("/*")
        .and_then(|text| text.strip_suffix("*/"))
    else {
        return Err("streaming assembly requires options");
    };
    if comment.contains("*/") || comment.contains('\0') {
        return Err("malformed assembly comment");
    }
    let mut used = 0;
    let mut next = 0;
    while let Some(start) = comment.find(['{', '}']) {
        let brace = comment.as_bytes()[start];
        comment = &comment[start + 1..];
        if comment.as_bytes().first() == Some(&brace) {
            // Escaped braces are literal text, even around a real operand.
            comment = &comment[1..];
            continue;
        }
        if brace == b'}' {
            return Err("malformed assembly comment");
        }
        let Some((placeholder, tail)) = comment.split_once('}') else {
            return Err("malformed assembly comment");
        };
        let (position, modifier) = placeholder.split_once(':').unwrap_or((placeholder, ""));
        // A register spelling inside a comment has no machine effect.
        if !matches!(modifier.trim_end(), "" | "l" | "x" | "e" | "r") {
            return Err("invalid assembly comment operand");
        }
        let index = match position.trim_end() {
            "" => {
                let index = next;
                next += 1;
                Some(index)
            }
            digits if digits.bytes().all(|byte| byte.is_ascii_digit()) => {
                digits.parse::<usize>().ok()
            }
            _ => None,
        };
        let Some(index) = index.filter(|&index| index < args) else {
            return Err("invalid assembly comment operand");
        };
        used |= 1 << index;
        comment = tail;
    }
    if used != (1 << args) - 1 {
        return Err("assembly comment must reference each register operand");
    }
    let mut inputs = [None; 2];
    let first = operands[0]
        .and_then(|operand| operand.output)
        .ok_or("assembly comment requires tied register operands")?;
    let mut places = [(0, first); 4];
    for (index, operand) in operands.into_iter().flatten().enumerate() {
        let (Some(input), Some(output)) = (operand.input, operand.output) else {
            return Err("assembly comment requires tied register operands");
        };
        if operand.class != AssemblyRegister::General
            || !operand.name.is_empty()
            || file.span(input) != file.span(output)
            || !matches!(file.arena.node(input).kind, Syntax::Name | Syntax::Path(..))
        {
            return Err("assembly comment requires tied register operands");
        }
        inputs[index] = Some(input);
        places[index] = (operand_number(index)?, output);
    }
    Ok(Expansion {
        expression: Syntax::ScalarAssembly(
            ScalarAssembly::RegisterBarrier { pair: args == 2 },
            inputs,
            false,
        ),
        outputs: Outputs::Registers {
            places,
            count: operand_number(args)?,
        },
    })
}

fn streaming(template: &str, [first, second]: [Operand<'_>; 2], options: u16) -> AssemblyResult {
    if first.name == second.name {
        return Err("duplicate assembly operand name");
    }
    let (mnemonic, address, value, load) = streaming_move(template)
        .ok_or("assembly template is outside the supported streaming move forms")?;
    let (value, modifier) = value
        .split_once(':')
        .map_or((value, None), |(name, modifier)| (name, Some(modifier)));
    let address_first = if (first.name, second.name) == (address, value) {
        true
    } else if (second.name, first.name) == (address, value) {
        false
    } else {
        return Err("streaming assembly must reference each named operand");
    };
    let (address, value) = if address_first {
        (first, second)
    } else {
        (second, first)
    };
    let opcode = StreamingMove::resolve(mnemonic, modifier, value.class, load).ok_or(
        "assembly instruction or register view is outside the supported streaming move forms",
    )?;
    let required_options = ASM_NOSTACK
        | ASM_PRESERVES_FLAGS
        | if opcode.describe().pure {
            ASM_PURE | ASM_READONLY
        } else {
            0
        };
    if options != required_options {
        return Err("streaming assembly requires options for its memory and register effects");
    }
    let value_class = opcode.describe().operand.register();
    if address.class != AssemblyRegister::General || value.class != value_class {
        return Err(if value_class == AssemblyRegister::Xmm {
            "streaming assembly requires reg address and xmm_reg value"
        } else {
            "streaming assembly register classes disagree with its instruction"
        });
    }
    match (
        load,
        address.input,
        address.output,
        value.input,
        value.output,
    ) {
        (true, Some(address), None, None, Some(place)) => Ok(Expansion {
            expression: Syntax::StreamingLoad(opcode, address),
            outputs: Outputs::Single(place),
        }),
        (false, Some(pointer), None, Some(data), None) => Ok(Expansion {
            expression: Syntax::StreamingStore(
                opcode,
                if address_first {
                    [pointer, data]
                } else {
                    [data, pointer]
                },
                address_first,
            ),
            outputs: Outputs::None,
        }),
        _ => Err("streaming assembly operand direction disagrees with its instruction"),
    }
}

fn placeholder(text: &str) -> Option<&str> {
    text.trim().strip_prefix('{')?.strip_suffix('}')
}

fn streaming_move(template: &str) -> Option<(&str, &str, &str, bool)> {
    let (before, rest) = template.trim().split_once('[')?;
    let (mnemonic, leading_operand) = before.split_once(char::is_whitespace)?;
    let (address, trailing_operand) = rest.split_once(']')?;
    let address = placeholder(address)?;
    let address = address.strip_suffix(":r").unwrap_or(address);
    let (leading, trailing) = (leading_operand.trim(), trailing_operand.trim());
    if leading.is_empty() {
        Some((
            mnemonic,
            address,
            placeholder(trailing.strip_prefix(',')?)?,
            false,
        ))
    } else if trailing.is_empty() {
        Some((
            mnemonic,
            address,
            placeholder(leading.strip_suffix(',')?)?,
            true,
        ))
    } else {
        None
    }
}

fn masked(template: &str, operands: [Operand<'_>; 3], options: u16) -> AssemblyResult {
    use MaskedMode::{Store, Zero};
    let (mnemonic, names, mode) =
        masked_operands(template).ok_or("malformed masked assembly template")?;
    let op =
        MaskedMove::resolve(mnemonic, mode).ok_or("unsupported masked assembly instruction")?;
    let memory_options = if mode == Store {
        0
    } else {
        ASM_PURE | ASM_READONLY
    };
    if options != ASM_NOSTACK | ASM_PRESERVES_FLAGS | memory_options {
        return Err("masked assembly options disagree with its memory and register effects");
    }
    let mut inputs = [None; 3];
    let mut order = 0u8;
    let mut count = 0;
    let mut seen = 0u8;
    let mut outputs = Outputs::None;
    for operand in operands {
        let role = names
            .iter()
            .position(|&name| name == operand.name)
            .ok_or("masked assembly must reference each named operand")?;
        if seen & (1 << role) != 0 {
            return Err("duplicate masked assembly operand");
        }
        seen |= 1 << role;
        let (class, input, output) = match role {
            0 => (AssemblyRegister::General, true, false),
            1 => (AssemblyRegister::Mask, true, false),
            2 => (AssemblyRegister::Xmm, mode != Zero, mode != Store),
            _ => unreachable!(),
        };
        if (
            operand.class,
            operand.input.is_some(),
            operand.output.is_some(),
        ) != (class, input, output)
        {
            return Err(
                "masked assembly operand direction or register class disagrees with its instruction",
            );
        }
        if let Some(input) = operand.input {
            inputs[count] = Some(input);
            order |= operand_number(role)? << (2 * count);
            count += 1;
        }
        if let Some(output) = operand.output {
            outputs = Outputs::Single(output);
        }
    }
    Ok(Expansion {
        expression: Syntax::MaskedAssembly(op, inputs, order),
        outputs,
    })
}

fn masked_operands(template: &str) -> Option<(&str, [&str; 3], MaskedMode)> {
    let (mnemonic, operands) = template.trim().split_once(char::is_whitespace)?;
    let (before, memory) = operands.split_once('[')?;
    let (address, after) = memory.split_once(']')?;
    let address = placeholder(address)?;
    let before = before.trim();
    if before.is_empty() {
        let (mask, vector) = after.split_once(',')?;
        let mask = mask.trim().strip_prefix("{{{")?.strip_suffix("}}}")?;
        Some((
            mnemonic,
            [address, mask, placeholder(vector)?],
            MaskedMode::Store,
        ))
    } else if after.trim().is_empty() {
        let (vector, tail) = before.strip_suffix(',')?.split_once("{{{")?;
        let (mask, zero) = tail.split_once("}}}")?;
        let mode = match zero.trim() {
            "" => MaskedMode::Merge,
            "{{z}}" => MaskedMode::Zero,
            _ => return None,
        };
        Some((mnemonic, [address, mask, placeholder(vector)?], mode))
    } else {
        None
    }
}

fn flags(first: &str, last: &str, operand: Operand<'_>, options: u16) -> AssemblyResult {
    if options != ASM_NOMEM | ASM_ATT
        || operand.class != AssemblyRegister::General
        || !operand.name.is_empty()
    {
        return Err(
            "flags assembly requires a positional reg operand and options(nomem, att_syntax)",
        );
    }
    let operation = match (first.trim(), last.trim(), operand.input, operand.output) {
        ("pushfq", "pop {}" | "popq {}", None, Some(_)) => ScalarAssembly::ReadFlags,
        ("push {}" | "pushq {}", "popfq", Some(_), None) => ScalarAssembly::WriteFlags,
        _ => return Err("unsupported x86-64 flags assembly"),
    };
    let inputs = [operand.input, None];
    Ok(Expansion {
        expression: Syntax::ScalarAssembly(operation, inputs, false),
        outputs: operand.output.map_or(Outputs::None, Outputs::Single),
    })
}

fn bit(first: &str, last: &str, operands: [Operand<'_>; 3], options: u16) -> AssemblyResult {
    use BitAction::{Complement, Reset, Set, Test};
    let (mnemonic, args) = first
        .trim()
        .split_once(char::is_whitespace)
        .ok_or("malformed bit test assembly template")?;
    let (action, wide) = match mnemonic {
        "btl" => (Test, false),
        "btq" => (Test, true),
        "btsl" => (Set, false),
        "btsq" => (Set, true),
        "btrl" => (Reset, false),
        "btrq" => (Reset, true),
        "btcl" => (Complement, false),
        "btcq" => (Complement, true),
        _ => return Err("unsupported x86 bit assembly instruction"),
    };
    let names = bit_bindings(args, last, wide).ok_or("malformed bit test assembly operands")?;
    let mut indices = [0; 3];
    for (slot, name) in indices.iter_mut().zip(names) {
        *slot = operands
            .iter()
            .position(|operand| operand.name == name)
            .ok_or("bit test assembly must reference each named operand")?;
    }
    let [address, index, output] = indices;
    let invalid =
        "bit test assembly requires matching memory effects, reg inputs and a reg_byte output";
    let place = operands[output].output.ok_or(invalid)?;
    let memory_options = if action == Test {
        ASM_PURE | ASM_READONLY
    } else {
        0
    };
    if options != ASM_ATT | ASM_NOSTACK | memory_options
        || address == index
        || operands[output].input.is_some()
        || operands[output].class != AssemblyRegister::Byte
        || [address, index].into_iter().any(|i| {
            let operand = operands[i];
            operand.output.is_some()
                || operand.input.is_none()
                || operand.class != AssemblyRegister::General
        })
    {
        return Err(invalid);
    }
    let invert = index < address;
    let input_order = if invert {
        [index, address]
    } else {
        [address, index]
    };
    let inputs = input_order.map(|i| operands[i].input);
    Ok(Expansion {
        expression: Syntax::ScalarAssembly(ScalarAssembly::Bit(action, wide), inputs, invert),
        outputs: Outputs::Single(place),
    })
}

fn cpuid(templates: [&str; 3], operands: [Operand<'_>; 4], options: u16) -> AssemblyResult {
    use AssemblyRegister::{Eax, Ecx, Edx, General};
    if templates.map(str::trim) != ["mov {0:r}, rbx", "cpuid", "xchg {0:r}, rbx"] {
        return Err("unsupported CPUID assembly template");
    }
    if options != ASM_NOSTACK | ASM_PRESERVES_FLAGS
        || operands[0].class != General
        || operands.iter().any(|operand| !operand.name.is_empty())
    {
        return Err(
            "CPUID assembly requires a positional reg output, fixed registers and preserving options",
        );
    }
    let mut registers = 0u8;
    let mut inputs = [None; 2];
    let mut count = 0;
    let mut reverse = false;
    let empty = (
        0,
        operands[0]
            .output
            .ok_or("CPUID scratch operand must be an output")?,
    );
    let mut outputs = [empty; 4];
    for (position, operand) in operands.into_iter().enumerate() {
        let index = match (operand.class, operand.input) {
            (General, None) => 1,
            (Eax, Some(_)) => 0,
            (Ecx, Some(_)) => 2,
            (Edx, None) => 3,
            _ => return Err("invalid CPUID input or output register"),
        };
        let register = 1 << index;
        if registers & register != 0 {
            return Err("duplicate CPUID operand register");
        }
        registers |= register;
        outputs[position] = (
            index,
            operand
                .output
                .ok_or("CPUID operand is missing its output place")?,
        );
        if let Some(input) = operand.input {
            reverse |= count == 0 && index == 2;
            inputs[count] = Some(input);
            count += 1;
        }
    }
    Ok(Expansion {
        expression: Syntax::CpuId(inputs.map(Option::unwrap), reverse),
        outputs: Outputs::Words {
            places: outputs,
            count: 4,
            wide: false,
        },
    })
}

fn divide_wide(template: &str, operands: [Operand<'_>; 3], options: u16) -> AssemblyResult {
    use AssemblyRegister::General;
    let divisor = template.trim().strip_prefix("div").and_then(placeholder);
    if !matches!(divisor, Some("" | "0" | "0:r")) || options != ASM_PURE | ASM_NOMEM | ASM_NOSTACK {
        return Err(
            "wide division requires a positional reg divisor and options(pure, nomem, nostack)",
        );
    }
    let mut order = 0;
    let mut seen = 0;
    let first = operands[0].input.ok_or("wide division requires inputs")?;
    let mut inputs = [first; 3];
    let mut places = [(0, first); 4];
    let mut count = 0;
    for (index, operand) in operands.iter().enumerate() {
        // Rust names one general register by each of its spellings ("ax",
        // "eax" and "rax"); the operand type, checked as u64 for this packet,
        // selects the width.
        let fixed = operand
            .class
            .explicit()
            .filter(|register| register.class() == General)
            .map(ExplicitRegister::number);
        let role = match (operand.class, fixed, operand.output, operand.name) {
            (General, _, None, "") => 0,
            (_, Some(0), Some(place), "") => {
                places[count] = (0, place);
                count += 1;
                1
            }
            (_, Some(2), Some(place), "") => {
                places[count] = (1, place);
                count += 1;
                2
            }
            _ => return Err("wide division requires fixed rax and rdx input-output operands"),
        };
        if seen & (1 << role) != 0 {
            return Err("wide division requires one input in each register");
        }
        inputs[index] = operand
            .input
            .ok_or("wide division requires one input in each register")?;
        seen |= 1 << role;
        order |= role << (2 * index);
    }
    Ok(Expansion {
        expression: Syntax::DivideWide(inputs, order),
        outputs: Outputs::Words {
            places,
            count: 2,
            wide: true,
        },
    })
}

fn float_assembly<const N: usize>(
    template: &str,
    operands: [Operand<'_>; N],
    options: u16,
) -> AssemblyResult {
    let (mnemonic, text) = template
        .trim()
        .split_once(char::is_whitespace)
        .ok_or("malformed floating-point assembly")?;
    let op = FloatAssembly::named(mnemonic)
        .filter(|op| op.inputs() == N)
        .ok_or("unsupported floating-point assembly instruction")?;
    if options != ASM_PURE | ASM_NOMEM | ASM_NOSTACK {
        return Err("floating-point assembly requires options(pure, nomem, nostack)");
    }
    let mut placeholders = text.split(',');
    let destination = placeholders
        .next()
        .and_then(placeholder)
        .ok_or("expected an assembly destination")?;
    if (N == 1 || op.fma4()) && placeholders.next().and_then(placeholder) != Some(destination) {
        return Err("floating-point assembly must tie the destination and first input");
    }
    let mut names = [destination; 3];
    for name in &mut names[1..N] {
        *name = placeholders
            .next()
            .and_then(placeholder)
            .ok_or("expected a named floating-point input")?;
    }
    if placeholders.next().is_some() {
        return Err("too many floating-point assembly inputs");
    }
    let mut inputs = [None; 3];
    let mut order = 0u8;
    let mut seen = 0u8;
    let mut output = None;
    for (index, operand) in operands.into_iter().enumerate() {
        let role = names[..N]
            .iter()
            .position(|&name| !name.is_empty() && name == operand.name)
            .ok_or("floating-point assembly must reference each named operand")?;
        if seen & (1 << role) != 0
            || operand.class != AssemblyRegister::Xmm
            || operand.input.is_none()
            || operand.output.is_some() != (role == 0)
        {
            return Err(
                "floating-point assembly requires distinct xmm_reg operands and a tied output",
            );
        }
        seen |= 1 << role;
        inputs[index] = operand.input;
        order |= operand_number(role)? << (2 * index);
        output = output.or(operand.output);
    }
    Ok(Expansion {
        expression: Syntax::FloatAssembly(op, inputs, order),
        outputs: Outputs::Single(output.ok_or("floating-point assembly requires a tied output")?),
    })
}

mod memory;
use memory::{repeated_backward, repeated_forward};

fn bit_bindings<'a>(args: &'a str, last: &'a str, wide: bool) -> Option<[&'a str; 3]> {
    let (index, address) = args.split_once(',')?;
    let index = placeholder(index)?;
    let (name, modifier) = index
        .split_once(':')
        .map_or((index, None), |(name, modifier)| (name, Some(modifier)));
    if !matches!(
        (wide, modifier),
        (true, None | Some("r")) | (false, Some("e"))
    ) {
        return None;
    }
    let address = address.trim().strip_prefix('(')?.strip_suffix(')')?;
    let output = last.trim().strip_prefix("setc ")?;
    Some([placeholder(address)?, name, placeholder(output)?])
}
