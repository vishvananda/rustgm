use super::{
    Argument, Body, DefId, DerefStep, IntType, LexicalSelection, List, MethodSelection, Missing,
    Predicate, Primitive, ReceiverInspection, ReceiverLayer, ReceiverLifetimes, ReceiverLookups,
    Region, RegionOrigin, Result, SelectedReceiver, Shape, Site, Syntax, Term, TypeId, Value,
    declarations, split_arguments, store,
};
use crate::names::source_bindings::Role;
use declarations::receivers::receiver_step;

impl Body<'_, '_> {
    pub(super) fn skip_legacy_iterator_receiver(
        &mut self,
        site: Site,
        method: DefId,
        receiver: Term,
    ) -> Result<bool> {
        use crate::edition::Edition;
        let graph = self.checker.graph;
        let into_iter = graph.role(Role::IntoIterIntoIter).or_else(|| {
            graph
                .iteration
                .as_deref()
                .map(|(header, _)| header.into_iterator.method)
        });
        if into_iter != Some(method) {
            return Ok(false);
        }
        let offset = match self.checker.syntax(site) {
            Syntax::MethodCall(_, name, _) => name.start,
            Syntax::GenericMethodCall(_, name, _) => self.checker.span(site.child(name)).start,
            _ => return Ok(false),
        };
        let edition = graph.edition_at(site.file, offset);
        if edition >= Edition::E2024 {
            return Ok(false);
        }
        if matches!(
            self.shape(receiver).1,
            Some(Shape::Array(..) | Shape::DependentArray(..))
        ) {
            return Ok(edition < Edition::E2021);
        }
        Ok(self
            .box_payload(site, receiver)?
            .is_some_and(|payload| matches!(self.shape(payload).1, Some(Shape::Slice(_)))))
    }

    pub(super) fn retain_receiver_borrow_origin(
        &mut self,
        site: Site,
        mut operand: Term,
        adjusted: Term,
        (steps, count): (std::ops::Range<u32>, u8),
    ) -> Result<()> {
        let Some(Shape::Reference(_, borrow, _)) = self.shape(adjusted).1 else {
            return Ok(());
        };
        let mut origin = None;
        for index in steps {
            let step = self.scratch.deref_steps[index as usize];
            self.receiver_reference_origin(&mut operand, &mut origin, step.references());
            operand = match step {
                DerefStep::OwnedBox { owner, .. } => self
                    .box_payload(site, owner)?
                    .ok_or(Missing("box payload type"))?,
                DerefStep::Trait { signature, .. } => {
                    let (
                        signature,
                        Some(Shape::Function {
                            parameters, result, ..
                        }),
                    ) = self.shape(signature)
                    else {
                        unreachable!()
                    };
                    let receiver = self.scratch.terms.list_child(
                        &self.checker.typed.types,
                        signature,
                        parameters,
                        0,
                    );
                    let Some(Shape::Reference(_, input, _)) = self.shape(receiver).1 else {
                        unreachable!()
                    };
                    let Some(Shape::Reference(_, output, target)) = self.shape(result).1 else {
                        unreachable!()
                    };
                    if let Some(origin) = origin {
                        self.require_predicate(site, Predicate::Region(origin, input));
                    }
                    origin = Some(output);
                    target
                }
            };
        }
        self.receiver_reference_origin(&mut operand, &mut origin, u32::from(count));
        if let Some(origin) = origin {
            // The closure result is inferred before the completed place proof.
            self.require_predicate(site, Predicate::Region(origin, borrow));
        }
        Ok(())
    }

    fn receiver_reference_origin(
        &mut self,
        operand: &mut Term,
        origin: &mut Option<Region>,
        count: u32,
    ) {
        for _ in 0..count {
            let Some(Shape::Reference(_, region, referent)) = self.shape(*operand).1 else {
                return;
            };
            *origin = Some(region);
            *operand = referent;
        }
    }

