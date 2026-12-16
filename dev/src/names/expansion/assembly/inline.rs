use super::{ASM_ATT, Context, EagerAction, ExpandResult, NodeId, Session, Span, Syntax, Task};
use crate::assembly::template::{ClobberAbis, Constraint, OperandClass, Template};
use crate::syntax::Children;
use std::sync::Arc;

impl Session<'_> {
    pub(super) fn inline_assembly(
        &mut self,
        task: Task,
        context: Context,
        span: Span,
        (templates, operands, options, abis): (Children, Children, u16, ClobberAbis),
        (action, legacy_diagnostic): (EagerAction, Option<&'static str>),
    ) -> ExpandResult<NodeId> {
        let file = self.graph.modules.file(task.site.file);
        let error = |message| self.error(task.site.file, span.start, message, Some(context));
        let standalone = action != EagerAction::Assembly;
        if standalone && (options & !(ASM_ATT | crate::assembly::ASM_RAW) != 0 || !abis.is_empty())
        {
            return Err(error(
                "global and naked assembly only support att_syntax and raw options",
            ));
        }
        if options & crate::assembly::ASM_MAY_UNWIND != 0 {
            if !self.graph.requests_feature("asm_unwind") {
                return Err(error(
                    "assembly option may_unwind requires feature asm_unwind",
                ));
            }
            if self.graph.source_provider()
                && self.graph.source_options.portable_bodies
                && !self.graph.source_options.source_pointer_abi
            {
                return Err(error("unwinding assembly is outside this source profile"));
            }
        }
        let mut strings = file
            .arena
            .children(templates)
            .filter_map(|node| file.unwrap(node))
            .map(|node| {
                super::super::builtins::string_arg(file, node)
                    .ok_or_else(|| error("assembly template must expand to a string literal"))
            });
        let mut text = strings
            .next()
            .transpose()?
            .ok_or_else(|| error("assembly requires at least one active template"))?;
        if let Some(message) = legacy_diagnostic.filter(|_| legacy_template(&text)) {
            return Err(error(message));
        }
        for piece in strings {
            let piece = piece?;
            if text.len() + piece.len() >= crate::assembly::template::MAX_TEMPLATE {
                return Err(error("assembly template exceeds its size limit"));
            }
            text.push('\n');
            text.push_str(&piece);
        }
        let mut constraints = Vec::new();
        let mut labels = Vec::new();
        let mut inputs = Vec::new();
        let mut outputs = Vec::new();
        let mut blocks = Vec::new();
        for node in file
            .arena
            .children(operands)
            .filter_map(|node| file.unwrap(node))
        {
            let (input, output, name, class, late) = match file.arena.node(node).kind {
                Syntax::AssemblyOperand(input, output, name, register, late) => {
                    if standalone {
                        return Err(error(
                            "global and naked assembly only support const and sym operands",
                        ));
                    }
                    (input, output, name, OperandClass::Register(register), late)
                }
                Syntax::AssemblyValueOperand(value, name, OperandClass::Label) => {
                    if standalone {
                        return Err(error(
                            "global and naked assembly only support const and sym operands",
                        ));
                    }
                    blocks.push(value);
                    (None, None, name, OperandClass::Label, false)
                }
                Syntax::AssemblyValueOperand(value, name, class) => {
                    (Some(value), None, name, class, false)
                }
                _ => unreachable!(),
            };
            let name = file.source.spelling(name);
            let name = name.strip_prefix("r#").unwrap_or(name);
            if !name.is_empty() && (labels.contains(&name) || class.explicit().is_some()) {
                return Err(error("invalid or duplicate named assembly operand"));
            }
            labels.push(name);
            inputs.extend(input);
            let discard = output.is_some_and(|node| file.source.spelling(file.span(node)) == "_");
            if let Some(place) = output.filter(|_| !discard) {
                outputs.push(place);
            }
            constraints.push(Constraint {
                class,
                input: input.is_some(),
                output: output.is_some(),
                late,
                discard,
            });
        }
        let template = Template::parse(
            &text,
            &labels,
            constraints.into_boxed_slice(),
            (
                options
                    | if action == EagerAction::NakedAssembly {
                        crate::assembly::ASM_NORETURN
                    } else {
                        0
                    },
                abis,
            ),
        )
        .map_err(error)?;
        if template.labels != 0
            && template.outputs != 0
            && !self.graph.requests_feature("asm_goto_with_outputs")
        {
            return Err(error(
                "assembly labels with outputs require feature asm_goto_with_outputs",
            ));
        }
        let templates = self
            .expansion
            .inline_assembly
            .get_or_insert_with(Box::default);
        let index = u32::try_from(templates.len())?;
        templates.push(Arc::new(template));

        let arena = &mut self.graph.modules.files[task.site.file.index()].arena;
        let inputs = arena.list(&inputs);
        let packet = arena.push(
            span,
            match action {
                EagerAction::GlobalAssembly => Syntax::GlobalAssembly(index, inputs),
                EagerAction::NakedAssembly => Syntax::NakedAssembly(index, inputs),
                _ => Syntax::InlineAssembly(index, inputs),
            },
        );
        if outputs.is_empty() && blocks.is_empty() {
            return Ok(packet);
        }
        for (index, place) in outputs.iter_mut().enumerate() {
            let word = arena.push(span, Syntax::AssemblyRegisterValue(u8::try_from(index)?));
            *place = arena.push(span, Syntax::AssemblyAssignment(*place, word));
        }
        let assignments = arena.list(&outputs);
        let outputs = arena.push(span, Syntax::AssemblyOutputs(packet, assignments));
        if blocks.is_empty() {
            Ok(outputs)
        } else {
            Ok(label_dispatch(arena, span, outputs, &blocks, options))
        }
    }
}

fn label_dispatch(
    arena: &mut crate::syntax::Arena,
    span: Span,
    packet: NodeId,
    blocks: &[NodeId],
    options: u16,
) -> NodeId {
    use crate::assembly::ASM_NORETURN;
    use crate::syntax::BlockFlavor;

    let mut arms = Vec::with_capacity(blocks.len() + 1);
    for (index, &block) in blocks.iter().enumerate() {
        let tag = arena.literals.push_u32(index as u32 + 1);
        let pattern = arena.push(span, Syntax::Literal(tag));
        let value = arena.push(span, Syntax::Statement(block, false));
        arms.push(arena.push(span, Syntax::Arm(pattern, None, value)));
    }
    let wildcard = arena.push(span, Syntax::Wildcard);
    let flavor = if options & ASM_NORETURN == 0 {
        BlockFlavor::Plain
    } else {
        BlockFlavor::AssemblyUnreachable
    };
    let default = arena.push(span, Syntax::Block(flavor, Children::default(), None));
    arms.push(arena.push(span, Syntax::Arm(wildcard, None, default)));
    let arms = arena.list(&arms);
    arena.push(span, Syntax::Match(packet, arms))
}

// The established streaming and runtime operations have stricter source
// contracts and a stable LowIR spelling. Preserve their diagnostics.
fn legacy_template(text: &str) -> bool {
    let text = text.trim_start();
    let first = text.split_ascii_whitespace().next().unwrap_or("");
    text.starts_with("/*")
        || first.starts_with("movnt")
        || first.starts_with("vmovnt")
        || first.starts_with("vfmadd")
        || matches!(first, "std" | "rep" | "pushfq" | "popfq" | "div")
}
