pub(super) mod forwarded;

use super::{
    Body, CallOperand, DefId, Function, HashMap, Missing, Reference, Region, RegionCoercion,
    RegionFact, RegionOrigin, Result, Shape, Site, Syntax, Term, TypeId, UNIT, UnaryOp,
    declarations, store,
};
use crate::names::types::FactResult;
use crate::names::types::declarations::traits::Application;
use crate::names::types::declarations::{generics::Argument, path_lifetimes};
use crate::names::types::regions::{
    EarlyParameter, Predicate, Signature,
    substitute::{SignatureOrder, Substitution, is_identity, shift},
};

#[derive(Clone, Copy)]
pub(super) struct SelectedArgument {
    named: Region,
    inferred: Region,
}

#[derive(Clone, Copy)]
pub(super) struct ItemContext {
    source: Site,
    previous: TypeId,
    branch: bool,
}

pub(super) struct ItemCall {
    source: Site,
    arguments: std::ops::Range<usize>,
}

struct EarlyTypeArguments {
    written: Vec<Site>,
    inherited: Option<(DefId, Application)>,
    before_item: bool,
}

pub(super) fn item_region_slots<'a, T: Copy>(
    count: usize,
    (inline, overflow): (&'a mut [T; 4], &'a mut Vec<T>),
    initial: T,
) -> &'a mut [T] {
    inline.get_mut(..count).unwrap_or_else(|| {
        overflow.resize(count, initial);
        &mut overflow[..]
    })
}

#[derive(Default)]
pub(super) struct CallableLocal {
    captures: HashMap<Region, Region>,
    inputs: Vec<TypeId>,
}

impl Body<'_, '_> {
    pub(super) fn region_item_with_captures(
        &mut self,
        site: Site,
        original: Term,
        captures: &[Region],
        retain_lifetimes: bool,
        mut prepared: Option<&mut Option<Vec<Argument>>>,
    ) -> Result<Term> {
        let (term, shape) = self.shape(original);
        if let Some(Shape::Aggregate(..)) = shape
            && let Some(&def) = self.checker.references.get(&site)
            && matches!(
                self.checker.graph.def(def).kind,
                crate::names::Kind::Variant | crate::names::Kind::Constructor
            )
        {
            return self.nominal_application(
                site,
                term.resolved_type()?,
                self.regions.root,
                super::generics::NominalValue::Unit,
            );
        }
        let Some(Shape::Item(def, signature, ..)) = shape else {
            return Ok(self.projection_value(original, term));
        };
        // A path to a local contains an already selected item instance.
        let Some(&path_def) = self.checker.references.get(&site) else {
            return Ok(term);
        };
        if path_def != def {
            return Ok(self.projection_value(original, term));
        }
        let signature = signature.resolved_type()?;
        let constructor = self
            .checker
            .typed
            .aggregates
            .constructors
            .contains_key(&def);
        let variant = self.checker.graph.def(def).kind == crate::names::Kind::Variant;
        let method = self.checker.inherent.methods.get(&def).copied();
        let trait_method = self.checker.typed.traits.method_traits.contains_key(&def);
        let generic = self.checker.parameterized(self.generic_owner(def))
            || method.is_some_and(|def| self.checker.parameterized(def))
            || trait_method;
        let (explicit, equation_arguments) = self.region_item_arguments(
            (site, def, signature),
            variant,
            (method.is_some() || trait_method, generic),
            prepared.is_some(),
        )?;
        let Shape::Function {
            binders,
            parameters,
            ..
        } = self.checker.typed.types.get(signature)
        else {
            unreachable!()
        };
        let contract = self.checker.typed.contracts.signatures.get(&def);
        let early = contract.map_or(&[][..], |signature| signature.early.as_slice());
        let sites = explicit.unwrap_or_default();
        self.validate_item_lifetime_arguments(
            site,
            constructor,
            binders,
            sites.len(),
            captures.len(),
            early.len(),
        )?;
        if early.is_empty() {
            if !generic {
                self.queue_item_traits(site, def);
            }
            return Ok(term);
        }
        let lifetime_contract =
            !constructor && !generic && self.retains_outlives_identity(def, contract);
        let lifetime_bound = self.checker.inspect_traits && lifetime_contract;
        let mut inline_early = [EarlyParameter::default(); 4];
        let mut wide_early = Vec::new();
        let copied = item_region_slots(
            early.len(),
            (&mut inline_early, &mut wide_early),
            EarlyParameter::default(),
        );
        copied.copy_from_slice(early);
        let early = &*copied;
        let equation_arguments = self.prepare_early_item_arguments(
            site,
            def,
            prepared.as_deref_mut(),
            equation_arguments,
        )?;
        if early.len() < binders as usize && !sites.is_empty() {
            self.record_mixed_item_result(site, signature, early);
        }
        let mut inline_arguments = [None; 4];
        let mut wide_arguments = Vec::new();
        let arguments = item_region_slots(
            binders as usize,
            (&mut inline_arguments, &mut wide_arguments),
            None,
        );
        let mut selected_arguments = if sites.is_empty() {
            Vec::new()
        } else {
            vec![None; early.len()]
        };
        let contextual = constructor && !generic && self.contextual_constructor(site, def)?;
        let retain_identity = retain_lifetimes
            || contextual
            || lifetime_contract
            || (self.retain_dependencies || self.checker.listing.semantics)
                && generic
                && (!constructor || !sites.is_empty());
        let identity_len = if retain_identity { early.len() } else { 0 };
        let mut inline_identity = [Region::Erased; 4];
        let mut wide_identity = Vec::new();
        let identity = item_region_slots(
            identity_len,
            (&mut inline_identity, &mut wide_identity),
            Region::Erased,
        );
        let mut has_static_argument = false;
        let mut shared = HashMap::default();
        let direct = self.direct_callee == Some(site);
        let projected_signature =
            self.checker.listing.semantics && self.checker.has_projected_signature(def);
        let named_predicate = self.checker.listing.semantics
            && (direct || projected_signature)
            && !trait_method
            && !sites.is_empty()
            && self.checker.owner_predicates(def).iter().any(|&(_, predicate)| {
                matches!(predicate, Predicate::Trait(goal) if goal.lifetimes != store::List::EMPTY)
            });
        if named_predicate {
            self.open_written_callable_lifetimes(&sites);
        }
        let has_inputs = !self.checker.typed.types.lists.get(parameters).is_empty();
        for (position, parameter) in early.iter().copied().enumerate() {
            let region = if let Some(&region) = captures.get(position) {
                region
            } else {
                match sites.get(position - captures.len()) {
                    Some(&name) => {
                        let named = self.written_lifetime(site, name)?;
                        // Predicate-only arguments do not flow through a value
                        // coercion. The inspection proof can refer to the
                        // caller's existing alias directly.
                        let predicate_only = self.checker.listing.semantics
                            && generic
                            && !parameter.input
                            && !parameter.output;
                        let alias = self.scratch.trait_work.universal_alias(named);
                        let shared_capture = alias != named
                            && (named_predicate || trait_method && captures.contains(&alias));
                        let named = if predicate_only || shared_capture {
                            alias
                        } else {
                            named
                        };
                        let rigid = predicate_only
                            || shared_capture
                            || named_predicate
                                && self.checker.inspect_traits
                                && named == Region::Static
                                && projected_signature
                            || direct
                                && !trait_method
                                && method.is_none()
                                && named == Region::Static
                                && self.checker.inspect_generics
                                && self.checker.early_projected_signature(def)
                                && self.has_quantified_signature_projections(def)
                            // An explicit static argument on a generic
                            // item must satisfy its bounds even if the
                            // item is never called.
                            || (direct || generic && self.checker.for_lowir)
                                && !has_inputs
                                && named == Region::Static;
                        let inferred = if rigid {
                            named
                        } else if let Some(&region) = shared.get(&named) {
                            region
                        } else {
                            let region = self.region_var(site, RegionOrigin::Inference);
                            let prior = self
                                .item_context
                                .filter(|ctx| ctx.source == site)
                                .and_then(|ctx| {
                                    self.context_argument(ctx, def, position, named)
                                        .map(|arg| (ctx, arg))
                                });
                            self.select_explicit_argument(
                                site, parameter, has_inputs, named, region, prior,
                            );
                            shared.insert(named, region);
                            region
                        };
                        has_static_argument |= named == Region::Static;
                        selected_arguments[position] = Some(SelectedArgument { named, inferred });
                        inferred
                    }
                    None => self.region_var(
                        site,
                        if self.scratch.closure_body
                            && self.checker.for_lowir
                            && (!constructor || direct)
                            && parameter.output
                            && !parameter.input
                        {
                            RegionOrigin::ResultArgument
                        } else if self.checker.listing.semantics
                            && (generic || contextual || lifetime_bound)
                        {
                            RegionOrigin::ItemArgument
                        } else {
                            RegionOrigin::Inference
                        },
                    ),
                }
            };
            arguments[parameter.index as usize] = Some(region);
            if retain_identity {
                identity[position] = selected_arguments
                    .get(position)
                    .copied()
                    .flatten()
                    .map_or(region, |selection| selection.named);
            }
        }
        self.publish_region_item(
            (site, def, signature),
            (arguments, identity),
            (contextual, lifetime_bound),
            prepared.zip(equation_arguments),
            (generic, constructor),
            (selected_arguments, has_static_argument),
        )
    }

    fn publish_region_item(
        &mut self,
        (site, def, signature): (Site, DefId, TypeId),
        (arguments, identity): (&[Option<Region>], &[Region]),
        (contextual, lifetime_bound): (bool, bool),
        prepared: Option<(&mut Option<Vec<Argument>>, EarlyTypeArguments)>,
        (generic, constructor): (bool, bool),
        (selected_arguments, has_static_argument): (Vec<Option<SelectedArgument>>, bool),
    ) -> Result<Term> {
        let mut inline_substitution = [Region::Erased; 4];
        let mut wide_substitution = Vec::new();
        let substitution = item_region_slots(
            arguments.len(),
            (&mut inline_substitution, &mut wide_substitution),
            Region::Erased,
        );
        let late = Self::fill_item_region_substitution(arguments, substitution);
        let env = Substitution {
            arguments: substitution,
            captures: &[],
            remove_binder: false,
        };
        let specialized = self.specialize_item_signature(
            (site, def, signature),
            late,
            &env,
            (contextual, lifetime_bound),
            prepared,
        )?;
        let types = &mut self.checker.typed.types;
        let identity = types.region_lists.intern(identity);
        let item = self.scratch.terms.structure(
            types,
            Shape::Item(def, specialized, store::List::EMPTY, identity),
            &[],
        );
        self.require_item_predicates(site, def, (generic, lifetime_bound), arguments)?;
        if constructor {
            let specialized = specialized.resolved_type()?;
            if generic {
                self.scratch
                    .generic_predicates
                    .entry((site, def))
                    .or_default()
                    .push(Predicate::WellFormed(specialized));
            } else {
                self.require_predicate(self.regions.root, Predicate::WellFormed(specialized));
            }
        }
        if let Some(item) = item.concrete() {
            self.retain_item_region_markers(item, selected_arguments, has_static_argument);
        } else {
            let early = self.checker.typed.types.region_lists.intern(substitution);
            self.defer_folded_item(
                site,
                (item, signature, early, late),
                selected_arguments,
                has_static_argument,
            );
        }
        Ok(item)
    }

