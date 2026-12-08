//! Source reference provenance and actual allocation size for pointer uses.
use super::{Checker, Error, Kind, NodeId, Type, TypeId, provenance_walk::Passage};
use crate::{
    resolve::unit::NodeKey,
    sema::{
        safety::Level,
        traits::selection::{self, Caller, Selection},
    },
    support::{diagnostics::WarningCode, hash::HashMap},
    syntax::ast::Unary,
    types::{
        infer::{Context, Instantiation},
        parameters::predicates::Predicate,
    },
};

#[derive(Clone, Copy)]
enum Access {
    Shared,
    Mutable,
    Write,
}

#[derive(Clone, Copy)]
struct Origin {
    initializer: NodeKey,
    source: NodeKey,
    raw_get: bool,
}

#[derive(Default)]
struct Origins {
    expressions: HashMap<NodeKey, Origin>,
    interior: HashMap<TypeId, bool>,
    work: Vec<(NodeKey, Passage)>,
}

impl Checker<'_> {
    pub(super) fn validate_reference_casting(&mut self) -> Result<(), Error> {
        if self.report.package.lint_cap().suppresses_lints() {
            return Ok(());
        }
        let mut origins = Origins::default();
        self.validate_reference_cast_places(&mut origins)?;
        if self.report.resolution.source_bindings.is_none() {
            return Ok(());
        }
        for index in 0..self.state.calls.len() {
            let node = self.state.calls[index].0;
            if let Some(pointer) = self.source_pointer_write(node) {
                self.validate_reference_cast(node, pointer, Access::Write, &mut origins)?;
            }
        }
        Ok(())
    }

    fn validate_reference_cast_places(&mut self, origins: &mut Origins) -> Result<(), Error> {
        for index in 0..self.state.assignments.len() {
            let node = self.state.assignments[index].0;
            if let Kind::Binary { left, .. } = self.kind(node)
                && let Some(pointer) = self.written_dereference(left)?
            {
                self.validate_reference_cast(node, pointer, Access::Write, origins)?;
            }
        }
        for index in 0..self.state.alignment.borrows.len() {
            let (node, operand) = self.state.alignment.borrows[index];
            if let Some(pointer) = self.written_dereference(operand)? {
                let mutable = matches!(
                    self.kind(node),
                    Kind::Unary {
                        op: Unary::BorrowMut,
                        ..
                    }
                );
                self.validate_reference_cast(node, pointer, borrow_access(mutable), origins)?;
            }
        }
        for index in 0..self.state.reference_cast_addresses.len() {
            let (node, pointer, mutable) = self.state.reference_cast_addresses[index];
            self.validate_reference_cast(node, pointer, borrow_access(mutable), origins)?;
        }
        Ok(())
    }

    fn written_dereference(&self, place: NodeId) -> Result<Option<NodeId>, Error> {
        Ok(match self.kind(self.ungroup_place(self.key(place))?.node) {
            Kind::Unary {
                op: Unary::Dereference,
                operand,
            } => Some(operand),
            _ => None,
        })
    }

    fn source_pointer_write(&self, node: NodeId) -> Option<NodeId> {
        let key = self.key(node);
        let (callee, arguments) = self.direct_call(key)?;
        self.pointer_diagnostic(callee, |name| {
            matches!(
                name,
                "ptr_write" | "ptr_write_volatile" | "ptr_write_unaligned"
            )
            .then_some(())
        })?;
        let [pointer, _] = self
            .report
            .package
            .unit(key.file)
            .configured
            .ast
            .list(arguments)
        else {
            return None;
        };
        Some(*pointer)
    }

    fn validate_reference_cast(
        &mut self,
        site: NodeId,
        pointer: NodeId,
        access: Access,
        origins: &mut Origins,
    ) -> Result<(), Error> {
        let key = self.key(site);
        if self.facts.safety_policies.invalid_reference_casting(key) == Level::Allow
            || !matches!(
                self.pointer_lint_type(self.key(pointer)),
                Some(Type::Pointer { .. })
            )
        {
            return Ok(());
        }
        let origin = self.reference_cast_origin(self.key(pointer), origins)?;
        let Some(Type::Pointer {
            mutable: raw_mut,
            pointee,
        }) = self.pointer_lint_type(origin.initializer)
        else {
            return Ok(());
        };
        let Some(Type::Reference {
            mutable, referent, ..
        }) = self.pointer_lint_type(origin.source)
        else {
            return Ok(());
        };
        if !mutable
            && raw_mut
            && !matches!(access, Access::Shared)
            && (!origin.raw_get || !self.reference_has_interior(site, referent, origins)?)
        {
            let message = match access {
                Access::Write => {
                    "assigning to shared-reference storage through a cast is undefined behavior"
                }
                Access::Mutable => {
                    "casting a shared reference to a mutable reference is undefined behavior"
                }
                Access::Shared => return Ok(()),
            };
            self.reference_cast_diagnostic(site, 0, message)?;
        }
        if self.oversized_reference_cast(site, origin.source, referent, pointee)? {
            self.reference_cast_diagnostic(
                site,
                1,
                "casting to a larger pointee than the backing allocation is undefined behavior",
            )?;
        }
        Ok(())
    }

    fn reference_cast_origin(
        &mut self,
        mut key: NodeKey,
        origins: &mut Origins,
    ) -> Result<Origin, Error> {
        let mut root = loop {
            if let Some(&known) = origins.expressions.get(&key) {
                break known;
            }
            if origins.work.len().saturating_add(origins.expressions.len()) >= 1_000_000 {
                return Err(self.error(key.node, "reference-cast provenance work budget exceeded"));
            }
            let Some((next, passage)) =
                self.preceding_pointer_expression(key, self.pointer_lint_kind(key))?
            else {
                break Origin {
                    initializer: key,
                    source: key,
                    raw_get: false,
                };
            };
            origins.work.push((key, passage));
            key = next;
        };
        while let Some((key, passage)) = origins.work.pop() {
            if !matches!(passage, Passage::Initializer) {
                root.initializer = key;
            }
            root.raw_get |= matches!(passage, Passage::RawGet);
            origins.expressions.insert(key, root);
        }
        Ok(root)
    }

    fn oversized_reference_cast(
        &mut self,
        site: NodeId,
        source: NodeKey,
        referent: TypeId,
        pointee: TypeId,
    ) -> Result<bool, Error> {
        if referent == pointee {
            return Ok(false);
        }
        let allocation = match self.pointer_lint_kind(source) {
            Kind::Unary {
                op: Unary::Borrow | Unary::BorrowMut | Unary::RawConst | Unary::RawMut,
                operand,
            } => self.ungroup_place(NodeKey {
                node: operand,
                ..source
            })?,
            _ => source,
        };
        if matches!(
            self.pointer_lint_kind(allocation),
            Kind::Index { .. }
                | Kind::Field { .. }
                | Kind::Unary {
                    op: Unary::Dereference,
                    ..
                }
        ) {
            return Ok(false);
        }
        let Some(ty) = self.facts.node(allocation).and_then(|f| f.ty) else {
            return Ok(false);
        };
        if matches!(
            self.facts.types.kind(ty),
            Some(Type::Pointer { .. } | Type::Reference { .. } | Type::Function { .. })
        ) {
            return Ok(false);
        }
        let Some((from, to)) = self
            .pointer_lint_layout(site, referent)?
            .zip(self.pointer_lint_layout(site, pointee)?)
        else {
            return Ok(false);
        };
        if to.size <= from.size {
            return Ok(false);
        }
        Ok(self
            .pointer_lint_layout(site, ty)?
            .is_some_and(|backing| to.size > backing.size))
    }

    fn reference_has_interior(
        &mut self,
        node: NodeId,
        ty: TypeId,
        origins: &mut Origins,
    ) -> Result<bool, Error> {
        if let Some(&interior) = origins.interior.get(&ty) {
            return Ok(interior);
        }
        if matches!(self.facts.types.kind(ty), Some(Type::Parameter(_))) {
            return Ok(false);
        }
        let Some(bound) = selection::freeze_bound(self.facts).map_err(|e| self.error(node, e))?
        else {
            return Ok(false);
        };
        let predicate = self.alias_predicate(node, Predicate { ty, bound })?;
        let assumptions = self.trait_assumptions(node)?.unwrap_or_default();
        let env = self.trait_query_environment(node)?;
        let caller = Caller::root(&assumptions, env.as_ref(), self.trait_region_start(node)?);
        let mut context = Context::default();
        let mut inputs = Instantiation::new(&mut context, &self.facts.types, &[])
            .map_err(|e| self.error(node, e))?;
        let goal = context
            .instantiate_predicate(&mut self.facts.types, predicate, &mut inputs)
            .map_err(|e| self.error(node, e))?;
        let selected =
            selection::select_available(self.facts, &mut context, &goal, caller, self.availability)
                .map_err(|e| self.error(node, e))?;
        let interior = !matches!(selected, Selection::Proven(_));
        origins.interior.insert(ty, interior);
        Ok(interior)
    }

    fn reference_cast_diagnostic(
        &mut self,
        node: NodeId,
        issue: u32,
        message: &str,
    ) -> Result<(), Error> {
        let key = self.key(node);
        let offset = self
            .report
            .package
            .unit(key.file)
            .configured
            .ast
            .node(key.node)
            .span
            .start;
        let code = WarningCode::InvalidReferenceCasting;
        self.facts.must_use_diagnostic(
            self.report,
            key,
            offset,
            issue,
            code,
            format!("{message} [{}]", code.name()),
        )
    }
}

const fn borrow_access(mutable: bool) -> Access {
    if mutable {
        Access::Mutable
    } else {
        Access::Shared
    }
}
