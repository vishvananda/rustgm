use super::object::{AdapterSource, CallableReceiver};
use super::{
    Argument, BTreeMap, BoundCall, CaptureCalls, Checker, DefId, HashMap, List, Missing, Region,
    Result, ScalarKind, Selection, Shape, Site, TypeId, TypedCrate, Types, regions, store,
};
use crate::names::external::CallTrait;
use crate::names::types::FactResult;

#[derive(Default)]
pub(super) struct Regions {
    arguments: HashMap<List, bool>,
    seen: crate::fasthash::HashSet<TypeId>,
    work: Vec<TypeId>,
    free: regions::types::Walk,
    bound_applications: HashMap<(DefId, List, TypeId), List>,
    object_applications: HashMap<TypeId, List>,
    application: Vec<Region>,
}

impl Selection {
    // Only reuse a concrete entry whose calling convention and arithmetic
    // are independent of this application. A wrapping body explicitly does
    // not inherit the client's overflow checks. Const evaluation can still
    // read the checked body. Forced inline calls keep their own policy.
    pub(super) fn can_use_inline_entry(checker: &Checker<'_>, def: DefId) -> bool {
        let typed = &checker.typed;
        typed.imported_symbols.contains_key(&def)
            && typed
                .templates
                .get(&def)
                .is_some_and(|frame| !frame.has_parameters())
            && typed
                .wrapping_bodies
                .as_ref()
                .is_some_and(|bodies| bodies.contains(&def))
            && typed
                .imported_bodies
                .get(&def)
                .is_some_and(|body| body.permits_native_entry())
            && !typed.tracks_caller(def)
            && typed.target_features(def).is_empty()
            && typed.async_function(def).is_none()
            && !typed.has_resumable_templates(def)
            && checker.graph.source_intrinsic(def).is_none()
            && !typed
                .opaque_returns
                .as_ref()
                .is_some_and(|returns| returns.contains_owner(def))
    }

    pub(super) fn retains_imported_inherent_regions(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        item: TypeId,
    ) -> Result<bool> {
        let types = &checker.typed.types;
        let Shape::Item(def, _, arguments, lifetimes) = types.get(item) else {
            return Ok(false);
        };
        if !types
            .region_lists
            .get(lifetimes)
            .iter()
            .copied()
            .any(caller_region)
            || checker.graph.def(def).site.is_some()
            || !checker.inherent.methods.contains_key(&def)
            || !checker.graph.portable_declaration(def)
        {
            return Ok(false);
        }
        let Shape::Item(_, signature, ..) = types.get(checker.typed.definition_type(def)?) else {
            unreachable!()
        };
        let Shape::Function { result, .. } = types.get(signature) else {
            unreachable!()
        };
        if !checker.graph.has_source_sysroot()
            || arguments != List::EMPTY
            || ScalarKind::of_type(types, result).is_none()
        {
            return Ok(true);
        }
        // The caller's receiver lifetime cannot affect a monomorphic scalar
        // accessor without dependencies to select during replay.
        checker.demand_imported_body(def, site)?;
        let range = self.dependencies.template(&checker.typed, def);
        Ok(range.next != range.end)
    }

    pub(super) fn has_recursive_opaque_opening(typed: &TypedCrate, item: TypeId) -> bool {
        let Shape::Item(def, _, _, lifetimes) = typed.types.get(item) else {
            return false;
        };
        // A recursive call proves its inferred captures in the defining
        // body. A consumer can have the same local slot numbers.
        lifetimes != List::EMPTY
            && typed
                .opaque_returns
                .as_ref()
                .is_some_and(|returns| returns.contains_owner(def))
            && typed
                .types
                .region_lists
                .get(lifetimes)
                .iter()
                .any(|region| matches!(region, Region::Pending(_)))
    }

