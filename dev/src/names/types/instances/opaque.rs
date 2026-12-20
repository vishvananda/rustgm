use super::{
    Argument, Checker, ConstArgument, DefId, HashMap, Instance, List, Missing, Result, Shape, Site,
    Terms, TypeId, TypedCrate, Types, declarations, ir, store,
};
use crate::fasthash::HashSet;
use crate::names::source_bindings::Role;
use declarations::opaque::HiddenSubstitution;
use declarations::traits::{Application, Assumptions, Evidence, Goal, Outcome, TraitProof};

#[derive(Default)]
pub(in crate::names::types) struct Storage {
    next: usize,
    prepared_projections: usize,
    projected_frames: Option<Box<HashMap<(DefId, Application), TypeId>>>,
    scratch: Option<Box<Scratch>>,
    async_closures: Option<Box<AsyncClosures>>,
}

struct AsyncClosures {
    planner: ir::FramePlanner,
    imports: HashMap<TypeId, Instance>,
    authored_frames: HashMap<TypeId, TypeId>,
    scalar_ids: HashMap<ConstArgument, u32>,
}

#[derive(Default)]
struct Scratch {
    pending: HashSet<TypeId>,
    work: Vec<Work>,
    substitution: HiddenSubstitution,
}

enum Work {
    Visit(TypeId),
    Select(TypeId),
    Finish(TypeId, TypeId),
}

impl Storage {
    /// Resolve an associated receiver through the concrete implementation
    /// of an opaque type. Source checking sees only the public interface.
    /// At dispatch, the iterator itself and an adapter that stores it must
    /// agree on the same selected representation.
    pub(super) fn callable_receiver(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        solver: &mut TraitProof,
        site: Site,
        receiver: TypeId,
    ) -> Result<TypeId> {
        let ty = self.reveal(checker, terms, solver, site, receiver)?;
        if let Shape::Projection(member, owner, regions, arguments) = checker.typed.types.get(ty)
            && matches!(checker.typed.types.get(owner), Shape::Opaque(..))
            && !checker.typed.types.has_parameters(owner)
        {
            let hidden = self.reveal(checker, terms, solver, site, owner)?;
            let concrete = checker
                .typed
                .types
                .intern(Shape::Projection(member, hidden, regions, arguments));
            let storage = checker.normalize_projected_storage(site, concrete)?;
            if !checker.typed.types.contains_projection(storage) {
                checker.typed.types.reveal_projection_storage(ty, storage);
                return Ok(storage);
            }
        }
        if checker.typed.types.contains_projection(ty)
            && !checker.typed.types.storage_has_parameters(ty)
        {
            return checker.normalize_projected_storage(site, ty);
        }
        Ok(ty)
    }