    fn validate_item_lifetime_arguments(
        &self,
        site: Site,
        constructor: bool,
        binders: u32,
        written: usize,
        captures: usize,
        early: usize,
    ) -> Result<()> {
        if written != 0 {
            if constructor && written != early {
                return Err(self
                    .checker
                    .error(site, "incorrect number of lifetime arguments"));
            }
            if binders == 0 {
                return Err(self
                    .checker
                    .error(site, "function does not accept lifetime arguments"));
            }
            if written + captures != early {
                return Err(self.checker.error(
                    site,
                    "explicit lifetime arguments must match early-bound parameters",
                ));
            }
        }
        Ok(())
    }

    fn fill_item_region_substitution(
        arguments: &[Option<Region>],
        substitution: &mut [Region],
    ) -> u32 {
        let mut late = 0;
        for (slot, &argument) in substitution.iter_mut().zip(arguments) {
            *slot = if let Some(region) = argument {
                shift(region, 1)
            } else {
                let index = late;
                late += 1;
                Region::Bound { depth: 0, index }
            };
        }
        late
    }

    fn retains_outlives_identity(&self, def: DefId, contract: Option<&Signature>) -> bool {
        (self.checker.inspect_traits
            || self.checker.for_lowir
                && self
                    .checker
                    .typed
                    .opaque_returns
                    .as_ref()
                    .is_some_and(|returns| returns.contains_owner(def)))
            && contract.is_some_and(|signature| {
                signature
                    .predicates
                    .iter()
                    .any(|&(_, predicate)| matches!(predicate, Predicate::Region(..)))
            })
    }

    pub(super) fn retain_item_region_markers(
        &mut self,
        item: TypeId,
        selected_arguments: Vec<Option<SelectedArgument>>,
        has_static_argument: bool,
    ) {
        if selected_arguments.iter().any(Option::is_some) {
            self.scratch
                .specialized_arguments
                .insert(item, selected_arguments);
        }
        if has_static_argument {
            self.checker
                .typed
                .contracts
                .static_item_arguments
                .insert((self.regions.root, item));
        }
    }

    fn region_item_arguments(
        &mut self,
        (site, def, signature): (Site, DefId, TypeId),
        variant: bool,
        (method, generic): (bool, bool),
        prepare: bool,
    ) -> Result<(Option<Vec<Site>>, Option<EarlyTypeArguments>)> {
        if method {
            Ok((
                self.method_arguments(site)?.map(|(lifetimes, _)| lifetimes),
                None,
            ))
        } else if generic {
            let (lifetimes, arguments) =
                declarations::generics::split_path_arguments(self.checker, site, variant)?;
            let mut early = None;
            if self.checker.inspect_traits && prepare {
                let inherited = (!lifetimes.is_empty() && self.direct_callee == Some(site))
                    .then(|| self.checker.inherited_callable_result(def, signature))
                    .flatten();
                let bound_equations = !self.checker.bound_signature_equations(def).is_empty();
                let captures = self.checker.quantified_signature_captures(def).is_some();
                let outlives = self.checker.inspect_generics
                    && self.direct_callee == Some(site)
                    && !lifetimes.is_empty()
                    && arguments.iter().any(|&argument| {
                        matches!(self.checker.syntax(argument), Syntax::Qualified(..))
                    })
                    && self
                        .checker
                        .owner_predicates(def)
                        .iter()
                        .any(|&(_, predicate)| {
                            matches!(
                                predicate,
                                Predicate::Type(_, Region::Bound { depth: 0, .. })
                            )
                        });
                let before_item = inherited.is_none() && !bound_equations && (captures || outlives);
                if inherited.is_some() || bound_equations || before_item {
                    early = Some(EarlyTypeArguments {
                        written: arguments,
                        inherited,
                        before_item,
                    });
                }
            }
            Ok((Some(lifetimes), early))
        } else {
            Ok((path_lifetimes(self.checker, site, variant)?, None))
        }
    }

    fn prepare_early_item_arguments(
        &mut self,
        site: Site,
        def: DefId,
        prepared: Option<&mut Option<Vec<Argument>>>,
        mut plan: Option<EarlyTypeArguments>,
    ) -> Result<Option<EarlyTypeArguments>> {
        if let Some(output) = prepared
            && plan.as_ref().is_some_and(|plan| plan.before_item)
        {
            // Written projections live in the caller's environment. Form
            // them before substituting the item's early lifetime slots.
            let arguments = plan.take().ok_or(Missing("region argument plan"))?;
            *output =
                Some(self.value_arguments(site, self.generic_owner(def), &arguments.written)?);
        }
        Ok(plan)
    }

    fn specialize_item_signature(
        &mut self,
        (site, def, signature): (Site, DefId, TypeId),
        late: u32,
        environment: &Substitution<'_>,
        (contextual, lifetime_bound): (bool, bool),
        prepared: Option<(&mut Option<Vec<Argument>>, EarlyTypeArguments)>,
    ) -> Result<Term> {
        if self.checker.inspect_traits {
            self.checker.retain_callable_result_inputs(
                def,
                signature,
                environment,
                &mut self.scratch.substitutions,
            )?;
            let types = &self.checker.typed.types;
            let defer = self.direct_callee == Some(site)
                && types.has_regions(signature)
                && self
                    .checker
                    .bound_signature_equations(def)
                    .iter()
                    .any(|&(_, result)| types.has_regions(result));
            if (late == 0 || defer)
                && let Some((prepared, early)) = prepared
            {
                let mut arguments =
                    self.value_arguments(site, self.generic_owner(def), &early.written)?;
                self.retain_bound_equation_arguments(site, def, environment, &arguments, false)?;
                if late == 0
                    && let Some(result) = early.inherited
                {
                    self.open_projected_type_captures(site, &mut arguments);
                    self.scratch.local_projections.prepare_inherited_receiver(
                        self.checker,
                        &mut self.scratch.terms,
                        &mut self.regions,
                        site,
                        (def, result),
                        (environment.arguments, &arguments),
                    )?;
                }
                *prepared = Some(arguments);
                if defer {
                    return self.apply_folded_item_signature(
                        site,
                        def,
                        (signature, late),
                        environment.arguments,
                        &[],
                    );
                }
            }
        }
        let order = if contextual {
            SignatureOrder::Result
        } else if lifetime_bound
            || self.checker.inspect_generics
                && environment.arguments.len() > 1
                && self.direct_callee == Some(site)
                && self.has_trait_opaque_result(def)
                && matches!(
                    self.checker.syntax(site),
                    Syntax::Path(..) | Syntax::Qualified(_, Some(_), _)
                )
        {
            // Early lifetime contracts publish input types in worklist order.
            // Keep the source operand order in the signature itself.
            SignatureOrder::ReverseInputs
        } else {
            SignatureOrder::Inputs
        };
        let types = &mut self.checker.typed.types;
        Ok(self
            .scratch
            .substitutions
            .signature_shape(types, types.get(signature), late, environment, order)
            .into())
    }

    fn contextual_constructor(&mut self, site: Site, def: DefId) -> Result<bool> {
        // A known nominal result constrains the constructor just as the
        // context of an inferred trait input does. Retain its lifetime slots.
        if !self.checker.listing.semantics || self.direct_callee != Some(site) {
            return Ok(false);
        }
        let has_opaque_result = self.open_owned_opaque_constructor(site, def)?;
        Ok(has_opaque_result
            || matches!(self.call_operand, Some(CallOperand::ContextualInput(call)) if
                matches!(self.checker.syntax(call), Syntax::Call(..)))
            || self.inspects_opaque_result_context(self.constructor_hint.map(|(_, hint)| hint))
            || self.checker.inspect_traits
                && self.constructor_hint.is_some_and(|(_, hint)| {
                    matches!(self.shape(hint).1, Some(Shape::Aggregate(owner, ..))
                            if owner == self.generic_owner(def))
                }))
    }

    fn require_item_predicates(
        &mut self,
        site: Site,
        def: DefId,
        (generic, lifetime_bound): (bool, bool),
        arguments: &[Option<Region>],
    ) -> Result<()> {
        let count = self.checker.typed.contracts.signatures[&def]
            .predicates
            .len();
        let inherited = if generic
            && self.checker.inspect_traits
            && self.checker.has_projected_signature(def)
        {
            self.checker
                .typed
                .traits
                .elaborated
                .get(&def)
                .map_or(0, Vec::len)
        } else {
            0
        };
        let mut inline = [Region::Static; 4];
        let mut wide = Vec::new();
        let supers = self
            .checker
            .typed
            .traits
            .inherited_callable_quantifiers(def)
            .len();
        let uses = if count == 0 && inherited == 0 && supers == 0 {
            0
        } else {
            arguments.len()
        };
        let supplied = item_region_slots(uses, (&mut inline, &mut wide), Region::Static);
        for (slot, &argument) in supplied.iter_mut().zip(arguments) {
            *slot = argument.unwrap_or(Region::Static);
        }
        let supplied = &*supplied;
        let env = Substitution {
            arguments: supplied,
            captures: &[],
            remove_binder: true,
        };
        let receiver_regions = self
            .scratch
            .callback_receiver_regions
            .as_deref()
            .filter(|_| {
                count != 0 && !supplied.is_empty() && self.checker.graph.has_source_sysroot()
            });
        let has_receiver_regions = receiver_regions.is_some();
        let source_call_output = receiver_regions.and_then(|_| {
            self.checker
                .graph
                .role(crate::names::source_bindings::Role::FnOnceOutput)
        });
        let mut inline_captures = [Region::Static; 4];
        let mut wide_captures = Vec::new();
        let callable_captures = if let Some(regions) = receiver_regions {
            // Invariant receiver matching already equated these fresh
            // impl slots to the caller's rigid slots. Quantified output
            // lookup keys on that identity.
            let captures = item_region_slots(
                supplied.len(),
                (&mut inline_captures, &mut wide_captures),
                Region::Static,
            );
            for (slot, &region) in captures.iter_mut().zip(supplied.iter()) {
                *slot = match region {
                    Region::Pending(slot) => {
                        regions
                            .get(&slot)
                            .copied()
                            .flatten()
                            .map_or(region, |index| Region::Bound {
                                depth: 0,
                                index: index.get() - 1,
                            })
                    }
                    _ => region,
                };
            }
            &*captures
        } else {
            supplied
        };
        self.scratch.substitutions.reset();
        for index in 0..count {
            let (_, predicate) = self.checker.typed.contracts.signatures[&def].predicates[index];
            let subst = |r| -> Result<Region> {
                let Region::Bound { depth: 0, index } = r else {
                    return Ok(r);
                };
                arguments
                    .get(index as usize)
                    .copied()
                    .flatten()
                    .ok_or_else(|| Missing("bound item lifetime").into())
            };
            let instantiated = match predicate {
                Predicate::Region(a, b) => Predicate::Region(subst(a)?, subst(b)?),
                Predicate::WellFormed(_) => unreachable!(),
                Predicate::Capability(ty, capability, cause) => Predicate::Capability(
                    self.scratch
                        .substitutions
                        .apply(&mut self.checker.typed.types, ty, 0, &env),
                    capability,
                    cause,
                ),
                Predicate::Type(ty, b) => Predicate::Type(
                    self.scratch
                        .substitutions
                        .apply(&mut self.checker.typed.types, ty, 0, &env),
                    subst(b)?,
                ),
                Predicate::Trait(goal) => {
                    Predicate::Trait(self.specialize_trait_regions(goal, &env))
                }
                Predicate::ForAll(id) => {
                    let mut clause = self.checker.typed.quantified(id);
                    let captures = if has_receiver_regions
                        && match clause.predicate {
                            Predicate::Trait(goal) => {
                                self.checker.graph.source_call_trait(goal.definition)
                            }
                            Predicate::ProjectionEq(left, _) => {
                                matches!(self.checker.typed.types.get(left),
                                Shape::Projection(member, ..) if Some(member) == source_call_output)
                            }
                            _ => false,
                        } {
                        callable_captures
                    } else {
                        supplied
                    };
                    clause.substitute_outer(
                        &mut self.checker.typed.types,
                        &mut self.scratch.substitutions,
                        captures,
                    );
                    self.checker.typed.intern_quantified(clause)
                }
                Predicate::ProjectionEq(left, right) => {
                    let rewrite = &mut self.scratch.substitutions;
                    let types = &mut self.checker.typed.types;
                    Predicate::ProjectionEq(
                        rewrite.apply(types, left, 0, &env),
                        rewrite.apply(types, right, 0, &env),
                    )
                }
            };
            if generic
                && matches!(
                    instantiated,
                    Predicate::Type(..)
                        | Predicate::Capability(..)
                        | Predicate::Trait(_)
                        | Predicate::ForAll(_)
                        | Predicate::ProjectionEq(..)
                )
            {
                // Type and const inference can still change the subject.
                self.scratch
                    .generic_predicates
                    .entry((site, def))
                    .or_default()
                    .push(instantiated);
            } else if let Predicate::Trait(goal) = instantiated {
                self.queue_trait(site, goal);
            } else if let Predicate::ForAll(id) = instantiated {
                self.queue_quantified(site, id);
            } else if let Predicate::ProjectionEq(left, right) = instantiated {
                self.queue_projection_equality(site, left, right);
            } else {
                let source = if lifetime_bound || self.checker.has_conditional_receiver(def) {
                    site
                } else {
                    self.regions.root
                };
                if let Predicate::Capability(ty, capability, cause) = instantiated {
                    // Lifetime-only calls have no later type inference pass.
                    self.require_capability(source, ty, capability, cause)?;
                } else {
                    self.require_predicate(source, instantiated);
                }
            }
        }
        for index in 0..inherited {
            let (_, predicate) = self.checker.typed.traits.elaborated[&def][index];
            if let Predicate::Trait(goal) = predicate {
                // Projection inspection needs the inherited parent under the
                // same early lifetime substitution as the written premises.
                let goal = self.specialize_trait_regions(goal, &env);
                self.scratch
                    .generic_predicates
                    .entry((site, def))
                    .or_default()
                    .push(Predicate::Trait(goal));
            }
        }
        if generic && supers != 0 {
            self.specialize_inherited_callable_quantifiers(site, def, supplied)?;
        }
        Ok(())
    }

