//! Offset inference follows checked storage members, never value accesses or autoderef.
use super::{Checker, Constructor, Error, NodeId, TermId};
use crate::{
    sema::{
        displacement_plans,
        members::{Name, Selection},
    },
    types::infer::arguments::Argument,
};

pub(super) struct OpenPlan {
    pub node: NodeId,
    pub steps: Vec<OpenStep>,
}
pub(super) struct OpenStep {
    pub container: TermId,
    pub selected: Selection,
    pub field_ty: TermId,
    pub call: super::protocol_control::OpenCall,
}
#[derive(Default)]
pub(super) struct Pending {
    pub rows: Vec<OpenPlan>,
}
impl Checker<'_> {
    pub(super) fn offset_readiness(
        &mut self,
        node: NodeId,
    ) -> Result<Option<super::Requirement>, Error> {
        let crate::syntax::ast::Kind::OffsetOf { container, .. } = self.kind(node) else {
            return Ok(None);
        };
        crate::resolve::require_offset(self.report, self.key(node))?;
        let receiver = self.offset_container(node, container)?;
        if let Some(Constructor::Adt(owner, _) | Constructor::AdtArgs(owner, _)) =
            self.head(node, receiver)?
            && self.facts.aggregates.get(owner).is_none()
        {
            return Ok(Some(super::Requirement::Nominal(owner)));
        }
        let target = self.offset_definition(node)?;
        if self
            .facts
            .declaration_header(target)
            .map_err(|e| self.error(node, e))?
            .is_none()
        {
            return Ok(Some(super::Requirement::Definition(target)));
        }
        Ok(None)
    }
    pub(super) fn offset_of(
        &mut self,
        node: NodeId,
        container: NodeId,
        fields: NodeId,
    ) -> Result<TermId, Error> {
        crate::resolve::require_offset(self.report, self.key(node))?;
        let mut receiver = self.offset_container(node, container)?;
        let key = self.key(node);
        let mut path = displacement_plans::components(self.report, self.facts, key, fields)?;
        let target = self.offset_definition(node)?;
        let mut steps = Vec::new();
        while let Some(part) = path.next() {
            let (selected, field_ty) = self.offset_step(node, receiver, part, &mut path)?;
            let call = self.offset_call(node, receiver, target)?;
            let growth = crate::support::retained::Growth::vector::<OpenStep>(
                steps.len(),
                steps.capacity(),
                1,
            );
            crate::sema::header_attributes::charge_source_retention(
                self.facts,
                growth.work.saturating_add(1),
                growth.bytes,
            )?;
            steps.push(OpenStep {
                container: receiver,
                selected,
                field_ty,
                call,
            });
            receiver = field_ty;
        }
        let first = steps
            .first()
            .ok_or_else(|| self.error(node, "offset requires an actual field"))?;
        let signature = first.call.signature;
        let result = self.child(node, signature, 2)?;
        self.retain_offset(OpenPlan { node, steps })?;
        self.state.calls.push((node, signature));
        Ok(result)
    }

    fn offset_step(
        &mut self,
        node: NodeId,
        receiver: TermId,
        part: displacement_plans::Component,
        path: &mut impl Iterator<Item = displacement_plans::Component>,
    ) -> Result<(Selection, TermId), Error> {
        match self.head(node, receiver)? {
            Some(Constructor::Adt(owner, _) | Constructor::AdtArgs(owner, _)) => {
                let (variant, span) = displacement_plans::nominal_member(
                    self.report,
                    self.facts,
                    self.key(node),
                    owner,
                    part,
                    path,
                    self.state.module,
                )?;
                let name = self.offset_member(node, span)?;
                let field = self.select_field(node, variant, name, span, "unknown offset field")?;
                let ty = self.instance_field(node, receiver, field)?;
                Ok((Selection::Nominal(field), ty))
            }
            Some(Constructor::Tuple) => {
                let Name::Index(index) = self.offset_member(node, part.1)? else {
                    return Err(self.error(node, "offset tuple field requires a numeric index"));
                };
                let count = self
                    .state
                    .infer
                    .arity(&self.facts.types, receiver)
                    .map_err(|e| self.error(node, e))?
                    .ok_or_else(|| self.error(node, "offset tuple lost its checked arity"))?;
                if index as usize >= count {
                    return Err(self.error(node, "offset tuple field index is out of range"));
                }
                Ok((
                    Selection::Tuple(index),
                    self.child(node, receiver, index as usize)?,
                ))
            }
            _ => Err(self.error(
                node,
                "offset container must be a nominal or tuple type without autoderef",
            )),
        }
    }

    fn offset_definition(&self, node: NodeId) -> Result<crate::resolve::model::DefId, Error> {
        self.facts
            .source_bindings
            .as_deref()
            .map(|catalog| catalog.role(crate::support::bindings::LangItem::OffsetOf))
            .transpose()
            .map_err(|e| self.error(node, e))?
            .flatten()
            .map(|role| role.definition)
            .ok_or_else(|| {
                self.error(
                    node,
                    "offset requires its actual source intrinsic declaration",
                )
            })
    }

    fn offset_call(
        &mut self,
        node: NodeId,
        receiver: TermId,
        target: crate::resolve::model::DefId,
    ) -> Result<super::protocol_control::OpenCall, Error> {
        let callable = self.implicit_source_function(node, target)?;
        let arguments = self
            .state
            .infer
            .item_arguments(&self.facts.types, callable)
            .map_err(|e| self.error(node, e))?;
        let [Argument::Type(subject)] = arguments.as_slice() else {
            return Err(self.error(node, "offset intrinsic changed its actual type formal"));
        };
        self.shape_equation(node, *subject, receiver)?;
        let signature = self.child(node, callable, 0)?;
        Ok(super::protocol_control::OpenCall {
            callable,
            signature: self.call_signature(node, signature)?,
        })
    }
    fn offset_container(&mut self, node: NodeId, container: NodeId) -> Result<TermId, Error> {
        if self
            .facts
            .node(self.key(container))
            .and_then(|fact| fact.ty)
            .is_none()
        {
            return Err(self.error(
                node,
                "offset container requires its completed source annotation",
            ));
        }
        self.annotation(container)
    }
    fn offset_member(
        &mut self,
        node: NodeId,
        span: crate::syntax::token_tree::Span,
    ) -> Result<crate::sema::members::Name, Error> {
        let spelling = self
            .report
            .package
            .unit(self.state.file)
            .spelling(span)
            .map_err(|e| self.error(node, e.message))?;
        crate::sema::header_attributes::charge_source_contract_query(
            self.facts,
            spelling.len().saturating_add(1),
        )?;
        if spelling.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            return self.member_name(node, span);
        }
        let mut names = std::mem::take(&mut self.facts.members.names);
        let selected = names.intern_paid(spelling, &mut |growth| {
            crate::sema::header_attributes::charge_source_retention(
                self.facts,
                growth.work,
                growth.bytes,
            )
            .map_err(|_| "offset member name budget exhausted")
        });
        self.facts.members.names = names;
        selected
            .map(crate::sema::members::Name::Named)
            .map_err(|e| self.error(node, e))
    }
    fn retain_offset(&mut self, plan: OpenPlan) -> Result<(), Error> {
        let rows = self.state.call_types.offsets.as_deref();
        let (length, capacity) =
            rows.map_or((0, 0), |rows| (rows.rows.len(), rows.rows.capacity()));
        let growth = crate::support::retained::Growth::vector::<OpenPlan>(length, capacity, 1);
        crate::sema::header_attributes::charge_source_retention(
            self.facts,
            growth.work.saturating_add(1),
            growth
                .bytes
                .saturating_add(usize::from(rows.is_none()) * size_of::<Vec<OpenPlan>>()),
        )?;
        let rows = self
            .state
            .call_types
            .offsets
            .get_or_insert_with(Default::default);
        let needed = if length == capacity {
            length.saturating_mul(2).max(4) - length
        } else {
            0
        };
        rows.rows.try_reserve_exact(needed).map_err(|_| {
            crate::sema::model::Declarations::error(
                self.report,
                self.state.body,
                "offset staging allocation failed",
            )
        })?;
        if rows
            .rows
            .capacity()
            .saturating_sub(capacity)
            .saturating_mul(size_of::<OpenPlan>())
            > growth.bytes
        {
            return Err(crate::sema::model::Declarations::error(
                self.report,
                self.state.body,
                "offset staging allocation exceeds prepaid storage",
            ));
        }
        rows.rows.push(plan);
        Ok(())
    }
}
