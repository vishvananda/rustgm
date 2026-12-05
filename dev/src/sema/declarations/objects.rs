//! Object syntax schedules ordinary trait inputs before publishing canonical bounds.
mod binding_times;
mod bounds;
mod containers;
use crate::sema::traits::object_bounds::graph;
mod lifetimes;
mod selections;
use super::{
    Checker, DefId, DefKind, Error, Kind, List, NodeKey, RegionId, Target, Type, TypeId, Work,
    generics::bounds::{Written, lexical::Scope},
    regions,
};
use crate::support::hash::HashMap;
use crate::syntax::ast::TraitTypeFlavor;
use crate::types::parameters::predicates::{Bound, Predicate};

#[derive(Default)]
pub(super) struct Syntax {
    pending: HashMap<NodeKey, Pending>,
    defaults: HashMap<NodeKey, RegionId>,
    containers: containers::Defaults,
    uses: Vec<(NodeKey, TypeId, DefId)>,
    times: binding_times::Times,
    members:
        HashMap<crate::types::parameters::clauses::Clause, std::sync::Arc<selections::Members>>,
    member_steps: usize,
}
struct Pending {
    principal: Option<Principal>,
    region: Option<RegionId>,
    autos: Vec<crate::types::auto_traits::AutoTrait>,
}
struct Principal {
    path: NodeKey,
    definition: DefId,
    scope: Option<Scope>,
}