    pub(in crate::names::types) fn reveal(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        solver: &mut TraitProof,
        site: Site,
        opaque: TypeId,
    ) -> Result<TypeId> {
        if let Some(selected) = checker.typed.types.revealed(opaque) {
            self.prepare_closure_frame(checker, terms, site, selected)?;
            return Ok(selected);
        }
        if let Some(frame) = self.select_projected_future(checker, terms, solver, site, opaque)? {
            self.prepare_closure_frame(checker, terms, site, frame)?;
            return Ok(frame);
        }
        if !matches!(checker.typed.types.get(opaque), Shape::Opaque(..)) {
            let frame = Self::reveal_frame(&mut checker.typed, opaque);
            self.prepare_closure_frame(checker, terms, site, frame)?;
            return Ok(frame);
        }
        let scratch = self.scratch.get_or_insert_with(Box::default);
        let Scratch {
            pending,
            work,
            substitution,
        } = scratch.as_mut();
        pending.clear();
        work.clear();
        work.push(Work::Visit(opaque));
        terms.reset();
        while let Some(task) = work.pop() {
            let current = match task {
                Work::Visit(ty) | Work::Select(ty) => ty,
                Work::Finish(ty, hidden) => {
                    let types = &mut checker.typed.types;
                    let hidden = types.revealed(hidden).unwrap_or(hidden);
                    types
                        .opaque_storage
                        .get_or_insert_with(Box::default)
                        .insert(ty, hidden);
                    pending.remove(&ty);
                    continue;
                }
            };
            if checker.typed.types.revealed(current).is_some() {
                continue;
            }
            let Shape::Opaque(id, _, regions, arguments) = checker.typed.types.get(current) else {
                unreachable!()
            };
            let declaration = checker
                .typed
                .opaque_returns
                .as_ref()
                .ok_or(Missing("opaque return table"))?
                .get(id);
            let source = declaration.source;
            if matches!(task, Work::Visit(_)) {
                if !pending.insert(current) {
                    return Err(checker.error(source, "cycle in opaque return types"));
                }
                if pending.len() > 65_536 {
                    return Err(checker.error(source, "opaque storage proof work budget exhausted"));
                }
                if declaration.trait_result {
                    let types = &checker.typed.types;
                    let subject = Self::trait_subject(types, arguments)?;
                    if matches!(types.get(subject), Shape::Opaque(..))
                        && types.revealed(subject).is_none()
                    {
                        work.push(Work::Select(current));
                        work.push(Work::Visit(subject));
                        continue;
                    }
                }
            }
            let mut hidden = if declaration.trait_result {
                Self::select_override(checker, solver, site, current, (terms, substitution))?
                    .ok_or_else(|| {
                        checker.error(source, "opaque return has no selected implementation")
                    })?
            } else {
                Self::defining_type(
                    checker,
                    site,
                    id,
                    (regions, arguments),
                    (terms, substitution),
                )?
            };
            if checker.typed.types.contains_projection(hidden) {
                hidden = checker.normalize_projected_storage(site, hidden)?;
            }
            let types = &mut checker.typed.types;
            if matches!(types.get(hidden), Shape::Opaque(..)) && types.revealed(hidden).is_none() {
                work.push(Work::Finish(current, hidden));
                work.push(Work::Visit(hidden));
            } else {
                let hidden = types.revealed(hidden).unwrap_or(hidden);
                types
                    .opaque_storage
                    .get_or_insert_with(Box::default)
                    .insert(current, hidden);
                pending.remove(&current);
            }
        }
        Ok(checker
            .typed
            .types
            .revealed(opaque)
            .ok_or(Missing("revealed opaque type"))?)
    }

    pub(super) fn async_future_projection(
        checker: &Checker<'_>,
        ty: TypeId,
    ) -> Option<(DefId, List)> {
        let Shape::Projection(member, subject, _, inputs) = checker.typed.types.get(ty) else {
            return None;
        };
        (!checker.typed.types.has_parameters(subject)
            && [Role::CallRefFuture, Role::CallOnceFuture]
                .into_iter()
                .any(|role| checker.graph.role(role) == Some(member)))
        .then_some((member, inputs))
    }

    fn select_projected_future(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        solver: &mut TraitProof,
        site: Site,
        projection: TypeId,
    ) -> Result<Option<TypeId>> {
        let Some((member, inputs)) = Self::async_future_projection(checker, projection) else {
            return Ok(None);
        };
        let (_, mut application) = checker.projection_goal(projection);
        let key = (member, application);
        let frame = if let Some(&frame) = self
            .projected_frames
            .as_ref()
            .and_then(|frames| frames.get(&key))
        {
            frame
        } else {
            application.subject = self.reveal(checker, terms, solver, site, application.subject)?;
            let Shape::Closure(id, ..) = checker.typed.types.get(application.subject) else {
                return Ok(None);
            };
            if !checker.typed.is_async_closure(id) {
                return Ok(None);
            }
            let regions = checker.typed.types.arguments.family_arguments(inputs).0;
            terms.reset();
            let Some(frame) = solver.async_closure_result(
                (checker, site, terms),
                &Assumptions::default(),
                member,
                application,
                regions,
            )?
            else {
                return Ok(None);
            };
            let frame = Self::reveal_frame(&mut checker.typed, frame);
            // Family lifetime applications borrow the same closure storage.
            self.projected_frames
                .get_or_insert_with(Box::default)
                .insert(key, frame);
            frame
        };
        checker
            .typed
            .types
            .reveal_projection_storage(projection, frame);
        Ok(Some(frame))
    }