    pub(super) fn captures_shared_receiver(&self, selection: &MethodSelection) -> bool {
        let declaration = match selection {
            MethodSelection::Inherent { .. } => return true,
            MethodSelection::Trait(choice) => choice.origin().0,
            MethodSelection::Bound(choice) => choice.declaration,
            MethodSelection::OpenObject(method, _) => *method,
            MethodSelection::BuiltinInherent(..) => return false,
        };
        self.method_receiver_shape(declaration)
            .is_some_and(|(_, depth)| depth != 0)
    }

    pub(super) fn reborrow_method_receiver(
        &mut self,
        selection: &MethodSelection,
        receiver: Term,
        referent: Term,
    ) -> bool {
        match selection {
            MethodSelection::Bound(_) | MethodSelection::OpenObject(..) => {
                self.checker.listing.semantics
            }
            MethodSelection::BuiltinInherent(..) => true,
            MethodSelection::Trait(LexicalSelection::Inferred {
                declaration,
                subject,
                ..
            }) if *subject == receiver
                && self
                    .method_receiver_shape(*declaration)
                    .is_some_and(|(_, depth)| depth == 0) =>
            {
                true
            }
            MethodSelection::Inherent { method, .. }
                if self.checker.listing.types
                    && self.checker.graph.atomic_op(*method).is_some() =>
            {
                true
            }
            _ => self.wide_receiver_reborrow(selection, referent),
        }
    }

    fn wide_receiver_reborrow(&mut self, selection: &MethodSelection, referent: Term) -> bool {
        let method = match selection {
            MethodSelection::Trait(selection) => selection.origin().0,
            MethodSelection::Inherent { method, .. } => *method,
            _ => return false,
        };
        matches!(
            self.shape(referent).1,
            Some(Shape::Slice(_) | Shape::Primitive(Primitive::Str))
        ) && self
            .method_receiver_shape(method)
            .is_some_and(|(_, depth)| depth != 0)
    }

    // A method call can be the first use that determines T in a returned
    // dyn Trait<T>. Keep the bound's original terms so the ordinary call
    // checker relates its arguments to those same inference variables.
    pub(super) fn open_object_method(
        &self,
        site: Site,
        name: crate::names::NameId,
        subject: Term,
        layers: &[ReceiverLayer],
        unavailable: &mut Option<DefId>,
    ) -> Result<Option<MethodSelection>> {
        let terms = &self.scratch.terms;
        if !terms.is_deferred_object(subject) {
            return Ok(None);
        }
        let typed = &self.checker.typed;
        let Some(bounds) = terms.object_bound_terms(&typed.types, subject) else {
            return Ok(None);
        };
        let mut found = None;
        for (bound, arguments) in bounds {
            let (store::ObjectBound::Principal(definition, inputs)
            | store::ObjectBound::Supertrait(definition, inputs)) = bound
            else {
                continue;
            };
            let Some(&method) = typed.traits.method_names.get(&(definition, name)) else {
                continue;
            };
            if inputs.binders != 0
                || !matches!(
                    self.receiver_prefix(method, layers),
                    super::ReceiverMatch::Exact
                )
            {
                continue;
            }
            if self.library_method_unavailable(method, site) {
                unavailable.get_or_insert(method);
                continue;
            }
            if !typed.traits.object_methods(definition).contains(&method) {
                return Err(self.checker.error(site, "generic argument must be sized"));
            }
            if found.is_some() {
                return Err(self
                    .checker
                    .error(site, "multiple applicable methods for this receiver"));
            }
            let goal = super::Goal {
                definition,
                subject,
                lifetimes: inputs.lifetimes,
                arguments: arguments.to_vec(),
                assumption_only: true,
                origin: None,
            };
            found = Some(MethodSelection::OpenObject(method, Box::new(goal)));
        }
        Ok(found)
    }

