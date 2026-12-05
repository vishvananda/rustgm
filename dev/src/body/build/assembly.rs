//! A real asm effect retains inputs and ordered output stores without native substitution.
use super::{
    Builder, DefId, DefKind, Error, Kind, List, NodeId, Rvalue, Target, ValueId, ValueList, Work,
};
use crate::{
    body::assembly::{Instruction, Operand, OperandClass, Payload, Piece, Template},
    syntax::assembly::{self, Direction},
    types::{Primitive, TypeId},
};
impl Builder<'_> {
    pub(super) fn assembly_read_place(&mut self, node: NodeId) -> Result<(), Error> {
        let place = self.pop_place(node)?;
        self.scratch.places.push(place);
        if let Some(place) = place
            && self.current.is_some()
        {
            let value = self.evaluate(node, self.ty(node)?, Rvalue::Read(place))?;
            self.save(node, value)?;
        }
        Ok(())
    }

    pub(super) fn assembly_children(&mut self, args: List) -> Result<(), Error> {
        let unit = self.report.package.unit(self.source.file);
        for &arg in unit.configured.ast.list(args).iter().rev() {
            if let Kind::AssemblyOperand {
                input,
                output,
                direction,
                ..
            } = unit.configured.ast.node(arg).kind
            {
                if direction == Direction::Label {
                    continue;
                }
                if input.is_some() && input == output {
                    if let Some(place) = input {
                        self.scratch.work.push(Work::AssemblyReadPlace(place));
                        self.scratch.work.push(Work::Place(place));
                    }
                } else {
                    if let Some(output) = output {
                        self.scratch.work.push(Work::Place(output));
                    }
                    if let Some(input) = input
                        && (direction != Direction::Sym || self.assembly_static(input)?.is_none())
                    {
                        self.scratch.work.push(Work::Enter(input));
                    }
                }
            }
        }
        Ok(())
    }
    fn assembly_static(&self, node: NodeId) -> Result<Option<DefId>, Error> {
        Ok(match self.fact(node)?.reference {
            Some(Target::Definition(id))
                if self.report.resolution.definitions[id.0 as usize].kind == DefKind::Static =>
            {
                Some(id)
            }
            _ => None,
        })
    }
    pub(super) fn finish_assembly(&mut self, node: NodeId, args: List) -> Result<(), Error> {
        if self.body.const_context {
            return Err(self.error(
                node,
                "inline assembly is not permitted in constant contexts",
            ));
        }
        let operands = self.assembly_preflight(node, args)?;
        let collected = self.assembly_operands(node, args, operands)?;
        let labels = collected
            .iter()
            .any(|operand| operand.class == OperandClass::Label);
        let start = self.index(node, self.body.arguments.len())?;
        self.body
            .arguments
            .extend(collected.iter().filter_map(|o| o.input));
        let arguments = ValueList {
            start,
            end: self.index(node, self.body.arguments.len())?,
        };
        let mut data = self.body.assembly.take().unwrap_or_default();
        let source = self.body.source;
        if source.source().is_none() {
            return Err(self.error(node, "assembly body has no actual source owner"));
        }
        if data.source.is_some_and(|actual| actual != source) {
            return Err(self.error(node, "assembly payload belongs to another source body"));
        }
        data.source = Some(source);
        let instruction = self.index(node, data.instructions.len())?;
        let operand_start = self.index(node, data.operands.len())?;
        data.operands.extend(collected.iter().copied());
        let operand_range = List {
            start: operand_start,
            end: self.index(node, data.operands.len())?,
        };
        let (templates, options) = self.assembly_templates(node, args, &mut data)?;
        data.instructions.push(Instruction {
            site: node.into(),
            templates,
            operands: operand_range,
            options,
        });
        self.body.assembly = Some(data);
        let effect = self.evaluate(
            node,
            if labels {
                TypeId::primitive(Primitive::U32)
            } else {
                TypeId::UNIT
            },
            Rvalue::Assembly {
                instruction,
                arguments,
            },
        )?;
        if options & assembly::MAY_UNWIND != 0 {
            self.unwind_after(node)?;
        }
        if !labels && options & assembly::NORETURN != 0 {
            self.terminate(node, super::Terminator::Unreachable);
            return self.save(node, effect);
        }
        for (operand, output) in collected.iter().enumerate() {
            if let Some(place) = output.output {
                let value = self.evaluate(
                    node,
                    output
                        .ty
                        .ok_or_else(|| self.error(node, "assembly output has no actual type"))?,
                    Rvalue::AssemblyOutput {
                        effect,
                        operand: u32::try_from(operand)
                            .map_err(|_| self.error(node, "too many assembly outputs"))?,
                    },
                )?;
                self.store(node, place, value)?;
            }
        }
        if labels {
            self.assembly_branches(node, args, effect, options)
        } else {
            self.save(node, effect)
        }
    }
    fn assembly_branches(
        &mut self,
        node: NodeId,
        args: List,
        selector: ValueId,
        options: u16,
    ) -> Result<(), Error> {
        let join = self.new_block(node)?;
        self.scratch.work.push(Work::Join {
            node,
            target: join,
            merge: None,
            control: false,
        });
        let ast = &self.report.package.unit(self.source.file).configured.ast;
        let operands = ast
            .list(args)
            .iter()
            .filter_map(|&arg| match ast.node(arg).kind {
                Kind::AssemblyOperand {
                    direction, input, ..
                } => Some((direction, input)),
                _ => None,
            });
        for (ordinal, (direction, input)) in operands.enumerate() {
            if direction != Direction::Label {
                continue;
            }
            let block = input.ok_or_else(|| self.error(node, "assembly label lacks its block"))?;
            let yes = self.new_block(block)?;
            let no = self.new_block(node)?;
            let tag = self.choice_value(node, self.index(node, ordinal + 1)?)?;
            let condition = self.evaluate(
                node,
                TypeId::primitive(Primitive::Bool),
                Rvalue::Binary {
                    operands: crate::body::ir::BinaryOperands::Neither,
                    operator: crate::lex::token::Punctuation::EqualEqual,
                    left: selector,
                    right: tag,
                },
            )?;
            self.terminate(node, super::Terminator::Branch { condition, yes, no });
            self.switch(node, no)?;
            self.scratch.work.push(Work::Arm {
                node: Some(block),
                source: node,
                merge: None,
                target: join,
                base: self.scratch.live.len(),
                scope_exit: None,
            });
            self.scratch.work.push(Work::Enter(block));
            self.scratch.work.push(Work::Switch(yes));
        }
        if options & assembly::NORETURN == 0 {
            self.terminate(node, super::Terminator::Jump(join));
        } else {
            self.terminate(node, super::Terminator::Unreachable);
        }
        Ok(())
    }
    fn assembly_preflight(&self, node: NodeId, args: List) -> Result<usize, Error> {
        let unit = self.report.package.unit(self.source.file);
        let rows = unit.configured.ast.list(args);
        let mut templates = 0usize;
        let mut operands = 0usize;
        let mut pieces = 0usize;
        let mut bytes = 0usize;
        for &arg in rows {
            match unit.configured.ast.node(arg).kind {
                Kind::AssemblyTemplate {
                    value,
                    pieces: range,
                } => {
                    templates += 1;
                    pieces = pieces.saturating_add((range.end - range.start) as usize);
                    let text = unit
                        .assembly_string(value)
                        .map_err(|e| self.error(node, e.message))?;
                    bytes = bytes.saturating_add(text.len());
                }
                Kind::AssemblyOperand { .. } => operands += 1,
                _ => {}
            }
        }
        let empty = Payload::default();
        let data = self.body.assembly.as_deref().unwrap_or(&empty);
        let bound = data
            .growth_bound(1, templates, pieces, operands, bytes)
            .saturating_add(if self.body.assembly.is_none() {
                size_of::<Payload>()
            } else {
                0
            })
            .saturating_add(operands.saturating_mul(size_of::<Operand>() * 4 + 128));
        self.report.prepare_assembly(
            crate::resolve::unit::NodeKey {
                node,
                ..self.source
            },
            rows.len().saturating_add(bytes).saturating_add(pieces),
            bound,
        )?;
        Ok(operands)
    }
    fn assembly_operands(
        &mut self,
        node: NodeId,
        args: List,
        operands: usize,
    ) -> Result<Vec<Operand>, Error> {
        let unit = self.report.package.unit(self.source.file);
        let rows = unit.configured.ast.list(args);
        let mut collected = Vec::with_capacity(operands);
        for &arg in rows.iter().rev() {
            let Kind::AssemblyOperand {
                register,
                input,
                output,
                direction,
                ..
            } = unit.configured.ast.node(arg).kind
            else {
                continue;
            };
            if direction == Direction::Label {
                collected.push(Operand {
                    class: OperandClass::Label,
                    input: None,
                    output: None,
                    discarded_output: false,
                    ty: None,
                    late: false,
                });
                continue;
            }
            let out = if let Some(output) = output {
                Some(self.pop_place(output)?.ok_or_else(|| {
                    self.error(output, "assembly output place was not constructed")
                })?)
            } else {
                None
            };
            let ty = if let Some(input) = input {
                Some(self.ty(input)?)
            } else if let Some(output) = output {
                Some(self.ty(output)?)
            } else {
                None
            };
            let class = match direction {
                Direction::Const => OperandClass::Immediate,
                Direction::Sym => {
                    let input = input.ok_or_else(|| self.error(arg, "missing assembly symbol"))?;
                    self.assembly_static(input)?
                        .map_or(OperandClass::FunctionSymbol, OperandClass::StaticSymbol)
                }
                _ => {
                    let register = register.ok_or_else(|| {
                        self.error(node, "assembly operand has no retained register")
                    })?;
                    OperandClass::Register(
                        unit.assembly_register(register)
                            .map_err(|e| self.error(node, e.message))?,
                    )
                }
            };
            let input_value = if let OperandClass::StaticSymbol(id) = class {
                self.static_place(arg, id)?;
                None
            } else {
                input.map(|input| self.value(input)).transpose()?
            };
            collected.push(Operand {
                class,
                input: input_value,
                output: out,
                discarded_output: output.is_none()
                    && matches!(
                        direction,
                        Direction::Out
                            | Direction::LateOut
                            | Direction::InOut
                            | Direction::InLateOut
                    ),
                ty,
                late: matches!(direction, Direction::LateOut | Direction::InLateOut),
            });
        }
        collected.reverse();
        Ok(collected)
    }
    fn assembly_templates(
        &self,
        node: NodeId,
        args: List,
        data: &mut Payload,
    ) -> Result<(List, u16), Error> {
        let unit = self.report.package.unit(self.source.file);
        let rows = unit.configured.ast.list(args);
        let template_start = self.index(node, data.templates.len())?;
        let mut options = if assembly::origin_options(&unit.configured.ast, args) == assembly::NAKED
        {
            assembly::NAKED | assembly::NORETURN
        } else {
            0
        };
        for &arg in rows {
            match unit.configured.ast.node(arg).kind {
                Kind::AssemblyOptions(bits) => options |= bits,
                Kind::AssemblyTemplate { value, pieces } => {
                    let text = unit
                        .assembly_string(value)
                        .map_err(|e| self.error(node, e.message))?;
                    let start = self.index(node, data.pieces.len())?;
                    for &piece in unit.configured.ast.list(pieces) {
                        let Kind::AssemblyPlaceholder {
                            start,
                            end,
                            operand,
                            modifier,
                        } = unit.configured.ast.node(piece).kind
                        else {
                            return Err(
                                self.error(node, "assembly placeholder changed its checked kind")
                            );
                        };
                        data.pieces.push(Piece {
                            start,
                            end,
                            operand,
                            modifier,
                        });
                    }
                    data.templates.push(Template {
                        text: text.to_owned(),
                        pieces: List {
                            start,
                            end: self.index(node, data.pieces.len())?,
                        },
                    });
                }
                _ => {}
            }
        }
        Ok((
            List {
                start: template_start,
                end: self.index(node, data.templates.len())?,
            },
            options,
        ))
    }
}
