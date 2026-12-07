//! Deferred expression bodies retain typed facts beside the enclosing expression.
use super::{Builder, NodeId, Owner, TypeId};
use crate::{
    sema::{inline_constants::RootFacts, model::ReferenceAdjustment},
    types::unsizing::Conversion,
};
impl Builder<'_> {
    pub(super) fn deferred_root(&self, node: NodeId) -> Option<&RootFacts> {
        if matches!(self.body.owner, Owner::GeneratorBody { .. }) {
            return self
                .facts
                .generator_block(self.source)
                .filter(|block| block.authored_body(self.source.node) == node)
                .map(|block| &block.root);
        }
        if node != self.source.node {
            return None;
        }
        match self.body.owner {
            Owner::AnonymousConstant => self
                .facts
                .inline_constants
                .as_deref()?
                .get(self.source)?
                .root
                .as_deref(),
            Owner::AsyncBody { .. } => self.facts.async_block(self.source).map(|block| &block.root),
            _ => None,
        }
    }
    pub(super) fn reference_adjustment(&self, node: NodeId) -> Option<ReferenceAdjustment> {
        self.deferred_root(node).map_or_else(
            || {
                self.facts
                    .reference_adjustments
                    .get(&super::NodeKey {
                        node,
                        ..self.source
                    })
                    .copied()
            },
            |root| root.reference,
        )
    }
    pub(super) fn pointer_adjustment(&self, node: NodeId) -> Option<TypeId> {
        self.deferred_root(node).map_or_else(
            || {
                self.facts
                    .pointer_adjustments
                    .get(&super::NodeKey {
                        node,
                        ..self.source
                    })
                    .copied()
            },
            |root| root.pointer,
        )
    }
    pub(super) fn unsizing_adjustment(&self, node: NodeId) -> Option<Conversion<TypeId>> {
        self.deferred_root(node).map_or_else(
            || {
                self.facts
                    .unsizing_adjustments
                    .get(&super::NodeKey {
                        node,
                        ..self.source
                    })
                    .copied()
            },
            |root| root.unsizing,
        )
    }
}

pub(super) fn concrete(
    report: &super::Report,
    facts: &super::Declarations,
    scratch: &mut super::Scratch,
    program: &mut super::Program,
    prepared: &mut crate::support::hash::HashMap<crate::body::ir::BodyKey, super::Body>,
    mut query: Option<&mut crate::types::destruction::NeedsDrop>,
) -> Result<(), super::Error> {
    // A bring-up stub replaces its function's body with the constants inside.
    let stubbed = crate::body::bringup::Stubbed::listed(report, facts);
    for (source, ty) in facts.constant_bodies() {
        if stubbed.contains(report, facts, source)
            || facts
                .inline_constants
                .as_deref()
                .and_then(|r| r.get(source))
                .is_some_and(|b| {
                    b.evaluation == crate::sema::inline_constants::Evaluation::DeferredTemplate
                })
        {
            continue;
        }
        if let Some(body) = prepared.remove(&crate::body::ir::BodyKey::Anonymous(source)) {
            if body.source != source.into()
                || body.result != ty
                || !matches!(body.owner, Owner::AnonymousConstant)
            {
                return Err(
                    report.body_error(source, "retained inline CFG identity or result changed")
                );
            }
            program.bodies.push(body);
            continue;
        }
        let scope_plan = super::scopes::constant_with_scratch(
            report,
            facts,
            source,
            std::mem::take(&mut scratch.scopes),
        )?;
        let body = super::Body::new(Owner::AnonymousConstant, source, ty);
        program.bodies.push(
            Builder::new(
                report,
                facts,
                scratch,
                body,
                scope_plan,
                query.as_deref_mut(),
            )?
            .run(None)
            .map_err(|e| report.diagnostic(e))?,
        );
    }
    Ok(())
}