    pub(super) fn retains_callable_regions(
        &mut self,
        crate_data: &TypedCrate,
        arguments: List,
    ) -> bool {
        if arguments == List::EMPTY || crate_data.traits.method_traits.is_empty() {
            return false;
        }
        let types = &crate_data.types;
        if !type_arguments(types, arguments).any(|ty| types.has_regions(ty)) {
            return false;
        }
        let regions = self.callable_regions.get_or_insert_with(Box::default);
        if let Some(&retained) = regions.arguments.get(&arguments) {
            return retained;
        }
        regions.work.clear();
        regions.seen.clear();
        regions.work.extend(type_arguments(types, arguments));
        let mut retained = false;
        while let Some(ty) = regions.work.pop() {
            if !types.has_regions(ty) || !regions.seen.insert(ty) {
                continue;
            }
            match types.get(ty) {
                Shape::Item(def, signature, arguments, lifetimes)
                    if crate_data.traits.method_traits.contains_key(&def)
                        && (types
                            .region_lists
                            .get(lifetimes)
                            .iter()
                            .copied()
                            .any(caller_region)
                            || regions.free.any_free_region(
                                crate_data,
                                signature,
                                caller_region,
                            )
                            || type_arguments(types, arguments).any(|arg| {
                                regions.free.any_free_region(crate_data, arg, caller_region)
                            })
                            || regions.free.exhausted) =>
                {
                    // A method whose regions are owned by its own binder
                    // contributes no caller scope to executable selection.
                    retained = true;
                    break;
                }
                Shape::Item(_, _, arguments, _)
                | Shape::Aggregate(_, _, _, arguments)
                | Shape::Opaque(_, _, _, arguments) => {
                    regions.work.extend(type_arguments(types, arguments));
                }
                Shape::Tuple(elements) => regions.work.extend(types.lists.get(elements)),
                Shape::Array(element, _)
                | Shape::DependentArray(element, _)
                | Shape::Pointer(_, element)
                | Shape::Reference(_, _, element)
                | Shape::Slice(element) => regions.work.push(element),
                _ => {}
            }
        }
        regions.arguments.insert(arguments, retained);
        retained
    }
}

fn caller_region(region: Region) -> bool {
    matches!(region, Region::Bound { .. } | Region::Pending(_))
}

fn type_arguments(types: &Types, arguments: List) -> impl Iterator<Item = TypeId> + '_ {
    types
        .arguments
        .get(arguments)
        .iter()
        .filter_map(|arg| match arg {
            Argument::Type(ty) => ty.concrete(),
            Argument::Const(_) => None,
        })
}

#[derive(Clone, Copy)]
pub(super) struct CallableTargetLeaf {
    pub(super) leaf: TypeId,
    pub(super) layers: u32,
    pub(super) forwarded: Option<CallTrait>,
}

impl Selection {
    /// Peel alternating reference and opaque layers, revealing opaques on
    /// demand with a cycle guard. Preserves the caller's original `subject`
    /// separately for receiver layout and returns the resolved leaf, reference
    /// layer count, and reference-forwarded `CallTrait`.
    pub(super) fn peel_callable_target(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        subject: TypeId,
        kind: CallTrait,
    ) -> Result<CallableTargetLeaf> {
        let mut ty = subject;
        let mut layers = 0u32;
        let mut forwarded = Some(kind);
        for _ in 0..128 {
            match checker.typed.types.get(ty) {
                Shape::Reference(mutable, _, referent) => {
                    ty = referent;
                    layers += 1;
                    forwarded = forwarded.and_then(|kind| kind.forwarded(mutable));
                }
                Shape::Opaque(..) => {
                    let hidden = self.opaque_storage.reveal(
                        checker,
                        &mut self.terms,
                        &mut self.trait_proof,
                        site,
                        ty,
                    )?;
                    if hidden == ty {
                        break;
                    }
                    ty = hidden;
                }
                _ => break,
            }
        }
        Ok(CallableTargetLeaf {
            leaf: ty,
            layers,
            forwarded,
        })
    }

    pub(super) fn specialize_bound_call(
        &self,
        checker: &mut Checker<'_>,
        instance: Option<usize>,
        call: &BoundCall,
    ) -> Result<(TypeId, Option<TypeId>)> {
        let specialize = |ty| instance.map_or(ty, |index| self.instances.bodies[index].ty(ty));
        let signature = specialize(call.signature);
        let types = &checker.typed.types;
        if let Shape::Function { result, .. } = types.get(signature)
            && matches!(types.get(result), Shape::Aggregate(.., args) if args != List::EMPTY)
        {
            // A field can mention this result behind a callable before
            // any by-value use. The caller needs its drop properties to
            // decide whether a pattern subject needs temporary storage.
            checker.prepare_result_application(result)?;
        }
        Ok((signature, call.borrow.map(specialize)))
    }