    // Method lookup needs the last dereference target even if the first
    // candidate would match. A known head can still contain open arguments.
    fn check_receiver_endpoint(&mut self, site: Site, actual: Term, last: Term) -> Result<()> {
        use super::Class;
        if !(self.checker.for_lowir && self.checker.graph.has_source_sysroot()) {
            return Ok(());
        }
        let (mut root, mut shape) = self.shape(last);
        // Raw pointer methods also require a known pointee at the end
        // of the chain. No actual raw dereference takes place here.
        while let Some(Shape::Pointer(_, target) | Shape::Reference(_, _, target)) = shape {
            (root, shape) = self.shape(target);
        }
        if root.concrete().is_some() {
            return Ok(());
        }
        if let Some(Shape::Aggregate(head, ..)) = shape {
            let Some(deref) = self.checker.graph.role(Role::Deref) else {
                return Ok(());
            };
            if !self.checker.has_receiver_impl(deref, head)
                || self.known_method_subject(site, root)?.is_some()
                || !self.available_deref(site, root, false)?
            {
                return Ok(());
            }
            let Some(target) = declarations::traits::TraitProof::open_deref_endpoint(
                self.checker,
                site,
                &mut self.scratch.terms,
                &self.scratch.trait_work.assumptions,
                root,
            )?
            else {
                return Ok(());
            };
            root = target;
        }
        // Numeric variables have a finite set of possible receiver heads.
        if root != self.scratch.terms.find_root(actual)
            && self.scratch.terms.variable_class(root) == Some(Class::Any)
        {
            self.advance_receiver_projections(site, root)?;
            let endpoint = self.scratch.terms.find_root(root);
            if self.scratch.terms.variable_class(endpoint) == Some(Class::Any) {
                return Err(self.checker.error(site, "type annotations needed"));
            }
        }
        Ok(())
    }

    // These layers discover Self while keeping the wrapper as the operand.
    pub(super) fn extend_wrapped_receiver(
        &mut self,
        site: Site,
        mut end: usize,
        layers: &mut [ReceiverLayer],
        referents: &mut [Term],
    ) -> Result<usize> {
        while let Some((layer, child)) = self.wrapped_receiver_step(site, referents[end])? {
            end += 1;
            let Some(slot) = layers.get_mut(end) else {
                return Err(self
                    .checker
                    .error(site, "method candidate work budget exhausted"));
            };
            *slot = layer;
            referents[end] = child;
        }
        self.check_receiver_endpoint(site, referents[0], referents[end])?;
        Ok(end)
    }

    fn wrapped_receiver_step(
        &mut self,
        site: Site,
        subject: Term,
    ) -> Result<Option<(ReceiverLayer, Term)>> {
        let graph = self.checker.graph;
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        let root = terms.find_root(subject);
        if let Some(step) = receiver_step(
            graph,
            root,
            |term| terms.shape(types, terms.find_root(term)),
            |owner, list| {
                let [Argument::Type(pointer), ..] =
                    terms.item_arguments(types, terms.find_root(owner), list)
                else {
                    return None;
                };
                Some(*pointer)
            },
        ) {
            return Ok(Some(step));
        }
        let (Some(Shape::Aggregate(head, ..)), Some(marker)) =
            (terms.shape(types, root), graph.role(Role::LegacyReceiver))
        else {
            return Ok(None);
        };
        if !self.checker.for_lowir || !graph.has_source_sysroot() {
            return Ok(None);
        }
        let assumptions = &self.scratch.trait_work.assumptions;
        let assumed = root.concrete().is_some_and(|subject| {
            assumptions
                .for_subject(subject)
                .iter()
                .any(|goal| goal.definition == marker)
        });
        if !assumed && !self.checker.has_receiver_impl(marker, head) {
            return Ok(None);
        }
        let Some(ty) = self.known_method_subject(site, root)? else {
            return Ok(None);
        };
        self.prepare_trait_assumptions()?;
        let lookup = self.scratch.deref_targets.get_or_insert_with(Box::default);
        Ok(lookup
            .target(
                self.checker,
                site,
                &self.scratch.trait_work.assumptions,
                Some(marker),
                ty,
            )?
            .map(|child| (ReceiverLayer::Legacy(head), child.into())))
    }