    pub(in crate::names::types) fn prepare_projected_futures(
        &mut self,
        checker: &mut Checker<'_>,
    ) -> Result<()> {
        if checker.typed.opaque_returns.is_none()
            || checker.graph.role(Role::CallRefFuture).is_none()
        {
            return Ok(());
        }
        let mut terms = Terms::default();
        let mut solver = TraitProof::default();
        let site = checker.metadata_site();
        while self.prepared_projections < checker.typed.types.shapes.len() {
            let ty = TypeId::new(self.prepared_projections);
            self.prepared_projections += 1;
            if let Some(frame) =
                self.select_projected_future(checker, &mut terms, &mut solver, site, ty)?
                && checker.typed.imported_async_closure_frame(frame).is_some()
            {
                // Local closure frames are planned with their authored blocks.
                self.prepare_closure_frame(checker, &mut terms, site, frame)?;
            }
        }
        Ok(())
    }

    pub(super) fn imported_closure_instance(&mut self, frame: TypeId) -> Option<&mut Instance> {
        let work = self.async_closures.as_mut()?;
        let frame = work.authored_frames.get(&frame).copied().unwrap_or(frame);
        work.imports.get_mut(&frame)
    }

    fn prepare_closure_frame(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        site: Site,
        frame: TypeId,
    ) -> Result<()> {
        if let Some(closure) = checker.typed.async_closure_owner(frame)
            && checker.typed.generator_body(frame).is_none()
            && !checker.typed.types.has_parameters(frame)
        {
            let work = self.async_closures.get_or_insert_with(|| {
                Box::new(AsyncClosures {
                    planner: ir::FramePlanner::new(&checker.typed, true),
                    imports: HashMap::default(),
                    authored_frames: HashMap::default(),
                    scalar_ids: HashMap::default(),
                })
            });
            if let Some((resume, _)) = checker.typed.imported_async_closure_frame(frame) {
                checker.require_poll_contract(site)?;
                checker.demand_imported_body(resume, site)?;
                let arguments = checker.typed.async_closure_arguments(frame)?;
                let (instance, bytes) = Instance::specialize_application(
                    checker,
                    site,
                    (resume, None),
                    resume,
                    arguments,
                    (terms, &mut work.scalar_ids),
                )?;
                checker
                    .typed
                    .charge_template_storage(bytes)
                    .map_err(|message| checker.error(site, message))?;
                checker.prepare_applications()?;
                work.planner.specialize_blocks(
                    checker.graph,
                    &mut checker.typed,
                    &instance,
                    |child| {
                        work.authored_frames.entry(child).or_insert(frame);
                    },
                )?;
                work.planner.prepare_imported_async_closure(
                    checker.graph,
                    &mut checker.typed,
                    frame,
                    &instance,
                )?;
                work.imports.insert(frame, instance);
            } else {
                if checker.typed.closure_body(closure.symbol()).is_none() {
                    return Err(checker.error(site, "async closure has no checked resume body"));
                }
                work.planner.prepare_async_closure(
                    checker.graph,
                    &mut checker.typed,
                    frame,
                    closure,
                )?;
            }
        }
        Ok(())
    }

    fn reveal_frame(typed: &mut TypedCrate, frame: TypeId) -> TypeId {
        let shape = typed.types.get(frame);
        let Shape::Future(id, _, arguments) = shape else {
            return frame;
        };
        let canonical = if let Some(named) = typed.named_future_storage(id, arguments) {
            named
        } else if typed.async_closure_owner(frame).is_some() {
            Shape::Future(id, List::EMPTY, arguments)
        } else if let Some(block) = typed.types.erased_block(frame) {
            typed.types.get(block)
        } else {
            return frame;
        };
        if shape == canonical {
            return frame;
        }
        // Instance substitution can erase a region on a Future already
        // selected from an opaque result. That view uses the same storage
        // and cleanup as the declaration's checked resume body.
        let canonical = typed.types.intern(canonical);
        typed
            .types
            .opaque_storage
            .get_or_insert_with(Box::default)
            .insert(frame, canonical);
        canonical
    }

    fn trait_subject(types: &Types, arguments: List) -> Result<TypeId> {
        let Some(&Argument::Type(subject)) = types.arguments.get(arguments).last() else {
            return Err(Missing("opaque trait subject").into());
        };
        Ok(subject.resolved_type()?)
    }