    // A qualified Fn::call, FnMut::call_mut or FnOnce::call_once on a builtin
    // callable has no written impl body. Its Rust-call ABI expands the tuple.
    pub(super) fn borrowed_call_target(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        definition: DefId,
        arguments: List,
    ) -> Result<Option<DefId>> {
        let Some(kind) = checker.graph.source_call_kind(definition) else {
            return Ok(None);
        };
        let &[Argument::Type(subject), tuple] = checker.typed.types.arguments.get(arguments) else {
            return Ok(None);
        };
        let subject = subject.resolved_type()?;
        let peeled = self.peel_callable_target(checker, site, subject, kind)?;
        if !matches!(
            checker.typed.types.get(peeled.leaf),
            Shape::Closure(..) | Shape::Item(..) | Shape::Function { .. }
        ) {
            return Ok(None);
        }
        if kind != CallTrait::Once {
            let inputs = store::ObjectInputs {
                arguments: checker.typed.types.arguments.intern(&[tuple]),
                lifetimes: List::EMPTY,
                binders: 0,
            };
            return self.callable_table_entry(checker, site, subject, kind, inputs);
        }
        self.owned_call_target(checker, site, peeled)
    }

    fn owned_call_target(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        peeled: CallableTargetLeaf,
    ) -> Result<Option<DefId>> {
        let (ty, layers) = (peeled.leaf, peeled.layers);
        let (signature, callee, receiver, closure, regions) = match checker.typed.types.get(ty) {
            Shape::Item(def, signature, arguments, _) => {
                self.select_callable(checker, site, None, ty, def, arguments)?;
                let target = self.instances.symbols[&ty];
                if layers == 0 {
                    return Ok(Some(target));
                }
                (
                    signature,
                    Some(target),
                    CallableReceiver::Borrowed(layers - 1),
                    None,
                    List::EMPTY,
                )
            }
            Shape::Function { .. } => {
                let receiver = if layers == 0 {
                    CallableReceiver::ByValueFunction
                } else {
                    CallableReceiver::Borrowed(layers - 1)
                };
                (ty, None, receiver, None, List::EMPTY)
            }
            Shape::Closure(id, signature, arguments, env) => {
                let actual = checker.typed.closure_kind(id)?;
                let body = self.select_closure(checker, site, ty, id, arguments)?;
                if layers == 0 && (env == store::UNIT || actual == CallTrait::Once) {
                    self.reference_closure(checker.graph, body);
                    return Ok(Some(body));
                }
                let receiver = if layers == 0 {
                    let recipe = self.callable_storage_recipe(checker, site, ty, false)?;
                    CallableReceiver::Owned {
                        environment: env,
                        recipe,
                        erased: false,
                    }
                } else {
                    CallableReceiver::Borrowed(layers - 1)
                };
                let regions = if env == store::UNIT {
                    List::EMPTY
                } else {
                    self.object_closure_regions(&mut checker.typed, ty)
                };
                if regions == List::EMPTY {
                    self.reference_closure(checker.graph, body);
                }
                (
                    signature,
                    Some(body),
                    receiver,
                    (env != store::UNIT).then_some(CallTrait::Once),
                    regions,
                )
            }
            _ => return Ok(None),
        };
        let (adapter, new) = self.intern_callable_target(
            ty,
            signature,
            callee,
            receiver,
            closure,
            AdapterSource::ObjectTable(regions),
        )?;
        if new {
            self.forward_callable_target(checker, site, adapter, ty, regions)?;
        }
        Ok(Some(adapter))
    }

