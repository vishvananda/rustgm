use super::{
    Annotation, Application, Assumptions, Checker, DefId, Evidence, HashMap, ItemKind,
    LifetimeMode, List, Missing, Predicate, ProofWork, Region, Result, Shape, Site, TypeId,
    formation, regions,
};
use regions::substitute::Substituter;

#[derive(Default)]
pub(in crate::names::types::declarations) struct SignatureReceivers {
    assumptions: Assumptions,
    proven: HashMap<(TypeId, u32), ProvedReceiver>,
    offset: u32,
    aliases: formation::DeclarationAliases,
    types: Substituter,
}

#[derive(Clone, Copy)]
struct ProvedReceiver {
    result: TypeId,
    source_receiver: TypeId,
    impl_receiver: TypeId,
    start: u32,
    end: u32,
}

impl Annotation<'_, '_> {
    pub(super) fn select_signature_member(
        &mut self,
        source: Site,
        original: TypeId,
        (member, goal): (DefId, Application),
        owner: DefId,
        family: bool,
        written: bool,
    ) -> Result<TypeId> {
        let index_output = self.checker.for_lowir
            && self
                .checker
                .graph
                .index_operator(false)
                .is_some_and(|header| Some(member) == header.output);
        // A concrete receiver can name a member from another impl.
        // This includes a supertrait's member for a struct borrowing
        // through an impl lifetime. Select its storage for the signature
        // while the declaration still proves the lifetime obligations.
        let receiver_member = self.checker.for_lowir
            && !family
            && written
            && match self.checker.typed.types.get(goal.subject) {
                Shape::Reference(..) => true,
                Shape::Aggregate(..) => self.projection_parent.is_some_and(|parent| {
                    self.checker
                        .typed
                        .traits
                        .results
                        .as_ref()
                        .and_then(|results| results.impl_application(parent))
                        .is_some_and(|current| {
                            current.subject == goal.subject && current.definition != goal.definition
                        })
                }),
                _ => false,
            };
        // A concrete projection on another trait can determine an impl
        // method's ABI, even when its trait arguments borrow for lifetimes
        // introduced by that method. Leave projections of the implemented
        // trait to the method's own premises.
        let concrete_result = (self.checker.for_lowir || self.checker.inspect_traits)
            && !family
            && written
            && goal.arguments != List::EMPTY
            && self.signature_source.is_some_and(|signature| {
                matches!(self.checker.item(signature).kind,
                    ItemKind::Function { result: Some(node), .. } if signature.child(node) == source)
            })
            && self.projection_parent.is_none_or(|parent| {
                self.checker.typed.traits.results.as_ref()
                    .and_then(|results| results.impl_application(parent))
                    .is_some_and(|current| current.definition != goal.definition)
            });
        if self.signature_source.is_none()
            || self.projection_parent.is_some()
                && !index_output
                && !receiver_member
                && !concrete_result
            || self.checker.header_readiness.is_some()
            || self.checker.parameterized(owner)
            || self
                .checker
                .owner_predicates(owner)
                .iter()
                .any(|&(_, predicate)| {
                    matches!(predicate, Predicate::Trait(_) | Predicate::ProjectionEq(..))
                })
        {
            return Ok(original);
        }
        let types = &self.checker.typed.types;
        if !goal.has_concrete_inputs(types) {
            return Ok(original);
        }
        // The declaration owns the parent proof, including the original
        // lifetime inputs. The signature and its ABI can use the selected
        // shape as soon as the registered impl determines it.
        let captured = if !family && written && self.checker.inspect_traits {
            self.normalize_concrete_capture(source, original, member, goal)?
        } else {
            None
        };
        let body_binders = if family
            && written
            && self.checker.inspect_generics
            && self.frames.len() == 1
            && self.checker.borrowed_family_projection(original)
            && let Some(signature) = self.signature_source
            && matches!(self.checker.item(signature).kind, ItemKind::Function { body: Some(_), result, .. }
                if self.signature_component == Some(source)
                    || result.is_some_and(|result| signature.child(result) == source))
        {
            self.frames[0].next
        } else {
            0
        };
        let checker = &mut *self.checker;
        let result = match captured {
            Some(result) => Some(result),
            None => {
                checker.selected_projection_view(source, original, (member, goal), body_binders)?
            }
        };
        let Some(result) = result else {
            return Ok(original);
        };
        // A concrete implementation may forward its member to another
        // projection containing a signature lifetime. Resolve that member
        // before using the selected type as a receiver or ABI input. The
        // declaration still proves the forwarding lifetime obligations.
        let result = if checker.for_lowir
            && written
            && !family
            && matches!(checker.typed.types.get(result), Shape::Projection(..))
        {
            checker.normalize_projected_storage(source, result)?
        } else {
            result
        };
        if written && (checker.inspect_traits || concrete_result) {
            checker
                .typed
                .retain_normalized_node(source, original, result);
        }
        Ok(result)
    }

