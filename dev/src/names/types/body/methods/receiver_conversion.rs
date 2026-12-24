use super::{
    Application, Body, DefId, Kind, LexicalSelection, List, MethodSelection, Missing, OpaqueLookup,
    PendingMethodCall, Predicate, ReceiverInspection, ReceiverLayer, ReceiverLifetimes,
    ReceiverMatch, Reference, Region, RegionCoercion, RegionOrigin, Relation, Result,
    SelectedReceiver, Shape, Site, Syntax, Term, TypeId, receiver_type_step,
};
use crate::names::types::FactResult;
use crate::source::output_index;

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn method_receiver_shape(
        &self,
        method: DefId,
    ) -> Option<(TypeId, u32)> {
        let library_depth = self
            .checker
            .graph
            .operator_method(method)
            .map(|header| u32::from(header.operator.receiver_borrow().is_some()))
            .or_else(|| {
                let kind = self
                    .checker
                    .graph
                    .comparison
                    .as_ref()?
                    .method_kind(method)?;
                Some(u32::from(!kind.owned()))
            })
            .or_else(|| {
                let (header, _) = self.checker.graph.iteration.as_deref()?;
                if method == header.iterator.method {
                    Some(1)
                } else {
                    (method == header.into_iterator.method).then_some(0)
                }
            })
            .or_else(|| {
                self.checker
                    .graph
                    .clone_hook
                    .as_ref()
                    .filter(|header| header.method == method)
                    .map(|_| 1)
            })
            .or_else(|| self.checker.graph.atomic_op(method).map(|_| 1));
        if let Some(depth) = library_depth {
            let typed = &self.checker.typed;
            let Shape::Item(_, signature, ..) = typed.types.get(typed.definitions[method.index()]?)
            else {
                unreachable!();
            };
            let Shape::Function { parameters, .. } = typed.types.get(signature) else {
                unreachable!();
            };
            return Some((typed.types.lists.get(parameters)[0], depth));
        }
        self.checker
            .typed
            .associated
            .member(method)
            .and_then(|member| member.receiver)
            .or_else(|| self.checker.early_method_receiver(method))
    }

    pub(super) fn selected_receiver_lifetimes(
        &mut self,
        retain_lookup_types: bool,
        selection: &MethodSelection,
        base: Term,
        borrow: Option<bool>,
        mutable_referent: Option<Term>,
    ) -> FactResult<ReceiverLifetimes> {
        if !retain_lookup_types {
            return Ok(ReceiverLifetimes::Ordinary);
        }
        let MethodSelection::Trait(LexicalSelection::Inferred {
            declaration,
            definition,
            subject,
            autoref: None,
        }) = *selection
        else {
            return Ok(ReceiverLifetimes::Ordinary);
        };
        let input = if borrow.is_some() {
            Some(base)
        } else {
            mutable_referent
        };
        Ok(
            if input.is_some_and(|input| {
                self.scratch.terms.root(input) == self.scratch.terms.root(subject)
            }) && self.borrowed_reference_self(declaration, definition, subject)?
            {
                ReceiverLifetimes::ReferenceSelf
            } else {
                ReceiverLifetimes::Ordinary
            },
        )
    }

    pub(super) fn borrowed_reference_self(
        &mut self,
        method: DefId,
        definition: DefId,
        subject: Term,
    ) -> FactResult<bool> {
        let typed = &self.checker.typed;
        if !self.checker.listing.semantics
            || self
                .method_receiver_shape(method)
                .is_none_or(|(_, depth)| depth != 1)
            || self.checker.parameterized(method)
            || typed
                .traits
                .results
                .as_ref()
                .is_some_and(|results| results.method(method).is_some())
            || !matches!(
                typed.traits.identities[&definition],
                Application {
                    lifetimes: List::EMPTY,
                    arguments: List::EMPTY,
                    ..
                }
            )
            || self.returns_exclusive_receiver_borrow(method)?
        {
            return Ok(false);
        }
        let Shape::Item(_, signature, ..) = typed.types.get(typed.definition_type(method)?) else {
            unreachable!();
        };
        Ok(matches!(
            typed.types.get(signature),
            Shape::Function { binders: 1, .. }
        ) && typed
            .contracts
            .signatures
            .get(&method)
            .is_none_or(|signature| signature.early.is_empty())
            && matches!(
                self.shape(subject).1,
                Some(Shape::Reference(_, Region::Pending(_), _))
            ))
    }

    pub(super) fn returns_exclusive_receiver_borrow(&self, method: DefId) -> FactResult<bool> {
        let Some((receiver, 1)) = self.method_receiver_shape(method) else {
            return Ok(false);
        };
        let types = &self.checker.typed.types;
        let Shape::Reference(true, region, _) = types.get(receiver) else {
            return Ok(false);
        };
        let Shape::Item(_, signature, ..) = types.get(self.checker.typed.definition_type(method)?)
        else {
            unreachable!();
        };
        let Shape::Function { result, .. } = types.get(signature) else {
            unreachable!();
        };
        Ok(matches!(types.get(result), Shape::Reference(true, output, _) if output == region))
    }

    pub(in crate::names::types::body) fn receiver_layers(
        &mut self,
        site: Site,
        method: DefId,
        layers: &[ReceiverLayer],
    ) -> Result<bool> {
        match self.receiver_prefix(method, layers) {
            ReceiverMatch::No => Ok(false),
            ReceiverMatch::Exact => Ok(true),
            ReceiverMatch::Legacy(ty, tail) => self
                .checker
                .matches_legacy_receiver_tail(site, method, ty, tail),
        }
    }

    pub(in crate::names::types::body) fn receiver_prefix<'a>(
        &self,
        method: DefId,
        layers: &'a [ReceiverLayer],
    ) -> ReceiverMatch<'a> {
        let typed = &self.checker.typed;
        let Some((mut ty, count)) = self.method_receiver_shape(method) else {
            return ReceiverMatch::No;
        };
        if count as usize != layers.len() {
            return ReceiverMatch::No;
        }
        for (index, &expected) in layers.iter().enumerate() {
            if let ReceiverLayer::Legacy(head) = expected {
                if !matches!(typed.types.get(ty), Shape::Aggregate(actual, ..) if actual == head) {
                    return ReceiverMatch::No;
                }
                return ReceiverMatch::Legacy(ty, &layers[index..]);
            }
            let Some((actual, child)) = receiver_type_step(self.checker.graph, &typed.types, ty)
            else {
                return ReceiverMatch::No;
            };
            if actual != expected {
                return ReceiverMatch::No;
            }
            ty = child;
        }
        ReceiverMatch::Exact
    }

    pub(in crate::names::types::body) fn convert_method_receiver(
        &mut self,
        source: Site,
        selection: SelectedReceiver,
        callable: Term,
        (signature, receiver): (Term, Term),
    ) -> Result<()> {
        let defer_exclusive_borrow = selection.inspection == ReceiverInspection::ExclusiveResult;
        let defer_inherent_borrow = selection.inspection == ReceiverInspection::InherentBorrow
            && matches!(self.shape(callable).1, Some(Shape::Item(def, ..))
                if !self.checker.generics.anonymous_parameters(def).is_empty());
        if selection.inspection == ReceiverInspection::InherentConstructor {
            // Publish this selected application before its actual borrow and
            // any later receiver's lookup types.
            self.known_method_subject(source, callable)?;
        }
        let borrow = if let Some(mutable) = selection.borrow
            && selection.borrow_term.is_none()
            && matches!(
                selection.inspection,
                ReceiverInspection::AssociatedOutput | ReceiverInspection::OpaqueProducer
            ) {
            let region = self.region_var(source, RegionOrigin::ExpressionBorrow);
            self.prove_ready_dispatch(source)?;
            if selection.inspection == ReceiverInspection::OpaqueProducer {
                self.finish_opaque_producer(selection.base)?;
                let base = self.finish_term(selection.base)?;
                self.retain_receiver_shape(base.into(), mutable);
            }
            // The selected result completes both the item and its opened
            // signature before the operand's reborrow is compared.
            for term in [callable, signature] {
                self.scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, term)
                    .map_err(|failure| self.checker.error(source, failure.message()))?;
            }
            Some(self.scratch.terms.structure(
                &mut self.checker.typed.types,
                Shape::Reference(mutable, region, selection.base),
                &[],
            ))
        } else if selection.borrow_term.is_none()
            && (defer_exclusive_borrow
                || defer_inherent_borrow
                || selection.inspection.borrowed_family()
                || matches!(
                    selection.inspection,
                    ReceiverInspection::OpaqueCapture | ReceiverInspection::OpaqueLookup
                ))
        {
            let region = self.region_var(source, RegionOrigin::ExpressionBorrow);
            let shape = Shape::Reference(
                selection.borrow.ok_or(Missing("borrow information"))?,
                region,
                selection.base,
            );
            Some(self.scratch.terms.defer_structure(shape, &[]))
        } else {
            selection.borrow_term.or_else(|| {
                selection
                    .borrow
                    .map(|mutable| self.borrow_method_receiver(source, selection.base, mutable))
            })
        };
        let actual = borrow.unwrap_or(selection.base);
        if selection.inspection == ReceiverInspection::InherentConstructor {
            self.known_method_subject(source, actual)?;
        }
        if self.scratch.capture_uses.is_some()
            && let Some(borrow) = borrow
            && let Some(Shape::Reference(mutable, region, _)) = self.shape(borrow).1
        {
            self.record_capture_receiver_borrow(source, region, mutable)?;
        }
        if matches!(selection.lifetimes, ReceiverLifetimes::OpenedAssociated(_)) {
            self.finish_term(actual)?;
        }
        if let ReceiverLifetimes::Bound(lifetimes) = selection.lifetimes {
            self.check_bound_capture_types(source, callable, lifetimes)?;
        }
        let mut coercion = if selection.unsize {
            self.convert_slice_receiver(source, actual, receiver)?;
            Some(RegionCoercion::ArrayToSlice)
        } else if selection.const_pointer
            && let (Some(Shape::Pointer(true, from)), Some(Shape::Pointer(false, to))) =
                (self.shape(actual).1, self.shape(receiver).1)
        {
            self.relate_raw_pointees((actual, from), (receiver, to), source, source)?;
            None
        } else if self.relate(actual, receiver, Relation::Coerce, source)? {
            Some(
                if selection.borrow.is_none()
                    && matches!(self.shape(actual).1, Some(Shape::Aggregate(..)))
                {
                    RegionCoercion::CallInput
                } else {
                    RegionCoercion::SameShape
                },
            )
        } else {
            None
        };
        if !self.checker.listing.semantics
            && let Some(kind) = coercion
        {
            self.scratch
                .region_coercions
                .push((source, actual, receiver, kind));
            if !selection.unsize {
                coercion = None;
            }
        }
        if self.checker.for_lowir
            && selection.dereferences == 0
            && let Some(mutable) = selection.borrow
        {
            self.record_receiver_promotion(source, mutable.then_some(selection.base))?;
        }
        if let ReceiverInspection::QuantifiedTypeArguments(slots) = selection.inspection {
            self.retain_quantified_receiver_comparison(selection, slots, callable, actual)?;
        }
        if selection.inspection == ReceiverInspection::OpaqueLookup || defer_inherent_borrow {
            self.scratch.opaque_lookups.ensure().push(OpaqueLookup {
                method: u32::try_from(self.scratch.method_calls.len())?,
                signature,
                argument_borrows: selection.argument_borrows,
            });
        }
        self.scratch.method_calls.push(PendingMethodCall {
            source,
            callable,
            receiver,
            actual,
            borrowed: borrow.is_some(),
            coercion,
            dereferences: selection.dereferences,
            deferred_exclusive_lookup: defer_exclusive_borrow,
        });
        Ok(())
    }

    pub(super) fn check_bound_capture_types(
        &mut self,
        source: Site,
        callable: Term,
        lifetimes: List,
    ) -> Result<()> {
        let (_, Some(Shape::Item(_, signature, _, item_lifetimes))) = self.shape(callable) else {
            unreachable!();
        };
        let (
            signature,
            Some(Shape::Function {
                parameters, result, ..
            }),
        ) = self.shape(signature)
        else {
            unreachable!();
        };
        let types = &self.checker.typed.types;
        // Reuse the opening scratch. The trait captures precede the
        // method's own early arguments and follow the trait's binder order.
        let captures = &mut self.scratch.call_captures;
        captures.clear();
        captures.extend(
            types
                .region_lists
                .get(item_lifetimes)
                .iter()
                .zip(types.region_lists.get(lifetimes))
                .map(|(&formal, &assumed)| {
                    let Region::Pending(formal) = formal else {
                        unreachable!()
                    };
                    (formal.get(), assumed)
                }),
        );
        let count = self.scratch.terms.list_len(types, signature, parameters);
        let substitutions = &mut self.scratch.substitutions;
        substitutions.reset();
        let start = self.checker.typed.contracts.uses.len();
        let mut previous = None;
        for index in 1..=count {
            let ty = if index == count {
                result
            } else {
                self.scratch.terms.list_child(
                    &self.checker.typed.types,
                    signature,
                    parameters,
                    index,
                )
            };
            let Some(ty) = self.scratch.terms.root(ty).concrete() else {
                continue;
            };
            if previous == Some(ty) || !self.checker.typed.types.has_regions(ty) {
                continue;
            }
            previous = Some(ty);
            let opened =
                substitutions.rewrite(&mut self.checker.typed.types, ty, 0, &|r, depth| {
                    if let Region::Pending(formal) = r
                        && let Ok(index) =
                            captures.binary_search_by_key(&formal.get(), |&(id, _)| id)
                    {
                        return crate::names::types::regions::substitute::shift(
                            captures[index].1,
                            depth,
                        );
                    }
                    r
                });
            if opened != ty {
                self.checker.typed.contracts.uses.push((
                    self.regions.root,
                    source,
                    Predicate::WellFormed(opened),
                ));
            }
        }
        if self.checker.typed.contracts.uses.len() != start {
            self.scratch
                .terms
                .finish_known(&mut self.checker.typed.types, callable)
                .map_err(|failure| self.checker.error(source, failure.message()))?;
        }
        Ok(())
    }

    pub(super) fn borrow_method_receiver(
        &mut self,
        source: Site,
        base: Term,
        mutable: bool,
    ) -> Term {
        let region = self.region_var(source, RegionOrigin::ExpressionBorrow);
        self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Reference(mutable, region, base),
            &[],
        )
    }

    pub(super) fn borrow_reference_self(
        &mut self,
        source: Site,
        receiver: &mut SelectedReceiver,
        subject: Term,
        mutable: bool,
    ) -> Term {
        let borrowed = self.borrow_method_receiver(source, subject, mutable);
        let actual = if receiver.unsize {
            let Some(Shape::Reference(_, region, _)) = self.shape(borrowed).1 else {
                unreachable!();
            };
            let array = Shape::Reference(mutable, region, receiver.base);
            if self.checker.listing.semantics {
                self.scratch.terms.defer_structure(array, &[])
            } else {
                self.scratch
                    .terms
                    .structure(&mut self.checker.typed.types, array, &[])
            }
        } else {
            borrowed
        };
        receiver.borrow_term = Some(actual);
        borrowed
    }

    /// The receiver's autoref borrows a temporary as an explicit borrow would.
    /// A mutable one, which carries the receiver's type, is promoted only for
    /// a whole empty array, as `&mut []` is, so `[].iter_mut()` can return
    /// `IterMut<'static, T>`.
    pub(super) fn record_receiver_promotion(
        &mut self,
        call: Site,
        mutable: Option<Term>,
    ) -> FactResult<()> {
        let (Syntax::MethodCall(operand, ..) | Syntax::GenericMethodCall(operand, ..)) =
            self.checker.syntax(call)
        else {
            unreachable!()
        };
        let operand = call.child(operand);
        if mutable.is_some_and(|base| {
            !matches!(self.shape(base).1, Some(Shape::Array(_, [0, 0])))
                || !self.checker.whole_temporary(operand)
        }) {
            return Ok(());
        }
        self.record_place_promotion(operand)?;
        Ok(())
    }

    pub(in crate::names::types::body) fn record_place_promotion(
        &mut self,
        operand: Site,
    ) -> FactResult<()> {
        if self
            .checker
            .references
            .get(&self.transparent(operand))
            .is_some_and(|&def| {
                matches!(
                    self.checker.graph.def(def).kind,
                    Kind::Local | Kind::Parameter | Kind::Static
                )
            })
        {
            return Ok(());
        }
        let typed = &mut self.checker.typed;
        typed
            .contracts
            .promotion_inputs
            .push((output_index(typed.body_facts.len())?, operand));
        Ok(())
    }

    pub(super) fn convert_slice_receiver(
        &mut self,
        source: Site,
        actual: Term,
        receiver: Term,
    ) -> Result<()> {
        let Some(Shape::Reference(mutable, region, referent)) = self.shape(actual).1 else {
            unreachable!();
        };
        let Some(Shape::Reference(want_mutable, want_region, slice)) = self.shape(receiver).1
        else {
            return Err(self.checker.error(source, "incompatible slice receiver"));
        };
        self.relate_referents(
            Reference {
                mutable,
                region,
                referent,
            },
            Reference {
                mutable: want_mutable,
                region: want_region,
                referent: slice,
            },
            source,
        )?;
        Ok(())
    }
}
