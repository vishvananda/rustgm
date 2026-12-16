use super::{
    Argument, Body, DefId, DerefStep, IntType, LexicalSelection, List, MethodSelection, Missing,
    Predicate, Primitive, ReceiverInspection, ReceiverLayer, ReceiverLifetimes, ReceiverLookups,
    Region, Result, SelectedReceiver, Shape, Site, Term, Value, declarations, split_arguments,
    store,
};
use crate::names::source_bindings::Role;
use declarations::receivers::receiver_step;

impl Body<'_, '_> {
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
        if !assumed && !self.checker.has_legacy_receiver_impl(marker, head) {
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
                && let (Some(method), _) =
                    self.pick_inherent(site, Some(subject), key, Some(&layers[..=index]), false)?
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
        (retain_lookup_types, slice_method): (bool, Option<(DefId, bool)>),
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
                Some(MethodSelection::SliceInherent(slice, method))
            } else if let Some(key) = source_key
                && let (Some(method), _) = self.pick_inherent(
                    site,
                    Some(slice),
                    key,
                    Some(&[ReceiverLayer::reference(mutable)]),
                    false,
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
                    &[ReceiverLayer::reference(mutable)],
                    &[slice],
                    true,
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

    pub(in crate::names::types::body) fn slice_inherent_value(
        &mut self,
        site: Site,
        member: Site,
        subject: Term,
    ) -> Result<Option<Value>> {
        let Some((method, _)) = self
            .method_name(member)
            .and_then(|name| self.slice_inherent(name))
        else {
            return Ok(None);
        };
        if !matches!(self.shape(subject).1, Some(Shape::Slice(_))) {
            return Ok(None);
        }
        let (_, explicit) = split_arguments(self.checker, member)?;
        if !explicit.is_empty() {
            return Err(self
                .checker
                .error(member, "incorrect number of type and const arguments"));
        }
        let item = self.slice_method_item(site, subject, method)?;
        self.checker.references.insert(site, method);
        self.record_path_binding(site, method);
        self.scratch.generic_items.push((site, item));
        Ok(Some(Value::new(item)))
    }

    pub(super) fn slice_method_item(
        &mut self,
        site: Site,
        slice: Term,
        method: DefId,
    ) -> Result<Term> {
        let (_, explicit) = self.method_arguments(site)?.unwrap_or_default();
        if !explicit.is_empty() {
            return Err(self
                .checker
                .error(site, "incorrect number of type and const arguments"));
        }
        let Some(Shape::Slice(element)) = self.shape(slice).1 else {
            return Err(self.checker.error(site, "expected a slice receiver"));
        };
        let parameter = if let Some((header, _)) = self.checker.graph.slice_cursor_method(method) {
            header.inherent_element
        } else {
            self.reserve_slice_length(site, method)?
        };
        let typed = &mut self.checker.typed;
        let types = &mut typed.types;
        let Some(Shape::Item(_, template, ..)) =
            typed.definitions[method.index()].map(|ty| types.get(ty))
        else {
            return Err(self.checker.error(site, "missing slice method signature"));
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

    fn reserve_slice_length(&mut self, site: Site, method: DefId) -> Result<DefId> {
        let Some(decl) = self
            .checker
            .graph
            .slice_length
            .filter(|decl| decl.method == method)
        else {
            return Err(self.checker.error(site, "missing slice length declaration"));
        };
        let typed = &mut self.checker.typed;
        let types = &mut typed.types;
        let region = Region::Bound { depth: 0, index: 0 };
        let result = Primitive::Integer(IntType::Usize).ty();
        if typed.definitions[method.index()].is_none() {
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
            typed.definitions[decl.owner.index()] = Some(subject);
            typed.definitions[decl.element.index()] = Some(parameter);
            typed.definitions[decl.method.index()] = Some(item);
            typed.templates.insert(
                decl.method,
                crate::names::types::instances::Template::new([decl.element].into_iter()),
            );
        }
        Ok(decl.element)
    }
}
