use super::{
    Argument, Checker, DefId, Graph, HashMap, Intrinsic, IntrinsicOp, List, Missing, Primitive,
    Region, Result, Selection, Shape, Site, Substitute, Substituter, Terms, TypeId, TypedCrate,
    declarations, ir, store,
};
use crate::names::source_bindings::Role;
use declarations::traits::{Application, Assumptions, Evidence, Goal, Outcome, TraitProof};
use store::UNIT;
mod components;
pub(in crate::names::types) use components::{
    AsyncDropComponents, Component, ComponentPlace, ComponentsKind,
};

#[derive(Clone, Copy)]
pub(in crate::names::types) struct AsyncDropBody {
    pub(in crate::names::types) constructor: TypeId,
    pub(in crate::names::types) child: TypeId,
    pub(in crate::names::types) resume: Option<(DefId, TypeId)>,
}

impl Checker<'_> {
    pub(super) fn async_drop_storage(
        &mut self,
        site: Site,
        id: store::OpaqueId,
        arguments: List,
    ) -> Result<TypeId> {
        let types = &mut self.typed.types;
        let [Argument::Type(target)] = *types.arguments.get(arguments) else {
            return Err(self.error(site, "incorrect async drop language item application"));
        };
        self.prepare_async_drop_storage(site, id, target.resolved_type()?, &mut Vec::new())
    }

    fn prepare_async_drop_storage(
        &mut self,
        site: Site,
        id: store::OpaqueId,
        target: TypeId,
        ancestors: &mut Vec<TypeId>,
    ) -> Result<TypeId> {
        let types = &mut self.typed.types;
        let arguments = types.arguments.intern(&[UNIT.into(), target.into()]);
        let frame = types.intern(Shape::Future(id, List::EMPTY, arguments));
        if types.frame_storage(frame).is_none() {
            use crate::literal::number::IntType;

            if ancestors.len() == 128 || ancestors.contains(&target) {
                return Err(self.error(
                    site,
                    "recursive asynchronous destruction requires indirect cleanup storage",
                ));
            }
            ancestors.push(target);
            let body = self.async_drop_body(site, target)?;
            let mut components = self.plan_async_drop_components(site, id, target, ancestors)?;
            ancestors.pop();
            let types = &mut self.typed.types;
            let reference = types.intern(Shape::Reference(true, Region::Erased, target));

            let state = if components.is_some() {
                IntType::U32
            } else {
                IntType::U8
            };
            let mut fields = vec![Primitive::Integer(state).ty(), reference];
            if let Some(body) = body {
                fields.push(body.child);
                types
                    .async_drop_bodies
                    .get_or_insert_with(Box::default)
                    .insert(frame, body);
            }
            if let Some(mut components) = components.take() {
                components.assign_storage(&mut fields)?;
                types
                    .async_drop_components
                    .get_or_insert_with(Box::default)
                    .insert(frame, components);
            }
            let fields = types.lists.intern(&fields);
            let storage = types.intern(Shape::Tuple(fields));
            types
                .frame_storage
                .get_or_insert_with(Box::default)
                .insert(frame, storage);
        }
        Ok(frame)
    }

    fn async_drop_body(&mut self, site: Site, target: TypeId) -> Result<Option<AsyncDropBody>> {
        if !matches!(self.typed.types.get(target), Shape::Aggregate(..)) {
            return Ok(None);
        }
        let Some(definition) = self.graph.role(Role::AsyncDrop) else {
            return Ok(None);
        };
        self.require_trait_environment(definition)?;
        let goal = Goal::from_application(
            &self.typed.types,
            Application {
                definition,
                subject: target,
                arguments: List::EMPTY,
                lifetimes: List::EMPTY,
            },
        );
        let mut terms = Terms::default();
        let outcome = TraitProof::default().prove(
            self,
            site,
            &mut terms,
            &Assumptions::default(),
            &goal,
            None,
        )?;
        let Outcome::Proven(Evidence::Implemented {
            implementation,
            arguments,
            lifetimes,
        }) = outcome
        else {
            return Ok(None);
        };
        let declaration = self
            .graph
            .names
            .find("drop")
            .and_then(|name| {
                self.typed
                    .traits
                    .method_names
                    .get(&(definition, name))
                    .copied()
            })
            .ok_or_else(|| self.error(site, "AsyncDrop requires its source drop method"))?;
        let trait_arguments = self.typed.types.arguments.intern(&[target.into()]);
        let (method, arguments, lifetimes) = self.selected_trait_callable(
            site,
            (declaration, trait_arguments, List::EMPTY),
            implementation,
            (arguments, lifetimes),
        )?;
        if self.typed.definitions[method.index()].is_none() {
            self.demand_imported_declaration(method, site)?;
        }
        let Some((_, UNIT)) = self.typed.async_function(method) else {
            return Err(self.error(site, declarations::opaque::ASYNC_DROP_BACKEND));
        };
        let original = self.typed.definition_type(method)?;
        let Shape::Item(_, signature, ..) = self.typed.types.get(original) else {
            unreachable!()
        };
        let signature = if arguments == List::EMPTY {
            signature
        } else {
            self.apply_async_drop_signature(site, method, signature, arguments, &mut terms)?
        };
        let types = &mut self.typed.types;
        let Shape::Function {
            parameters, result, ..
        } = types.get(signature)
        else {
            unreachable!()
        };
        let [receiver] = *types.lists.get(parameters) else {
            return Err(self.error(site, "AsyncDrop::drop requires a Pin<&mut Self> receiver"));
        };
        let Some(referent) = self.typed.pinned_mutable_target(self.graph, receiver) else {
            return Err(self.error(site, "AsyncDrop::drop requires a Pin<&mut Self> receiver"));
        };
        // Trait selection checked the impl's lifetime application. The
        // constructor ABI keeps the same type arguments and erases regions.
        let types = &mut self.typed.types;
        if referent != target {
            let mut regions = Substituter::default();
            let erase = |_, _| Region::Erased;
            if regions.rewrite(types, referent, 0, &erase)
                != regions.rewrite(types, target, 0, &erase)
            {
                return Err(self.error(site, "AsyncDrop::drop requires a Pin<&mut Self> receiver"));
            }
        }
        let Shape::Opaque(owner, _, _, captures) = self.typed.types.get(result) else {
            unreachable!()
        };
        let frame = self
            .typed
            .named_future_storage(owner, captures)
            .ok_or(Missing("named future storage"))?;
        let types = &mut self.typed.types;
        Ok(Some(AsyncDropBody {
            constructor: types.intern(Shape::Item(method, signature, arguments, lifetimes)),
            child: types.intern(frame),
            resume: None,
        }))
    }

    fn apply_async_drop_signature(
        &mut self,
        site: Site,
        method: DefId,
        signature: TypeId,
        arguments: List,
        terms: &mut Terms,
    ) -> Result<TypeId> {
        let typed = &mut self.typed;
        let template = &typed.templates[&method];
        let arguments = typed.types.arguments.get(arguments).to_vec();
        terms.reset();
        let mut substitute =
            Substitute::new(&mut typed.types, terms, self.graph, site, |parameter| {
                template.argument(&typed.templates, &arguments, parameter)
            });
        let signature = substitute.apply(signature)?;
        let signature = substitute.finish_term(signature)?;
        self.normalize_projected_storage(site, signature)
    }
}