    pub(super) fn normalize_signature_receiver(
        &mut self,
        source: Site,
        original: TypeId,
        member: DefId,
        goal: Application,
    ) -> Result<Option<TypeId>> {
        let Some(signature) = self.signature_source else {
            return Ok(None);
        };
        let [binder] = self.frames.as_slice() else {
            return Ok(None);
        };
        let types = &self.checker.typed.types;
        if !self.checker.inspect_traits
            || self.checker.header_readiness.is_some()
            || self.projection_parent.is_some()
            || !matches!(binder.mode, LifetimeMode::Input | LifetimeMode::Output)
            || goal.lifetimes == List::EMPTY
            || !matches!(types.get(goal.subject), Shape::Reference(_, Region::Bound { depth: 0, .. }, referent)
                if types.has_parameters(referent))
            || binder.names.values().any(|slot| slot.index.is_none())
        {
            return Ok(None);
        }
        // The input has already assigned all named lifetime slots. Lower the
        // signature's complete predicates here so this proof sees their final
        // identities, and let later annotations reuse that typed environment.
        let binders = binder.next;
        if !self.signature_predicates_ready {
            let item = self.checker.item(signature);
            let (generics, where_clause) = (item.generics, item.where_clause);
            self.lower_signature_predicates(signature, generics, where_clause)?;
        }
        if self.signature_receivers.is_none() {
            if !self
                .predicates
                .iter()
                .any(|&(_, predicate)| matches!(predicate, Predicate::Region(..)))
            {
                return Ok(None);
            }
            let mut receivers = Box::<SignatureReceivers>::default();
            receivers
                .assumptions
                .extend_predicates(self.checker, source, &self.predicates)?;
            self.signature_receivers = Some(receivers);
        }
        let normalized = self
            .signature_receivers
            .as_mut()
            .ok_or(Missing("signature receivers"))?
            .normalize(self.checker, source, (original, binders), (member, goal))?;
        if let Some(result) = normalized {
            self.checker
                .typed
                .retain_normalized_node(source, original, result);
        }
        Ok(normalized)
    }
}

impl SignatureReceivers {
    pub(in crate::names::types::declarations) fn projections(self) -> Vec<TypeId> {
        let mut roots: Vec<_> = self.proven.into_keys().map(|(ty, _)| ty).collect();
        roots.sort_unstable_by_key(|ty| ty.index());
        roots.dedup();
        roots
    }

