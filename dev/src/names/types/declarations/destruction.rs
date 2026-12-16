use super::generics::{Argument, ConstArgument, SignatureRegions};
use super::receivers::{Member, Method};
use super::traits::{Assumptions, TraitProof};
use super::{
    Annotation, Binder, Checker, DefId, GenericKind, Graph, HashMap, InputType, Item, ItemKind,
    LifetimeMode, Literal, Missing, Namespace, NodeId, Predicate, Region, Result, Shape, Site,
    Syntax, Target, Term, Terms, TypeId, TypedCrate, UNIT, generics, instances, path_lifetimes,
    regions, store,
};
use crate::fasthash::HashSet;
use crate::names::types::FactResult;
use crate::names::{Kind, ScopeId};
use crate::source::output_index;
use crate::syntax::items::{FunctionQualifiers, Visibility};

type DropPredicates = Vec<(Site, Predicate)>;

#[derive(Default)]
pub(in crate::names::types) struct DropImpls {
    definitions: Vec<DefId>,
    members: HashMap<ScopeId, Vec<DefId>>,
}

impl DropImpls {
    pub(super) fn collect(checker: &Checker<'_>) -> Result<Self> {
        let mut result = Self::default();
        if let Some(language_drop) = checker.graph.language_drop {
            for (index, def) in checker.graph.definitions.locals() {
                if def.kind == Kind::SelfType
                    && let Some(site) = def.site
                    && let ItemKind::Impl {
                        trait_path: Some(path),
                        ..
                    } = checker.item(site).kind
                    && checker.resolved_type(site.child(path)) == Some(language_drop)
                {
                    result.definitions.push(DefId::new(index));
                    result.members.insert(def.scope, Vec::new());
                }
            }
        }
        result.check_dangle_placement(checker)?;
        if !result.is_empty() {
            for (index, def) in checker.graph.definitions.locals() {
                if matches!(def.kind, Kind::Function | Kind::Alias | Kind::Const)
                    && let Some(members) = result.members.get_mut(&def.scope)
                {
                    members.push(DefId::new(index));
                }
            }
        }
        Ok(result)
    }

    fn check_dangle_placement(&self, checker: &Checker<'_>) -> Result<()> {
        let Some(marked) = &checker.graph.may_dangle_parameters else {
            return Ok(());
        };
        let mut remaining = marked.as_ref().clone();
        for &owner in &self.definitions {
            let site = checker.graph.def(owner).source_site()?;
            for parameter in checker
                .children(site, checker.item(site).generics)
                .filter_map(|site| checker.graph.unwrapped(site))
            {
                remaining.remove(&parameter);
            }
        }
        if let Some(site) = remaining
            .into_iter()
            .min_by_key(|site| (site.file.index(), site.node.index()))
        {
            return Err(checker.error(site, "may_dangle is only allowed on Drop impl parameters"));
        }
        Ok(())
    }

    pub(super) fn owns(&self, scope: ScopeId) -> bool {
        self.members.contains_key(&scope)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.definitions.is_empty()
    }

    pub(super) fn prepare_signatures(
        &self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
    ) -> Result<HashMap<DefId, Method>> {
        let mut signatures =
            HashMap::with_capacity_and_hasher(self.definitions.len(), crate::fasthash::Build);
        for &owner in &self.definitions {
            let (method, signature) = self.header(checker, owner, terms, facts)?;
            signatures.insert(method, signature);
        }
        Ok(signatures)
    }

    fn header(
        &self,
        checker: &mut Checker<'_>,
        self_def: DefId,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
    ) -> Result<(DefId, Method)> {
        let owner = checker.graph.def(self_def);
        let site = owner.site.ok_or(Missing("local definition site"))?;
        checker.complete_parameter_declarations(self_def)?;
        let (target, binder, predicates) = checker.drop_target(site, self_def, terms, facts)?;
        let members = &self.members[&owner.scope];
        let [method] = *members.as_slice() else {
            return Err(checker.error(site, if members.is_empty() {
                "Drop impl is missing its drop method"
            } else {
                "Drop requires exactly one drop or pin_drop method and no other associated items"
            }));
        };
        let def = checker.graph.def(method);
        if def.kind != Kind::Function || checker.graph.names.get(def.name) != "drop" {
            return Err(checker.error(
                site,
                "Drop requires exactly one drop or pin_drop method and no other associated items",
            ));
        }
        let source = def.site.ok_or(Missing("local definition site"))?;
        let input = checker.drop_receiver(source, checker.item(source), target)?;
        checker.record_const_drop_method(method, self_def);
        if binder.next != 0 {
            checker
                .typed
                .contracts
                .arities
                .insert(self_def, binder.next);
        }
        if !predicates.is_empty() {
            checker
                .typed
                .associated
                .predicates
                .insert(self_def, predicates.clone());
        }
        let signature = Method {
            owner: self_def,
            input: Some(input),
            target,
            binder,
            predicates,
            destructor: true,
        };
        Ok((method, signature))
    }