    pub(super) fn pick_wrapped_inherent(
        &mut self,
        site: Site,
        name: crate::names::NameId,
        layers: &[ReceiverLayer],
        referents: &[Term],
        prefix: usize,
        unavailable: &mut Option<DefId>,
    ) -> Result<Option<(DefId, Term)>> {
        for index in prefix..layers.len() {
            if layers[index] == ReceiverLayer::Pin {
                continue;
            }
            let subject = referents[index];
            let Some(head) = self.inherent_receiver_head(subject) else {
                continue;
            };
            self.checker.demand_inherent_member(site, head, name)?;
            let key = (head, name);
            if self.checker.inherent.names.contains_key(&key)
                && let (Some(method), _) = self.pick_inherent(
                    site,
                    Some(subject),
                    key,
                    (Some(&layers[..=index]), false),
                    unavailable,
                )?
            {
                return Ok(Some((method, subject)));
            }
        }
        Ok(None)
    }
}

// Array receivers can unsize to a slice. Direct slice paths must select
// the same inherent method and instantiate the same element parameter.
impl Body<'_, '_> {
    pub(super) fn select_slice_receiver(
        &mut self,
        site: Site,
        name: crate::names::NameId,
        target: Term,
        lexical: Option<List>,
        dereferences: u8,
        (retain_lookup_types, slice_method, unavailable): (
            bool,
            Option<(DefId, bool)>,
            &mut Option<DefId>,
        ),
    ) -> Result<Option<(MethodSelection, SelectedReceiver)>> {
        let Some(Shape::Array(element, _) | Shape::DependentArray(element, _)) =
            self.shape(target).1
        else {
            return Ok(None);
        };
        let Some(lexical) = lexical else {
            return Ok(None);
        };
        let slice_head = self
            .checker
            .graph
            .role(crate::names::source_bindings::Role::SliceLen);
        if let Some(head) = slice_head {
            self.checker.demand_inherent_member(site, head, name)?;
        }
        let source_key = slice_head
            .map(|head| (head, name))
            .filter(|key| self.checker.inherent.names.contains_key(key));
        if slice_method.is_none() && source_key.is_none() && lexical == List::EMPTY {
            return Ok(None);
        }
        let slice =
            self.scratch
                .terms
                .structure(&mut self.checker.typed.types, Shape::Slice(element), &[]);
        for mutable in [false, true] {
            let selected = if let Some((method, wants_mutable)) = slice_method
                && wants_mutable == mutable
            {
                Some(MethodSelection::BuiltinInherent(slice, method))
            } else if let Some(key) = source_key
                && let (Some(method), _) = self.pick_inherent(
                    site,
                    Some(slice),
                    key,
                    (Some(&[ReceiverLayer::reference(mutable)]), false),
                    unavailable,
                )?
            {
                Some(MethodSelection::Inherent {
                    method,
                    subject: slice,
                    lookups: ReceiverLookups::default(),
                })
            } else {
                self.dot_trait(
                    site,
                    name,
                    lexical,
                    (&[ReceiverLayer::reference(mutable)], &[slice], true),
                    unavailable,
                )?
                .map(MethodSelection::Trait)
            };
            if retain_lookup_types {
                if !mutable
                    && !matches!(
                        &selected,
                        Some(MethodSelection::Trait(LexicalSelection::Inferred {
                            autoref: Some(false),
                            ..
                        }))
                    )
                {
                    let target = self.scratch.terms.root(target);
                    self.retain_receiver_shape(target, true);
                }
                self.retain_receiver_shape(slice, mutable);
            }
            if let Some(selected) = selected {
                return Ok(Some((
                    selected,
                    SelectedReceiver {
                        base: target,
                        dereferences,
                        borrow: Some(mutable),
                        unsize: true,
                        const_pointer: false,
                        borrow_term: None,
                        argument_borrows: None,
                        lifetimes: ReceiverLifetimes::Ordinary,
                        inspection: ReceiverInspection::Immediate,
                    },
                )));
            }
        }
        Ok(None)
    }