    pub(super) fn select_written_call(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        (instance, owner, requester): (Option<usize>, DefId, DefId),
        subject: TypeId,
        call: BoundCall,
    ) -> Result<()> {
        let (signature, borrow) = self.specialize_bound_call(checker, instance, &call)?;
        let types = &mut checker.typed.types;
        let kind = match borrow.map(|ty| types.get(ty)) {
            Some(Shape::Reference(true, ..)) => CallTrait::Mutable,
            Some(Shape::Reference(false, ..)) => CallTrait::Shared,
            _ => CallTrait::Once,
        };
        let (role, method) = kind.source_method();
        let method = checker
            .graph
            .role(role)
            .and_then(|definition| {
                let name = checker.graph.names.find(method)?;
                checker
                    .typed
                    .traits
                    .method_names
                    .get(&(definition, name))
                    .copied()
            })
            .ok_or_else(|| {
                checker
                    .graph
                    .type_diagnostic(site, "callable trait has no method declaration")
            })?;
        let Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            ..
        } = types.get(signature)
        else {
            unreachable!()
        };
        let tuple = types.intern(Shape::Tuple(parameters));
        let receiver = borrow.unwrap_or(subject);
        let parameters = types.lists.intern(&[receiver, tuple]);
        let method_signature = types.intern(Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi: store::Abi::RustCall,
            variadic: false,
        });
        // Keep reference layers in Self. A written implementation can be
        // specific to a reference, and the ordinary trait proof owns forwarding.
        let subject = types.callable_storage(subject);
        let arguments = types.arguments.intern(&[subject.into(), tuple.into()]);
        let item = types.intern(Shape::Item(
            method,
            method_signature,
            arguments,
            List::EMPTY,
        ));
        self.select_callable(
            checker,
            site,
            Some((owner, requester)),
            item,
            method,
            arguments,
        )?;
        let symbol = self
            .instances
            .scoped_symbols
            .as_ref()
            .and_then(|symbols| symbols.get(&(requester, item)))
            .or_else(|| self.instances.symbols.get(&item))
            .copied()
            .ok_or(Missing("scoped symbols entry"))?;

        // Native Rust-call expands the final tuple into its field operands.
        // This call already has those operands in source order.
        let types = &mut checker.typed.types;
        let signature =
            super::super::body::closure::prepend_receiver(types, signature, receiver, binders);
        self.record_call_adjustment(
            &mut checker.typed,
            (instance, requester),
            site,
            call.value,
            (signature, Some(symbol)),
        )?;
        Ok(())
    }

    fn bound_closure_regions(
        &mut self,
        typed: &mut TypedCrate,
        closure: TypeId,
        (def, arguments): (DefId, List),
        receiver: TypeId,
    ) -> FactResult<List> {
        if arguments == List::EMPTY {
            return Ok(List::EMPTY);
        }
        let Shape::Closure(id, ..) = typed.types.get(closure) else {
            unreachable!()
        };
        if !typed.templates.contains_key(&id.symbol()) {
            return Ok(List::EMPTY);
        }
        let work = self.callable_regions.get_or_insert_with(Box::default);
        let key = (def, arguments, receiver);
        if let Some(&regions) = work.bound_applications.get(&key) {
            return Ok(regions);
        }
        let regions = work.open_bound_closure(typed, (def, arguments), receiver)?;
        work.bound_applications.insert(key, regions);
        Ok(regions)
    }

    pub(super) fn object_closure_regions(
        &mut self,
        typed: &mut TypedCrate,
        closure: TypeId,
    ) -> List {
        let Shape::Closure(id, signature, _, env) = typed.types.get(closure) else {
            unreachable!()
        };
        let Shape::Function { binders, .. } = typed.types.get(signature) else {
            unreachable!()
        };
        if binders == 0
            || !typed.templates.contains_key(&id.symbol())
            || !typed.types.has_regions(env)
        {
            return List::EMPTY;
        }
        let work = self.callable_regions.get_or_insert_with(Box::default);
        if let Some(&regions) = work.object_applications.get(&closure) {
            return regions;
        }
        let captures = work
            .free
            .summary(typed, env)
            .free
            .iter()
            .copied()
            .filter(|&region| caller_region(region))
            .count();
        let regions = work.adapter_application(&mut typed.types, binders as usize, captures);
        work.object_applications.insert(closure, regions);
        regions
    }

    pub(super) fn capture_bound_call(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        (instance, requester): (Option<usize>, DefId),
        closure: TypeId,
        (receiver_template, subject, call): (TypeId, TypeId, BoundCall),
        application: (DefId, List),
    ) -> Result<()> {
        let (signature, borrow) = self.specialize_bound_call(checker, instance, &call)?;
        let receiver = borrow.unwrap_or(subject);
        let types = &checker.typed.types;
        let (_, layers) = types.callable_layers(subject);
        let kind = match borrow.map(|ty| types.get(ty)) {
            Some(Shape::Reference(true, ..)) => CallTrait::Mutable,
            Some(Shape::Reference(false, ..)) => CallTrait::Shared,
            _ => CallTrait::Once,
        };
        let Shape::Closure(id, target, _, environment) = types.get(closure) else {
            unreachable!()
        };
        let body = self
            .instances
            .symbols
            .get(&closure)
            .copied()
            .unwrap_or_else(|| id.symbol());
        let declared_kind = checker.typed.closure_kind(id)?;
        let types = &mut checker.typed.types;
        let Shape::Function { binders, .. } = types.get(signature) else {
            unreachable!()
        };
        let signature =
            super::super::body::closure::prepend_receiver(types, signature, receiver, binders);
        let direct_owned = layers == 0
            && kind == CallTrait::Once
            && declared_kind != kind
            && call.value.is_some()
            && checker.graph.portable_source_declaration(application.0)
            && checker.typed.closure_body(body).is_some()
            && !checker.typed.types.storage_needs_drop(closure);
        let adapter = if direct_owned {
            // A drop-free environment can enter the checked closure CFG as
            // an owned parameter. Keep the borrowed ABI available for
            // direct calls and object tables that use the same closure.
            let (owned, _) = self.intern_callable_target(
                closure,
                signature,
                Some(body),
                CallableReceiver::DirectOwned(environment),
                None,
                AdapterSource::BoundCall {
                    regions: List::EMPTY,
                    open_body_first: false,
                },
            )?;
            Some(owned)
        } else if layers != 0 || declared_kind != kind {
            let receiver = if layers == 0 && kind == CallTrait::Once {
                let recipe = self.callable_storage_recipe(checker, site, closure, false)?;
                CallableReceiver::Owned {
                    environment,
                    recipe,
                    erased: false,
                }
            } else {
                // A by-value reference operand already supplies the first pointer.
                let loads = layers - u32::from(layers != 0 && borrow.is_none());
                CallableReceiver::Borrowed(loads)
            };
            let regions = self.bound_closure_regions(
                &mut checker.typed,
                closure,
                application,
                receiver_template,
            )?;
            if regions == List::EMPTY {
                self.reference_closure(checker.graph, body);
            }
            let types = &checker.typed.types;
            let open_body_first = checker.typed.templates.contains_key(&id.symbol())
                && matches!(
                    types.get(types.callable_leaf(receiver_template)),
                    Shape::Parameter(..)
                );
            let (adapter, new) = self.intern_callable_target(
                closure,
                target,
                Some(body),
                receiver,
                Some(kind),
                AdapterSource::BoundCall {
                    regions,
                    open_body_first,
                },
            )?;
            if new {
                self.forward_callable_target(checker, site, adapter, closure, regions)?;
            }
            Some(adapter)
        } else {
            self.reference_closure(checker.graph, body);
            None
        };
        self.record_call_adjustment(
            &mut checker.typed,
            (instance, requester),
            site,
            call.value,
            (signature, adapter),
        )?;
        Ok(())
    }

    pub(super) fn bound_receiver(
        typed: &TypedCrate,
        def: DefId,
        site: Site,
        link: u32,
    ) -> FactResult<BoundCall> {
        if let Some(body) = typed.imported_bodies.get(&def) {
            let (value, signature, borrow) = body
                .bound_receiver(link)
                .ok_or(Missing("imported bound call receiver"))?;
            Ok(BoundCall {
                signature,
                borrow,
                value: Some(value),
            })
        } else {
            let &(signature, borrow) = typed
                .bound_call_receivers
                .as_ref()
                .and_then(|receivers| receivers.get(&site))
                .ok_or(Missing("bound call receiver"))?;
            Ok(BoundCall {
                signature,
                borrow,
                value: None,
            })
        }
    }

    pub(super) fn record_call_adjustment(
        &mut self,
        typed: &mut TypedCrate,
        (instance, requester): (Option<usize>, DefId),
        site: Site,
        value: Option<u32>,
        (signature, adapter): (TypeId, Option<DefId>),
    ) -> FactResult<()> {
        if let Some(value) = value {
            let instance =
                &mut self.instances.bodies[instance.ok_or(Missing("call adjustment instance"))?];
            let calls = instance
                .capture_calls
                .get_or_insert_with(|| Box::new(CaptureCalls::Imported(BTreeMap::new())));
            let CaptureCalls::Imported(calls) = calls.as_mut() else {
                unreachable!()
            };
            calls.insert(value, (signature, adapter));
            return Ok(());
        }
        if let Some(adapter) = adapter {
            self.instances
                .objects
                .get_or_insert_with(Box::default)
                .calls
                .insert((requester, site), adapter);
        }
        if let Some(index) = instance {
            let calls = self.instances.bodies[index]
                .capture_calls
                .get_or_insert_with(|| Box::new(CaptureCalls::Source(HashMap::default())));
            let CaptureCalls::Source(calls) = calls.as_mut() else {
                unreachable!()
            };
            calls.insert(site, signature);
        } else {
            typed
                .opaque_call_adapters
                .get_or_insert_with(Box::default)
                .insert(site, signature);
        }
        Ok(())
    }
}

