//! Module assembly has a source site and constant/symbol uses, with no Rust stack.
use super::{Checker, Error, Kind, NodeId, Target, Type};
use crate::{
    resolve::{model::DefId, unit::NodeKey},
    syntax::assembly::Direction,
    types::{Primitive, TypeId},
};

pub(crate) struct Assembly {
    pub(crate) site: NodeKey,
    pub(crate) templates: Vec<Template>,
    pub(crate) operands: Vec<Operand>,
    pub(crate) options: u16,
}

pub(crate) struct Template {
    pub(crate) text: String,
    pub(crate) uses: Vec<Use>,
}

pub(crate) struct Use {
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) operand: u32,
}

#[derive(Clone, Copy)]
pub(crate) enum Operand {
    Immediate { body: NodeKey, primitive: Primitive },
    Function(TypeId),
    Static(DefId),
}

impl Checker<'_> {
    pub(super) fn retain_module_assembly(&mut self, site: NodeKey) -> Result<(), Error> {
        let unit = self.report.package.unit(site.file);
        let ast = &unit.configured.ast;
        let Kind::InlineAssembly(args) = ast.node(site.node).kind else {
            return Err(self.error(site.node, "module assembly lost its syntax"));
        };
        let mut assembly = Assembly {
            site,
            templates: Vec::new(),
            operands: Vec::new(),
            options: 0,
        };
        let mut comments = crate::support::initial_assembly::Comments::default();
        for &arg in ast.list(args) {
            match ast.node(arg).kind {
                Kind::AssemblyOptions(bits) => assembly.options |= bits,
                Kind::AssemblyTemplate { value, pieces } => {
                    let template = self.module_template(value, ast.list(pieces))?;
                    comments
                        .template(
                            &template.text,
                            template.uses.iter().map(|piece| (piece.start, piece.end)),
                        )
                        .map_err(|message| self.error(arg, message))?;
                    assembly.templates.push(template);
                }
                Kind::AssemblyOperand {
                    direction,
                    input: Some(input),
                    ..
                } => {
                    assembly
                        .operands
                        .push(self.module_operand(direction, input)?);
                }
                _ => {}
            }
        }
        self.facts
            .assembly_facts
            .get_or_insert_default()
            .globals
            .push(assembly);
        Ok(())
    }

    fn module_template(&self, value: NodeId, pieces: &[NodeId]) -> Result<Template, Error> {
        let unit = self.report.package.unit(self.state.file);
        let text = unit
            .assembly_string(value)
            .map_err(|error| self.error(value, error.message))?
            .to_owned();
        let mut uses = Vec::with_capacity(pieces.len());
        for &piece in pieces {
            let Kind::AssemblyPlaceholder {
                start,
                end,
                operand,
                modifier: 0,
            } = self.kind(piece)
            else {
                return Err(self.error(
                    piece,
                    "module assembly placeholder lost its checked operand",
                ));
            };
            uses.push(Use {
                start,
                end,
                operand,
            });
        }
        Ok(Template { text, uses })
    }

    fn module_operand(&self, direction: Direction, input: NodeId) -> Result<Operand, Error> {
        let fact = self
            .facts
            .node(self.key(input))
            .ok_or_else(|| self.error(input, "module assembly operand lost its checked type"))?;
        let ty = fact
            .ty
            .ok_or_else(|| self.error(input, "module assembly operand has no type"))?;
        Ok(
            match (direction, self.facts.types.kind(ty), fact.reference) {
                (Direction::Const, Some(Type::Primitive(primitive)), _) => Operand::Immediate {
                    body: self.key(input),
                    primitive,
                },
                (Direction::Sym, Some(Type::FunctionItem { .. }), _) => Operand::Function(ty),
                (Direction::Sym, _, Some(Target::Definition(definition))) => {
                    Operand::Static(definition)
                }
                _ => return Err(self.error(input, "module assembly lost its checked operand")),
            },
        )
    }
}