    /// Probes by-value trait methods on `*const T` when the current receiver
    /// step is `*mut T`, matching rustc's `ToConstPtr` receiver adjustment.
    /// Inherent `*const T` methods and autoref receivers are excluded.
    pub(super) fn select_const_pointer_receiver(
        &mut self,
        site: Site,
        name: crate::names::NameId,
        base: Term,
        dereferences: u8,
        (lexical, unavailable): (&mut Option<List>, &mut Option<DefId>),
    ) -> Result<Option<(MethodSelection, SelectedReceiver)>> {
        let Some(Shape::Pointer(true, pointee)) = self.shape(base).1 else {
            return Ok(None);
        };
        let candidates = if let Some(candidates) = *lexical {
            candidates
        } else {
            let candidates = self.checker.trait_visibility.candidates(
                self.checker.graph,
                &self.checker.typed.traits,
                site,
                name,
            )?;
            *lexical = Some(candidates);
            candidates
        };
        if candidates == List::EMPTY {
            return Ok(None);
        }
        let const_ptr = self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Pointer(false, pointee),
            &[],
        );
        let Some(choice) = self.dot_trait(
            site,
            name,
            candidates,
            (&[], &[const_ptr], false),
            unavailable,
        )?
        else {
            return Ok(None);
        };
        Ok(Some((
            MethodSelection::Trait(choice),
            SelectedReceiver {
                base,
                dereferences,
                borrow: None,
                unsize: false,
                const_pointer: true,
                borrow_term: None,
                argument_borrows: None,
                lifetimes: ReceiverLifetimes::Ordinary,
                inspection: ReceiverInspection::Immediate,
            },
        )))
    }

    pub(super) fn finish_dot_receiver(
        &mut self,
        mut selected: MethodSelection,
        (layers, referents): (&[ReceiverLayer], &[Term]),
        (dereferences, mut borrow, target_shape): (usize, Option<bool>, Option<Shape<Term>>),
        (lifetimes, inspection): (ReceiverLifetimes, ReceiverInspection),
    ) -> Result<(MethodSelection, SelectedReceiver)> {
        let count = layers.len() - 1;
        let mut place_depth = dereferences;
        // Keep a place reborrow when receiver lookup selected an
        // inferred reference-valued Self. Other shared thin
        // receivers can pass their existing pointer.
        if borrow.is_none()
            && dereferences < count
            && (layers[dereferences + 1] == ReceiverLayer::Mutable
                || matches!(target_shape, Some(Shape::Object(..)))
                || self.reborrow_method_receiver(
                    &selected,
                    referents[dereferences],
                    referents[dereferences + 1],
                ))
        {
            place_depth += 1;
            borrow = Some(layers[place_depth] == ReceiverLayer::Mutable);
            if let MethodSelection::Trait(LexicalSelection::Inferred {
                subject, autoref, ..
            }) = &mut selected
                && *subject == referents[dereferences]
            {
                // A reference-valued Self uses the region of the
                // place reborrow.
                *subject = referents[place_depth];
                *autoref = borrow;
            }
        }
        Ok((
            selected,
            SelectedReceiver {
                base: referents[place_depth],
                dereferences: u8::try_from(place_depth)?,
                borrow,
                unsize: false,
                const_pointer: false,
                borrow_term: None,
                argument_borrows: None,
                lifetimes,
                inspection,
            },
        ))
    }

    pub(in crate::names::types::body) fn slice_inherent(
        &self,
        name: crate::names::NameId,
    ) -> Option<(DefId, bool)> {
        let graph = self.checker.graph;
        if let Some(length) = graph
            .slice_length
            .filter(|decl| graph.def(decl.method).name == name)
        {
            return Some((length.method, false));
        }
        let (headers, _) = graph.slice_cursors.as_deref()?;
        headers
            .iter()
            .enumerate()
            .find(|(_, header)| graph.def(header.inherent).name == name)
            .map(|(index, header)| (header.inherent, index != 0))
    }

    pub(in crate::names::types::body) fn builtin_inherent_value(
        &mut self,
        site: Site,
        member: Site,
        subject: Term,
    ) -> Result<Option<Value>> {
        let Some(name) = self.method_name(member) else {
            return Ok(None);
        };
        let shape = self.shape(subject).1;
        let method = if let Some(method) = self.pointer_method(name, shape) {
            method
        } else if let Some(Shape::Slice(_)) = shape
            && let Some((method, _)) = self.slice_inherent(name)
        {
            method
        } else {
            return Ok(None);
        };
        let (_, explicit) = split_arguments(self.checker, member)?;
        if !explicit.is_empty() {
            return Err(self
                .checker
                .error(member, "incorrect number of type and const arguments"));
        }
        let item = self.builtin_method_item(site, subject, method)?;
        self.checker.references.insert(site, method);
        self.record_path_binding(site, method);
        self.scratch.generic_items.push((site, item));
        Ok(Some(Value::new(item)))
    }

    pub(super) fn builtin_method_item(
        &mut self,
        site: Site,
        subject: Term,
        method: DefId,
    ) -> Result<Term> {
        let (_, explicit) = self.method_arguments(site)?.unwrap_or_default();
        if !explicit.is_empty() {
            return Err(self
                .checker
                .error(site, "incorrect number of type and const arguments"));
        }
        let (element, parameter) = match self.shape(subject).1 {
            Some(Shape::Slice(element)) => {
                let parameter =
                    if let Some((header, _)) = self.checker.graph.slice_cursor_method(method) {
                        header.inherent_element
                    } else {
                        self.reserve_slice_length(site, method)?
                    };
                (element, parameter)
            }
            Some(Shape::Pointer(mutable, element)) => {
                if element
                    .concrete()
                    .is_some_and(|ty| !self.checker.typed.types.sized(ty))
                {
                    return Err(self
                        .checker
                        .error(site, "pointer addition requires a Sized pointee"));
                }
                (element, self.reserve_pointer_add(mutable, method)?)
            }
            _ => {
                return Err(self
                    .checker
                    .error(site, "expected a slice or pointer receiver"));
            }
        };
        let facts = &mut self.checker.typed;
        let types = &mut facts.types;
        let Some(Shape::Item(_, template, ..)) =
            facts.definitions[method.index()].map(|ty| types.get(ty))
        else {
            return Err(self.checker.error(site, "missing builtin method signature"));
        };
        let terms = &mut self.scratch.terms;
        let element = terms.root(element);
        let argument = Argument::Type(element);
        let signature = declarations::generics::substitute::Substitute::new(
            types,
            terms,
            self.checker.graph,
            site,
            |def| (def == parameter).then_some(argument),
        )
        .apply_callable(template, false, &mut self.scratch.call_substitution)?;
        if let Some(signature) = signature.concrete() {
            let arguments = types.arguments.intern(&[argument]);
            return Ok(types
                .intern(Shape::Item(method, signature, arguments, List::EMPTY))
                .into());
        }
        Ok(terms.item(method, signature, List::EMPTY, &[argument]))
    }

    pub(super) fn pointer_method(
        &self,
        name: crate::names::NameId,
        shape: Option<Shape<Term>>,
    ) -> Option<DefId> {
        let Shape::Pointer(mutable, _) = shape? else {
            return None;
        };
        let graph = self.checker.graph;
        let method = graph.pointer_add?[usize::from(mutable)].method;
        (graph.def(method).name == name).then_some(method)
    }

    fn reserve_pointer_add(&mut self, mutable: bool, method: DefId) -> Result<DefId> {
        let decl = self
            .checker
            .graph
            .pointer_add
            .map(|pair| pair[usize::from(mutable)])
            .filter(|decl| decl.method == method)
            .ok_or(Missing("pointer addition declaration"))?;
        let facts = &mut self.checker.typed;
        if facts.definitions[method.index()].is_none() {
            let types = &mut facts.types;
            let parameter = types.parameter(decl.element, false, false, false);
            types
                .parameter_origins
                .insert(decl.element, (decl.owner, 0));
            let pointer = types.intern(Shape::Pointer(mutable, parameter));
            let count = Primitive::Integer(IntType::Usize).ty();
            let parameters = types.lists.intern(&[pointer, count]);
            let signature = types.intern(Shape::Function {
                parameters,
                result: pointer,
                binders: 0,
                unsafe_: true,
                abi: store::Abi::Rust,
                variadic: false,
            });
            let item = types.intern(Shape::Item(method, signature, List::EMPTY, List::EMPTY));
            facts.definitions[decl.owner.index()] = Some(pointer);
            facts.definitions[decl.element.index()] = Some(parameter);
            facts.definitions[method.index()] = Some(item);
            facts.templates.insert(
                method,
                crate::names::types::instances::Template::new(std::iter::once(decl.element)),
            );
        }
        Ok(decl.element)
    }

    fn reserve_slice_length(&mut self, site: Site, method: DefId) -> Result<DefId> {
        let Some(decl) = self
            .checker
            .graph
            .slice_length
            .filter(|decl| decl.method == method)
        else {
            return Err(self.checker.error(site, "missing slice length declaration"));
        };
        let facts = &mut self.checker.typed;
        let types = &mut facts.types;
        let region = Region::Bound { depth: 0, index: 0 };
        let result = Primitive::Integer(IntType::Usize).ty();
        if facts.definitions[method.index()].is_none() {
            let parameter = types.parameter(decl.element, true, false, false);
            types
                .parameter_origins
                .insert(decl.element, (decl.owner, 0));
            let subject = types.intern(Shape::Slice(parameter));
            let reference = types.intern(Shape::Reference(false, region, subject));
            let parameters = types.lists.intern(&[reference]);
            let signature = types.intern(Shape::Function {
                parameters,
                result,
                binders: 1,
                unsafe_: false,
                abi: store::Abi::Rust,
                variadic: false,
            });
            let item = types.intern(Shape::Item(
                decl.method,
                signature,
                List::EMPTY,
                List::EMPTY,
            ));
            facts.definitions[decl.owner.index()] = Some(subject);
            facts.definitions[decl.element.index()] = Some(parameter);
            facts.definitions[decl.method.index()] = Some(item);
            facts.templates.insert(
                decl.method,
                crate::names::types::instances::Template::new([decl.element].into_iter()),
            );
        }
        Ok(decl.element)
    }

    pub(super) fn object_trait_receiver_input(
        &mut self,
        source: Site,
        declaration: DefId,
        ty: TypeId,
    ) -> Option<Term> {
        let types = &self.checker.typed.types;
        match types.get(ty) {
            Shape::Reference(true, _, referent)
                if matches!(types.get(referent), Shape::Object(..)) =>
            {
                // `&mut T` is invariant in `T`; keep the trait object's own
                // lifetimes intact while allowing the outer borrow to shorten.
                let region = self.region_var(source, RegionOrigin::Annotation);
                Some(
                    self.checker
                        .typed
                        .types
                        .intern(Shape::Reference(true, region, referent))
                        .into(),
                )
            }
            Shape::Aggregate(_, _, List::EMPTY, arguments) => {
                let trait_def = self
                    .checker
                    .typed
                    .traits
                    .method_traits
                    .get(&declaration)
                    .map(|&(trait_def, _)| trait_def)?;
                let has_trait_lifetimes = self
                    .checker
                    .typed
                    .contracts
                    .arities
                    .get(&trait_def)
                    .is_some_and(|&arity| arity != 0);
                if !has_trait_lifetimes {
                    return None;
                }
                let has_assumed_object = types.arguments.get(arguments).iter().any(|&argument| {
                    let Argument::Type(input) = argument else {
                        return false;
                    };
                    let Some(inner) = input.concrete() else {
                        return false;
                    };
                    matches!(types.get(inner), Shape::Object(_, bounds)
                        if types.object_principal(bounds) == Some(trait_def))
                        && !self
                            .scratch
                            .trait_work
                            .assumptions
                            .for_subject(inner)
                            .is_empty()
                });
                has_assumed_object.then_some(ty.into())
            }
            _ => None,
        }
    }
}