    fn select_override(
        checker: &mut Checker<'_>,
        solver: &mut TraitProof,
        site: Site,
        opaque: TypeId,
        (terms, storage): (&mut Terms, &mut HiddenSubstitution),
    ) -> Result<Option<TypeId>> {
        let Shape::Opaque(id, _, regions, arguments) = checker.typed.types.get(opaque) else {
            unreachable!();
        };
        let declaration = checker
            .typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?
            .get(id);
        let definition = declaration.parent.ok_or(Missing("parent scope"))?;
        let types = &mut checker.typed.types;
        let own = checker.generics.range(id.owner).len();
        let inputs = types.arguments.get(arguments);
        let subject = Self::trait_subject(types, arguments)?;
        let subject = types.revealed(subject).unwrap_or(subject).into();
        let trait_arguments = inputs[own..inputs.len() - 1].to_vec();
        let parent_count = types
            .region_lists
            .get(checker.typed.traits.identities[&definition].lifetimes)
            .len();
        let lifetimes = if parent_count == 0 {
            List::EMPTY
        } else {
            let trait_regions: Vec<_> = declaration
                .iter_region_arguments(types.region_lists.get(regions))
                .take(parent_count)
                .collect();
            types.region_lists.intern(&trait_regions)
        };
        let goal = Goal {
            definition,
            subject,
            lifetimes,
            arguments: trait_arguments,
            assumption_only: false,
            origin: None,
        };
        terms.reset();
        let Outcome::Proven(Evidence::Implemented {
            implementation,
            arguments: impl_arguments,
            lifetimes,
        }) = solver.prove(checker, site, terms, &Assumptions::default(), &goal, None)?
        else {
            return Ok(None);
        };
        if let Some(selected) = checker.apply_opaque_override(
            site,
            id,
            opaque.into(),
            (implementation, impl_arguments, lifetimes),
            (
                terms,
                &mut storage.substitute,
                declarations::traits::OpaqueOverrideMode::Storage,
            ),
        )? {
            return Ok(selected.concrete());
        }
        if checker
            .typed
            .traits
            .dispatched_method(implementation, id.owner)?
            == id.owner
        {
            return Self::defining_type(checker, site, id, (regions, arguments), (terms, storage))
                .map(Some);
        }
        Ok(None)
    }

    fn defining_type(
        checker: &mut Checker<'_>,
        site: Site,
        id: store::OpaqueId,
        (regions, arguments): (List, List),
        (terms, storage): (&mut Terms, &mut HiddenSubstitution),
    ) -> Result<TypeId> {
        if checker
            .graph
            .role(crate::names::source_bindings::Role::AsyncDropInPlace)
            == Some(id.owner)
        {
            return checker.async_drop_storage(site, id, arguments);
        }
        let declaration = checker
            .typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?
            .get(id);
        let template = declaration
            .hidden
            .ok_or_else(|| checker.error(declaration.source, "opaque return has no hidden type"))?;
        let hidden = checker.instantiate_hidden_type(
            site,
            id,
            (regions, arguments),
            template,
            (terms, storage),
            true,
        )?;
        Ok(Self::reveal_frame(&mut checker.typed, hidden))
    }

    pub(super) fn complete(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        solver: &mut TraitProof,
    ) -> Result<()> {
        if checker.typed.opaque_returns.is_none() {
            return Ok(());
        }
        while self.next < checker.typed.types.shapes.len() {
            let ty = TypeId::new(self.next);
            self.next += 1;
            match checker.typed.types.get(ty) {
                Shape::Opaque(id, ..) if !checker.typed.types.has_parameters(ty) => {
                    let source = match checker.graph.def(id.owner).site {
                        Some(site) => site,
                        None => {
                            checker
                                .typed
                                .opaque_returns
                                .as_ref()
                                .ok_or(Missing("opaque return table"))?
                                .get(id)
                                .source
                        }
                    };
                    self.reveal(checker, terms, solver, source, ty)?;
                }
                Shape::Future(..)
                    if !checker.typed.types.has_parameters(ty)
                        && checker.typed.types.revealed(ty).is_none() =>
                {
                    let frame = Self::reveal_frame(&mut checker.typed, ty);
                    self.prepare_closure_frame(checker, terms, checker.metadata_site(), frame)?;
                }
                Shape::Projection(..)
                    if ty.index() >= self.prepared_projections
                        && checker.typed.types.revealed(ty).is_none()
                        && Self::async_future_projection(checker, ty).is_some() =>
                {
                    self.reveal(checker, terms, solver, checker.metadata_site(), ty)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}