impl TypedCrate {
    pub(super) fn async_drop_target(&self, graph: &Graph, frame: TypeId) -> Option<TypeId> {
        let Shape::Future(id, _, arguments) = self.types.get(frame) else {
            return None;
        };
        if graph.role(Role::AsyncDropInPlace) != Some(id.owner) {
            return None;
        }
        let [_, Argument::Type(target)] = self.types.arguments.get(arguments) else {
            return None;
        };
        target.concrete()
    }
}

impl Selection {
    pub(super) fn select_async_drop_constructor(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        def: DefId,
        item: TypeId,
    ) -> Result<()> {
        let Shape::Item(_, signature, ..) = checker.typed.types.get(item) else {
            unreachable!()
        };
        let Shape::Function { result, .. } = checker.typed.types.get(signature) else {
            unreachable!()
        };
        let frame = self.opaque_storage.reveal(
            checker,
            &mut self.terms,
            &mut self.trait_proof,
            site,
            result,
        )?;
        self.prepare_async_drop_child_storage(checker, site, frame)?;
        checker.require_poll_contract(site)?;
        self.select_intrinsic(
            &mut checker.typed.types,
            def,
            item,
            Intrinsic {
                operation: IntrinsicOp::AsyncDropStart(frame),
                signature,
            },
        );
        Ok(())
    }