    fn record_mixed_item_result(
        &mut self,
        site: Site,
        signature: TypeId,
        early: &[EarlyParameter],
    ) {
        let Shape::Function { result, .. } = self.checker.typed.types.get(signature) else {
            unreachable!()
        };
        let Shape::Reference(_, Region::Bound { depth: 0, index }, _) =
            self.checker.typed.types.get(result)
        else {
            return;
        };
        if early.iter().any(|param| param.index == index) {
            return;
        }
        // Keep the enclosing result environment independent from the
        // signature's late-bound result while choosing early item arguments.
        let Some(enclosing) = self
            .return_type
            .and_then(|ty| Reference::from_shape(self.shape(ty).1))
        else {
            return;
        };
        if self.scratch.mixed_item_results.insert(signature) {
            let region = self.region_var(site, RegionOrigin::Inference);
            self.explicit_region(site, region, enclosing.region, true);
        }
    }

    fn select_explicit_argument(
        &mut self,
        site: Site,
        parameter: EarlyParameter,
        has_inputs: bool,
        named: Region,
        inferred: Region,
        prior: Option<(ItemContext, SelectedArgument)>,
    ) {
        if let Some((context, previous)) = prior {
            if context.branch && parameter.input && parameter.output {
                // Invariant uses share the branch environment through the
                // item join, which relates the two specialized arguments.
                return;
            }
            if !context.branch && has_inputs && parameter.output && !parameter.input {
                // A covariant result can use its assignment target as the
                // upper bound. Its required lower bound comes from use.
                self.require_predicate(
                    self.regions.root,
                    Predicate::Region(previous.inferred, inferred),
                );
                return;
            }
        }
        self.explicit_region(
            self.regions.root,
            inferred,
            named,
            has_inputs && self.cast_operand != Some(site),
        );
    }

    pub(super) fn begin_item_context(
        &mut self,
        site: Site,
        expected: Term,
        branch: bool,
    ) -> Option<ItemContext> {
        let previous = self.item_context;
        if self.checker.flow.regions
            && let Some(ty) = self.scratch.terms.root(expected).concrete()
            && matches!(self.checker.typed.types.get(ty), Shape::Item(..))
        {
            self.item_context = Some(ItemContext {
                source: self.reborrow_source(site),
                previous: ty,
                branch,
            });
        }
        previous
    }

    fn context_argument(
        &self,
        context: ItemContext,
        def: DefId,
        position: usize,
        named: Region,
    ) -> Option<SelectedArgument> {
        let Shape::Item(previous, ..) = self.checker.typed.types.get(context.previous) else {
            return None;
        };
        if previous != def {
            return None;
        }
        self.scratch
            .specialized_arguments
            .get(&context.previous)?
            .get(position)
            .copied()
            .flatten()
            .filter(|arg| arg.named == named)
    }

    pub(super) fn same_item_branch(&mut self, left: Term, right: Term) -> Option<Term> {
        if !self.checker.flow.regions || left == right {
            return None;
        }
        let (left_type, right_type) = (left.concrete()?, right.concrete()?);
        let types = &self.checker.typed.types;
        let (Shape::Item(l, ..), Shape::Item(r, ..)) =
            (types.get(left_type), types.get(right_type))
        else {
            return None;
        };
        if l != r {
            return None;
        }
        let left_arguments = self.scratch.specialized_arguments.get(&left_type)?;
        let right_arguments = self.scratch.specialized_arguments.get(&right_type)?;
        if left_arguments
            .iter()
            .map(|arg| arg.map(|a| a.named))
            .eq(right_arguments.iter().map(|arg| arg.map(|a| a.named)))
        {
            self.scratch.branch_items.insert(right_type);
            Some(right)
        } else {
            None
        }
    }

    pub(super) fn require_predicate(&mut self, source: Site, predicate: Predicate) {
        if matches!(predicate, Predicate::Region(a, b) if a == b) {
            return;
        }
        if let Predicate::WellFormed(ty) = predicate {
            self.retain_storage_outlives(ty);
        }
        self.checker
            .typed
            .contracts
            .uses
            .push((self.regions.root, source, predicate));
    }

    fn explicit_region(
        &mut self,
        site: Site,
        region: Region,
        explicit: Region,
        static_exact: bool,
    ) {
        self.require_predicate(site, Predicate::Region(explicit, region));
        if explicit != Region::Static || static_exact {
            self.require_predicate(site, Predicate::Region(region, explicit));
        }
    }

    pub(super) fn region_nominal(
        &mut self,
        site: Site,
        ty: TypeId,
        formation: Site,
        elided: (Site, RegionOrigin),
    ) -> Result<TypeId> {
        let Shape::Aggregate(def, index, arguments, generic) = self.checker.typed.types.get(ty)
        else {
            return Ok(ty);
        };
        let variant = self.checker.typed.aggregates.nominals[index as usize].is_enum;
        let explicit = if generic == store::List::EMPTY {
            path_lifetimes(self.checker, site, variant)?.unwrap_or_default()
        } else {
            declarations::generics::split_path_arguments(self.checker, site, variant)?.0
        };
        let regions = self.open_nominal_regions(site, arguments, &explicit, elided)?;
        if regions == store::List::EMPTY {
            return Ok(ty);
        }
        let ty = self
            .checker
            .typed
            .types
            .intern(Shape::Aggregate(def, index, regions, generic));
        if generic == store::List::EMPTY {
            self.require_predicate(formation, Predicate::WellFormed(ty));
        }
        Ok(ty)
    }

    pub(super) fn fresh_operand_regions(&mut self, site: Site, ty: TypeId) -> Result<TypeId> {
        self.fresh_operand_regions_under(site, ty, 0)
    }

    pub(super) fn fresh_operand_regions_under(
        &mut self,
        site: Site,
        ty: TypeId,
        depth: u32,
    ) -> Result<TypeId> {
        self.fresh_regions_at(site, ty, depth, RegionOrigin::Inference)
    }

    fn fresh_regions_at(
        &mut self,
        site: Site,
        ty: TypeId,
        depth: u32,
        origin: RegionOrigin,
    ) -> Result<TypeId> {
        let typed = &mut self.checker.typed;
        let allocator = std::cell::RefCell::new((&mut self.regions, &mut typed.regions));
        self.scratch
            .substitutions
            .rewrite_occurrences(&mut typed.types, ty, depth, &|region, nesting| {
                if matches!(region, Region::Bound { depth, .. } if depth < nesting)
                    || region == Region::Erased
                {
                    return region;
                }
                let (unit, facts) = &mut *allocator.borrow_mut();
                unit.fresh(facts, site, origin)
            })
            .ok_or_else(|| {
                self.checker
                    .error(site, "region contract work budget exhausted")
            })
    }

    pub(super) fn fresh_open_tuple(
        &mut self,
        source: Site,
        root: Term,
        fields: store::List,
    ) -> Result<Option<Term>> {
        let count = self
            .scratch
            .terms
            .list_len(&self.checker.typed.types, root, fields);
        let mut inputs = Vec::new();
        for index in 0..count {
            let terms = &self.scratch.terms;
            let types = &self.checker.typed.types;
            let field = terms.list_child(types, root, fields, index);
            if let Some(ty) = terms.find_root(field).concrete()
                && types.has_regions(ty)
            {
                if inputs.is_empty() {
                    inputs.reserve(count);
                    inputs.extend((0..index).map(|i| terms.list_child(types, root, fields, i)));
                }
                inputs.push(self.fresh_operand_regions(source, ty)?.into());
            } else if !inputs.is_empty() {
                inputs.push(field);
            }
        }
        Ok((!inputs.is_empty()).then(|| {
            self.scratch
                .terms
                .defer_structure(Shape::Tuple(store::List::EMPTY), &inputs)
        }))
    }

    pub(super) fn fresh_open_aggregate(
        &mut self,
        source: Site,
        root: Term,
        origin: RegionOrigin,
    ) -> Result<Option<Term>> {
        let mut scratch = Vec::new();
        self.fresh_open_aggregate_with(source, root, origin, &mut scratch)
    }