    pub(in crate::names::types) fn complete(&self, checker: &mut Checker<'_>) -> Result<()> {
        if self.is_empty() {
            return Ok(());
        }
        let mut terms = Terms::default();
        let mut facts = Vec::new();
        let mut methods = HashSet::default();
        let mut bounds = DropBounds::default();
        for &self_def in &self.definitions {
            let owner = checker.graph.def(self_def);
            let site = owner.site.ok_or(Missing("local definition site"))?;
            let method = if checker.listing.semantics {
                self.members[&owner.scope][0]
            } else {
                let (method, signature) = self.header(checker, self_def, &mut terms, &mut facts)?;
                let source = checker.graph.def(method).source_site()?;
                let item = checker.item(source).clone();
                checker.declare_function(
                    method,
                    source,
                    &item,
                    (&mut terms, &mut facts),
                    Some(signature),
                )?;
                method
            };
            let target = checker.typed.definition_type(self_def)?;
            let Shape::Aggregate(_, nominal, ..) = checker.typed.types.get(target) else {
                unreachable!();
            };
            if checker.typed.aggregates.destructors.contains_key(&nominal) {
                return Err(checker.error(
                    site,
                    "conflicting Drop implementations for the same nominal type",
                ));
            }
            if checker.typed.aggregates.nominals[nominal as usize]
                .derives
                .copy
            {
                return Err(checker.error(site, "a type cannot implement both Copy and Drop"));
            }
            let arguments = checker.drop_arguments(site, self_def, target)?;
            checker.record_drop_may_dangle(site, target, &arguments)?;
            if checker.listing.semantics {
                checker.retain_drop_member(self_def, method)?;
            }
            checker.typed.aggregates.destructors.insert(nominal, method);
            if !arguments.is_empty() {
                checker
                    .typed
                    .aggregates
                    .drop_arguments
                    .insert(nominal, arguments);
                checker.typed.templates.insert(
                    method,
                    instances::Template::new(
                        checker.generics.parameters[checker.generics.range(self_def)]
                            .iter()
                            .map(|parameter| parameter.def),
                    ),
                );
            }
            checker.typed.aggregates.nominals[nominal as usize]
                .variants_info
                .integer_cast = false;
            methods.insert(method);
            let predicates = checker.typed.contracts.signatures[&method]
                .predicates
                .clone();
            let source = checker.graph.def(method).source_site()?;
            DropBounds::generic_requirements(
                checker,
                (site, source),
                self_def,
                target,
                &predicates,
            )?;
            bounds.check(checker, site, target, &predicates)?;
        }
        if checker.listing.semantics {
            checker
                .typed
                .associated
                .members
                .sort_unstable_by_key(|member| member.def);
        } else {
            checker.sort_function_declarations();
        }
        checker.record_explicit_destructors(&methods);
        Ok(())
    }