    fn prepare_async_drop_child_storage(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        root: TypeId,
    ) -> Result<()> {
        // A dormant helper contains its child slots even when no poll
        // instance is demanded. Specialize those layouts at construction.
        let mut pending = vec![root];
        while let Some(frame) = pending.pop() {
            let types = &mut checker.typed.types;
            if let Some(components) = types
                .async_drop_components
                .as_mut()
                .and_then(|plans| plans.get_mut(&frame))
                && !components.storage_ready
            {
                components.storage_ready = true;
                pending.extend(
                    components
                        .fields
                        .iter()
                        .rev()
                        .filter_map(|field| field.child),
                );
            }
            if let Some(body) = types
                .async_drop_bodies
                .as_ref()
                .and_then(|bodies| bodies.get(&frame))
                && (frame == root || types.frame_storage(body.child).is_none())
            {
                let constructor = body.constructor;
                let Shape::Item(method, _, arguments, _) = types.get(constructor) else {
                    unreachable!()
                };
                self.select_callable(checker, site, None, constructor, method, arguments)?;
            }
        }
        Ok(())
    }

    pub(super) fn select_async_drop_poll(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        (def, item, signature): (DefId, TypeId, TypeId),
        (frame, target): (TypeId, TypeId),
    ) -> Result<()> {
        if self.instances.symbols.contains_key(&item) {
            return Ok(());
        }
        let body = checker
            .typed
            .types
            .async_drop_bodies
            .as_ref()
            .and_then(|bodies| bodies.get(&frame))
            .copied();
        if let Some(body) = body
            && body.resume.is_none()
        {
            let Shape::Item(method, _, arguments, _) = checker.typed.types.get(body.constructor)
            else {
                unreachable!()
            };
            self.select_callable(checker, site, None, body.constructor, method, arguments)?;
            let types = &mut checker.typed.types;
            let child = types.revealed(body.child).unwrap_or(body.child);
            let poll = Self::async_drop_child_signature(types, signature, child);
            checker.prepare_applications()?;
            let resume = self.select_generated_resume(checker, site, def, child, Some(poll))?;
            checker
                .typed
                .types
                .async_drop_bodies
                .as_mut()
                .ok_or(Missing("async drop bodies"))?
                .get_mut(&frame)
                .ok_or(Missing("async drop body"))?
                .resume = Some((resume, poll));
        }
        let recipe = if checker.typed.types.storage_needs_drop(target) {
            self.cleanups
                .get_or_insert_with(|| Box::new(ir::CleanupDemand::new(&checker.typed, true)));
            self.callable_storage_recipe(checker, site, target, false)?
        } else {
            None
        };
        checker.require_poll_contract(site)?;
        self.select_async_drop_components(checker, site, (def, signature), frame)?;
        self.select_intrinsic(
            &mut checker.typed.types,
            def,
            item,
            Intrinsic {
                operation: IntrinsicOp::AsyncDropPoll(recipe),
                signature,
            },
        );
        Ok(())
    }

    fn async_drop_child_signature(
        types: &mut store::Types,
        signature: TypeId,
        child: TypeId,
    ) -> TypeId {
        let Shape::Function {
            parameters,
            result,
            binders,
            unsafe_,
            abi,
            variadic,
        } = types.get(signature)
        else {
            unreachable!()
        };
        let &[pin, context] = types.lists.get(parameters) else {
            unreachable!()
        };
        let Shape::Aggregate(def, nominal, regions, _) = types.get(pin) else {
            unreachable!()
        };
        let reference = types.intern(Shape::Reference(true, Region::Erased, child));
        let arguments = types.arguments.intern(&[reference.into()]);
        let receiver = types.intern(Shape::Aggregate(def, nominal, regions, arguments));
        let parameters = types.lists.intern(&[receiver, context]);
        types.intern(Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        })
    }
}