    fn fresh_open_aggregate_with(
        &mut self,
        source: Site,
        root: Term,
        origin: RegionOrigin,
        scratch: &mut Vec<Argument>,
    ) -> Result<Option<Term>> {
        let root = self.scratch.terms.find_root(root);
        if root.concrete().is_some() {
            return Ok(None);
        }
        let Some(Shape::Aggregate(def, nominal, regions, arguments)) =
            self.scratch.terms.shape(&self.checker.typed.types, root)
        else {
            return Ok(None);
        };
        let region_count = self.checker.typed.types.region_lists.get(regions).len();
        let mut changed = region_count != 0
            && self
                .checker
                .typed
                .types
                .region_lists
                .get(regions)
                .iter()
                .any(|&region| region != Region::Erased);
        let fresh_regions = if changed {
            let mut inline = [Region::Erased; 4];
            let mut wide = Vec::new();
            let slots = item_region_slots(region_count, (&mut inline, &mut wide), Region::Erased);
            for (index, slot) in slots.iter_mut().enumerate() {
                if self.checker.typed.types.region_lists.get(regions)[index] != Region::Erased {
                    *slot = self.region_var(source, origin);
                }
            }
            self.checker.typed.types.region_lists.intern(slots)
        } else {
            regions
        };
        let count = self
            .scratch
            .terms
            .item_arguments(&self.checker.typed.types, root, arguments)
            .len();
        let base = scratch.len();
        let mut args_changed = false;
        let result = (|| {
            for index in 0..count {
                let arg =
                    self.scratch
                        .terms
                        .item_arguments(&self.checker.typed.types, root, arguments)[index];
                let replacement = match arg {
                    Argument::Type(term) => {
                        let term = self.scratch.terms.find_root(term);
                        if let Some(ty) = term.concrete()
                            && self.checker.typed.types.has_regions(ty)
                        {
                            Some(Argument::Type(
                                self.fresh_regions_at(source, ty, 0, origin)?.into(),
                            ))
                        } else {
                            self.fresh_open_aggregate_with(source, term, origin, scratch)?
                                .map(Argument::Type)
                        }
                    }
                    Argument::Const(_) => None,
                };
                if let Some(next) = replacement {
                    if !args_changed {
                        args_changed = true;
                        scratch.reserve(count);
                        for prev in 0..index {
                            let prev_arg = self.scratch.terms.item_arguments(
                                &self.checker.typed.types,
                                root,
                                arguments,
                            )[prev];
                            scratch.push(match prev_arg {
                                Argument::Type(term) => {
                                    Argument::Type(self.scratch.terms.find_root(term))
                                }
                                Argument::Const(value) => Argument::Const(value),
                            });
                        }
                    }
                    scratch.push(next);
                } else if args_changed {
                    scratch.push(match arg {
                        Argument::Type(term) => Argument::Type(self.scratch.terms.find_root(term)),
                        Argument::Const(value) => Argument::Const(value),
                    });
                }
            }
            changed |= args_changed;
            if !changed {
                return Ok(None);
            }
            if !args_changed {
                scratch.reserve(count);
                for index in 0..count {
                    let arg = self.scratch.terms.item_arguments(
                        &self.checker.typed.types,
                        root,
                        arguments,
                    )[index];
                    scratch.push(match arg {
                        Argument::Type(term) => Argument::Type(self.scratch.terms.find_root(term)),
                        Argument::Const(value) => Argument::Const(value),
                    });
                }
            }
            Ok(Some(self.scratch.terms.nominal(
                &mut self.checker.typed.types,
                def,
                nominal,
                fresh_regions,
                &scratch[base..],
            )))
        })();
        scratch.truncate(base);
        result
    }

    pub(super) fn open_nominal_regions(
        &mut self,
        path: Site,
        lifetimes: store::List,
        explicit: &[Site],
        (source, origin): (Site, RegionOrigin),
    ) -> Result<store::List> {
        let count = self.checker.typed.types.region_lists.get(lifetimes).len();
        if !explicit.is_empty() && explicit.len() != count {
            return Err(self
                .checker
                .error(path, "incorrect number of lifetime arguments"));
        }
        if count == 0 {
            return Ok(store::List::EMPTY);
        }
        let mut inline = [Region::Erased; 4];
        let mut wide = Vec::new();
        let regions = item_region_slots(count, (&mut inline, &mut wide), Region::Erased);
        for (position, slot) in regions.iter_mut().enumerate() {
            *slot = if let Some(&name) = explicit.get(position) {
                self.written_lifetime(path, name)?
            } else {
                self.region_var(source, origin)
            };
        }
        Ok(self.checker.typed.types.region_lists.intern(regions))
    }

    pub(super) fn region_field(&mut self, owner: TypeId, field: TypeId) -> TypeId {
        use crate::names::types::store::List;
        let types = &mut self.checker.typed.types;
        let Shape::Aggregate(_, _, arguments, _) = types.get(owner) else {
            return field;
        };
        if arguments == List::EMPTY || !types.has_regions(field) {
            return field;
        }
        let arguments = types.region_lists.get(arguments);
        if let Shape::Reference(mutable, region @ Region::Bound { depth: 0, index }, referent) =
            types.get(field)
            && !types.has_regions(referent)
        {
            let applied = arguments[index as usize];
            return if applied == region {
                field
            } else {
                types.intern(Shape::Reference(mutable, applied, referent))
            };
        }
        if is_identity(arguments) {
            return field;
        }
        let arguments = arguments.to_vec();
        let env = Substitution {
            arguments: &arguments,
            captures: &[],
            remove_binder: true,
        };
        self.scratch.substitutions.reset();
        self.scratch.substitutions.apply(types, field, 0, &env)
    }

    pub(super) fn local_reference_input(
        &mut self,
        source: Site,
        mutable: bool,
        referent: Term,
        planned_borrow: bool,
    ) -> FactResult<Term> {
        let region = self.region_var(source, RegionOrigin::LocalInput);
        let deferred = self.checker.listing.semantics
            && mutable
            && matches!(
                self.checker.syntax(self.transparent(source)),
                Syntax::Unary(UnaryOp::BorrowMut, _)
            );
        let referent =
            if deferred && let Some(Shape::Reference(true, _, target)) = self.shape(referent).1 {
                // The local's outer exclusive borrow has its own invariant
                // referent type. The source-to-local coercion relates the two
                // inner lifetimes when the place is used.
                let inner = self.region_var(source, RegionOrigin::LocalInput);
                self.scratch
                    .terms
                    .defer_structure(Shape::Reference(true, inner, target), &[])
            } else if !mutable
                && self.checker.flow.regions
                && let Some(Shape::Slice(element)) = self.shape(referent).1
                && let Some(Shape::Reference(false, _, target)) = self.shape(element).1
            {
                // A shared slice can shorten the borrows in its elements
                // before the local is passed through an exclusive borrow.
                let inner = self.region_var(source, RegionOrigin::LocalInput);
                let terms = &mut self.scratch.terms;
                let types = &mut self.checker.typed.types;
                let element = terms.structure(types, Shape::Reference(false, inner, target), &[]);
                terms.structure(types, Shape::Slice(element), &[])
            } else {
                referent
            };
        let shape = Shape::Reference(mutable, region, referent);
        let captured = self.captured_signature_result(source);
        let expected = if planned_borrow
            || deferred
            || self.defers_inline_reference()
            || captured.is_some()
            || self.deferred_pointer_result == Some(self.transparent(source))
        {
            self.scratch.terms.defer_structure(shape, &[])
        } else {
            self.scratch
                .terms
                .structure(&mut self.checker.typed.types, shape, &[])
        };
        if let Some(source) = captured {
            self.scratch
                .local_projections
                .captured_signature_calls
                .as_mut()
                .ok_or(Missing("captured signature calls"))?
                .sites
                .get_mut(&source)
                .ok_or(Missing("captured signature call site"))?
                .local_input = Some(expected);
        }
        Ok(expected)
    }