impl Regions {
    fn open_bound_closure(
        &mut self,
        crate_data: &mut TypedCrate,
        (def, arguments): (DefId, List),
        receiver: TypeId,
    ) -> FactResult<List> {
        let types = &crate_data.types;
        let signature = if let Some(function) = crate_data.function_body(def) {
            function.signature
        } else if let Some(Shape::Item(_, signature, ..)) = crate_data
            .definitions
            .get(def.index())
            .and_then(|ty| ty.map(|ty| types.get(ty)))
        {
            signature
        } else {
            return Ok(List::EMPTY);
        };
        let Shape::Parameter(receiver, _) = types.get(types.callable_leaf(receiver)) else {
            return Ok(List::EMPTY);
        };
        let formals = crate_data.templates[&def].formals(&crate_data.templates);
        let Ok(input) = formals.binary_search_by_key(&receiver, |&(def, _)| def) else {
            return Ok(List::EMPTY);
        };
        let slot = formals[input].1 as usize;
        let all = types.arguments.get(arguments);
        let Argument::Type(input) = all[slot] else {
            unreachable!()
        };
        let source = types.callable_leaf(input.resolved_type()?);
        let Shape::Closure(_, _, enclosing, environment) = types.get(source) else {
            return Ok(List::EMPTY);
        };
        if !types.has_regions(source) {
            return Ok(List::EMPTY);
        }
        // Type arguments containing borrowed storage open in the enclosing
        // specialization. Keep that scope when opening the adapter receiver.
        let enclosing = type_arguments(types, enclosing)
            .map(|ty| self.free_count(crate_data, ty))
            .sum();
        let captures = self.free_count(crate_data, environment);
        let Shape::Function { result, .. } = types.get(signature) else {
            unreachable!()
        };
        let mut prefix = enclosing;
        if let Shape::Parameter(result, _) = types.get(result)
            && let Ok(result) = formals.binary_search_by_key(&result, |&(def, _)| def)
            && (formals[result].1 as usize) < slot
            && let Argument::Type(result) = all[formals[result].1 as usize]
        {
            // The output opens its own slots before the receiver. Even a
            // shared caller region has a separate position in that opening.
            prefix += self.free_count(crate_data, result.resolved_type()?);
        }
        let receiver_slots = captures.max(usize::from(enclosing != 0));
        Ok(self.adapter_application(&mut crate_data.types, prefix, receiver_slots))
    }

    fn free_count(&mut self, typed: &TypedCrate, ty: TypeId) -> usize {
        if !typed.types.has_regions(ty) {
            return 0;
        }
        self.free
            .summary(typed, ty)
            .free
            .iter()
            .filter(|&&region| region != Region::Static)
            .count()
    }

    fn adapter_application(&mut self, types: &mut Types, prefix: usize, captures: usize) -> List {
        if captures == 0 || prefix + captures == 1 {
            // A single opening at slot zero is the ordinary representative.
            return List::EMPTY;
        }
        self.application.clear();
        self.application
            .extend((prefix..prefix + captures).map(|index| Region::Bound {
                depth: 0,
                index: crate::arena_index::offset(index),
            }));
        types.region_lists.intern(&self.application)
    }
}
