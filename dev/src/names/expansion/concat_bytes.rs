use crate::literal::number::IntType;
use crate::literal::{Literal, StringKind};
use crate::syntax::Children;

use super::{Context, ExpandResult, NodeId, Session, Syntax, Task, load};

impl Session<'_> {
    pub(super) fn concat_bytes(
        &self,
        task: Task,
        context: Context,
        arguments: Children,
    ) -> ExpandResult<Vec<u8>> {
        let id = task.site.file;
        let file = self.graph.modules.file(id);
        let mut bytes = Vec::new();
        for node in file.arena.children(arguments) {
            let offset = file.span(node).start;
            let diagnostic = |message| self.error(id, offset, message, Some(context));
            match file.arena.node(node).kind {
                Syntax::Array(elements) => {
                    for element in file.arena.children(elements) {
                        let byte = array_element(file, element).ok_or_else(|| {
                            self.error(id, file.span(element).start, "byte array requires literal u8 elements", Some(context))
                        })?;
                        bytes.push(byte);
                    }
                }
                Syntax::Repeat(element, count) => {
                    let byte = array_element(file, element).ok_or_else(|| diagnostic("byte repetition requires a literal u8"))?;
                    let count = file.arena.node(count).kind;
                    let count = match count {
                        Syntax::Literal(literal) => file.arena.literals.with(&file.source, literal, |literal| {
                            match literal {
                                Literal::Integer(value) => usize::try_from(value.magnitude()).ok(),
                                _ => None,
                            }
                        }),
                        _ => None,
                    }.ok_or_else(|| diagnostic("byte repetition requires a literal count"))?;
                    let end = bytes.len().checked_add(count).filter(|&len| u32::try_from(len).is_ok())
                        .ok_or_else(|| diagnostic("concatenated byte string exceeds source size limit"))?;
                    bytes.try_reserve(count).map_err(|_| diagnostic("could not allocate concatenated byte string"))?;
                    bytes.resize(end, byte);
                }
                Syntax::Literal(literal) => file.arena.literals.with(&file.source, literal, |literal| {
                    match literal {
                        Literal::Byte(value) => bytes.push(*value),
                        Literal::String(StringKind::Bytes, value) => bytes.extend_from_slice(value),
                        _ => return Err(diagnostic("concat_bytes requires byte literals, byte strings, or byte arrays")),
                    }
                    Ok(())
                })?,
                _ => return Err(diagnostic("concat_bytes requires byte literals, byte strings, or byte arrays")),
            }
        }
        Ok(bytes)
    }
}

fn array_element(file: &load::File, node: NodeId) -> Option<u8> {
    let Syntax::Literal(literal) = file.arena.node(node).kind else {
        return None;
    };
    file.arena
        .literals
        .with(&file.source, literal, |literal| match literal {
            Literal::Byte(value) => Some(*value),
            Literal::Integer(value) if matches!(value.suffix, None | Some(IntType::U8)) => {
                u8::try_from(value.magnitude()).ok()
            }
            _ => None,
        })
}