    pub(super) fn fresh_projected_callable_local(
        &mut self,
        site: Site,
        actual: Term,
    ) -> Option<Term> {
        let signature = self.scratch.terms.root(actual).concrete()?;
        let types = &self.checker.typed.types;
        let Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        } = types.get(signature)
        else {
            return None;
        };
        if binders == 0 || !types.has_regions(signature) {
            return None;
        }
        let callee = self.projected_quantifier_callee(site)?;
        let owner = *self.checker.references.get(&callee)?;
        let written = self.checker.folded_signature(owner)?;
        let Shape::Function {
            result: written, ..
        } = types.get(written)
        else {
            return None;
        };
        if !types.contains_projection(written) {
            return None;
        }
        // The local pointer has its own inference variables on the two
        // sides of the function type. Its coercion relates input captures
        // contravariantly and result captures covariantly to the initializer.
        let mut work = self.scratch.callable_local.take().unwrap_or_default();
        work.inputs.extend_from_slice(types.lists.get(parameters));
        for &input in &work.inputs {
            self.infer_callable_local_regions(site, input, &mut work.captures);
        }
        let changed = !work.captures.is_empty();
        if changed {
            self.scratch.substitutions.reset();
            for input in &mut work.inputs {
                *input = self.scratch.substitutions.rewrite(
                    &mut self.checker.typed.types,
                    *input,
                    0,
                    &|region, _| work.captures.get(&region).copied().unwrap_or(region),
                );
            }
            work.captures.clear();
        }
        self.infer_callable_local_regions(site, result, &mut work.captures);
        let types = &mut self.checker.typed.types;
        let local = (changed || !work.captures.is_empty()).then(|| {
            let result = if work.captures.is_empty() {
                result
            } else {
                self.scratch.substitutions.reset();
                self.scratch
                    .substitutions
                    .rewrite(types, result, 0, &|region, _| {
                        work.captures.get(&region).copied().unwrap_or(region)
                    })
            };
            let parameters = types.lists.intern(&work.inputs);
            types
                .intern(Shape::Function {
                    binders,
                    parameters,
                    result,
                    unsafe_,
                    abi,
                    variadic,
                })
                .into()
        });
        work.captures.clear();
        work.inputs.clear();
        self.scratch.callable_local = Some(work);
        local
    }

    fn infer_callable_local_regions(
        &mut self,
        site: Site,
        ty: TypeId,
        captures: &mut HashMap<Region, Region>,
    ) {
        let typed = &mut self.checker.typed;
        let reference;
        let free = if let Shape::Reference(_, region, referent) = typed.types.get(ty)
            && !typed.types.has_regions(referent)
        {
            reference = [region];
            &reference[..]
        } else {
            &self.scratch.region_types.summary(typed, ty).free
        };
        for &region in free {
            if matches!(region, Region::Pending(_)) {
                captures.entry(region).or_insert_with(|| {
                    self.regions
                        .fresh(&mut typed.regions, site, RegionOrigin::Inference)
                });
            }
        }
    }

    pub(super) fn fresh_opaque_drop_input(
        &mut self,
        site: Site,
        actual: Term,
    ) -> Result<Option<Term>> {
        if !self.checker.inspect_generics
            || self.checker.typed.aggregates.destructors.is_empty()
            || self.checker.typed.opaque_returns.is_none()
        {
            return Ok(None);
        }
        let (actual, Some(Shape::Aggregate(def, index, regions, arguments))) = self.shape(actual)
        else {
            return Ok(None);
        };
        if arguments == store::List::EMPTY
            || !self
                .checker
                .typed
                .aggregates
                .destructors
                .contains_key(&index)
            || self.write_place_definition(site).is_none()
        {
            return Ok(None);
        }
        // A wildcard observes an existing place. Relate its capture view
        // without forming another owned temporary or invoking its destructor.
        let len = self
            .scratch
            .terms
            .item_arguments(&self.checker.typed.types, actual, arguments)
            .len();
        let mut inline = [Argument::Type(UNIT.into()); 4];
        let mut wide = Vec::new();
        let mut changed = false;
        for position in 0..len {
            let argument =
                self.scratch
                    .terms
                    .item_arguments(&self.checker.typed.types, actual, arguments)[position];
            let Some(fresh) = (if let Argument::Type(ty) = argument
                && let (ty, Some(Shape::Opaque(id, flags, lifetimes, args))) = self.shape(ty)
                && lifetimes != store::List::EMPTY
            {
                self.fresh_opaque_local(site, ty, (id, flags, lifetimes, args), true)?
                    .map(Argument::Type)
            } else {
                None
            }) else {
                continue;
            };
            if !changed {
                let original =
                    self.scratch
                        .terms
                        .item_arguments(&self.checker.typed.types, actual, arguments);
                if let Some(captured) = inline.get_mut(..len) {
                    captured.copy_from_slice(original);
                } else {
                    wide.extend_from_slice(original);
                }
                changed = true;
            }
            if wide.is_empty() {
                inline[position] = fresh;
            } else {
                wide[position] = fresh;
            }
        }
        Ok(changed.then(|| {
            let captured = inline.get(..len).unwrap_or(&wide);
            self.scratch
                .terms
                .defer_nominal(def, index, regions, captured)
        }))
    }

    pub(super) fn fresh_nominal_local(&mut self, site: Site, actual: Term) -> Result<Option<Term>> {
        let (actual, shape) = self.shape(actual);
        if let Some(Shape::Opaque(owner, flags, regions, arguments)) = shape {
            return self.fresh_opaque_local(
                site,
                actual,
                (owner, flags, regions, arguments),
                false,
            );
        }
        let Some(Shape::Aggregate(def, index, regions, arguments)) = shape else {
            return Ok(None);
        };
        let len = self.checker.typed.types.region_lists.get(regions).len();
        if len == 0 {
            return Ok(self.fresh_reference_arguments(site, actual, (def, index, arguments), None));
        }
        if (self.scoped_lifetime_record(index, regions, arguments)
            || self.checker.for_lowir
                && arguments == store::List::EMPTY
                && self
                    .checker
                    .typed
                    .types
                    .region_lists
                    .get(regions)
                    .iter()
                    .all(|region| matches!(region, Region::Pending(_))))
            && matches!(
                self.checker.syntax(self.transparent(site)),
                Syntax::Struct(..)
            )
        {
            // A lifetime-only literal forms its own storage type, with
            // the field initializers supplying the lifetime constraints.
            return Ok(None);
        }
        // A generic prvalue already carries its result regions. A new
        // local receiving a place can infer a shorter nominal application.
        let place = self.owned_generic_place(site, shape);
        // A slice cursor owns its position, and its source lifetime is
        // covariant even when the cursor yields mutable references.
        let cursor = self
            .checker
            .graph
            .slice_cursors
            .as_deref()
            .is_some_and(|(headers, _)| {
                headers
                    .iter()
                    .any(|header| def == header.nominal.definition)
            });
        let forwarded = self.has_forwarded_record_destination(site);
        let shorten_static = !place
            && self.checker.typed.aggregates.nominals[index as usize].projected_fields
            && self
                .checker
                .typed
                .types
                .region_lists
                .get(regions)
                .iter()
                .enumerate()
                .any(|(index, &region)| self.shorten_projected_local_region(def, index, region));
        let arguments = if (place || cursor) && actual.concrete().is_none() {
            let Some(ty) = self.finish_known_input(site, actual)? else {
                return Ok(None);
            };
            let Shape::Aggregate(_, _, _, arguments) = self.checker.typed.types.get(ty) else {
                unreachable!();
            };
            arguments
        } else if actual.concrete().is_none()
            || (arguments != store::List::EMPTY
                && !place
                && !cursor
                && !shorten_static
                && !forwarded)
        {
            return Ok(None);
        } else {
            arguments
        };
        let fresh: Vec<_> = (0..len)
            .map(|index| {
                let previous = self.checker.typed.types.region_lists.get(regions)[index];
                if shorten_static && !self.shorten_projected_local_region(def, index, previous) {
                    previous
                } else {
                    self.region_var(site, RegionOrigin::LocalInput)
                }
            })
            .collect();
        let types = &mut self.checker.typed.types;
        let fresh = types.region_lists.intern(&fresh);
        if arguments != store::List::EMPTY {
            // Keep the inferred local behind its initializer's generic uses
            // until the body has finalized their argument types.
            let term =
                self.scratch
                    .terms
                    .defer_nominal(def, index, fresh, types.arguments.get(arguments));
            if forwarded {
                self.retain_forwarded_record_destination(term)?;
            }
            self.scratch.inferred_well_formed.push((site, term));
            return Ok(Some(term));
        }
        let ty = types.intern(Shape::Aggregate(def, index, fresh, arguments));
        self.require_predicate(site, Predicate::WellFormed(ty));
        Ok(Some(ty.into()))
    }

    pub(super) fn fresh_reference_arguments(
        &mut self,
        site: Site,
        actual: Term,
        (def, index, arguments): (DefId, u32, store::List),
        peer: Option<(Term, store::List)>,
    ) -> Option<Term> {
        if !self.checker.for_lowir
            || !self.checker.graph.has_source_sysroot()
                && (peer.is_none() || !self.checker.flow.regions)
            || arguments == store::List::EMPTY
        {
            return None;
        }
        let pinned = self.checker.inspect_legacy_receivers()
            && self
                .checker
                .graph
                .role(crate::names::source_bindings::Role::Pin)
                == Some(def);
        // A fresh local can shorten covariant borrowed elements before its
        // first mutation. Leave invariant positions and nested referents
        // untouched, and prove the initializer against the new storage.
        let count = self
            .scratch
            .terms
            .item_arguments(&self.checker.typed.types, actual, arguments)
            .len();
        let mut inline = [Argument::Type(UNIT.into()); 4];
        let mut wide = Vec::new();
        let mut changed = false;
        for position in 0..count {
            let typed = &self.checker.typed;
            let terms = &self.scratch.terms;
            let originals = terms.item_arguments(&typed.types, actual, arguments);
            let Argument::Type(argument) = originals[position] else {
                continue;
            };
            let Some(Shape::Reference(mutable, lifetime, referent)) =
                terms.shape(&typed.types, terms.find_root(argument))
            else {
                continue;
            };
            if let Some((right, other)) = peer {
                let Argument::Type(other) = *terms
                    .item_arguments(&typed.types, right, other)
                    .get(position)?
                else {
                    continue;
                };
                let Some(Shape::Reference(m, region, inner)) =
                    terms.shape(&typed.types, terms.find_root(other))
                else {
                    continue;
                };
                if m != mutable
                    || lifetime == region
                    || terms.find_root(inner) != terms.find_root(referent)
                {
                    continue;
                }
            } else if lifetime != Region::Static
                && !(pinned && matches!(lifetime, Region::Pending(_)))
            {
                continue;
            }
            if !typed
                .contracts
                .nominals
                .get(&def)?
                .covariant_argument(position)
            {
                continue;
            }
            if !changed {
                if let Some(output) = inline.get_mut(..count) {
                    output.copy_from_slice(originals);
                } else {
                    wide.extend_from_slice(originals);
                }
                changed = true;
            }
            let origin = if pinned {
                RegionOrigin::Inference
            } else {
                RegionOrigin::LocalInput
            };
            let region = self.region_var(site, origin);
            let reference = Shape::Reference(mutable, region, referent);
            let reference = if pinned {
                self.scratch.terms.defer_structure(reference, &[])
            } else {
                self.scratch
                    .terms
                    .structure(&mut self.checker.typed.types, reference, &[])
            };
            inline.get_mut(..count).unwrap_or(&mut wide)[position] = Argument::Type(reference);
        }
        changed.then(|| {
            let local = self.scratch.terms.defer_nominal(
                def,
                index,
                store::List::EMPTY,
                inline.get(..count).unwrap_or(&wide),
            );
            if pinned {
                self.remember_local_storage_view(local, (0, 0));
            }
            local
        })
    }

    pub(super) fn fresh_opaque_capture_regions(
        &mut self,
        site: Site,
        regions: store::List,
    ) -> store::List {
        let count = self.checker.typed.types.region_lists.get(regions).len();
        self.scratch.call_binders.clear();
        for _ in 0..count {
            let region = self.region_var(site, RegionOrigin::Inference);
            self.scratch.call_binders.push(region);
        }
        self.checker
            .typed
            .types
            .region_lists
            .intern(&self.scratch.call_binders)
    }

    pub(super) fn fresh_opaque_local(
        &mut self,
        site: Site,
        actual: Term,
        (owner, flags, regions, arguments): (store::OpaqueId, u8, store::List, store::List),
        defer: bool,
    ) -> Result<Option<Term>> {
        let regions = if regions == store::List::EMPTY {
            regions
        } else {
            self.fresh_opaque_capture_regions(site, regions)
        };
        if self.checker.inspect_generics && arguments != store::List::EMPTY {
            let mut captures = self
                .scratch
                .opaque_capture_uses
                .as_mut()
                .map_or_else(Vec::new, |uses| std::mem::take(&mut uses.arguments));
            self.fresh_opaque_type_captures(site, actual, arguments, &mut captures)?;
            if defer && captures.is_empty() && regions != store::List::EMPTY {
                captures.extend_from_slice(self.scratch.terms.item_arguments(
                    &self.checker.typed.types,
                    actual,
                    arguments,
                ));
            }
            let fresh = (!captures.is_empty()).then(|| {
                if defer {
                    self.scratch
                        .terms
                        .defer_opaque(owner, flags, regions, &captures)
                } else {
                    self.scratch.terms.opaque(
                        &mut self.checker.typed.types,
                        owner,
                        flags,
                        regions,
                        &captures,
                    )
                }
            });
            if captures.capacity() != 0 {
                captures.clear();
                self.scratch
                    .opaque_capture_uses
                    .get_or_insert_with(Box::default)
                    .arguments = captures;
            }
            if fresh.is_some() {
                return Ok(fresh);
            }
        }
        if regions == store::List::EMPTY {
            return Ok(None);
        }
        let types = &mut self.checker.typed.types;
        // The local's coercion proves its new lifetime slots.
        Ok(Some(if actual.concrete().is_some() && !defer {
            types
                .intern(Shape::Opaque(owner, flags, regions, arguments))
                .into()
        } else {
            self.scratch
                .terms
                .defer_structure(Shape::Opaque(owner, flags, regions, arguments), &[])
        }))
    }

    fn fresh_opaque_type_captures(
        &mut self,
        site: Site,
        actual: Term,
        arguments: store::List,
        captures: &mut Vec<Argument>,
    ) -> Result<()> {
        let len = self
            .scratch
            .terms
            .item_arguments(&self.checker.typed.types, actual, arguments)
            .len();
        for index in 0..len {
            let argument =
                self.scratch
                    .terms
                    .item_arguments(&self.checker.typed.types, actual, arguments)[index];
            let replacement = if let Argument::Type(ty) = argument {
                Argument::Type(self.fresh_opaque_capture_type(site, ty)?)
            } else {
                argument
            };
            if captures.is_empty() && argument != replacement {
                captures.reserve_exact(len);
                captures.extend_from_slice(
                    &self.scratch.terms.item_arguments(
                        &self.checker.typed.types,
                        actual,
                        arguments,
                    )[..index],
                );
            }
            if argument != replacement || !captures.is_empty() {
                captures.push(replacement);
            }
        }
        Ok(())
    }

    fn fresh_opaque_capture_type(&mut self, site: Site, original: Term) -> Result<Term> {
        let (term, shape) = self.shape(original);
        if shape.is_none() {
            return Ok(original);
        }
        if let Some(Shape::Reference(
            mutable,
            Region::Bound { .. } | Region::Pending(_),
            referent,
        )) = shape
        {
            let (referent, shape) = self.shape(referent);
            if shape.is_none()
                || referent
                    .concrete()
                    .is_some_and(|ty| !self.checker.typed.types.has_regions(ty))
            {
                // Preserve an unresolved referent. The new lifetime belongs
                // to the type capture and its coercion relates the two uses.
                let region = self.region_var(site, RegionOrigin::Inference);
                let shape = Shape::Reference(mutable, region, referent);
                return Ok(if term.concrete().is_some() {
                    self.scratch
                        .terms
                        .structure(&mut self.checker.typed.types, shape, &[])
                } else {
                    self.scratch.terms.defer_structure(shape, &[])
                });
            }
        }
        let Some(ty) = self.finish_known_input(site, term)? else {
            return Ok(original);
        };
        if !self.checker.typed.types.has_regions(ty) {
            return Ok(original);
        }
        let fresh = self.fresh_region_type(
            site,
            ty,
            InputRegions::TraitArgument,
            (true, false),
            (0, &[], &mut HashMap::default()),
        );
        Ok(fresh.map_or(original, Into::into))
    }

    pub(super) fn scoped_lifetime_record(
        &self,
        nominal: u32,
        regions: store::List,
        arguments: store::List,
    ) -> bool {
        self.checker.inspect_traits
            && arguments == store::List::EMPTY
            && regions != store::List::EMPTY
            && self.checker.typed.aggregates.nominals[nominal as usize].projected_fields
            && self
                .checker
                .typed
                .types
                .region_lists
                .get(regions)
                .iter()
                .all(|region| matches!(region, Region::Bound { depth: 0, .. }))
    }

    fn shorten_projected_local_region(&self, def: DefId, index: usize, region: Region) -> bool {
        region == Region::Static
            && self.checker.typed.contracts.nominals[&def].covariant_lifetime(index)
    }

    pub(super) fn retain_item_call_requirements(
        &mut self,
        def: DefId,
        previous: Term,
        incoming: Term,
    ) -> Result<()> {
        let (Some(previous), Some(incoming_type)) = (previous.concrete(), incoming.concrete())
        else {
            return Ok(());
        };
        let types = &self.checker.typed.types;
        let (Shape::Item(old_def, ..), Shape::Item(new_def, incoming_signature, ..)) =
            (types.get(previous), types.get(incoming_type))
        else {
            return Ok(());
        };
        if old_def != new_def
            || self
                .checker
                .typed
                .aggregates
                .constructors
                .contains_key(&old_def)
            || !self.has_static_input(new_def, incoming_type)
            || self.has_static_input(old_def, previous)
        {
            return Ok(());
        }
        // A local item type has one callable contract across its assignments.
        // Check earlier calls once when an incoming specialization strengthens
        // that contract, including calls whose results were discarded.
        for call in self
            .scratch
            .early_item_calls
            .remove(&def)
            .into_iter()
            .flatten()
        {
            let (signature, Some(Shape::Function { parameters, .. })) = self.call_regions(
                call.source,
                incoming,
                Some(Shape::Item(
                    new_def,
                    incoming_signature.into(),
                    store::List::EMPTY,
                    store::List::EMPTY,
                )),
            )?
            else {
                unreachable!()
            };
            for (position, index) in call.arguments.enumerate() {
                let (source, actual) = self.scratch.early_item_arguments[index];
                let expected = self.scratch.terms.list_child(
                    &self.checker.typed.types,
                    signature,
                    parameters,
                    position,
                );
                self.scratch.region_coercions.push((
                    source,
                    actual,
                    expected,
                    RegionCoercion::SameShape,
                ));
            }
        }
        self.scratch.locals.insert(def, incoming);
        Ok(())
    }

    pub(super) fn item_call_binding(&self, source: Site, term: Term) -> Option<DefId> {
        if !self.checker.flow.regions {
            return None;
        }
        let item = term.concrete()?;
        let Shape::Item(def, ..) = self.checker.typed.types.get(item) else {
            return None;
        };
        let local = *self.checker.references.get(&source)?;
        if self.checker.graph.def(local).kind != crate::names::Kind::Local
            || self
                .checker
                .typed
                .aggregates
                .constructors
                .contains_key(&def)
            || self.has_static_input(def, item)
        {
            return None;
        }
        self.checker
            .typed
            .contracts
            .signatures
            .get(&def)?
            .early
            .iter()
            .any(|param| param.input)
            .then_some(local)
    }

    pub(super) fn remember_item_call(
        &mut self,
        def: DefId,
        source: Site,
        arguments: &[(Site, Term)],
    ) {
        let arena = &mut self.scratch.early_item_arguments;
        let first = arena.len();
        arena.extend_from_slice(arguments);
        self.scratch
            .early_item_calls
            .entry(def)
            .or_default()
            .push(ItemCall {
                source,
                arguments: first..arena.len(),
            });
    }

    fn has_static_input(&self, def: DefId, item: TypeId) -> bool {
        self.scratch
            .specialized_arguments
            .get(&item)
            .is_some_and(|arguments| {
                self.checker.typed.contracts.signatures[&def]
                    .early
                    .iter()
                    .zip(arguments)
                    .any(|(param, argument)| {
                        param.input && argument.is_some_and(|arg| arg.named == Region::Static)
                    })
            })
    }

    pub(super) fn cast_item_regions(
        &mut self,
        site: Site,
        signature: TypeId,
        target: Term,
    ) -> Result<()> {
        let target = self.finish_term(target)?;
        let types = &self.checker.typed.types;
        let Shape::Function {
            binders: 0,
            parameters: inputs,
            result,
            ..
        } = types.get(target)
        else {
            return Ok(());
        };
        if !types.has_regions(target) {
            return Ok(());
        }
        let Shape::Function { binders, .. } = types.get(signature) else {
            unreachable!()
        };
        let result_type = types.get(result);
        let input = types
            .lists
            .get(inputs)
            .iter()
            .find_map(|&ty| match types.get(ty) {
                Shape::Reference(_, region, _) => Some(region),
                _ => None,
            });
        // Cast selection probes the source item with body-level variables, then
        // checks the selected callable conversion under its own binder.
        let probe: Vec<_> = (0..binders)
            .map(|_| self.region_var(site, RegionOrigin::Inference))
            .collect();
        if !probe.is_empty() {
            let instantiation = Substitution {
                arguments: &probe,
                captures: &[],
                remove_binder: true,
            };
            let signature = self.scratch.substitutions.signature(
                &mut self.checker.typed.types,
                signature,
                0,
                &instantiation,
            );
            let Shape::Function { result: from, .. } = self.checker.typed.types.get(signature)
            else {
                unreachable!()
            };
            if let (Shape::Reference(_, a, _), Shape::Reference(_, b, _)) =
                (self.checker.typed.types.get(from), result_type)
            {
                self.require_predicate(site, Predicate::Region(a, leave_callable(b)?));
            }
        }
        if let Some(input) = input {
            let region = self.region_var(site, RegionOrigin::Inference);
            self.require_predicate(site, Predicate::Region(leave_callable(input)?, region));
        }
        Ok(())
    }

    pub(super) fn call_regions(
        &mut self,
        site: Site,
        term: Term,
        shape: Option<Shape<Term>>,
    ) -> Result<(Term, Option<Shape<Term>>)> {
        self.call_regions_with_receiver(site, term, shape, None)
    }

    pub(super) fn call_regions_with_receiver(
        &mut self,
        site: Site,
        term: Term,
        shape: Option<Shape<Term>>,
        receiver: Option<super::methods::OpenedReceiver>,
    ) -> Result<(Term, Option<Shape<Term>>)> {
        let item = matches!(shape, Some(Shape::Item(..)));
        let closure = matches!(shape, Some(Shape::Closure(..)));
        let generic = matches!(shape, Some(Shape::Item(def, ..))
            if self.checker.parameterized(self.generic_owner(def)));
        let branch_item = term
            .concrete()
            .is_some_and(|ty| self.scratch.branch_items.contains(&ty));
        let term = match shape {
            Some(Shape::Item(_, signature, ..) | Shape::Closure(_, signature, ..)) => signature,
            _ => term,
        };
        if let Some(Shape::Closure(id, ..)) = shape
            && let Some(opened) = self.open_inline_closure_output(site, id)?
        {
            return Ok(self.shape(opened));
        }
        let owner = self.shared_signature_owner(shape);
        let signature = match term.concrete() {
            Some(signature) => signature,
            None if let (term, Some(Shape::Function { binders, .. })) = self.shape(term)
                && (matches!(shape, Some(Shape::Function { .. }))
                    || closure
                        && (binders != 0
                            || owner.is_some()
                            || self.has_shared_closure_inputs(shape))) =>
            {
                // The arguments to this invocation may still determine the
                // type of a callable extracted from a generic place.
                let known = self
                    .scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, term)
                    .map_err(|failure| self.checker.error(site, failure.message()))?;
                if let Some(known) = known {
                    known
                } else {
                    // Removing the signature binder also shifts enclosing
                    // lifetimes into the caller's scope, even when the
                    // signature binds no lifetimes of its own.
                    let opened =
                        self.open_deferred_callable_signature(site, term, binders, owner)?;
                    return Ok(self.shape(opened));
                }
            }
            None => return Ok(self.shape(term)),
        };
        let signature = if !item && !closure {
            self.scratch
                .local_projections
                .pending
                .as_deref()
                .and_then(|work| work.captured_callable(signature))
                .unwrap_or(signature)
        } else {
            signature
        };
        let types = &self.checker.typed.types;
        let Shape::Function { binders, .. } = types.get(signature) else {
            return Ok(self.shape(term));
        };
        if !types.has_regions(signature) {
            return Ok(self.shape(signature.into()));
        }
        let signature = if let Some(Shape::Closure(id, ..)) = shape {
            let slots = if owner == Some(self.regions.root) {
                // An inner callback may name a local through a capture
                // of its caller. That slot also belongs to this frame.
                self.universal_slots.max(self.imported_closure_regions())
            } else {
                self.imported_closure_regions()
            };
            self.open_shared_closure_inputs(
                id,
                site,
                signature,
                slots,
                owner == Some(self.regions.root),
            )?
        } else {
            signature
        };
        let types = &self.checker.typed.types;
        let Shape::Function { result, .. } = types.get(signature) else {
            unreachable!()
        };
        let shared_capture = self.checker.inspect_traits
            && !item
            && !closure
            && binders == 0
            && !types.contains_projection(signature);
        if shared_capture
            && let Some((original, opened)) = self.opened_capture
            && original == signature
        {
            return Ok(self.shape(opened.into()));
        }
        let direct_captures = self.checker.for_lowir && types.contains_projection(signature);
        match receiver {
            Some(super::methods::OpenedReceiver::Single(region)) => {
                debug_assert_eq!(binders, 1);
                self.scratch.call_binders.clear();
                self.scratch.call_binders.push(region);
            }
            Some(super::methods::OpenedReceiver::Binders(first)) => {
                self.scratch.call_binders.clear();
                let end = first
                    .checked_add(binders)
                    .ok_or(Missing("receiver binder range"))?;
                self.scratch
                    .call_binders
                    .extend(Region::pending_between(first, end));
            }
            None => self.open_call_binders(site, binders),
        }
        self.scratch.call_captures.clear();
        // An exported closure signature refers to the enclosing body slots
        // directly. Opening its binder shifts those slots back into this
        // body while giving only its own late-bound slots fresh regions.
        let rigid = !item
            && !closure
            && !direct_captures
            && self.call_capture_regions(site, signature, result, binders != 0);
        let env = Substitution {
            arguments: &self.scratch.call_binders,
            captures: &self.scratch.call_captures,
            remove_binder: true,
        };
        let opened =
            self.scratch
                .substitutions
                .signature(&mut self.checker.typed.types, signature, 0, &env);
        if shared_capture && rigid {
            // The captures refer only to this body's fixed caller aliases.
            // Neither higher-ranked openings nor projection proofs are shared.
            self.opened_capture = Some((signature, opened));
        }
        let signature = if branch_item {
            self.instantiate_branch_call(site, opened)
        } else {
            opened
        };
        if item && !generic {
            let Shape::Function { result, .. } = self.checker.typed.types.get(signature) else {
                unreachable!()
            };
            if matches!(self.checker.typed.types.get(result), Shape::Aggregate(..)) {
                self.require_predicate(site, Predicate::WellFormed(result));
            }
        }
        let signature = self.normalize_callable_type(site, signature.into(), true)?;
        if !item {
            self.retain_captured_callable_use(site, signature);
        }
        Ok(self.shape(signature))
    }

    pub(super) fn open_call_binders(&mut self, site: Site, binders: u32) {
        self.scratch.call_binders.clear();
        for _ in 0..binders {
            let argument = self.region_var(
                site,
                if self.checker.listing.semantics || self.scratch.closure_body {
                    RegionOrigin::CallArgument
                } else {
                    RegionOrigin::Inference
                },
            );
            self.scratch.call_binders.push(argument);
        }
    }

    pub(super) fn retain_indirect_projection_scope(
        &mut self,
        site: Site,
        signature: Term,
        input: Term,
    ) {
        if !self.checker.inspect_traits
            || self.scratch.trait_work.universal_count == 0
            || self.scratch.trait_work.has_universal_aliases()
            || !signature.concrete().is_some_and(|signature| {
                let types = &self.checker.typed.types;
                matches!(types.get(signature), Shape::Function { binders: 1.., .. })
                    && types.contains_projection(signature)
            })
        {
            return;
        }
        if matches!(
            self.shape(input).1,
            Some(Shape::Reference(_, Region::Bound { depth: 0, .. }, _))
        ) {
            // The operand is a caller universal. Retain it separately from
            // the fresh binder of the projected function pointer.
            self.retain_universal_aliases(site);
        }
    }

    fn call_capture_regions(
        &mut self,
        site: Site,
        signature: TypeId,
        result: TypeId,
        bound: bool,
    ) -> bool {
        let summary = self
            .scratch
            .region_types
            .summary(&self.checker.typed, signature);
        let captures = &mut self.scratch.call_captures;
        captures.extend(summary.free.iter().filter_map(|&region| match region {
            Region::Bound { depth: 0, index } => Some((index, region)),
            _ => None,
        }));
        if captures.is_empty() {
            return false;
        }
        if self.checker.inspect_traits {
            self.retain_universal_aliases(site);
        }
        let results = &mut self.scratch.call_result_captures;
        results.clear();
        if self.checker.flow.loans {
            let summary = self
                .scratch
                .region_types
                .summary(&self.checker.typed, result);
            results.extend(summary.free.iter().filter_map(|&region| match region {
                Region::Bound { depth: 1, index } => Some(index),
                _ => None,
            }));
        }
        let mut rigid = self.checker.inspect_traits;
        for index in 0..self.scratch.call_captures.len() {
            let (capture, named) = self.scratch.call_captures[index];
            let alias = self.scratch.trait_work.universal_alias(named);
            let mut instance = if self.checker.inspect_traits && alias != named {
                alias
            } else {
                rigid = false;
                self.bind_call_capture(site, named)
            };
            if self.scratch.call_result_captures.contains(&capture) {
                // Keep the callable's capture, its opened binder environment,
                // and the result slot related without tying it to a fresh
                // late-bound argument. Substitute the same slot for any
                // parameter that really does share the capture.
                if bound {
                    instance = self.bind_call_capture(site, instance);
                }
                instance = self.bind_call_capture(site, instance);
            }
            self.scratch.call_captures[index].1 = instance;
        }
        // Allocate in source discovery order and index the selected regions
        // by their outer binder slots for substitution.
        self.scratch
            .call_captures
            .sort_unstable_by_key(|&(index, _)| index);
        rigid
    }

    fn bind_call_capture(&mut self, site: Site, captured: Region) -> Region {
        let instance = self.region_var(site, RegionOrigin::Inference);
        self.explicit_region(site, instance, captured, true);
        instance
    }
}