    fn normalize(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        key @ (_, binders): (TypeId, u32),
        (member, goal): (DefId, Application),
    ) -> Result<Option<TypeId>> {
        if let Some(&proved) = self.proven.get(&key) {
            // The environment and rigids are identical. Rebase its structural
            // evidence for this occurrence using only its own witness range.
            let end = self
                .offset
                .checked_add(proved.end - proved.start)
                .filter(|end| *end as usize <= regions::LIMIT)
                .ok_or_else(|| checker.error(source, "region contract work budget exhausted"))?;
            let types = &mut checker.typed.types;
            self.types.reset();
            for ty in [proved.source_receiver, proved.impl_receiver] {
                self.types.rewrite(types, ty, 0, &|region, _| match region {
                    Region::Pending(id) if id.get() > proved.start && id.get() <= proved.end => {
                        Region::Pending(crate::arena_index::slot(
                            (id.get() - proved.start - 1 + self.offset) as usize,
                        ))
                    }
                    _ => region,
                });
            }
            self.offset = end;
            return Ok(Some(proved.result));
        }

        let checkpoint = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let mut work = checker
            .typed
            .traits
            .results_mut()?
            .projections
            .scratch
            .take()
            .unwrap_or_default();
        let proved = self.prove(checker, source, &mut work, binders, (member, goal));
        work.solver.start_body();
        if matches!(proved, Ok(None)) && revision == checker.type_publication_revision() {
            if checkpoint.has_new_shapes(&checker.typed.types) {
                work.regions.forget_type_summaries();
            }
            checker.typed.types.rewind(checkpoint);
        }
        checker.typed.traits.results_mut()?.projections.scratch = Some(work);
        let Some(proved) = proved? else {
            return Ok(None);
        };
        self.offset = proved.end;
        let result = proved.result;
        self.proven.insert(key, proved);
        Ok(Some(result))
    }

    fn prove(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        work: &mut ProofWork,
        binders: u32,
        (member, goal): (DefId, Application),
    ) -> Result<Option<ProvedReceiver>> {
        work.solver.start_body();
        work.regions.start_declaration_scope(binders, self.offset);
        for &(site, predicate) in &self.assumptions.implied {
            work.regions
                .predicate(&checker.typed, predicate, true, site);
        }
        work.regions
            .well_formed(&checker.typed, goal.subject, false, source);
        self.aliases
            .open(checker, &mut work.regions, binders, source)?;
        let opened = self.aliases.application(&mut checker.typed.types, goal);
        self.types.reset();
        self.types.rewrite(
            &mut checker.typed.types,
            goal.subject,
            0,
            &|region, depth| match region {
                Region::Bound { depth: owner, .. } if owner == depth => Region::Static,
                _ => region,
            },
        );
        let Some(Evidence::Implemented {
            implementation,
            lifetimes,
            arguments,
        }) = work.solver.check_closed_projection(
            checker,
            source,
            &mut work.terms,
            &self.assumptions,
            opened,
            &mut work.regions,
        )?
        else {
            return Ok(None);
        };
        let types = &checker.typed.types;
        let header_slots = types.region_lists.get(implementation.application.lifetimes);
        let matched = types.region_lists.get(lifetimes);
        let mut result_slots = matched.to_vec();
        // Open the result's forwarded arguments independently of the
        // selected receiver. The result may erase these inputs after proof.
        for &slot in header_slots {
            if let Region::Bound { depth: 0, index } = slot {
                let slot = index as usize;
                if result_slots[slot] == matched[slot] {
                    result_slots[slot] = work.regions.alias_declaration_region(
                        &checker.typed,
                        source,
                        matched[slot],
                    );
                }
            }
        }
        let result_slots = checker.typed.types.region_lists.intern(&result_slots);
        let selected = checker.selected_associated_result(
            source,
            member,
            implementation.owner,
            arguments,
            result_slots,
        )?;
        let selected = work.solver.normalize_declaration_type(
            checker,
            source,
            &self.assumptions,
            selected,
            &mut work.regions,
        )?;
        let types = &mut checker.typed.types;
        if types.has_regions(selected)
            || types.contains_projection(selected)
            || work.regions.check(checker.graph, source).is_err()
        {
            return Ok(None);
        }
        let lifetimes = types.region_lists.get(lifetimes).to_vec();
        let impl_receiver = work.solver.rebase_projection_subject(
            types,
            implementation.application.subject,
            &lifetimes,
        );
        Ok(Some(ProvedReceiver {
            result: selected,
            source_receiver: opened.subject,
            impl_receiver,
            start: self.offset,
            end: work.regions.declaration_witness_base().get() - 1,
        }))
    }
}