    pub(in crate::names::types) fn validate_trait_coverage(
        &self,
        checker: &mut Checker<'_>,
    ) -> Result<()> {
        if self.is_empty() || !checker.has_trait_predicates() {
            return Ok(());
        }
        let mut work = DropTraitCoverage::default();
        for &owner in &self.definitions {
            let definition = checker.graph.def(owner);
            let site = definition.site.ok_or(Missing("local definition site"))?;
            let method = self.members[&definition.scope][0];
            let target = checker.typed.definition_type(owner)?;
            let Shape::Aggregate(nominal, ..) = checker.typed.types.get(target) else {
                unreachable!();
            };
            let has_trait =
                |(_, predicate): &(Site, Predicate)| matches!(predicate, Predicate::Trait(_));
            if !checker.owner_predicates(method).iter().any(has_trait)
                && !checker.owner_predicates(nominal).iter().any(has_trait)
            {
                continue;
            }
            let actual = checker.owner_predicates(method).to_vec();
            let item = checker.typed.definition_type(method)?;
            let Shape::Item(_, signature, ..) = checker.typed.types.get(item) else {
                unreachable!();
            };
            let Shape::Function {
                binders: universals,
                ..
            } = checker.typed.types.get(signature)
            else {
                unreachable!();
            };
            let required: Vec<_> = checker
                .nominal_requirements(site, target, true)?
                .into_iter()
                .map(|predicate| (site, predicate))
                .collect();
            let method_site = checker.graph.def(method).source_site()?;
            work.equalities.clear();
            work.check(
                checker,
                (method_site, target, universals),
                &actual,
                &required,
                true,
            )?;
            work.check(
                checker,
                (site, target, universals),
                &required,
                &actual,
                false,
            )?;
            if !work.equalities.is_empty() {
                let ItemKind::Function {
                    body: Some(body), ..
                } = checker.item(method_site).kind
                else {
                    unreachable!();
                };
                let body = method_site.child(body);
                checker.body_regions.signatures.insert(
                    body,
                    SignatureRegions::from_equalities(body, universals, &work.equalities)?,
                );
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct DropTraitCoverage {
    regions: regions::Proof,
    traits: TraitProof,
    terms: Terms,
    assumptions: Assumptions,
    nominal_lifetimes: Vec<bool>,
    equalities: Vec<(Region, Region)>,
}

impl DropTraitCoverage {
    fn check(
        &mut self,
        checker: &mut Checker<'_>,
        (site, target, universals): (Site, TypeId, u32),
        provided: &[(Site, Predicate)],
        required: &[(Site, Predicate)],
        formation: bool,
    ) -> Result<()> {
        self.assumptions.clear();
        self.assumptions
            .extend_predicates(checker, site, provided)?;
        self.regions.start(universals, 0, &[]);
        if !formation {
            // The nominal application fixes the lifetimes in Self. An
            // impl-only binder may choose a lifetime satisfying the bounds.
            let Shape::Aggregate(_, _, regions, _) = checker.typed.types.get(target) else {
                unreachable!()
            };
            self.nominal_lifetimes.clear();
            self.nominal_lifetimes.resize(universals as usize, false);
            for &region in checker.typed.types.region_lists.get(regions) {
                let Region::Bound { index, .. } = region else {
                    unreachable!()
                };
                self.nominal_lifetimes[index as usize] = true;
            }
            for (index, &fixed) in self.nominal_lifetimes.iter().enumerate() {
                if !fixed {
                    self.regions.make_existential(u32::try_from(index)?, site);
                }
            }
        }
        self.regions.well_formed(&checker.typed, target, true, site);
        for &(source, predicate) in &self.assumptions.implied {
            self.regions
                .predicate(&checker.typed, predicate, true, source);
        }
        for &(_, predicate) in required {
            if !formation && matches!(predicate, Predicate::Region(..)) {
                self.regions
                    .predicate(&checker.typed, predicate, false, site);
            }
            if let Predicate::Trait(goal) = predicate {
                if !self.traits.prove_application(
                    checker,
                    site,
                    &mut self.terms,
                    &self.assumptions,
                    goal,
                    &mut self.regions,
                )? {
                    let message = if formation {
                        "nominal type argument must implement its declared trait"
                    } else {
                        "Drop impl adds type requirements to its nominal type"
                    };
                    return Err(checker.error(site, message));
                }
                if formation && checker.listing.semantics {
                    self.equalities.extend_from_slice(&self.traits.equalities);
                }
            }
        }
        self.regions.check(checker.graph, site).map_err(|_| {
            let message = if formation {
                "trait argument lifetime requirement is not satisfied: required lifetime does not outlive its target"
            } else {
                "Drop impl adds lifetime requirements to its nominal type"
            };
            checker.error(site, message)
        })
    }
}

impl Method {
    pub(super) fn validate_drop(
        &self,
        checker: &Checker<'_>,
        source: Site,
        signature: TypeId,
        binder: &Binder,
    ) -> Result<()> {
        for lifetime in binder.names.values() {
            if lifetime.index.ok_or(Missing("Drop lifetime index"))? >= self.binder.next
                && (lifetime.predicate || (lifetime.output && !lifetime.input))
            {
                return Err(checker.error(
                    source,
                    "Drop method cannot introduce early-bound lifetime parameters",
                ));
            }
        }
        let Shape::Function {
            parameters, result, ..
        } = checker.typed.types.get(signature)
        else {
            unreachable!()
        };
        let receiver = checker.typed.types.lists.get(parameters)[0];
        let Shape::Reference(true, lifetime, referent) = checker.typed.types.get(receiver) else {
            return Err(checker.error(
                self.input.ok_or(Missing("input"))?.0,
                "Drop receiver must have type &mut Self",
            ));
        };
        if !matches!(lifetime, Region::Bound { depth: 0, index } if index >= self.binder.next)
            || referent != self.target
        {
            return Err(checker.error(
                self.input.ok_or(Missing("input"))?.0,
                "Drop receiver requires an independent lifetime and the exact Self type",
            ));
        }
        if result != UNIT {
            return Err(checker.error(source, "Drop method must return unit"));
        }
        Ok(())
    }
}

impl TypedCrate {
    pub(in crate::names::types) fn drop_captures(
        &mut self,
        ty: TypeId,
    ) -> (store::List, store::List) {
        let Shape::Aggregate(_, nominal, lifetimes, arguments) = self.types.get(ty) else {
            unreachable!()
        };
        let arguments =
            self.aggregates
                .drop_arguments
                .get(&nominal)
                .map_or(store::List::EMPTY, |slots| {
                    let inputs = self.types.arguments.get(arguments);
                    let arguments: Vec<_> =
                        slots.iter().map(|&slot| inputs[slot as usize]).collect();
                    self.types.arguments.intern(&arguments)
                });
        (arguments, lifetimes)
    }

    pub(in crate::names::types) fn const_drop_item(
        &mut self,
        ty: TypeId,
        method: DefId,
    ) -> Option<TypeId> {
        if !self.imported_const_functions.contains(&method)
            && !self
                .const_methods
                .as_ref()
                .is_some_and(|methods| methods.contains(&method))
        {
            return None;
        }
        let Shape::Item(_, signature, ..) = self.types.get(self.definitions[method.index()]?)
        else {
            unreachable!();
        };
        let (arguments, lifetimes) = self.drop_captures(ty);
        Some(
            self.types
                .intern(Shape::Item(method, signature, arguments, lifetimes)),
        )
    }

    pub(in crate::names::types) fn pending_destruction_boundary(
        &self,
        graph: &Graph,
    ) -> Result<()> {
        if let Some(method) = self.aggregates.destructors.values().copied().min() {
            let source = graph.def(method).source_site()?;
            return Err(graph.type_diagnostic(source, "destruction requires a later assignment"));
        }
        Ok(())
    }

    pub(in crate::names::types) fn custom_drop(&self, ty: TypeId) -> Option<DefId> {
        match self.types.get(ty) {
            Shape::Aggregate(_, nominal, _, _) => {
                self.aggregates.destructors.get(&nominal).copied()
            }
            _ => None,
        }
    }
}

impl Checker<'_> {
    fn retain_drop_member(&mut self, owner: DefId, method: DefId) -> FactResult<()> {
        let owner = output_index(
            self.typed
                .associated
                .owners
                .binary_search_by_key(&owner, |entry| entry.self_def)
                .map_err(|_| Missing("destructor owner"))?,
        )?;
        let typed = &mut self.typed;
        let Shape::Item(_, signature, ..) = typed.types.get(typed.definition_type(method)?) else {
            unreachable!()
        };
        let Shape::Function { parameters, .. } = typed.types.get(signature) else {
            unreachable!()
        };
        typed.associated.members.push(Member {
            def: method,
            owner,
            receiver: Some((typed.types.lists.get(parameters)[0], 1)),
        });
        Ok(())
    }

    pub(in crate::names::types) fn item(&self, site: Site) -> &Item {
        let Syntax::Item(item, _) = self.syntax(site) else {
            unreachable!()
        };
        &self.graph.modules.file(site.file).arena.items.records[item.0 as usize]
    }

    pub(in crate::names::types) fn resolved_type(&self, mut site: Site) -> Option<DefId> {
        loop {
            match self.syntax(site) {
                Syntax::Group(inner)
                | Syntax::Expansion(_, Some(inner))
                | Syntax::Attributed(_, _, inner) => site = site.child(inner),
                _ => return self.references.get(&site).copied(),
            }
        }
    }

    fn drop_target(
        &mut self,
        site: Site,
        self_def: DefId,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
    ) -> Result<(TypeId, Binder, DropPredicates)> {
        let item = self.item(site).clone();
        let ItemKind::Impl {
            unsafe_,
            negative,
            trait_path: Some(path),
            target,
            ..
        } = item.kind
        else {
            unreachable!()
        };
        let dangles = self
            .graph
            .may_dangle_parameters
            .as_ref()
            .is_some_and(|parameters| {
                self.children(site, item.generics)
                    .filter_map(|site| self.graph.unwrapped(site))
                    .any(|parameter| parameters.contains(&parameter))
            });
        if dangles && !unsafe_ {
            return Err(self.error(
                site,
                "Drop with may_dangle parameters requires an unsafe impl",
            ));
        }
        if unsafe_ != dangles
            || negative
            || path_lifetimes(self, site.child(path), false)?.is_some()
        {
            return Err(self.error(
                site,
                "Drop requires a positive safe impl without trait arguments",
            ));
        }
        let target_site = site.child(target);
        if let Some(def) = self.resolved_type(target_site)
            && self.typed.contracts.arities.get(&def).copied().unwrap_or(0) != 0
            && generics::split_arguments(self, target_site)?.0.is_empty()
        {
            return Err(self.error(
                target_site,
                "impl target requires explicit lifetime arguments",
            ));
        }
        let binder = self.nominal_binder(site, item.generics)?;
        let mut annotation = Annotation::new(self, terms, facts, None, None);
        annotation.frames.push(binder);
        annotation
            .frames
            .last_mut()
            .ok_or(Missing("active frame"))?
            .mode = LifetimeMode::Input;
        let target = annotation.lower(target_site, 0)?.resolved_type()?;
        let arguments = match annotation.checker.typed.types.get(target) {
            Shape::Aggregate(def, _, arguments, _)
                if annotation.checker.graph.def(def).site.is_some() =>
            {
                arguments
            }
            _ => {
                return Err(annotation
                    .checker
                    .error(site, "Drop requires a local struct or enum target"));
            }
        };
        let mut seen = HashSet::default();
        if !annotation
            .checker
            .typed
            .types
            .region_lists
            .get(arguments)
            .iter()
            .all(|&region| matches!(region, Region::Bound { depth: 0, .. }) && seen.insert(region))
        {
            return Err(annotation.checker.error(
                site,
                "Drop target requires distinct lifetime parameters without specialization",
            ));
        }
        annotation.checker.typed.definitions[self_def.index()] = Some(target);
        annotation
            .frames
            .last_mut()
            .ok_or(Missing("active frame"))?
            .mode = LifetimeMode::Predicate;
        annotation.projection_owner = Some(self_def);
        annotation.lower_predicates(site, item.generics, item.where_clause)?;
        let binder = annotation.frames.pop().ok_or(Missing("active frame"))?;
        let predicates = std::mem::take(&mut annotation.predicates);
        self.publish_type_facts(facts)?;
        Ok((target, binder, predicates))
    }

    fn drop_arguments(
        &mut self,
        site: Site,
        impl_def: DefId,
        target: TypeId,
    ) -> Result<Box<[u32]>> {
        self.schema_slots(impl_def, target).map_err(|failure| {
            let reason = match failure {
                SchemaMismatch::Specialized => {
                    "Drop target requires distinct type and const parameters without specialization"
                }
                SchemaMismatch::Unconstrained => {
                    "Drop impl has unconstrained type or const parameters"
                }
            };
            self.error(site, reason)
        })
    }

    fn record_drop_may_dangle(
        &mut self,
        site: Site,
        target: TypeId,
        slots: &[u32],
    ) -> FactResult<()> {
        use crate::syntax::items::GenericKind;

        let Some(marked) = &self.graph.may_dangle_parameters else {
            return Ok(());
        };
        let Shape::Aggregate(_, nominal, regions, _) = self.typed.types.get(target) else {
            unreachable!()
        };
        let regions = self.typed.types.region_lists.get(regions);
        let file = self.graph.modules.file(site.file);
        let mut dangles = Vec::new();
        let mut lifetime = 0;
        let mut argument = 0;
        for parameter in self
            .children(site, self.item(site).generics)
            .filter_map(|site| self.graph.unwrapped(site))
        {
            let Syntax::Generic(id) = self.syntax(parameter) else {
                unreachable!()
            };
            let kind = file.arena.items.generics[id as usize].kind;
            if matches!(kind, GenericKind::Lifetime) {
                if marked.contains(&parameter)
                    && let Some(index) = regions.iter().position(|&region| {
                        region
                            == Region::Bound {
                                depth: 0,
                                index: lifetime,
                            }
                    })
                {
                    dangles.push(output_index(index)?);
                }
                lifetime += 1;
            } else {
                if marked.contains(&parameter) {
                    dangles.push(output_index(regions.len())? + slots[argument]);
                }
                argument += 1;
            }
        }
        if !dangles.is_empty() {
            dangles.sort_unstable();
            self.typed
                .aggregates
                .drop_may_dangle
                .get_or_insert_with(Box::default)
                .insert(nominal, dangles.into_boxed_slice());
        }
        Ok(())
    }
}

pub(super) enum SchemaMismatch {
    Specialized,
    Unconstrained,
}

impl Checker<'_> {
    pub(super) fn schema_slots(
        &self,
        impl_def: DefId,
        target: TypeId,
    ) -> std::result::Result<Box<[u32]>, SchemaMismatch> {
        let Shape::Aggregate(_, _, _, arguments) = self.typed.types.get(target) else {
            unreachable!()
        };
        let arguments = self.typed.types.arguments.get(arguments);
        let parameters = &self.generics.parameters[self.generics.range(impl_def)];
        let mut inverse = vec![u32::MAX; parameters.len()];
        let slots: HashMap<_, _> = parameters
            .iter()
            .enumerate()
            .map(|(index, parameter)| (parameter.def, index))
            .collect();
        for (index, argument) in arguments.iter().enumerate() {
            let def = match *argument {
                Argument::Type(ty) => match self
                    .typed
                    .types
                    .get(ty.concrete().ok_or(SchemaMismatch::Specialized)?)
                {
                    Shape::Parameter(def, _) => Some(def),
                    _ => None,
                },
                Argument::Const(ConstArgument::Parameter(def)) => Some(def),
                Argument::Const(_) => None,
            };
            if let Some(slot) = def.and_then(|def| slots.get(&def))
                && inverse[*slot] == u32::MAX
            {
                inverse[*slot] = u32::try_from(index).map_err(|_| SchemaMismatch::Specialized)?;
            } else {
                return Err(SchemaMismatch::Specialized);
            }
        }
        if inverse.contains(&u32::MAX) {
            return Err(SchemaMismatch::Unconstrained);
        }
        Ok(inverse.into_boxed_slice())
    }

    pub(super) fn rust_abi(&self, source: Site, qualifiers: &FunctionQualifiers) -> bool {
        !qualifiers.external() || self.explicit_rust_abi(source, qualifiers.abi())
    }

    pub(super) fn explicit_rust_abi(&self, source: Site, abi: Option<NodeId>) -> bool {
        abi.is_some_and(|node| {
            let site = source.child(node);
            let Syntax::Literal(id) = self.syntax(site) else {
                return false;
            };
            self.literal(
                site,
                id,
                |literal| matches!(literal, Literal::String(_, bytes) if bytes.as_ref() == b"Rust"),
            )
        })
    }

    fn drop_receiver(
        &self,
        site: Site,
        item: &Item,
        target: TypeId,
    ) -> Result<(Site, Site, InputType)> {
        let ItemKind::Function {
            ref qualifiers,
            parameters,
            body,
            ..
        } = item.kind
        else {
            unreachable!()
        };
        if qualifiers.asynchronous
            || qualifiers.is_unsafe()
            || qualifiers.constant
            || !self.rust_abi(site, qualifiers)
            || !matches!(item.visibility, Visibility::Private)
            || body.is_none()
        {
            return Err(self.error(site,
                "Drop method must be a safe, non-const, non-async Rust method with an inherited visibility and a body"));
        }
        for generic in self
            .children(site, item.generics)
            .filter_map(|s| self.graph.unwrapped(s))
        {
            let Syntax::Generic(id) = self.syntax(generic) else {
                unreachable!()
            };
            let kind = self.graph.modules.file(site.file).arena.items.generics[id as usize].kind;
            if !matches!(kind, GenericKind::Lifetime) {
                return Err(self.error(
                    site,
                    "type/const parameters and lifetime bounds require later semantic assignments",
                ));
            }
        }
        let mut parameters = self
            .children(site, parameters)
            .filter_map(|s| self.graph.unwrapped(s));
        let Some(param) = parameters.next().filter(|_| parameters.next().is_none()) else {
            return Err(self.error(site, "Drop requires exactly one receiver parameter"));
        };
        let Syntax::Parameter(pattern, annotation) = self.syntax(param) else {
            return Err(self.error(param, "Drop method requires a self receiver"));
        };
        let receiver = param.child(pattern);
        let (binding, input) = match self.syntax(receiver) {
            Syntax::ReferencePattern(mutable, binding)
                if self.is_self_binding(param.child(binding)) =>
            {
                if !mutable {
                    return Err(self.error(param, "Drop receiver must have type &mut Self"));
                }
                (
                    param.child(binding),
                    InputType::Receiver {
                        site: receiver,
                        named: false,
                        mutable,
                        target,
                        elide_output: false,
                    },
                )
            }
            Syntax::Receiver(mutable, _) => {
                if !mutable {
                    return Err(self.error(param, "Drop receiver must have type &mut Self"));
                }
                (
                    receiver,
                    InputType::Receiver {
                        site: receiver,
                        named: true,
                        mutable,
                        target,
                        elide_output: false,
                    },
                )
            }
            _ if self.is_self_binding(receiver) => {
                let Some(ty) = annotation else {
                    return Err(self.error(param, "Drop receiver must borrow self mutably"));
                };
                (receiver, InputType::Annotation(param.child(ty)))
            }
            _ => return Err(self.error(param, "Drop method requires a self receiver")),
        };
        Ok((param, binding, input))
    }

    pub(super) fn is_self_binding(&self, site: Site) -> bool {
        matches!(self.syntax(site), Syntax::Binding { name, .. }
            if self.graph.modules.file(site.file).source.spelling(name) == "self")
    }

    fn record_explicit_destructors(&mut self, methods: &HashSet<DefId>) {
        for reference in &self.graph.references {
            if reference.namespace != Namespace::Value {
                continue;
            }
            let site = reference.site;
            let explicit = match reference.target {
                Target::Def(def) => methods.contains(&def),
                Target::Associated(def) => {
                    let Syntax::Path(_, segments) = self.syntax(site) else {
                        continue;
                    };
                    let Some(last) = self.children(site, segments).next_back() else {
                        continue;
                    };
                    let name = match self.syntax(last) {
                        Syntax::Applied(name, ..) => last.child(name),
                        _ => last,
                    };
                    matches!(self.syntax(name), Syntax::Name)
                        && self.name(name) == "drop"
                        && (Some(def) == self.graph.language_drop
                            || self.typed.definitions[def.index()]
                                .is_some_and(|ty| self.typed.custom_drop(ty).is_some()))
                }
                _ => false,
            };
            if explicit {
                self.explicit_destructors.insert(site);
            }
        }
    }
}

#[derive(Default)]
struct DropBounds {
    proof: regions::Proof,
    walk: regions::types::Walk,
    edges: HashMap<Region, Vec<Region>>,
    seen: HashSet<Region>,
    pending: Vec<Region>,
}

impl DropBounds {
    fn generic_requirements(
        checker: &mut Checker<'_>,
        (site, method): (Site, Site),
        owner: DefId,
        target: TypeId,
        impl_predicates: &[(Site, Predicate)],
    ) -> Result<()> {
        use regions::{Capability, CapabilityCause};
        if !checker.parameterized(owner) {
            return Ok(());
        }
        let mut impl_bounds: Vec<_> = impl_predicates.iter().map(|&(_, bound)| bound).collect();
        let cause = CapabilityCause::NominalArgument;
        for slot in checker.generics.range(owner) {
            let parameter = checker.generics.parameters[slot];
            if let Some(ty) = checker.typed.definitions[parameter.def.index()] {
                for capability in [Capability::Sized, Capability::Copy, Capability::Clone] {
                    if capability.holds(&checker.typed.types, ty) {
                        impl_bounds.push(Predicate::Capability(ty, capability, cause));
                    }
                }
            }
        }
        let nominal_bounds = checker.nominal_requirements(site, target, true)?;
        let typed = &checker.typed;
        // Compare logical requirements without consulting flags on the rigid
        // impl parameters: those flags describe the impl environment.
        let mut proof = regions::Proof::default();
        let Shape::Aggregate(_, _, lifetimes, _) = typed.types.get(target) else {
            unreachable!()
        };
        let universals = typed
            .types
            .region_lists
            .get(lifetimes)
            .iter()
            .filter_map(|&region| {
                if let Region::Bound { index, .. } = region {
                    Some(index + 1)
                } else {
                    None
                }
            })
            .max()
            .unwrap_or(0);
        let declare = |proof: &mut regions::Proof, predicates: &[Predicate], assumption, source| {
            for &predicate in predicates {
                if let Predicate::Capability(..) = predicate {
                    proof.predicate(typed, predicate, assumption, source);
                }
            }
        };
        proof.start(universals, 0, &[]);
        declare(&mut proof, &impl_bounds, true, method);
        declare(&mut proof, &nominal_bounds, false, method);
        proof.prove_header_capabilities(typed, checker.graph, method)?;

        proof.start(universals, 0, &[]);
        declare(&mut proof, &nominal_bounds, true, site);
        declare(&mut proof, &impl_bounds, false, site);
        proof
            .prove_header_capabilities(typed, checker.graph, site)
            .map_err(|_| {
                checker.error(site, "Drop impl adds type requirements to its nominal type")
            })?;
        Self::check_generic_outlives(checker, site, target, &nominal_bounds, &impl_bounds)
    }

    fn check_generic_outlives(
        checker: &Checker<'_>,
        site: Site,
        target: TypeId,
        nominal_bounds: &[Predicate],
        impl_bounds: &[Predicate],
    ) -> Result<()> {
        let typed = &checker.typed;
        let Shape::Aggregate(_, nominal, lifetimes, _) = typed.types.get(target) else {
            unreachable!()
        };
        let lifetimes = typed.types.region_lists.get(lifetimes);
        let mut allowed = HashSet::default();
        for &bound in nominal_bounds {
            if let Predicate::Type(ty, region) = bound {
                allowed.extend(
                    typed
                        .types
                        .type_parameters(ty)
                        .into_iter()
                        .map(|p| (p, region)),
                );
            }
        }
        let mut pending: Vec<_> = typed
            .aggregates
            .variants(nominal)
            .iter()
            .flat_map(|variant| typed.aggregates.fields(variant))
            .map(|field| field.ty)
            .collect();
        let mut seen = HashSet::default();
        let mut implied = Vec::new();
        while let Some(ty) = pending.pop() {
            if !seen.insert(ty) {
                continue;
            }
            match typed.types.get(ty) {
                Shape::Reference(_, Region::Bound { depth: 0, index }, referent) => {
                    implied.push((referent, lifetimes[index as usize]));
                    pending.push(referent);
                }
                Shape::Tuple(fields) => pending.extend_from_slice(typed.types.lists.get(fields)),
                Shape::Array(child, _) | Shape::DependentArray(child, _) => pending.push(child),
                _ => {}
            }
        }
        let Shape::Aggregate(owner, _, _, arguments) = typed.types.get(target) else {
            unreachable!()
        };
        let arguments = typed.types.arguments.get(arguments);
        for (ty, region) in implied {
            for parameter in typed.types.type_parameters(ty) {
                if let Some(Argument::Type(actual)) =
                    checker.generics.argument(owner, arguments, parameter)
                {
                    allowed.extend(
                        typed
                            .types
                            .type_parameters(actual.resolved_type()?)
                            .into_iter()
                            .map(|parameter| (parameter, region)),
                    );
                }
            }
        }
        let mut edges = HashMap::<Region, Vec<Region>>::default();
        for &bound in impl_bounds {
            if let Predicate::Region(a, b) = bound {
                edges.entry(a).or_default().push(b);
            }
        }
        let mut work = regions::LIMIT;
        for &bound in impl_bounds {
            let Predicate::Type(ty, region) = bound else {
                continue;
            };
            let parameters = typed.types.type_parameters(ty);
            if parameters.is_empty() {
                continue;
            }
            let mut regions = vec![region];
            let mut visited = HashSet::default();
            while let Some(region) = regions.pop() {
                work = work
                    .checked_sub(1)
                    .ok_or_else(|| checker.error(site, "region contract work budget exhausted"))?;
                if !visited.insert(region) {
                    continue;
                }
                if region == Region::Static || lifetimes.contains(&region) {
                    if parameters.iter().any(|&p| {
                        !allowed.contains(&(p, region)) && !allowed.contains(&(p, Region::Static))
                    }) {
                        return Err(checker.error(
                            site,
                            "Drop impl adds lifetime requirements to its nominal type",
                        ));
                    }
                } else {
                    regions.extend(edges.get(&region).into_iter().flatten().copied());
                }
            }
        }
        Ok(())
    }

    fn check(
        &mut self,
        checker: &Checker<'_>,
        site: Site,
        target: TypeId,
        predicates: &[(Site, Predicate)],
    ) -> Result<()> {
        if predicates.is_empty() {
            return Ok(());
        }
        let typed = &checker.typed;
        let Shape::Aggregate(_, _, arguments, _) = typed.types.get(target) else {
            unreachable!()
        };
        let arguments = typed.types.region_lists.get(arguments);
        if arguments.is_empty() {
            return Ok(());
        }
        let universals = arguments
            .iter()
            .map(|&region| match region {
                Region::Bound { index, .. } => index + 1,
                _ => unreachable!(),
            })
            .max()
            .ok_or(Missing("iter"))?;
        self.proof.start(universals, 0, &[]);
        self.proof.well_formed(typed, target, true, site);
        self.edges.clear();
        for &(_, bound) in predicates {
            match bound {
                Predicate::Region(a, b) => self.edges.entry(a).or_default().push(b),
                Predicate::Type(ty, b) => {
                    for &a in &self.walk.summary(typed, ty).free {
                        self.edges.entry(a).or_default().push(b);
                    }
                }
                Predicate::Capability(..) | Predicate::Trait(_) | Predicate::ProjectionEq(..) => {}
                Predicate::ForAll(_) => {
                    return Err(
                        checker.error(site, "cannot establish quantified destruction requirements")
                    );
                }
                Predicate::WellFormed(_) => unreachable!(),
            }
        }
        let roots: HashSet<_> = arguments.iter().copied().chain([Region::Static]).collect();
        let mut work = regions::LIMIT;
        for &root in arguments {
            self.seen.clear();
            self.pending.clear();
            self.pending
                .extend(self.edges.get(&root).into_iter().flatten().copied());
            while let Some(next) = self.pending.pop() {
                work = work
                    .checked_sub(1)
                    .filter(|_| !self.walk.exhausted)
                    .ok_or_else(|| checker.error(site, "region contract work budget exhausted"))?;
                if next == root || !self.seen.insert(next) {
                    continue;
                }
                if roots.contains(&next) {
                    self.proof
                        .predicate(typed, Predicate::Region(root, next), false, site);
                } else {
                    self.pending
                        .extend(self.edges.get(&next).into_iter().flatten().copied());
                }
            }
        }
        self.proof.check(checker.graph, site).map_err(|_| {
            checker.error(
                site,
                "Drop impl adds lifetime requirements to its nominal type",
            )
        })
    }
}