impl Body<'_, '_> {
    fn instantiate_branch_call(&mut self, site: Site, signature: TypeId) -> TypeId {
        let Shape::Function {
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
            ..
        } = self.checker.typed.types.get(signature)
        else {
            unreachable!();
        };
        let types = &self.checker.typed.types;
        let inputs = types.lists.get(parameters).to_vec();
        let regions: Vec<_> = inputs
            .iter()
            .chain(std::iter::once(&result))
            .flat_map(|&ty| {
                self.scratch
                    .region_types
                    .summary(&self.checker.typed, ty)
                    .free
                    .clone()
            })
            .collect();
        let mut replacements = HashMap::default();
        for region in regions {
            if matches!(region, Region::Pending(_)) && !replacements.contains_key(&region) {
                let instance = self.region_var(site, RegionOrigin::Inference);
                self.require_predicate(site, Predicate::Region(instance, region));
                self.require_predicate(site, Predicate::Region(region, instance));
                replacements.insert(region, instance);
            }
        }
        let map = |r, _| replacements.get(&r).copied().unwrap_or(r);
        let types = &mut self.checker.typed.types;
        let substitution = &mut self.scratch.substitutions;
        substitution.reset();
        let params: Vec<_> = inputs
            .iter()
            .map(|&ty| substitution.rewrite(types, ty, 0, &map))
            .collect();
        let parameters = types.lists.intern(&params);
        let result = substitution.rewrite(types, result, 0, &map);
        types.intern(Shape::Function {
            binders: 0,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        })
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
enum HoleRegion {
    Body(Region),
    Callable(u32, u32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum InputRegions {
    Ordinary,
    Receiver,
    CallArgument,
    TraitArgument,
}

impl Body<'_, '_> {
    pub(super) fn shared_call_argument_place(&self, mut source: Site) -> bool {
        loop {
            source = self.reborrow_source(source);
            match self.checker.syntax(source) {
                Syntax::Unary(UnaryOp::Borrow | UnaryOp::BorrowMut, referent) => {
                    source = source.child(referent);
                }
                _ => break,
            }
        }
        // A stored value already has a type. A temporary such as a borrowed
        // constructor can infer its own generic arguments from the call.
        self.stored_input_place(source)
    }

    fn owned_generic_place(&self, source: Site, shape: Option<Shape<Term>>) -> bool {
        matches!(
            shape,
            Some(Shape::Aggregate(..) | Shape::Array(..) | Shape::Tuple(..))
        ) && self.stored_input_place(source)
    }

    fn stored_input_place(&self, source: Site) -> bool {
        self.write_place_definition(source).is_some_and(|def| {
            matches!(
                self.checker.graph.def(def).kind,
                crate::names::Kind::Local
                    | crate::names::Kind::Parameter
                    | crate::names::Kind::Static
            )
        })
    }

    pub(super) fn fresh_generic_input(&self, source: Site, shape: Option<Shape<Term>>) -> bool {
        if self.owned_generic_place(source, shape) {
            return true;
        }
        if !matches!(shape, Some(Shape::Aggregate(..))) {
            return false;
        }
        let source = self.reborrow_source(source);
        match self.checker.syntax(source) {
            Syntax::Call(callee, _) => self
                .checker
                .references
                .get(&self.transparent(source.child(callee)))
                .is_some_and(|&def| {
                    self.checker.graph.def(def).kind == crate::names::Kind::Function
                }),
            Syntax::MethodCall(..) | Syntax::GenericMethodCall(..) => true,
            _ => false,
        }
    }

    pub(super) fn finish_known_input(&mut self, site: Site, term: Term) -> Result<Option<TypeId>> {
        self.scratch
            .terms
            .finish_known(&mut self.checker.typed.types, term)
            .map_err(|err| self.checker.error(site, err.message()))
    }

    pub(super) fn fresh_callable_value(
        &mut self,
        source: Site,
        ty: TypeId,
    ) -> Result<Option<Term>> {
        let typed = &mut self.checker.typed;
        if !typed.types.has_regions(ty)
            || !self
                .scratch
                .region_types
                .summary(typed, ty)
                .free
                .contains(&Region::Static)
        {
            return Ok(None);
        }
        let allocator = std::cell::RefCell::new((&mut self.regions, &mut typed.regions));
        let fresh = self
            .scratch
            .substitutions
            .rewrite_occurrences(&mut typed.types, ty, 0, &|region, _| {
                if region != Region::Static {
                    return region;
                }
                let (unit, facts) = &mut *allocator.borrow_mut();
                unit.fresh(facts, source, RegionOrigin::Inference)
            })
            .ok_or_else(|| {
                self.checker
                    .error(source, "region contract work budget exhausted")
            })?;
        Ok((fresh != ty).then_some(fresh.into()))
    }

    pub(super) fn prepare_generic_result_regions(
        &mut self,
        actual: Term,
        expected: Term,
        source: Site,
    ) -> Result<()> {
        let args = match self.checker.syntax(source) {
            Syntax::Call(callee, args)
                if self
                    .checker
                    .references
                    .get(&self.transparent(source.child(callee)))
                    .is_some_and(|&def| {
                        self.checker.graph.def(def).kind == crate::names::Kind::Function
                    }) =>
            {
                args
            }
            Syntax::MethodCall(_, _, args) | Syntax::GenericMethodCall(_, _, args) => args,
            _ => return Ok(()),
        };
        if self
            .checker
            .graph
            .modules
            .file(source.file)
            .arena
            .children(args)
            .any(|arg| {
                matches!(
                    self.checker.syntax(self.transparent(source.child(arg))),
                    Syntax::Closure { .. }
                )
            })
        {
            return Ok(());
        }
        let (actual, Some(Shape::Aggregate(def, _, _, actual_args))) = self.shape(actual) else {
            return Ok(());
        };
        let (expected, Some(Shape::Aggregate(expected_def, _, _, expected_args))) =
            self.shape(expected)
        else {
            return Ok(());
        };
        if def != expected_def {
            return Ok(());
        }
        let pairs: Vec<_> = {
            let terms = &self.scratch.terms;
            let types = &self.checker.typed.types;
            terms
                .item_arguments(types, actual, actual_args)
                .iter()
                .zip(terms.item_arguments(types, expected, expected_args))
                .filter_map(|(&a, &b)| match (a, b) {
                    (Argument::Type(a), Argument::Type(b)) => Some((a, b)),
                    _ => None,
                })
                .collect()
        };
        for (a, b) in pairs {
            let (left, ls) = self.shape(a);
            if ls.is_none()
                && self.scratch.terms.is_generic_argument(left)
                && !self.scratch.terms.is_captured_input(left)
                && !self.scratch.terms.is_deferred_object(left)
                && let Some(ty) = b.concrete()
                && self.checker.typed.types.has_regions(ty)
                && !contains_object_type(&self.checker.typed.types, ty)
                && self
                    .scratch
                    .region_types
                    .summary(&self.checker.typed, ty)
                    .free
                    .iter()
                    .any(|region| matches!(region, Region::Bound { depth: 0, .. }))
            {
                let fresh = self.fresh_regions_at(source, ty, 0, RegionOrigin::Inference)?;
                self.unify(left, fresh.into(), source)?;
            }
        }
        Ok(())
    }

    pub(super) fn prepare_region_holes(
        &mut self,
        actual: Term,
        expected: Term,
        source: Site,
        input: InputRegions,
    ) -> Result<()> {
        if input == InputRegions::TraitArgument
            && let Some(Shape::Reference(mutable, region, referent)) = self.shape(actual).1
            && let Some(referent) = referent.concrete()
            && !self.checker.typed.types.has_regions(referent)
        {
            // The argument is a subtype of the trait input: a `'static`
            // operand only bounds the selected lifetime from below, as
            // `From::from("")` leaves `Cow<'_, str>` free to shorten.
            if matches!(
                region,
                Region::Bound { .. } | Region::Pending(_) | Region::Static
            ) {
                let region = self.region_var(source, RegionOrigin::Inference);
                let ty = self
                    .checker
                    .typed
                    .types
                    .intern(Shape::Reference(mutable, region, referent));
                self.unify(expected, ty.into(), source)?;
            }
            return Ok(());
        }
        let mut first = Some((actual, expected, 0));
        let mut pending = Vec::new();
        let mut environments = Vec::new();
        let mut variables = HashMap::default();
        let receiver_input = input == InputRegions::Receiver;
        let subtype_input = receiver_input || input == InputRegions::CallArgument;
        let mut root = true;
        let mut shared_input = false;
        let mut covariant_pointer = false;
        while let Some((a, b, context)) = first.take().or_else(|| pending.pop()) {
            let (left, ls) = self.shape(a);
            let (right, rs) = self.shape(b);
            if root {
                root = false;
                // A shared argument can be coerced to a shorter instance
                // of a generic referent. Its final type relation supplies
                // the variance checks, including nested invariant fields.
                shared_input = input == InputRegions::Ordinary
                    && matches!(ls, Some(Shape::Reference(false, ..)))
                    && matches!(rs, Some(Shape::Reference(false, ..)))
                    && self.checker.graph.has_source_sysroot();
                // `*const T` is covariant in `T`, so coercing a reference or
                // raw pointer into `*const ?T` can shorten covariant regions
                // inside `T`; `RegionCoercion::RawPointer` still checks exact
                // variance on the pointee.
                covariant_pointer = input == InputRegions::Ordinary
                    && matches!(ls, Some(Shape::Reference(..) | Shape::Pointer(..)))
                    && matches!(rs, Some(Shape::Pointer(false, _)));
            }
            if left == right || right.concrete().is_some() {
                continue;
            }
            // An object with an inferred associated result already has
            // a principal and lifetime. Replacing the whole object with
            // the operand here would force equality before an upcast.
            if rs.is_none() && self.scratch.terms.is_deferred_object(right) {
                continue;
            }
            let generic =
                rs.is_none() && (receiver_input || self.scratch.terms.is_generic_argument(right));
            let fresh_input = generic
                && context == 0
                && (subtype_input
                    || shared_input
                    || covariant_pointer
                    || input == InputRegions::TraitArgument
                        && matches!(ls, Some(Shape::Reference(..)))
                    || self.fresh_generic_input(source, ls));
            let mut ty = left.concrete();
            if ty.is_none() && fresh_input {
                ty = self.finish_known_input(source, left)?;
            }
            if let (Some(ty), None) = (ty, rs)
                && self.checker.typed.types.has_regions(ty)
            {
                if (subtype_input
                    || covariant_pointer && !self.scratch.terms.is_captured_input(right))
                    && fresh_input
                {
                    // Separate slots can shorten independently even when
                    // the operand supplies the same lifetime for both.
                    let fresh = self.fresh_regions_at(source, ty, 0, RegionOrigin::Annotation)?;
                    self.unify(right, fresh.into(), source)?;
                    continue;
                }
                // Fresh input regions can select a subtype of a place or
                // function pointer. Nested callable binders stay intact.
                let fresh_input =
                    fresh_input || generic && matches!(ls, Some(Shape::Function { .. }));
                // A previously captured hole is shared with the closure.
                // Keep a static lifetime valid in both bodies instead of
                // replacing it with a variable local to this argument.
                let shorten_static = fresh_input
                    && (receiver_input || shared_input || matches!(ls, Some(Shape::Aggregate(..))))
                    && !self.scratch.terms.is_captured_input(right);
                if let Some(fresh) = self.fresh_region_type(
                    source,
                    ty,
                    input,
                    (fresh_input, shorten_static),
                    (context, &environments, &mut variables),
                ) {
                    self.unify(right, fresh.into(), source)?;
                }
                continue;
            }
            if ty.is_none()
                && rs.is_none()
                && subtype_input
                && fresh_input
                && matches!(ls, Some(Shape::Aggregate(..)))
                && let Some(fresh) =
                    self.fresh_open_aggregate(source, left, RegionOrigin::Annotation)?
            {
                self.unify(right, fresh, source)?;
                continue;
            }
            let (left, ls) = if let Some(Shape::Item(_, ty, ..)) = ls {
                self.shape(ty)
            } else {
                (left, ls)
            };
            if let (Some(Shape::Reference(_, region, _)), Some(Shape::Reference(_, _, referent))) =
                (ls, rs)
                && self.shape(referent).1.is_none()
            {
                let identity = hole_region(region, context, &environments);
                if matches!(identity, HoleRegion::Callable(..)) {
                    variables
                        .entry(identity)
                        .or_insert_with(|| self.region_var(source, RegionOrigin::Annotation));
                }
            }
            let lists = match (ls, rs) {
                (
                    Some(Shape::Aggregate(owner, _, _, a)),
                    Some(Shape::Aggregate(expected, _, _, b)),
                ) if subtype_input && owner == expected => {
                    let terms = &self.scratch.terms;
                    let types = &self.checker.typed.types;
                    for (&a, &b) in terms
                        .item_arguments(types, left, a)
                        .iter()
                        .zip(terms.item_arguments(types, right, b))
                    {
                        if let (Argument::Type(a), Argument::Type(b)) = (a, b) {
                            pending.push((a, b, context));
                        }
                    }
                    None
                }
                (
                    Some(Shape::Function {
                        parameters: a,
                        result: x,
                        ..
                    }),
                    Some(Shape::Function {
                        parameters: b,
                        result: y,
                        ..
                    }),
                ) => {
                    let nested = u32::try_from(environments.len())? + 1;
                    environments.push(context);
                    pending.push((x, y, nested));
                    Some((a, b, nested))
                }
                (Some(Shape::Tuple(a)), Some(Shape::Tuple(b))) => Some((a, b, context)),
                (Some(Shape::Reference(true, _, a)), Some(Shape::Reference(true, _, b)))
                    if context == 0
                        && input == InputRegions::Ordinary
                        && self.checker.graph.has_source_sysroot()
                        && matches!(self.shape(a).1, Some(Shape::Aggregate(..)))
                        && self.shape(b).1.is_none() =>
                {
                    // An invariant operand determines its referent. Keep
                    // its regions available to later contextual arguments.
                    None
                }
                (
                    Some(Shape::Reference(_, _, a)),
                    Some(Shape::Reference(_, _, b) | Shape::Pointer(false, b)),
                )
                | (Some(Shape::Pointer(_, a)), Some(Shape::Pointer(_, b)))
                | (Some(Shape::Array(a, _)), Some(Shape::Array(b, _)))
                | (Some(Shape::Slice(a)), Some(Shape::Slice(b))) => {
                    pending.push((a, b, context));
                    None
                }
                _ => None,
            };
            if let Some((a, b, context)) = lists {
                let terms = &self.scratch.terms;
                let types = &self.checker.typed.types;
                let len = terms
                    .list_len(types, left, a)
                    .min(terms.list_len(types, right, b));
                for index in (0..len).rev() {
                    pending.push((
                        terms.list_child(types, left, a, index),
                        terms.list_child(types, right, b, index),
                        context,
                    ));
                }
            }
        }
        Ok(())
    }

    fn fresh_region_type(
        &mut self,
        source: Site,
        ty: TypeId,
        input: InputRegions,
        (fresh_input, shorten_static): (bool, bool),
        (context, environments, variables): (u32, &[u32], &mut HashMap<HoleRegion, Region>),
    ) -> Option<TypeId> {
        let regions = self
            .scratch
            .region_types
            .summary(&self.checker.typed, ty)
            .free
            .as_slice();
        let trait_callable = self.checker.listing.semantics
            && input == InputRegions::TraitArgument
            && matches!(self.checker.typed.types.get(ty), Shape::Function { .. });
        let origin = if input == InputRegions::TraitArgument {
            RegionOrigin::Inference
        } else {
            RegionOrigin::Annotation
        };
        let accepts =
            |region| shorten_static || matches!(region, Region::Bound { .. } | Region::Pending(_));
        if let &[region] = regions
            && context == 0
            && fresh_input
        {
            if !accepts(region) {
                return None;
            }
            let fresh = self.region_var(source, origin);
            if trait_callable && matches!(region, Region::Bound { .. }) {
                self.retain_universal_aliases(source);
            }
            return Some(self.rewrite_region_type(ty, |r| (r == region).then_some(fresh)));
        }
        let regions = regions.to_vec();
        let mut substitutions = HashMap::default();
        let mut has_capture = false;
        for region in regions.into_iter().filter(|&region| accepts(region)) {
            let fresh = match hole_region(region, context, environments) {
                HoleRegion::Body(_) if fresh_input => {
                    has_capture |= trait_callable && matches!(region, Region::Bound { .. });
                    self.region_var(source, origin)
                }
                HoleRegion::Body(_) => continue,
                identity @ HoleRegion::Callable(..) => *variables
                    .entry(identity)
                    .or_insert_with(|| self.region_var(source, RegionOrigin::Annotation)),
            };
            substitutions.insert(region, fresh);
        }
        if substitutions.is_empty() {
            return None;
        }
        if has_capture {
            // Keep the body binder available for proof of the inferred
            // callable argument and its coercion.
            self.retain_universal_aliases(source);
        }
        Some(self.rewrite_region_type(ty, |r| substitutions.get(&r).copied()))
    }

    pub(super) fn rewrite_region_type(
        &mut self,
        ty: TypeId,
        replacement: impl Fn(Region) -> Option<Region>,
    ) -> TypeId {
        let map = |region, depth| {
            let outside = match region {
                Region::Bound {
                    depth: binder,
                    index,
                } if binder >= depth => Region::Bound {
                    depth: binder - depth,
                    index,
                },
                Region::Bound { .. } => return region,
                other => other,
            };
            replacement(outside).unwrap_or(region)
        };
        self.scratch.substitutions.reset();
        self.scratch
            .substitutions
            .rewrite(&mut self.checker.typed.types, ty, 0, &map)
    }
}

fn hole_region(region: Region, mut context: u32, environments: &[u32]) -> HoleRegion {
    let Region::Bound { mut depth, index } = region else {
        return HoleRegion::Body(region);
    };
    while depth != 0 && context != 0 {
        depth -= 1;
        context = environments[context as usize - 1];
    }
    if context == 0 {
        HoleRegion::Body(Region::Bound { depth, index })
    } else {
        HoleRegion::Callable(context, index)
    }
}

fn contains_object_type(types: &super::Types, root: TypeId) -> bool {
    use crate::names::types::store::Child;
    if !types.has_object_types() {
        return false;
    }
    let mut stack = vec![root];
    let mut seen = crate::names::types::HashSet::default();
    let mut found = false;
    while let Some(ty) = stack.pop() {
        if !seen.insert(ty) {
            continue;
        }
        types.for_each_child(ty, |child| match child {
            Child::Direct(inner) => stack.push(inner),
            Child::Object(_) => found = true,
            Child::Opaque(args) => {
                types.for_each_type_argument(args, |inner| stack.push(inner));
            }
            Child::Function(_, parameters, result) => {
                stack.extend_from_slice(types.lists.get(parameters));
                stack.push(result);
            }
            Child::Projection(..)
            | Child::Future(_)
            | Child::Pattern(_)
            | Child::Item(..)
            | Child::Closure(..)
            | Child::Generator(..)
            | Child::Coroutine(_) => {}
        });
        if found {
            return true;
        }
    }
    false
}

fn leave_callable(region: Region) -> FactResult<Region> {
    Ok(match region {
        Region::Bound { depth, index } => Region::Bound {
            depth: depth
                .checked_sub(1)
                .ok_or(Missing("outer callable depth"))?,
            index,
        },
        other => other,
    })
}