impl Checker<'_> {
    pub(super) fn require_legacy_object(&mut self, key: NodeKey) -> Result<(), Error> {
        let unit = self.report.package.unit(key.file);
        let span = unit.configured.ast.node(key.node).span;
        let edition = crate::resolve::unit::editions::leading(key.file, span, |file| {
            self.report.package.units.get(file.0 as usize)
        })
        .map_err(|error| self.error(key, error.message))?;
        if edition.legacy().is_none() {
            return Err(self.error(key, "trait object types require `dyn` in this edition"));
        }
        self.facts.must_use_diagnostic(
            self.report,
            key,
            span.start,
            0,
            crate::support::diagnostics::WarningCode::BareTraitObjects,
            "trait objects without an explicit `dyn` are deprecated".into(),
        )
    }

    pub(super) fn object_trait_kind(kind: DefKind) -> bool {
        matches!(
            kind,
            DefKind::Trait | DefKind::BuiltinTrait | DefKind::TraitAlias
        )
    }

    fn object_annotation(&self, mut key: NodeKey) -> Option<NodeKey> {
        loop {
            match self.kind(key) {
                Kind::Group(child) | Kind::Attributed { value: child, .. } => key.node = child,
                Kind::TraitType {
                    flavor: TraitTypeFlavor::Dynamic | TraitTypeFlavor::Bare,
                    ..
                } => {
                    return Some(key);
                }
                Kind::Path { .. } | Kind::Applied { .. } | Kind::Name(..) => {
                    let Some(Target::Definition(id)) =
                        self.facts.node(key).and_then(|facts| facts.reference)
                    else {
                        return None;
                    };
                    let kind = self.report.resolution.definitions[id.0 as usize].kind;
                    return Self::object_trait_kind(kind).then_some(key);
                }
                _ => return None,
            }
        }
    }

    pub(super) fn object_reference_default(
        &mut self,
        key: NodeKey,
        region: RegionId,
        context: regions::Context,
    ) {
        if matches!(
            context.position,
            regions::Position::Local(_) | regions::Position::Constant(_)
        ) && region != RegionId::STATIC
            && region.bound_parts().is_none()
        {
            return;
        }
        if let Some(object) = self.object_annotation(key) {
            self.object_syntax.defaults.insert(object, region);
        }
    }

    pub(super) fn object_type(
        &mut self,
        key: NodeKey,
        bounds: List,
        context: regions::Context,
        finish: bool,
    ) -> Result<Option<TypeId>, Error> {
        if !finish {
            self.work.push(Work::Node(key, true, context));
            let pending = self.prepare_object(key, bounds, context)?;
            return self.schedule_object(key, pending, context).map(|()| None);
        }
        self.finish_object_type(key, context).map(Some)
    }

    pub(super) fn schedule_bare_object(
        &mut self,
        key: NodeKey,
        context: regions::Context,
    ) -> Result<(), Error> {
        self.require_legacy_object(key)?;
        let written = self.trait_bound(key)?;
        let mut pending = Pending {
            principal: None,
            region: None,
            autos: Vec::new(),
        };
        match written {
            Written::Trait(Bound::Auto(marker)) => pending.autos.push(marker),
            Written::User {
                path, definition, ..
            } => {
                if let Some(marker) = self.source_object_auto(path, definition)? {
                    pending.autos.push(marker);
                } else {
                    let scope = self.call_bound_scope(key, written, None, context)?;
                    pending.principal =
                        Some(self.prepare_object_principal(path, definition, scope, context)?);
                }
            }
            _ => return Err(self.error(key, "object principal must be dyn compatible")),
        }
        self.schedule_object(key, pending, context)
    }

    fn schedule_object(
        &mut self,
        key: NodeKey,
        pending: Pending,
        context: regions::Context,
    ) -> Result<(), Error> {
        self.prepare_object_binding_times(context)?;
        self.object_syntax.pending.insert(key, pending);
        Ok(())
    }

    pub(super) fn finish_object_type(
        &mut self,
        key: NodeKey,
        context: regions::Context,
    ) -> Result<TypeId, Error> {
        let pending = self
            .object_syntax
            .pending
            .remove(&key)
            .ok_or_else(|| self.error(key, "missing object annotation continuation"))?;
        let Some(principal) = &pending.principal else {
            return self.auto_object_type(key, &pending, context);
        };
        let inner = principal
            .scope
            .map_or(context, |scope| scope.context(context));
        self.prepare_object_guarantees(key, principal.definition)?;
        let self_type = self
            .facts
            .associated
            .schema(principal.definition)
            .ok_or_else(|| self.error(key, "missing principal trait declaration"))?
            .self_type;
        let subject = self.bound_subject(key, principal.scope, self_type)?;
        let (bound, original) = self.bound_values(
            Written::User {
                path: principal.path,
                definition: principal.definition,
                constness: crate::support::constness::Constness::Ordinary,
            },
            subject,
            subject,
            inner,
        )?;
        let predicate = Predicate { ty: subject, bound };
        let equalities = self.object_bindings(
            key,
            &pending,
            predicate,
            Predicate {
                ty: subject,
                bound: original,
            },
        )?;
        let bound_regions = self.object_bound_regions(key, principal.scope, predicate)?;
        let region = self.object_region(key, &pending, Some(predicate), context)?;
        let ty = self.complete_object_bounds(
            key,
            &pending,
            predicate,
            equalities,
            bound_regions,
            region,
        )?;
        self.object_syntax
            .uses
            .push((key, ty, principal.definition));
        Ok(ty)
    }

    fn auto_object_type(
        &mut self,
        key: NodeKey,
        pending: &Pending,
        context: regions::Context,
    ) -> Result<TypeId, Error> {
        let region = self.object_region(key, pending, None, context)?;
        let shape = self
            .facts
            .types
            .intern_dynamic_shape(crate::types::dynamic::Bounds {
                principal: None,
                principal_arguments: 0,
                bindings: &[],
                auto_traits: &pending.autos,
            })
            .map_err(|e| self.error(key, e))?;
        self.intern(
            key,
            Type::Dynamic {
                shape,
                arguments: crate::types::GenericArgs::EMPTY,
                bound_regions: 0,
                region,
            },
        )
    }

    fn prepare_object(
        &mut self,
        key: NodeKey,
        bounds: List,
        context: regions::Context,
    ) -> Result<Pending, Error> {
        let mut principal: Option<Principal> = None;
        let mut region = None;
        let mut autos = Vec::new();
        let nodes = self
            .report
            .package
            .unit(key.file)
            .configured
            .ast
            .list(bounds)
            .to_vec();
        for node in nodes {
            let source = NodeKey { node, ..key };
            let Kind::Bound {
                optional,
                constness,
                quantified,
                binders,
                value,
            } = self.kind(source)
            else {
                return Err(self.error(source, "invalid object bound"));
            };
            if optional {
                return Err(self.error(source, "object bounds cannot be relaxed"));
            }
            if constness != crate::support::constness::Constness::Ordinary {
                return Err(self.error(source, "object bounds cannot require const traits"));
            }
            let value = NodeKey { node: value, ..key };
            if self.lifetime_argument(value) {
                if quantified || region.is_some() {
                    return Err(self.error(source, "object requires at most one lifetime bound"));
                }
                region = Some(self.region(value, Some(value.node), context)?);
                continue;
            }
            let written = self.trait_bound(value)?;
            if let Written::Trait(Bound::Auto(marker)) = written {
                if quantified {
                    self.bound_scope(source, Some(binders), context, false)?;
                }
                autos.push(marker);
                continue;
            }
            let Written::User {
                path, definition, ..
            } = written
            else {
                return Err(self.error(source, "object principal must be dyn compatible"));
            };
            if let Some(marker) = self.source_object_auto(path, definition)? {
                if quantified {
                    self.bound_scope(source, Some(binders), context, false)?;
                }
                autos.push(marker);
                continue;
            }
            if let Some(first) = &principal {
                // Custom auto declarations have no represented object marker.
                return Err(self.error(
                    source,
                    if self.declared_auto(first.definition) || self.declared_auto(definition) {
                        "object auto traits without a represented marker are not implemented"
                    } else {
                        "object requires exactly one principal trait"
                    },
                ));
            }
            let scope = self.bound_scope(source, quantified.then_some(binders), context, false)?;
            let scope = self.call_bound_scope(source, written, scope, context)?;
            principal = Some(self.prepare_object_principal(path, definition, scope, context)?);
        }
        if principal.is_none() && autos.is_empty() {
            return Err(self.error(key, "object requires at least one trait"));
        }
        Ok(Pending {
            principal,
            region,
            autos,
        })
    }

    fn prepare_object_principal(
        &mut self,
        path: NodeKey,
        definition: DefId,
        scope: Option<Scope>,
        context: regions::Context,
    ) -> Result<Principal, Error> {
        let inner = scope.map_or(context, |scope| scope.context(context));
        self.schedule_associated_bindings(path, inner)?;
        self.work.push(Work::PathArguments(path, definition, inner));
        Ok(Principal {
            path,
            definition,
            scope,
        })
    }

    /// The declaration's own `auto` header classifies it; its catalog role,
    /// not its spelling, selects the represented structural marker.
    fn declared_auto(&self, definition: DefId) -> bool {
        self.facts
            .associated
            .owner(definition)
            .and_then(|owner| self.facts.associated.get(owner))
            .is_some_and(|owner| {
                matches!(owner.kind, crate::sema::associated::OwnerKind::Trait {
                    definition: actual, auto_: true, ..
                } if actual == definition)
            })
    }
    fn source_object_auto(
        &self,
        path: NodeKey,
        definition: DefId,
    ) -> Result<Option<crate::types::auto_traits::AutoTrait>, Error> {
        let Some(marker) =
            crate::sema::traits::selection::source_object_marker(&self.facts, definition)
                .map_err(|e| self.error(path, e))?
        else {
            return Ok(None);
        };
        if !self.declared_auto(definition) {
            return Err(self.error(
                path,
                "source auto role requires its actual auto trait declaration",
            ));
        }
        if crate::sema::lifetimes::arguments(self.report, path, false)?
            .is_some_and(|list| list.start != list.end)
        {
            return Err(self.error(path, "auto traits do not accept generic arguments"));
        }
        Ok(Some(marker))
    }

    fn object_bound_regions(
        &mut self,
        key: NodeKey,
        scope: Option<Scope>,
        predicate: Predicate,
    ) -> Result<u32, Error> {
        match self.bound_clause(key, scope, predicate)? {
            crate::types::parameters::clauses::Clause::UnstableFeature(_) => Err(self.error(
                key,
                "non-type feature condition cannot become an object binder",
            )),
            crate::types::parameters::clauses::Clause::Predicate(_) => Ok(0),
            crate::types::parameters::clauses::Clause::ForAll(id) => self
                .facts
                .types
                .quantified(id)
                .map(|q| q.bound_regions)
                .ok_or_else(|| self.error(key, "invalid object trait binder")),
        }
    }

    pub(super) fn validate_objects(&mut self) -> Result<(), Error> {
        let mut queries = crate::sema::dyn_compat::Queries::default();
        let mut checked = CheckedObjects::default();
        for (source, ty, principal) in std::mem::take(&mut self.object_syntax.uses) {
            self.validate_object(source, ty, principal, &mut queries, &mut checked)?;
        }
        if crate::support::sealed::self_check()
            && self.facts.crates.is_some()
            && self.facts.types.has_dynamic_shapes()
        {
            self.validate_imported_objects(&mut queries, &mut checked)?;
        }
        self.census_annotations()
    }

    fn validate_imported_objects(
        &mut self,
        queries: &mut crate::sema::dyn_compat::Queries,
        checked: &mut CheckedObjects,
    ) -> Result<(), Error> {
        let module =
            self.report.package.modules.first().ok_or_else(|| {
                Error::unlocated("missing crate root for imported object validation")
            })?;
        let source = NodeKey {
            file: module.file,
            node: module.root,
        };
        for index in 0..self.facts.types.len() {
            let ty = TypeId(
                u32::try_from(index)
                    .map_err(|_| self.error(source, "imported object type index overflow"))?,
            );
            let Some(Type::Dynamic { shape, .. }) = self.facts.types.kind(ty) else {
                continue;
            };
            let actual = self
                .facts
                .types
                .dynamic_shape(shape)
                .ok_or_else(|| self.error(source, "imported object has no actual bounds"))?;
            if let Some(principal) = actual.principal {
                let owner = DefId(principal.0);
                let result = self.validate_object(source, ty, owner, queries, checked);
                self.census_imported(owner, result)?;
            }
        }
        Ok(())
    }

    fn validate_object(
        &mut self,
        source: NodeKey,
        ty: TypeId,
        principal: DefId,
        queries: &mut crate::sema::dyn_compat::Queries,
        checked: &mut CheckedObjects,
    ) -> Result<(), Error> {
        let Some(Type::Dynamic {
            shape,
            arguments,
            bound_regions,
            ..
        }) = self.facts.types.kind(ty)
        else {
            return Err(self.error(source, "missing object formation type"));
        };
        if checked.insert((shape, arguments, bound_regions)) {
            queries
                .demand(self.report, &mut self.facts, principal)
                .map_err(|e| self.error(source, e.to_string()))?;
            self.check_object_bindings(source, ty, principal, queries)?;
        }
        Ok(())
    }
}

type CheckedObjects = crate::support::hash::HashSet<(
    crate::types::dynamic::ShapeId,
    crate::types::GenericArgs,
    u32,
)>;
