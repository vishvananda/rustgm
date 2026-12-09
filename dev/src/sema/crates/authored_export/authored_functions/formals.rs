//! Only real simple input declarations are associated with formal value slots.
use super::{Context, Declarations, Kind, Report, Stage, g, s};
use crate::{resolve::unit::NodeKey, syntax::ast::Kind as Syntax};

impl Stage {
    pub(in super::super) fn formals(
        &mut self,
        report: &Report,
        facts: &Declarations,
        function: &crate::sema::model::Function,
        context: Context,
    ) -> Result<(g::Range, Option<s::Receiver>), &'static str> {
        let Some(Kind::Function {
            parameters,
            convention,
            ..
        }) = facts.types.kind(function.signature)
        else {
            return Err("source formal signature is unknown");
        };
        // The ellipsis in a foreign declaration contributes no bound formal.
        let foreign_ellipsis = self.declaration_policies()
            && function.body.is_none()
            && convention.variadic
            && (convention.abi == crate::types::callable::Abi::C
                || self.checked_calls()
                    && matches!(
                        convention.abi,
                        crate::types::callable::Abi::Sysv64
                            | crate::types::callable::Abi::Sysv64Unwind
                    ));
        let unit = report.package.unit(function.node.file);
        let ast = &unit.configured.ast;
        let start =
            u32::try_from(self.rows.formals.len()).map_err(|_| "source formal table overflow")?;
        if self.generated_bodies() && facts.authored_async_block_constructor(function.definition)? {
            let count = facts
                .types
                .list(parameters)
                .ok_or("source async block capture types are unknown")?
                .len();
            return self.capture_formals(start, count);
        }
        let mut receiver = None;
        for &parameter in ast.list(function.parameters) {
            self.charge(1)?;
            if !unit.configured.active[parameter.get() as usize] {
                continue;
            }
            let mut node = parameter;
            while let Syntax::Attributed { value, .. } = ast.node(node).kind {
                self.charge(1)?;
                node = value;
            }
            if foreign_ellipsis && matches!(ast.node(node).kind, Syntax::Variadic) {
                continue;
            }
            let source = NodeKey {
                node,
                ..function.node
            };
            let ordinal = u32::try_from(self.rows.formals.len())
                .map_err(|_| "source formal table overflow")?
                - start;
            let binding = if let Some(actual) = facts.receivers.get(&source) {
                if ordinal != 0 || receiver.is_some() {
                    return Err("source receiver is not the exact first formal");
                }
                receiver = Some(s::Receiver {
                    formal: ordinal,
                    base: self.ty(facts, actual.base, context)?,
                    references: actual.references,
                    mutable_binding: actual.mutable,
                });
                Some(actual.definition)
            } else {
                parameter_binding(facts, unit, source, self.declaration_policies())?
            };
            let declaration = binding
                .map(|binding| self.declaration(binding))
                .transpose()?;
            if declaration.is_some_and(|id| {
                self.rows.declarations[id.0 as usize].definition.kind
                    != s::DefinitionKind::ValueParameter
            }) {
                return Err("source formal binding is not an actual value parameter declaration");
            }
            self.reserve(4 * size_of::<s::Formal>())?;
            self.rows.formals.push(s::Formal {
                declaration,
                ordinal,
            });
        }
        let end =
            u32::try_from(self.rows.formals.len()).map_err(|_| "source formal table overflow")?;
        if facts
            .types
            .list(parameters)
            .is_none_or(|parameters| parameters.len() != (end - start) as usize)
        {
            return Err("source formal inventory disagrees with the actual function signature");
        }
        Ok((g::Range { start, end }, receiver))
    }

    pub(super) fn resumable_formals(
        &mut self,
        report: &Report,
        facts: &Declarations,
        source: NodeKey,
        written: Option<crate::syntax::ast::List>,
        captured: usize,
    ) -> Result<g::Range, &'static str> {
        let start =
            u32::try_from(self.rows.formals.len()).map_err(|_| "source formal table overflow")?;
        let (mut formals, _) = self.capture_formals(start, captured)?;
        let Some(written) = written else {
            return Ok(formals);
        };
        let unit = report.package.unit(source.file);
        let ast = &unit.configured.ast;
        let [mut node] = *ast.list(written) else {
            return Err("source coroutine resumption requires its actual initial parameter");
        };
        while let Syntax::Attributed { value, .. } = ast.node(node).kind {
            self.charge(1)?;
            node = value;
        }
        let declaration = parameter_binding(facts, unit, NodeKey { node, ..source }, true)?
            .map(|binding| self.declaration(binding))
            .transpose()?;
        self.reserve(4 * size_of::<s::Formal>())?;
        self.rows.formals.push(s::Formal {
            declaration,
            ordinal: formals.end - formals.start,
        });
        formals.end = formals
            .end
            .checked_add(1)
            .ok_or("source formal table overflow")?;
        Ok(formals)
    }

    fn capture_formals(
        &mut self,
        start: u32,
        count: usize,
    ) -> Result<(g::Range, Option<s::Receiver>), &'static str> {
        let count = u32::try_from(count).map_err(|_| "source capture formal count overflow")?;
        let end = start
            .checked_add(count)
            .ok_or("source capture formal table overflow")?;
        self.charge(count as usize)?;
        self.reserve((count as usize).saturating_mul(4 * size_of::<s::Formal>()))?;
        self.rows
            .formals
            .extend((0..count).map(|ordinal| s::Formal {
                ordinal,
                declaration: None,
            }));
        Ok((g::Range { start, end }, None))
    }
}

fn parameter_binding(
    facts: &Declarations,
    unit: &crate::resolve::unit::Unit,
    source: NodeKey,
    declaration_policies: bool,
) -> Result<Option<crate::resolve::model::DefId>, &'static str> {
    let ast = &unit.configured.ast;
    let Syntax::Parameter { pattern, .. } = ast.node(source.node).kind else {
        return Err("source function parameter has no actual formal syntax");
    };
    match ast.node(pattern).kind {
        Syntax::Wildcard => Ok(None),
        Syntax::Binding {
            by_ref: false,
            subpattern: None,
            ..
        } => facts
            .node(NodeKey {
                node: pattern,
                ..source
            })
            .and_then(|facts| facts.binding)
            .map(Some)
            .ok_or("source formal has no actual resolver binding"),
        _ if declaration_policies => Ok(None),
        _ => Err("source destructured parameter transport is not implemented"),
    }
}
