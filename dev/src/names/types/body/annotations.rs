use super::{
    Body, Capability, Checker, DefId, HashMap, Kind, Namespace, Predicate, Region, RegionFact,
    RegionOrigin, Result, Shape, Site, Span, Syntax, Target, Term, TypeId, TypedCrate, UnaryOp,
    declarations, generics, site_key, store,
};
use crate::fasthash::HashSet;
use crate::names::types::FactResult;
use crate::source::Missing;
use crate::syntax::TypeFlavor;
use crate::syntax::items::GenericKind;
use std::cmp::Reverse;

#[derive(Clone, Copy)]
enum EarlyAnnotation {
    Reference(bool, TypeId),
    Projection(Site),
}

impl Body<'_, '_> {
    pub(super) fn body_storage_formed(&self, ty: TypeId) -> bool {
        let typed = &self.checker.typed;
        typed.types.well_formed(ty)
            || (self.checker.for_lowir
                && typed.types.has_parameters(ty)
                && self.scoped_storage_formation([(ty, false)]))
    }

    pub(super) fn scoped_storage_formation(
        &self,
        roots: impl IntoIterator<Item = (TypeId, bool)>,
    ) -> bool {
        self.checker
            .typed
            .storage_formation(roots, |ty| self.assumes_sized(ty))
    }

    pub(super) fn assumes_sized(&self, needed: TypeId) -> bool {
        self.scratch
            .trait_work
            .assumptions
            .implied
            .iter()
            .any(|(_, premise)| {
                matches!(premise, Predicate::Capability(ty, capability, _)
                if *ty == needed && capability.implies(Capability::Sized))
            })
    }

    pub(super) fn finish_annotations(&mut self) -> Result<()> {
        let mut next_root = 0;
        let mut next_qualifier = 0;
        self.scratch.substitutions.reset();
        for index in 0..self.scratch.annotations.len() {
            let (site, term) = self.scratch.annotations[index];
            let root = self.scratch.annotation_roots.get(next_root).copied();
            let qualifier = self
                .scratch
                .constant_qualifiers
                .as_ref()
                .and_then(|qualifiers| qualifiers.annotations.get(next_qualifier));
            let ty = if let Some(range) = qualifier
                .filter(|range| (range.start as usize..range.end as usize).contains(&index))
            {
                if range.end as usize == index + 1 {
                    next_qualifier += 1;
                }
                // Qualification still uses the type's nominal and region
                // predicates. Storage is only needed by a value of this type.
                self.resolve_term(term)?
            } else {
                self.finish_term(term)?
            };
            if matches!(self.checker.syntax(site), Syntax::Name | Syntax::Path(..))
                && !root.is_some_and(|root| root.index as usize == index && root.nominal_checked)
            {
                self.require_nominal_capabilities(
                    site,
                    ty,
                    if let Some(root) = root.filter(|root| root.closure_signature) {
                        generics::NominalRequirementContext::ClosureSignature(root.capability)
                    } else {
                        generics::NominalRequirementContext::Annotation(
                            root.map(|root| root.capability),
                        )
                    },
                )?;
            }
            self.checker.prepare_storage_use(ty)?;
            if !self.body_storage_formed(ty) {
                return Err(self.checker.error(site, "body uses an ill-formed type"));
            }
            self.check_privacy(site, ty)?;
            if root.is_some_and(|root| root.index as usize == index) {
                self.retain_storage_outlives(ty);
                if !root.is_some_and(|root| root.closure_signature) {
                    self.checker
                        .typed
                        .contracts
                        .annotations
                        .push((self.regions.root, site, ty));
                }
                next_root += 1;
            }
            self.checker.record(site, ty, None);
        }
        self.scratch.annotations.clear();
        self.scratch.annotation_roots.clear();
        if let Some(qualifiers) = &mut self.scratch.constant_qualifiers {
            qualifiers.annotations.clear();
        }
        // A nominal type in a cast can impose an associated output
        // equality. Check it with this body's bounds before reusing the
        // projection queue for another function.
        if !self
            .scratch
            .local_projections
            .equations
            .as_slice()
            .is_empty()
        {
            self.finish_projection_equalities()?;
        }
        Ok(())
    }

    pub(super) fn local_annotation(&mut self, source: Site) -> Result<Term> {
        let first = u32::try_from(self.checker.typed.regions.len())?;
        let ty = self.lower_body_annotation(declarations::BodyAnnotation::LocalType(source))?;
        let end = u32::try_from(self.checker.typed.regions.len())?;
        if self.checker.inspect_generics && first != end {
            self.checker.typed.retain_local_annotation_facts(first..end);
        }
        Ok(ty)
    }
}

impl TypedCrate {
    fn retain_local_annotation_facts(&mut self, facts: std::ops::Range<u32>) {
        // Keep the checked facts in the body's graph. A range also retains
        // their place in the annotation phase of generic inspection.
        let ranges = self.contracts.local_annotation_facts.ensure();
        if let Some(previous) = ranges
            .last_mut()
            .filter(|previous| previous.end == facts.start)
        {
            previous.end = facts.end;
        } else {
            ranges.push(facts);
        }
    }
}

impl Checker<'_> {
    pub(super) fn retain_callable_annotation_indices(&mut self, facts: &[RegionFact]) {
        let count = facts
            .iter()
            .rev()
            .take_while(|fact| {
                matches!(
                    fact,
                    RegionFact::Variable {
                        origin: RegionOrigin::CallableAnnotation,
                        ..
                    }
                )
            })
            .count();
        if count != 0 {
            // Keep each fact with its body's region graph. Inspection
            // also needs the annotations in their pre-body phase.
            let end = self.typed.regions.len() + facts.len();
            self.typed
                .contracts
                .callable_annotations
                .ensure()
                .extend(end - count..end);
        }
    }

    pub(super) fn prepare_callable_annotations(&mut self) -> FactResult<()> {
        let captured_signatures = self.inspect_generics && self.has_captured_signature_equations();
        if !self.has_projected_signatures() && !captured_signatures {
            return Ok(());
        }
        let mut written = Vec::new();
        let mut projected_calls = HashMap::default();
        let mut outlives_calls = HashMap::default();
        let mut named_lifetimes = Vec::new();
        let mut files = HashSet::default();
        for reference in &self.graph.references {
            let Target::Def(def) = reference.target else {
                continue;
            };
            if reference.namespace != Namespace::Value {
                continue;
            }
            let syntax = self.syntax(reference.site);
            if !matches!(
                syntax,
                Syntax::Name | Syntax::Applied(..) | Syntax::Path(..)
            ) {
                continue;
            }
            let projected = self.has_projected_signature(def);
            let captured_equation =
                captured_signatures && self.quantified_signature_captures(def) == Some(false);
            if projected
                && projected_calls
                    .entry(def)
                    .or_insert_with(|| self.projected_reference_inputs(def))
                    .is_some()
            {
                files.insert(reference.site.file);
            }
            if matches!(syntax, Syntax::Name) {
                continue;
            }
            let range = self.generics.range(def);
            let outlives = if self.inspect_traits && !range.is_empty() {
                outlives_calls
                    .entry(def)
                    .or_insert_with(|| self.named_argument_outlives(def))
                    .as_slice()
            } else {
                &[]
            };
            if !projected && !captured_equation && outlives.is_empty() {
                continue;
            }
            let Ok(Some(arguments)) =
                declarations::path_argument_sites(self, reference.site, false)
            else {
                continue;
            };
            named_lifetimes.clear();
            let mut arguments = arguments.peekable();
            while let Some(argument) =
                arguments.next_if(|&site| declarations::is_lifetime(self, site))
            {
                if !outlives.is_empty() {
                    named_lifetimes.push(self.references.contains_key(&argument));
                }
            }
            for (argument, index) in arguments.zip(range) {
                let parameter = self.generics.parameters[index];
                if !matches!(parameter.kind, GenericKind::Type) {
                    continue;
                }
                let plan = if self.associated_types.contains_key(&argument)
                    && outlives.iter().any(|&(def, slot)| {
                        def == parameter.def && named_lifetimes.get(slot) == Some(&true)
                    }) {
                    EarlyAnnotation::Projection(reference.site)
                } else if (projected || captured_equation)
                    && let Some((mutable, referent)) = self.closed_reference_annotation(argument)
                {
                    EarlyAnnotation::Reference(mutable, referent)
                } else {
                    continue;
                };
                written.push((argument, self.span(argument), plan));
            }
        }
        if !files.is_empty() {
            self.plan_projected_borrow_locals(files, &projected_calls);
        }
        if written.is_empty() {
            return Ok(());
        }

        // Body spans nest for local items. Use their innermost containing
        // body, and leave expansion spans outside a body for ordinary typing.
        let mut bodies: Vec<_> = self
            .typed
            .functions
            .iter()
            .map(|f| (f.body, self.span(f.body)))
            .collect();
        bodies.sort_unstable_by_key(|&(root, span)| {
            (root.file.index(), span.start, Reverse(span.end))
        });
        written.sort_unstable_by_key(|&(site, span, ..)| {
            (site.file.index(), span.start, site.node.index())
        });
        written.dedup_by_key(|(site, ..)| *site);
        let mut pending = bodies.into_iter().peekable();
        let mut enclosing = Vec::<(Site, Span)>::new();
        let mut facts = Vec::new();
        let origin = if self.inspect_generics {
            RegionOrigin::CallableAnnotation
        } else {
            RegionOrigin::Annotation
        };
        for (site, span, annotation) in written {
            let before = |root: Site, body: Span| {
                (root.file.index(), body.start) <= (site.file.index(), span.start)
            };
            let contains = |root: Site, body: Span| root.file == site.file && span.end <= body.end;
            while let Some((root, body)) = pending.next_if(|&(root, body)| before(root, body)) {
                if contains(root, body) {
                    enclosing.push((root, body));
                }
            }
            while enclosing
                .last()
                .is_some_and(|&(root, body)| !contains(root, body))
            {
                enclosing.pop();
            }
            let Some(&(root, _)) = enclosing.last() else {
                continue;
            };
            let (mutable, referent) = match annotation {
                EarlyAnnotation::Reference(mutable, referent) => (mutable, referent),
                EarlyAnnotation::Projection(call) => {
                    self.body_regions
                        .projection_arguments
                        .get_or_insert_with(Box::default)
                        .entry(root)
                        .or_default()
                        .push((call, site));
                    continue;
                }
            };
            let scope = self.body_regions.signatures.entry(root).or_default();
            let region = Region::Pending(scope.next);
            scope.next = scope
                .next
                .checked_add(1)
                .ok_or(Missing("representable scope slot"))?;
            facts.push(RegionFact::Variable {
                body: root,
                source: site,
                region,
                origin,
            });
            self.typed
                .types
                .intern(Shape::Reference(mutable, region, referent));
            self.body_regions
                .annotations
                .get_or_insert_with(Box::default)
                .insert(site, (root, region));
        }
        self.append_callable_annotation_facts(facts)?;
        Ok(())
    }

    fn append_callable_annotation_facts(&mut self, mut facts: Vec<RegionFact>) -> FactResult<()> {
        // Nested bodies can interleave in source order. Group their planned
        // facts in one buffer, retaining region order within each body.
        let key = |fact: &RegionFact| {
            let RegionFact::Variable {
                body,
                region: Region::Pending(region),
                ..
            } = *fact
            else {
                unreachable!()
            };
            (body, region.get())
        };
        facts.sort_unstable_by_key(|fact| {
            let (body, region) = key(fact);
            (site_key(body), region)
        });
        for added in facts.chunk_by(|a, b| key(a).0 == key(b).0) {
            let root = key(&added[0]).0;
            let scope = self
                .body_regions
                .signatures
                .get_mut(&root)
                .ok_or(Missing("body signature"))?;
            let mut retained = if scope.facts.is_empty() && scope.alias_count != 0 {
                declarations::generics::SignatureRegions::alias_facts(root, scope.alias_count)
                    .collect()
            } else {
                std::mem::take(&mut scope.facts).into_vec()
            };
            retained.reserve_exact(added.len());
            retained.extend_from_slice(added);
            scope.facts = retained.into_boxed_slice();
        }
        Ok(())
    }

    fn named_argument_outlives(&self, owner: DefId) -> Vec<(DefId, usize)> {
        let Some(signature) = self.typed.contracts.signatures.get(&owner) else {
            return Vec::new();
        };
        self.owner_predicates(owner)
            .iter()
            .filter_map(|&(_, predicate)| {
                let Predicate::Type(ty, Region::Bound { depth: 0, index }) = predicate else {
                    return None;
                };
                let Shape::Parameter(def, _) = self.typed.types.get(ty) else {
                    return None;
                };
                signature
                    .early
                    .iter()
                    .position(|param| param.index == index)
                    .map(|slot| (def, slot))
            })
            .collect()
    }

    fn projected_reference_inputs(&self, def: DefId) -> Option<store::List> {
        if !self.early_projected_signature(def) {
            return None;
        }
        let types = &self.typed.types;
        let Shape::Item(_, signature, ..) = types.get(self.typed.definitions[def.index()]?) else {
            return None;
        };
        let Shape::Function { parameters, .. } = types.get(signature) else {
            return None;
        };
        let inputs = types.lists.get(parameters);
        let mut callable = false;
        let mut reference = false;
        for &ty in inputs {
            if types.contains_projection(ty) && types.has_regions(ty) {
                match types.get(ty) {
                    Shape::Function { .. } => callable = true,
                    Shape::Reference(..) => reference = true,
                    _ => {}
                }
            }
        }
        (callable && reference).then_some(parameters)
    }

    fn plan_projected_borrow_locals(
        &mut self,
        files: HashSet<crate::names::FileId>,
        declarations: &HashMap<DefId, Option<store::List>>,
    ) {
        let mut locals = HashSet::default();
        let types = &self.typed.types;
        // These operands consume a local reference through a specialized
        // projection. Keep the local and its initializer as terms until
        // the call's projected signature has been formed.
        for file in files {
            let syntax = self.graph.modules.file(file);
            for (node, expression) in syntax.arena.nodes() {
                let Syntax::Call(callee, operands) = expression.kind else {
                    continue;
                };
                if !syntax.configuration.is_active(node) {
                    continue;
                }
                let Some(callee) = self.unwrapped_value(Site { file, node: callee }) else {
                    continue;
                };
                let Some(parameters) = self
                    .references
                    .get(&callee)
                    .and_then(|def| declarations.get(def))
                    .copied()
                    .flatten()
                else {
                    continue;
                };
                let operands = self
                    .children(Site { file, node }, operands)
                    .filter_map(|site| self.unwrapped_value(site));
                for (argument, &parameter) in operands.zip(types.lists.get(parameters)) {
                    let Shape::Reference(_, _, referent) = types.get(parameter) else {
                        continue;
                    };
                    if !types.contains_projection(referent) || !types.has_regions(referent) {
                        continue;
                    }
                    let Syntax::Unary(UnaryOp::Borrow | UnaryOp::BorrowMut, local) =
                        self.syntax(argument)
                    else {
                        continue;
                    };
                    let Some(local) = self.unwrapped_value(argument.child(local)) else {
                        continue;
                    };
                    if let Some(&def) = self.references.get(&local)
                        && self.graph.def(def).kind == Kind::Local
                    {
                        locals.insert(def);
                    }
                }
            }
        }
        self.body_regions.borrowed_locals = (!locals.is_empty()).then(|| Box::new(locals));
    }

    fn unwrapped_value(&self, mut site: Site) -> Option<Site> {
        loop {
            site = self.graph.unwrapped(site)?;
            match self.syntax(site) {
                Syntax::Group(inner) | Syntax::Expansion(_, Some(inner)) => {
                    site = site.child(inner);
                }
                _ => return Some(site),
            }
        }
    }

    fn closed_reference_annotation(&self, site: Site) -> Option<(bool, TypeId)> {
        let Syntax::Type(flavor @ (TypeFlavor::Ref | TypeFlavor::RefMut), children) =
            self.syntax(site)
        else {
            return None;
        };
        let mut children = self.children(site, children);
        let referent = children.next()?;
        if children.next().is_some() || !matches!(self.syntax(referent), Syntax::Name) {
            return None;
        }
        let def = self.resolved_type(referent)?;
        let ty = self.typed.definitions[def.index()]?;
        let types = &self.typed.types;
        (!types.has_regions(ty) && !types.has_parameters(ty) && !types.contains_projection(ty))
            .then_some((matches!(flavor, TypeFlavor::RefMut), ty))
    }

    pub(in crate::names::types) fn planned_annotation(
        &mut self,
        source: Site,
        body: Site,
    ) -> Option<Region> {
        let planned = self.body_regions.annotations.as_deref_mut()?;
        let &(owner, region) = planned.get(&source)?;
        if owner != body {
            return None;
        }
        planned.remove(&source);
        Some(region)
    }
}
